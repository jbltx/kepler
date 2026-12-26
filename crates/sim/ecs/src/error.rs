use crate::codec::CodecError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// A NaN or an infinity reached the state.
    NonFinite { system: String, part: String },
    /// A value could not be encoded or decoded.
    Codec { part: String, error: CodecError },
    /// The bytes are not a snapshot of this version, or are damaged. The world is unchanged.
    NotASnapshot,
    /// The snapshot holds other components or resources than the world registered. The world is
    /// unchanged.
    OtherParts {
        missing: Vec<String>,
        unknown: Vec<String>,
    },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NonFinite { system, part } => {
                write!(
                    f,
                    "system `{system}` wrote a NaN or an infinity to `{part}`"
                )
            }
            Self::Codec { part, error } => write!(f, "`{part}`: {error}"),
            Self::NotASnapshot => f.write_str("not a snapshot of this version, or damaged"),
            Self::OtherParts { missing, unknown } => write!(
                f,
                "the snapshot doesn't fit this world: it lacks {missing:?} and has unknown {unknown:?}"
            ),
        }
    }
}

impl std::error::Error for Error {}
