//! How a program gets to a hub: through the project on this machine, or over the network.

use std::{
    env, fmt,
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    time::Duration,
};

use rustls::pki_types::ServerName;

use crate::{Client, Fingerprint, Token, Trouble, client::broken, timed::Timed, tls};

/// How somebody names a hub on another machine. The token never comes from an argument, because
/// other users can see those.
#[derive(Default)]
pub struct Remote {
    /// `<host>:<port>`
    pub hub: Option<String>,
    pub token: Option<String>,
    pub token_file: Option<PathBuf>,
    /// Of the only certificate to trust. Otherwise it is one that this machine trusts.
    pub fingerprint: Option<String>,
}

impl Remote {
    /// Takes what is missing from KEPLER_HUB, KEPLER_TOKEN, KEPLER_TOKEN_FILE and
    /// KEPLER_HUB_FINGERPRINT.
    ///
    /// Never from the project: one from a stranger could send the token to the stranger's machine.
    #[must_use]
    pub fn or_environment(mut self) -> Self {
        let get = |name| env::var(name).ok();
        self.hub = self.hub.or_else(|| get("KEPLER_HUB"));
        // A file that somebody names goes before the variables.
        if self.token.is_none() && self.token_file.is_none() {
            self.token = get("KEPLER_TOKEN");
            self.token_file = env::var_os("KEPLER_TOKEN_FILE").map(Into::into);
        }
        self.fingerprint = self.fingerprint.or_else(|| get("KEPLER_HUB_FINGERPRINT"));
        self
    }
}

/// The way to one hub.
#[derive(Clone)]
pub enum Access {
    /// The hub of this project, which runs on this machine for the same user.
    Here(PathBuf),
    There(Box<There>),
}

/// A hub on another machine.
#[derive(Clone)]
pub struct There {
    host: String,
    port: u16,
    name: ServerName<'static>,
    token: Token,
    fingerprint: Option<Fingerprint>,
    /// For what a program remembers about this hub.
    folder: PathBuf,
}

impl Access {
    /// The hub that `remote` names, or the one of the project if it names none.
    ///
    /// # Errors
    /// If a part of `remote` is missing or isn't right.
    pub fn find(
        project: impl FnOnce() -> Result<PathBuf, String>,
        remote: Remote,
    ) -> Result<Self, String> {
        let token = Token::find(remote.token, remote.token_file.as_deref())?;
        let Some(hub) = remote.hub else {
            // Otherwise somebody could believe to be that agent, and be the user instead.
            if token.is_some() || remote.fingerprint.is_some() {
                return Err(
                    "there is a token or a fingerprint, but no hub. Name it with --hub or \
                            KEPLER_HUB"
                        .into(),
                );
            }
            return project().map(Self::Here);
        };
        let wrong = || "a hub is <host>:<port>, such as hub.example.com:7878".to_owned();
        let (host, port) = hub.rsplit_once(':').ok_or_else(wrong)?;
        let port = port.parse().map_err(|_| wrong())?;
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let host = host.to_ascii_lowercase();
        let name = ServerName::try_from(host.clone()).map_err(|_| wrong())?;
        let token = token.ok_or("this needs a token: KEPLER_TOKEN_FILE or KEPLER_TOKEN")?;
        let fingerprint = remote.fingerprint.as_deref().map(str::parse).transpose()?;
        let state = match env::var_os("XDG_STATE_HOME") {
            Some(state) => state.into(),
            None => env::home_dir()
                .ok_or("there is no home folder. Set XDG_STATE_HOME")?
                .join(".local/state"),
        };
        // The host is a name or an address, so it can't lead anywhere else. Windows allows no `:`,
        // and no name of a host has a `+`, so two hubs never share a folder.
        let folder = format!("{}+{port}", host.replace(':', "+"));
        Ok(Self::There(Box::new(There {
            host,
            port,
            name,
            token,
            fingerprint,
            folder: state.join("kepler/hubs").join(folder),
        })))
    }

