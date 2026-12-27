use alloc::{string::String, vec, vec::Vec};

use crate::abi::{Host, Reason};

/// What a task can keep between two calls. [`crate::state!`] writes this for a struct.
///
/// There is none for `usize`, which has another size in wasm.
pub trait State: Sized {
    fn write(&self, out: &mut Writer);
    /// Reads what `write` wrote, in the same order.
    fn read(input: &mut Reader) -> Self;
}

/// Declares a struct that a task can keep.
///
/// ```
/// kepler_sdk::state! {
///     struct Combo {
///         hits: u32,
///         damage: f64,
///         last: Option<String>,
///     }
/// }
/// ```
#[macro_export]
macro_rules! state {
    (
        $(#[$meta:meta])*
        $seen:vis struct $name:ident {
            $($(#[$about:meta])* $field_seen:vis $field:ident: $type:ty),* $(,)?
        }
    ) => {
        $(#[$meta])*
        $seen struct $name {
            $($(#[$about])* $field_seen $field: $type),*
        }

        impl $crate::State for $name {
            fn write(&self, _out: &mut $crate::Writer) {
                $($crate::State::write(&self.$field, _out);)*
            }

            fn read(_input: &mut $crate::Reader) -> Self {
                Self { $($field: $crate::State::read(_input)),* }
            }
        }
    };
}

pub struct Writer<'a> {
    host: &'a dyn Host,
    bytes: Vec<u8>,
}

impl<'a> Writer<'a> {
    pub(crate) fn new(host: &'a dyn Host) -> Self {
        Self {
            host,
            bytes: vec![],
        }
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

pub struct Reader<'a> {
    host: &'a dyn Host,
    bytes: &'a [u8],
}

impl Reader<'_> {
    /// Reads one value that takes all bytes.
    pub(crate) fn whole<T: State>(bytes: &[u8], host: &dyn Host) -> T {
        let mut input = Reader { host, bytes };
        let value = T::read(&mut input);
        if input.bytes.is_empty() {
            value
        } else {
            input.fail()
        }
    }

    fn take<const N: usize>(&mut self) -> [u8; N] {
        match self.bytes.split_first_chunk() {
            Some((first, rest)) => {
                self.bytes = rest;
                *first
            }
            None => self.fail(),
        }
    }

    /// The bytes are from another version of the script.
    fn fail(&self) -> ! {
        self.host.fail(Reason::BadState, "")
    }
}

macro_rules! integers {
    ($($type:ty),+) => {$(
        impl State for $type {
            fn write(&self, out: &mut Writer) {
                out.bytes.extend(self.to_le_bytes());
            }
            fn read(input: &mut Reader) -> Self {
                Self::from_le_bytes(input.take())
            }
        }
    )+};
}

integers!(u8, u16, u32, u64, i8, i16, i32, i64);

macro_rules! floats {
    ($($type:ty),+) => {$(
        impl State for $type {
            fn write(&self, out: &mut Writer) {
                if self.is_nan() {
                    out.host.fail(Reason::NotANumber, "");
                }
                out.bytes.extend(self.to_le_bytes());
            }
            /// The bytes can be damaged, or from somewhere else than `write`.
            fn read(input: &mut Reader) -> Self {
                let value = Self::from_le_bytes(input.take());
                if value.is_nan() {
                    input.host.fail(Reason::NotANumber, "");
                }
                value
            }
        }
    )+};
}

floats!(f32, f64);

impl State for bool {
    fn write(&self, out: &mut Writer) {
        u8::from(*self).write(out);
    }

    fn read(input: &mut Reader) -> Self {
        match u8::read(input) {
            0 => false,
            1 => true,
            _ => input.fail(),
        }
    }
}

impl<T: State> State for Option<T> {
    fn write(&self, out: &mut Writer) {
        self.is_some().write(out);
        if let Some(value) = self {
            value.write(out);
        }
    }

    fn read(input: &mut Reader) -> Self {
        bool::read(input).then(|| T::read(input))
    }
}

impl<T: State> State for Vec<T> {
    fn write(&self, out: &mut Writer) {
        crate::calc::index(self.len()).write(out);
        for value in self {
            value.write(out);
        }
    }

    fn read(input: &mut Reader) -> Self {
        let length = u32::read(input);
        // Without `collect`, which would trust a wrong length and ask for all of its memory.
        let mut list = vec![];
        for _ in 0..length {
            list.push(T::read(input));
        }
        list
    }
}

impl State for String {
    fn write(&self, out: &mut Writer) {
        crate::calc::index(self.len()).write(out);
        out.bytes.extend(self.as_bytes());
    }

    fn read(input: &mut Reader) -> Self {
        Self::from_utf8(Vec::read(input)).unwrap_or_else(|_| input.fail())
    }
}
