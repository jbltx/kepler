/// What is wrong with an effect, for the agent or person who wrote it: the field, the problem and
/// a fix to try.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// The path in the document, such as `init.life` or `update[2].amount`.
    pub field: String,
    pub problem: String,
    pub fix: String,
}

impl Error {
    pub(crate) fn new(field: &str, problem: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            field: field.to_owned(),
            problem: problem.into(),
            fix: fix.into(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "`{}`: {}. Fix: {}", self.field, self.problem, self.fix)
    }
}

impl std::error::Error for Error {}
