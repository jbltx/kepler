/// An argument or a result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
}

/// The state of a script between two calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    /// The hash of the module's bytes. Only the same module can load this.
    pub module: u64,
    /// This can hold a NaN: here its bits look like any others, so nothing refuses it. They are
    /// still the same on every platform, because each calculation gives the same NaN.
    pub memory: Vec<u8>,
    /// The bits of each global that can change.
    pub globals: Vec<u64>,
}
