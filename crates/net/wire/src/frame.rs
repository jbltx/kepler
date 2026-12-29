//! The bytes of the real transports, natively and in a browser.
//!
//! A message on a stream of its own ends with the stream. The ordered stream carries messages one
//! after another, so each goes after its length, four bytes little-endian. Both readers stop at a
//! limit: the bytes come from the network.

/// The most bytes one message from a server may have, on any stream. A snapshot delta that doesn't
/// fit a datagram goes on a stream, and a large world's first one may take megabytes.
pub(crate) const FROM_SERVER: usize = 1 << 24;
/// The most bytes one message from a client may have. A client sends inputs of at most
/// [`MAX_INPUT`](crate::MAX_INPUT) bytes, acknowledgements and the game's reliable messages. The
/// server holds each stream's message until it ends, so a hostile client with many streams can
/// make it hold this many times the streams that QUIC lets it open.
pub(crate) const FROM_CLIENT: usize = 1 << 16;

/// The message's bytes on the ordered stream.
pub(crate) fn frame(bytes: &[u8]) -> Vec<u8> {
    let len = u32::try_from(bytes.len()).expect("a message of at most FROM_SERVER bytes");
    let mut out = Vec::with_capacity(4 + bytes.len());
    out.extend(len.to_le_bytes());
    out.extend(bytes);
    out
}

/// A length on the ordered stream larger than the limit. Nothing after it can be read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TooLarge;

/// Reads the messages of the ordered stream from the pieces that arrive, which may end anywhere.
#[derive(Debug)]
pub(crate) struct Frames {
    limit: usize,
    buffer: Vec<u8>,
}

impl Frames {
    /// Reads messages of at most `limit` bytes.
    pub(crate) fn new(limit: usize) -> Frames {
        Frames {
            limit,
            buffer: vec![],
        }
    }

    /// The messages that the bytes so far complete.
    pub(crate) fn push(&mut self, piece: &[u8]) -> Result<Vec<Vec<u8>>, TooLarge> {
        self.buffer.extend(piece);
        let mut messages = vec![];
        let mut at = 0;
        while let Some(head) = self.buffer.get(at..at + 4) {
            let len = u32::from_le_bytes(head.try_into().expect("four bytes")) as usize;
            if len > self.limit {
                return Err(TooLarge);
            }
            let Some(bytes) = self.buffer.get(at + 4..at + 4 + len) else {
                break;
            };
            messages.push(bytes.to_vec());
            at += 4 + len;
        }
        self.buffer.drain(..at);
        Ok(messages)
    }
}

/// Collects a message that arrives in pieces on a stream of its own.
#[derive(Debug)]
pub(crate) struct Whole {
    limit: usize,
    bytes: Vec<u8>,
}

impl Whole {
    /// Collects a message of at most `limit` bytes.
    pub(crate) fn new(limit: usize) -> Whole {
        Whole {
            limit,
            bytes: vec![],
        }
    }

    /// Adds a piece. False once the message is larger than the limit: stop reading it.
    pub(crate) fn push(&mut self, piece: &[u8]) -> bool {
        if self.bytes.len() + piece.len() > self.limit {
            return false;
        }
        self.bytes.extend(piece);
        true
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_come_back_whatever_the_pieces() {
        let messages: Vec<Vec<u8>> = vec![b"hello".to_vec(), vec![], vec![7; 300], b"x".to_vec()];
        let stream: Vec<u8> = messages.iter().flat_map(|m| frame(m)).collect();
        for size in [1, 2, 3, 5, 64, stream.len()] {
            let mut frames = Frames::new(FROM_CLIENT);
            let mut read = vec![];
            for piece in stream.chunks(size) {
                read.extend(frames.push(piece).unwrap());
            }
            assert_eq!(read, messages, "pieces of {size} bytes");
            assert!(frames.buffer.is_empty());
        }
    }

    #[test]
    fn a_length_too_large_stops_the_stream() {
        let mut frames = Frames::new(1_000);
        assert_eq!(frames.push(&1_001u32.to_le_bytes()), Err(TooLarge));
        // The largest one is fine, and waits for its bytes.
        let mut frames = Frames::new(1_000);
        assert_eq!(frames.push(&1_000u32.to_le_bytes()), Ok(vec![]));
        assert_eq!(frames.push(&[1; 1_000]), Ok(vec![vec![1; 1_000]]));
    }

    #[test]
    fn a_whole_message_stops_at_the_limit() {
        let mut whole = Whole::new(1_000);
        assert!(whole.push(b"ab"));
        assert!(whole.push(&[0; 998]));
        assert!(!whole.push(b"c"));
        let bytes = whole.into_bytes();
        assert_eq!(bytes.len(), 1_000);
        assert_eq!(&bytes[..2], b"ab");
    }
}
