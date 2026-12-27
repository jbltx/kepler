//! TLS between the hub and agents on other machines. All of it is rustls, and only TLS 1.3.
//!
//! A client trusts a certificate if this machine does, or, with a [`Fingerprint`], only the one that
//! has it. The second way is for a test or a home network, where nobody signs certificates.

use std::{
    fmt,
    io::{self, Read, Write},
    path::Path,
    str::FromStr,
    sync::Arc,
    time::Duration,
};

use rustls::{
    ClientConfig, ClientConnection, DigitallySignedStruct, DistinguishedName, Error, RootCertStore,
    ServerConfig, ServerConnection, SignatureScheme, StreamOwned,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{CryptoProvider, aws_lc_rs, verify_tls13_signature},
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject},
    version::TLS13,
};
use sha2::{Digest, Sha256};

use crate::{private::is_same, timed::Timed, tokens::read_private};

/// The SHA-256 of a certificate. It is no secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    fn of(certificate: &CertificateDer) -> Self {
        Self(Sha256::digest(certificate).into())
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// Takes what the hub prints, and also what `openssl x509 -fingerprint -sha256` does.
impl FromStr for Fingerprint {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let wrong = "a fingerprint is a SHA-256, so 64 digits from 0 to f";
        let digits = text.replace(':', "");
        if digits.len() != 64 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(wrong);
        }
        let mut bytes = [0; 32];
        for (byte, two) in bytes.iter_mut().zip(digits.as_bytes().chunks(2)) {
            let two = str::from_utf8(two).map_err(|_| wrong)?;
            *byte = u8::from_str_radix(two, 16).map_err(|_| wrong)?;
        }
        Ok(Self(bytes))
    }
}

/// Reads the hub's certificate and key, as PEM.
pub(crate) fn server(
    certificate: &Path,
    key: &Path,
) -> Result<(Arc<ServerConfig>, Fingerprint), String> {
    let at = |file: &Path, e: &dyn fmt::Display| format!("{}: {e}", file.display());
    let chain: Result<Vec<_>, _> =
        CertificateDer::pem_file_iter(certificate).and_then(Iterator::collect);
    let chain = chain.map_err(|e| at(certificate, &e))?;
    let first = chain
        .first()
        .ok_or_else(|| at(certificate, &"there is no certificate in it"))?;
    let fingerprint = Fingerprint::of(first);
    let text = read_private(key).map_err(|e| at(key, &e))?;
    // Without the reason, so that no message can hold a part of the key.
    let key = PrivateKeyDer::from_pem_slice(text.as_bytes())
        .map_err(|_| at(key, &"there is no private key in it"))?;
    let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_protocol_versions(&[&TLS13])
        .and_then(|config| config.with_no_client_auth().with_single_cert(chain, key))
        .map_err(|e| at(certificate, &e))?;
    Ok((Arc::new(config), fingerprint))
}

pub(crate) fn accept(stream: Timed, config: &Arc<ServerConfig>) -> Result<Line, Error> {
    let connection = ServerConnection::new(Arc::clone(config))?;
    Ok(Line::Hub(Box::new(StreamOwned::new(connection, stream))))
}

pub(crate) fn connect(
    stream: Timed,
    name: ServerName<'static>,
    pinned: Option<Fingerprint>,
) -> Result<Line, String> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_protocol_versions(&[&TLS13])
        .map_err(|e| e.to_string())?;
    let config = match pinned {
        Some(fingerprint) => config
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Pinned {
                fingerprint,
                provider,
            }))
            .with_no_client_auth(),
        None => {
            let mut roots = RootCertStore::empty();
            // Without any, no certificate is right. That is an error with a reason too.
            roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
            config.with_root_certificates(roots).with_no_client_auth()
        }
    };
    let connection = ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
    Ok(Line::Client(Box::new(StreamOwned::new(connection, stream))))
}

/// Accepts one certificate, whatever its name and its dates say.
#[derive(Debug)]
struct Pinned {
    fingerprint: Fingerprint,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if is_same(&Fingerprint::of(certificate).0, &self.fingerprint.0) {
            return Ok(ServerCertVerified::assertion());
        }
        Err(Error::General(
            "its certificate has another fingerprint".into(),
        ))
    }

    /// We never offer TLS 1.2.
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(Error::General("TLS 1.2 isn't supported".into()))
    }

    /// Whoever answers must have the key too, because everybody can get the certificate.
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls13_signature(message, certificate, signed, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        let algorithms = &self.provider.signature_verification_algorithms;
        algorithms.supported_schemes()
    }

    fn root_hint_subjects(&self) -> Option<&[DistinguishedName]> {
        None
    }
}

/// A connection, with TLS or on this machine without it.
pub(crate) enum Line {
    Plain(Timed),
    Hub(Box<StreamOwned<ServerConnection, Timed>>),
    Client(Box<StreamOwned<ClientConnection, Timed>>),
}

impl Line {
    /// Gives it this much time from now on.
    pub fn allow(&mut self, time: Duration) {
        match self {
            Self::Plain(stream) => stream,
            Self::Hub(stream) => &mut stream.sock,
            Self::Client(stream) => &mut stream.sock,
        }
        .allow(time);
    }
}

impl Read for Line {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(stream) => stream.read(bytes),
            Self::Hub(stream) => stream.read(bytes),
            Self::Client(stream) => stream.read(bytes),
        }
    }
}

impl Write for Line {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(stream) => stream.write(bytes),
            Self::Hub(stream) => stream.write(bytes),
            Self::Client(stream) => stream.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(stream) => stream.flush(),
            Self::Hub(stream) => stream.flush(),
            Self::Client(stream) => stream.flush(),
        }
    }
}