    /// Where a program can remember things about this hub, below `.kepler/local`.
    #[must_use]
    pub fn folder(&self) -> &Path {
        match self {
            Self::Here(project) => project,
            Self::There(there) => &there.folder,
        }
    }

    /// # Errors
    /// If there is no hub, or it doesn't let this program in.
    pub fn connect(&self) -> Result<Client, Trouble> {
        match self {
            Self::Here(project) => Client::connect(project),
            Self::There(there) => {
                let (address, line) = there.reach()?;
                let host = format!("{there}");
                Client::enter(line, address, &host, &there.token)
            }
        }
    }
}

impl There {
    fn reach(&self) -> Result<(SocketAddr, tls::Line), Trouble> {
        let addresses = (&*self.host, self.port).to_socket_addrs();
        let addresses = addresses.map_err(|e| Trouble::Away(format!("{}: {e}", self.host)))?;
        let mut why = format!("{} has no address", self.host);
        for address in addresses {
            match TcpStream::connect_timeout(&address, CONNECT) {
                Ok(stream) => {
                    let stream = Timed::new(stream, CONNECT).map_err(broken)?;
                    let line = tls::connect(stream, self.name.clone(), self.fingerprint);
                    return Ok((address, line.map_err(Trouble::Refused)?));
                }
                Err(e) => why = format!("{address}: {e}"),
            }
        }
        Err(Trouble::Away(why))
    }
}

/// As in the address of a web page.
impl fmt::Display for There {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.name {
            ServerName::IpAddress(rustls::pki_types::IpAddr::V6(_)) => {
                write!(f, "[{}]:{}", self.host, self.port)
            }
            _ => write!(f, "{}:{}", self.host, self.port),
        }
    }
}

pub(crate) const CONNECT: Duration = Duration::from_secs(10);

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "kepler_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn find(
        hub: Option<&str>,
        token: Option<&str>,
        fingerprint: Option<&str>,
    ) -> Result<Access, String> {
        let remote = Remote {
            hub: hub.map(Into::into),
            token: token.map(Into::into),
            token_file: None,
            fingerprint: fingerprint.map(Into::into),
        };
        Access::find(|| Ok("game".into()), remote)
    }

    #[test]
    fn a_hub_has_a_name_a_port_and_a_token() {
        for (hub, shown, folder) in [
            (
                "Hub.example.com:7878",
                "hub.example.com:7878",
                "hub.example.com+7878",
            ),
            ("127.0.0.1:1", "127.0.0.1:1", "127.0.0.1+1"),
            ("[::1]:1", "[::1]:1", "++1+1"),
        ] {
            let Ok(Access::There(there)) = find(Some(hub), Some(TOKEN), None) else {
                panic!("{hub}")
            };
            assert_eq!(there.to_string(), shown);
            assert!(there.folder.ends_with(folder), "{}", there.folder.display());
        }
        for hub in [
            "",
            "hub",
            "hub:",
            "hub:x",
            ":1",
            "../..:1",
            "a/b:1",
            "https://hub:1",
        ] {
            assert!(find(Some(hub), Some(TOKEN), None).is_err(), "{hub}");
        }
        assert!(find(Some("hub:1"), None, None).is_err());
        assert!(find(Some("hub:1"), Some(TOKEN), Some("12:34")).is_err());
        let long = "AB:".repeat(31) + "ab";
        assert!(find(Some("hub:1"), Some(TOKEN), Some(&long)).is_ok());
    }

    #[test]
    fn two_hubs_never_share_a_folder() {
        let folder = |hub| {
            let access = find(Some(hub), Some(TOKEN), None).unwrap();
            access.folder().to_owned()
        };
        assert_ne!(folder("[2001:db8::1]:7878"), folder("2001-db8--1:7878"));
        assert_ne!(folder("hub:1"), folder("hub:2"));
    }

    #[test]
    fn a_token_without_a_hub_is_a_mistake() {
        assert!(matches!(find(None, None, None), Ok(Access::Here(_))));
        assert!(find(None, Some(TOKEN), None).is_err());
    }
}
