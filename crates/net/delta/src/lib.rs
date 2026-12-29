//! Snapshot deltas, as [decision 5](../../../docs/decisions/0005-snapshot-deltas.md) says.
//!
//! The server sends each client the newest snapshot as a delta against the last one that the
//! client acknowledged. The client rebuilds the exact bytes of `World::save`, and `World::load`
//! refuses them unless they hash to the server's hash. No transport: packets are bytes in, bytes out.
//!
//! ```text
//! server                                   client
//! encoder.push(world.save()?)?
//! let packet = encoder.encode(acked);  ──►  let rebuilt = decoder.decode(&packet)?;
//!                                           world.load(rebuilt.snapshot())?;
//! acked = Some(tick)                   ◄──  let tick = decoder.keep(rebuilt); // send tick back
//! ```
//!
//! A snapshot is cut where `save` cuts it: the tick and the entity table, then each part with its
//! name. A part whose bytes didn't change costs one bit. A changed part is its new length and its
//! bytes XOR the old ones, so the bytes that stayed the same become zeros. Deflate at level 1
//! compresses the result. Without an acknowledged snapshot in the last [`WINDOW`] ticks, the
//! delta is against nothing, which is the full snapshot.
//!
//! A packet is the tick, the state hash and how many ticks older the baseline is (0 for none),
//! then the compressed delta:
//!
//! ```text
//! tick: u64, hash: u64, age: u32, deflate(count: u32, changed: [bit; count], [length: u32, xor]…)
//! ```
//!
//! All numbers are little-endian. Like `crates/sim`, this crate uses no clock, thread or
//! randomness, so it gives the same bytes natively and in a browser.

use std::collections::{BTreeMap, VecDeque};
use std::fmt::{self, Display};

/// How many ticks old a baseline may be. Older acknowledgements get a full snapshot.
pub const WINDOW: u64 = 64;

/// What `World::save` writes first: its magic and its format. The hash follows.
const START: [u8; 8] = *b"KPLR\x01\0\0\0";
/// The magic, the format and the hash.
const HEADER: usize = 16;
/// The tick, the hash and the age of the baseline.
const PACKET_HEAD: usize = 20;
/// The most bytes a client inflates from one packet, and the longest snapshot it rebuilds, unless it
/// says otherwise. Damaged or hostile packets can't make it allocate more.
pub const LIMIT: usize = 64 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The server was given bytes that `World::save` didn't write.
    NotASnapshot,
    /// The server was given a snapshot whose tick isn't after the newest one it has.
    NotNewer { tick: u64, newest: u64 },
    /// The client doesn't keep the snapshot this packet is a delta against. It was never kept, or
    /// is more than [`WINDOW`] ticks older than the newest one kept.
    NoBaseline { tick: u64 },
    /// The packet can't be read. Its bytes were damaged, or no encoder wrote them.
    Damaged(&'static str),
}

impl Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotASnapshot => write!(f, "these bytes aren't a snapshot of `World::save`"),
            Self::NotNewer { tick, newest } => {
                write!(f, "a snapshot of tick {tick} after one of tick {newest}")
            }
            Self::NoBaseline { tick } => write!(f, "the snapshot of tick {tick} isn't kept"),
            Self::Damaged(what) => write!(f, "a damaged packet: {what}"),
        }
    }
}

impl std::error::Error for Error {}

/// A snapshot and where its parts end.
struct Snapshot {
    tick: u64,
    bytes: Vec<u8>,
    /// Where each part ends in the body, which is what follows the header.
    ends: Vec<usize>,
}

impl Snapshot {
    fn new(bytes: Vec<u8>) -> Result<Self, Error> {
        if bytes.len() < HEADER + 8 || bytes[..8] != START {
            return Err(Error::NotASnapshot);
        }
        let tick = u64_at(&bytes, HEADER).ok_or(Error::NotASnapshot)?;
        let ends = parts(&bytes[HEADER..]);
        Ok(Self { tick, bytes, ends })
    }

    fn hash(&self) -> u64 {
        u64_at(&self.bytes, 8).expect("a header")
    }

    fn body(&self) -> &[u8] {
        &self.bytes[HEADER..]
    }

    fn part(&self, index: usize) -> Option<&[u8]> {
        let end = *self.ends.get(index)?;
        let start = index.checked_sub(1).map_or(0, |i| self.ends[i]);
        Some(&self.body()[start..end])
    }
}

/// Where each part of a snapshot's body ends: the tick and the entity table, then each part with
/// its name, as `kepler_ecs::codec` writes them. A delta is right whatever the cut, so bytes that
/// don't read as expected are one part, which only costs size.
fn parts(body: &[u8]) -> Vec<usize> {
    let mut ends = vec![];
    let mut at = 8;
    // The entity table is two lists of `u32`.
    let head = (0..2).try_fold(at, |at, _| {
        let count = usize::try_from(u32_at(body, at)?).ok()?;
        at.checked_add(4)?.checked_add(count.checked_mul(4)?)
    });
    if let Some(end) = head.filter(|end| *end <= body.len()) {
        ends.push(end);
        at = end;
        // A part is its name and its bytes, each after its length.
        while at < body.len() {
            let part = (0..2).try_fold(at, |at, _| {
                let length = usize::try_from(u32_at(body, at)?).ok()?;
                at.checked_add(4)?.checked_add(length)
            });
            match part.filter(|end| *end <= body.len()) {
                Some(end) => {
                    ends.push(end);
                    at = end;
                }
                None => break,
            }
        }
    }
    if at < body.len() || ends.is_empty() {
        ends.push(body.len());
    }
    ends
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let chunk = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(chunk.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    let chunk = bytes.get(at..at.checked_add(8)?)?;
    Some(u64::from_le_bytes(chunk.try_into().ok()?))
}

/// The server's side: the snapshots of the last [`WINDOW`] ticks, and a packet for each client.
pub struct Encoder {
    /// Oldest first, the newest last.
    saved: VecDeque<Snapshot>,
}

impl Encoder {
    /// Starts with the snapshot of the first tick.
    ///
    /// # Errors
    /// [`Error::NotASnapshot`] if `World::save` didn't write these bytes.
    pub fn new(snapshot: Vec<u8>) -> Result<Self, Error> {
        Ok(Self {
            saved: VecDeque::from([Snapshot::new(snapshot)?]),
        })
    }

    /// Adds the snapshot of a newer tick, which packets then carry, and forgets the snapshots that
    /// are more than [`WINDOW`] ticks older. Returns its tick.
    ///
    /// # Errors
    /// [`Error::NotASnapshot`] if `World::save` didn't write these bytes, [`Error::NotNewer`] if its
    /// tick isn't after the newest one. Nothing changes then.
    pub fn push(&mut self, snapshot: Vec<u8>) -> Result<u64, Error> {
        let snapshot = Snapshot::new(snapshot)?;
        let newest = self.newest().tick;
        if snapshot.tick <= newest {
            return Err(Error::NotNewer {
                tick: snapshot.tick,
                newest,
            });
        }
        let tick = snapshot.tick;
        self.saved.push_back(snapshot);
        while self.saved.front().is_some_and(|s| tick - s.tick > WINDOW) {
            self.saved.pop_front();
        }
        Ok(tick)
    }

    /// The tick of the newest snapshot, which [`encode`](Self::encode) sends.
    #[must_use]
    pub fn tick(&self) -> u64 {
        self.newest().tick
    }

    fn newest(&self) -> &Snapshot {
        self.saved.back().expect("one snapshot or more")
    }

    /// The packet with the newest snapshot, for a client whose newest acknowledgement is `acked`.
    /// It comes from the client, so any tick is fine: one that isn't kept gets a full snapshot.
    #[must_use]
    pub fn encode(&self, acked: Option<u64>) -> Vec<u8> {
        let new = self.newest();
        let baseline = acked
            .filter(|acked| *acked < new.tick)
            .and_then(|acked| self.saved.iter().find(|s| s.tick == acked));
        let age = baseline.map_or(0, |b| {
            u32::try_from(new.tick - b.tick).expect("at most WINDOW")
        });

        let mut delta = Vec::with_capacity(new.body().len() / 4);
        let count = u32::try_from(new.ends.len()).expect("parts come from a `u32` length");
        delta.extend(count.to_le_bytes());
        let flags = delta.len();
        delta.resize(flags + new.ends.len().div_ceil(8), 0);
        for index in 0..new.ends.len() {
            let part = new.part(index).expect("a part");
            let old = baseline.and_then(|b| b.part(index));
            if old == Some(part) {
                continue;
            }
            delta[flags + index / 8] |= 1 << (index % 8);
            let length = u32::try_from(part.len()).expect("a part fits a `u32` length");
            delta.extend(length.to_le_bytes());
            let old = old.unwrap_or_default();
            delta.extend(
                part.iter()
                    .enumerate()
                    .map(|(i, byte)| byte ^ old.get(i).copied().unwrap_or(0)),
            );
        }

        let mut packet = Vec::with_capacity(PACKET_HEAD + delta.len() / 2);
        packet.extend(new.tick.to_le_bytes());
        packet.extend(new.hash().to_le_bytes());
        packet.extend(age.to_le_bytes());
        packet.extend(miniz_oxide::deflate::compress_to_vec(&delta, 1));
        packet
    }
}

/// A snapshot that a client rebuilt from a packet. Load it before you [`keep`](Decoder::keep) it.
pub struct Rebuilt {
    tick: u64,
    snapshot: Vec<u8>,
}

impl Rebuilt {
    #[must_use]
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// The bytes for `World::load`, which refuses them unless they hash to the server's hash.
    #[must_use]
    pub fn snapshot(&self) -> &[u8] {
        &self.snapshot
    }
}

/// The client's side: the snapshots it acknowledged in the last [`WINDOW`] ticks, which the server
/// may send deltas against.
pub struct Decoder {
    kept: BTreeMap<u64, Snapshot>,
    limit: usize,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    #[must_use]
    pub fn new() -> Self {
        Self::with_limit(LIMIT)
    }

    /// Inflates at most `limit` bytes of delta from one packet, and rebuilds snapshots of at most
    /// `limit` bytes. Unchanged parts cost the server one bit each, so without the second bound a
    /// run of small deltas could grow the snapshot, and the [`WINDOW`] of kept ones, without end.
    #[must_use]
    pub fn with_limit(limit: usize) -> Self {
        Self {
            kept: BTreeMap::new(),
            limit,
        }
    }

    /// Rebuilds the server's snapshot from a packet. Nothing is kept yet: a damaged packet can
    /// rebuild bytes that `World::load` then refuses.
    ///
    /// # Errors
    /// [`Error::NoBaseline`] if the snapshot that the delta needs isn't kept, [`Error::Damaged`]
    /// if the packet can't be read.
    pub fn decode(&self, packet: &[u8]) -> Result<Rebuilt, Error> {
        let damaged = Error::Damaged;
        let tick = u64_at(packet, 0).ok_or(damaged("too short"))?;
        let hash = u64_at(packet, 8).ok_or(damaged("too short"))?;
        let age = u32_at(packet, 16).ok_or(damaged("too short"))?;
        let baseline = match age {
            0 => None,
            age => {
                let at = tick
                    .checked_sub(age.into())
                    .ok_or(damaged("a baseline before 0"))?;
                Some(self.kept.get(&at).ok_or(Error::NoBaseline { tick: at })?)
            }
        };
        let delta =
            miniz_oxide::inflate::decompress_to_vec_with_limit(&packet[PACKET_HEAD..], self.limit)
                .map_err(|_| damaged("not deflate, or too long"))?;

        let count = u32_at(&delta, 0).ok_or(damaged("no count"))?;
        let count = usize::try_from(count).map_err(|_| damaged("too many parts"))?;
        let flags = delta
            .get(4..4 + count.div_ceil(8))
            .ok_or(damaged("too many parts"))?;
        // Every bit means something, so that no damage goes unseen.
        if count % 8 != 0 && flags.last().is_some_and(|last| last >> (count % 8) != 0) {
            return Err(damaged("flags of parts that don't exist"));
        }
        let mut at = 4 + flags.len();
        // The baseline was rebuilt under the same limit, so this capacity is bounded too.
        let mut snapshot = Vec::with_capacity(HEADER + baseline.map_or(0, |b| b.body().len()));
        snapshot.extend(START);
        snapshot.extend(hash.to_le_bytes());
        for index in 0..count {
            let old = baseline.and_then(|b| b.part(index));
            if flags[index / 8] & (1 << (index % 8)) == 0 {
                let old = old.ok_or(damaged("an unchanged part that isn't there"))?;
                self.fits(&snapshot, old.len())?;
                snapshot.extend(old);
                continue;
            }
            let length = u32_at(&delta, at).ok_or(damaged("a part without a length"))?;
            let length = usize::try_from(length).map_err(|_| damaged("a part too long"))?;
            self.fits(&snapshot, length)?;
            let xor = delta
                .get(at + 4..)
                .and_then(|rest| rest.get(..length))
                .ok_or(damaged("a part longer than the packet"))?;
            let old = old.unwrap_or_default();
            snapshot.extend(
                xor.iter()
                    .enumerate()
                    .map(|(i, byte)| byte ^ old.get(i).copied().unwrap_or(0)),
            );
            at += 4 + length;
        }
        if at != delta.len() {
            return Err(damaged("bytes after the last part"));
        }
        if u64_at(&snapshot, HEADER) != Some(tick) {
            return Err(damaged("the tick differs from the snapshot's"));
        }
        Ok(Rebuilt { tick, snapshot })
    }

    /// Refuses to grow `snapshot` by `more` bytes past the limit, before anything is allocated.
    fn fits(&self, snapshot: &[u8], more: usize) -> Result<(), Error> {
        if snapshot.len().saturating_add(more) > self.limit {
            return Err(Error::Damaged("a snapshot longer than the limit"));
        }
        Ok(())
    }

    /// Keeps a snapshot that `World::load` accepted, so that the server may send deltas against it,
    /// and forgets those more than [`WINDOW`] ticks older than the newest. Returns the tick to
    /// acknowledge.
    pub fn keep(&mut self, rebuilt: Rebuilt) -> u64 {
        let Rebuilt { tick, snapshot } = rebuilt;
        let snapshot = Snapshot::new(snapshot).expect("a rebuilt snapshot has a header and a tick");
        self.kept.insert(tick, snapshot);
        let newest = *self.kept.last_key_value().expect("one or more").0;
        self.kept = self.kept.split_off(&newest.saturating_sub(WINDOW));
        tick
    }

    /// The ticks of the kept snapshots, oldest first.
    pub fn kept(&self) -> impl Iterator<Item = u64> + '_ {
        self.kept.keys().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bytes that `World::save` writes, without needing a world.
    fn snapshot(tick: u64, parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut body = tick.to_le_bytes().to_vec();
        // An entity table with one live entity and an empty free list.
        body.extend(1u32.to_le_bytes());
        body.extend(1u32.to_le_bytes());
        body.extend(0u32.to_le_bytes());
        for (name, bytes) in parts {
            for bytes in [name.as_bytes(), bytes] {
                body.extend(u32::try_from(bytes.len()).unwrap().to_le_bytes());
                body.extend(bytes);
            }
        }
        let mut out = START.to_vec();
        out.extend(tick.wrapping_mul(31).to_le_bytes());
        out.extend(body);
        out
    }

    #[test]
    fn parts_end_where_save_ends_them() {
        let bytes = snapshot(5, &[("a", b"xyz"), ("b", b"")]);
        let s = Snapshot::new(bytes).unwrap();
        assert_eq!(s.ends, [20, 20 + 4 + 1 + 4 + 3, 20 + 12 + 4 + 1 + 4]);
        assert_eq!(s.part(1), Some(&b"\x01\0\0\0a\x03\0\0\0xyz"[..]));
        assert_eq!(s.part(3), None);
    }

    #[test]
    fn bytes_that_dont_read_as_parts_are_one() {
        let mut bytes = snapshot(5, &[("a", b"xyz")]);
        bytes.extend([9, 9]);
        let body = bytes.len() - HEADER;
        assert_eq!(Snapshot::new(bytes).unwrap().ends, [20, 32, body]);
        // An entity table longer than the body.
        let mut bytes = snapshot(5, &[]);
        bytes[HEADER + 8] = 200;
        let body = bytes.len() - HEADER;
        assert_eq!(Snapshot::new(bytes).unwrap().ends, [body]);
    }

    #[test]
    fn only_snapshots_are_taken() {
        assert_eq!(Encoder::new(vec![0; 40]).err(), Some(Error::NotASnapshot));
        assert_eq!(
            Encoder::new(START.to_vec()).err(),
            Some(Error::NotASnapshot)
        );
        let mut encoder = Encoder::new(snapshot(3, &[])).unwrap();
        assert_eq!(
            encoder.push(snapshot(3, &[])),
            Err(Error::NotNewer { tick: 3, newest: 3 })
        );
        assert_eq!(encoder.tick(), 3);
    }

    fn round_trip(encoder: &Encoder, decoder: &mut Decoder, acked: Option<u64>) -> Vec<u8> {
        let packet = encoder.encode(acked);
        let rebuilt = decoder.decode(&packet).unwrap();
        assert_eq!(rebuilt.snapshot(), encoder.newest().bytes);
        assert_eq!(rebuilt.tick(), encoder.tick());
        decoder.keep(rebuilt);
        packet
    }

    #[test]
    fn an_unchanged_part_costs_a_bit() {
        let big = [7u8; 3000];
        let mut encoder = Encoder::new(snapshot(1, &[("a", &big), ("b", b"1")])).unwrap();
        let mut decoder = Decoder::new();
        let full = round_trip(&encoder, &mut decoder, None);
        assert_eq!(u32_at(&full, 16), Some(0));

        encoder
            .push(snapshot(2, &[("a", &big), ("b", b"2")]))
            .unwrap();
        let delta = round_trip(&encoder, &mut decoder, Some(1));
        assert_eq!(u32_at(&delta, 16), Some(1));
        let inflated = miniz_oxide::inflate::decompress_to_vec(&delta[PACKET_HEAD..]).unwrap();
        // The count, one byte of flags, then the head and `b`: their lengths and XOR.
        assert_eq!(inflated[..5], [3, 0, 0, 0, 0b101]);
        assert_eq!(inflated.len(), 5 + 4 + 20 + 4 + 10);
        assert!(inflated[9..29].iter().filter(|b| **b != 0).count() <= 2);
    }

    #[test]
    fn parts_that_grow_shrink_come_and_go() {
        let mut encoder = Encoder::new(snapshot(1, &[("a", b"abc"), ("b", b"xy")])).unwrap();
        let mut decoder = Decoder::new();
        round_trip(&encoder, &mut decoder, None);
        let changes: [&[(&str, &[u8])]; 4] = [
            &[("a", b"abcdef"), ("b", b"xy")],
            &[("a", b"a"), ("b", b"xy")],
            &[("a", b"a")],
            &[("a", b"a"), ("b", b""), ("c", b"zz")],
        ];
        for (tick, parts) in (2..).zip(changes) {
            encoder.push(snapshot(tick, parts)).unwrap();
            round_trip(&encoder, &mut decoder, Some(tick - 1));
        }
    }

    #[test]
    fn an_old_or_unknown_acknowledgement_gets_a_full_snapshot() {
        let mut encoder = Encoder::new(snapshot(0, &[("a", b"a")])).unwrap();
        let mut decoder = Decoder::new();
        round_trip(&encoder, &mut decoder, None);
        for tick in 1..=WINDOW {
            encoder.push(snapshot(tick, &[("a", b"a")])).unwrap();
        }
        // Tick 0 is still a baseline, exactly WINDOW ticks old.
        let packet = round_trip(&encoder, &mut decoder, Some(0));
        assert_eq!(u32_at(&packet, 16), Some(64));
        encoder.push(snapshot(WINDOW + 1, &[("a", b"a")])).unwrap();
        for acked in [
            Some(0),
            Some(WINDOW + 1),
            Some(WINDOW + 7),
            Some(u64::MAX),
            None,
        ] {
            let packet = encoder.encode(acked);
            assert_eq!(u32_at(&packet, 16), Some(0), "{acked:?}");
        }
        let packet = round_trip(&encoder, &mut decoder, Some(WINDOW));
        assert_eq!(u32_at(&packet, 16), Some(1));
    }

    #[test]
    fn the_client_keeps_a_window() {
        let mut decoder = Decoder::new();
        for tick in [5, 3, 100, 35, 36, 40] {
            let encoder = Encoder::new(snapshot(tick, &[])).unwrap();
            assert_eq!(
                decoder.keep(decoder.decode(&encoder.encode(None)).unwrap()),
                tick
            );
        }
        // Exactly WINDOW ticks older than the newest is kept, as on the server.
        assert_eq!(decoder.kept().collect::<Vec<_>>(), [36, 40, 100]);
        let mut encoder = Encoder::new(snapshot(35, &[])).unwrap();
        encoder.push(snapshot(99, &[])).unwrap();
        assert_eq!(
            decoder.decode(&encoder.encode(Some(35))).err(),
            Some(Error::NoBaseline { tick: 35 })
        );
    }

    #[test]
    fn a_missing_baseline_is_named() {
        let mut encoder = Encoder::new(snapshot(1, &[])).unwrap();
        encoder.push(snapshot(2, &[])).unwrap();
        let packet = encoder.encode(Some(1));
        assert_eq!(
            Decoder::new().decode(&packet).err(),
            Some(Error::NoBaseline { tick: 1 })
        );
    }

    #[test]
    fn damaged_packets_are_refused() {
        let encoder = Encoder::new(snapshot(1, &[("a", b"abc")])).unwrap();
        let decoder = Decoder::new();
        let packet = encoder.encode(None);
        let decode = |packet: &[u8]| decoder.decode(packet).err();
        let damaged = |what| Some(Error::Damaged(what));

        assert_eq!(decode(&packet[..19]), damaged("too short"));
        let mut early = packet.clone();
        early[16] = 2;
        assert_eq!(decode(&early), damaged("a baseline before 0"));
        assert_eq!(
            decode(&packet[..PACKET_HEAD]),
            damaged("not deflate, or too long")
        );
        let small = Decoder::with_limit(8);
        assert_eq!(
            small.decode(&packet).err(),
            damaged("not deflate, or too long")
        );

        let delta = |delta: &[u8]| {
            let mut out = packet[..PACKET_HEAD].to_vec();
            out.extend(miniz_oxide::deflate::compress_to_vec(delta, 1));
            decode(&out)
        };
        assert_eq!(delta(&[1, 0]), damaged("no count"));
        assert_eq!(delta(&[9, 0, 0, 0, 0]), damaged("too many parts"));
        assert_eq!(
            delta(&[1, 0, 0, 0, 2]),
            damaged("flags of parts that don't exist")
        );
        assert_eq!(
            delta(&[1, 0, 0, 0, 0]),
            damaged("an unchanged part that isn't there")
        );
        assert_eq!(
            delta(&[1, 0, 0, 0, 1, 1]),
            damaged("a part without a length")
        );
        assert_eq!(
            delta(&[1, 0, 0, 0, 1, 9, 0, 0, 0, 1]),
            damaged("a part longer than the packet")
        );
        assert_eq!(
            delta(&[1, 0, 0, 0, 1, 1, 0, 0, 0, 7, 0]),
            damaged("bytes after the last part")
        );
        assert_eq!(
            delta(&[1, 0, 0, 0, 1, 8, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0]),
            damaged("the tick differs from the snapshot's")
        );
        // Eight parts fill the flags, with no bit to spare.
        let mut eight = vec![8, 0, 0, 0, 0xff];
        for _ in 0..8 {
            eight.extend([1, 0, 0, 0, 0]);
        }
        assert_eq!(
            delta(&eight),
            damaged("the tick differs from the snapshot's")
        );
    }

    #[test]
    fn a_run_of_small_deltas_cant_grow_the_snapshot_past_the_limit() {
        // Each tick adds a part. The delta carries only the new part, but the client rebuilds the
        // old ones from its baseline too.
        let part = [5u8; 50];
        let names: Vec<String> = (0..40).map(|i| format!("p{i}")).collect();
        let parts_of = |count: usize| -> Vec<(&str, &[u8])> {
            names[..count]
                .iter()
                .map(|n| (n.as_str(), &part[..]))
                .collect()
        };
        let limit = 1000;
        let mut encoder = Encoder::new(snapshot(0, &[])).unwrap();
        let mut decoder = Decoder::with_limit(limit);
        decoder.keep(decoder.decode(&encoder.encode(None)).unwrap());
        let mut refused = None;
        for tick in 1..40u64 {
            encoder
                .push(snapshot(tick, &parts_of(usize::try_from(tick).unwrap())))
                .unwrap();
            let packet = encoder.encode(Some(tick - 1));
            let inflated = miniz_oxide::inflate::decompress_to_vec(&packet[PACKET_HEAD..]);
            assert!(inflated.unwrap().len() < limit / 4, "each delta is small");
            match decoder.decode(&packet) {
                Ok(rebuilt) => {
                    assert!(rebuilt.snapshot().len() <= limit);
                    decoder.keep(rebuilt);
                }
                Err(error) => {
                    refused = Some((tick, error));
                    break;
                }
            }
        }
        let (tick, error) = refused.expect("the snapshot grows past the limit");
        assert_eq!(error, Error::Damaged("a snapshot longer than the limit"));
        // It was refused at the first tick whose snapshot is too long, not later.
        let length = encoder.newest().bytes.len();
        assert!(length > limit, "tick {tick}: {length} bytes");
        encoder.saved.pop_back();
        assert!(encoder.newest().bytes.len() <= limit);
    }

    #[test]
    fn a_snapshot_of_exactly_the_limit_is_rebuilt() {
        type Parts<'a> = &'a [(&'a str, &'a [u8])];
        // The last part crosses the limit: first one copied from the baseline, then a changed one.
        let cases: [(Parts, Parts); 2] = [
            (
                &[("a", b"x1"), ("b", b"abc")],
                &[("a", b"x2"), ("b", b"abc")],
            ),
            (&[("a", b"x1")], &[("a", b"x1"), ("b", b"abc")]),
        ];
        for (old, new) in cases {
            let mut encoder = Encoder::new(snapshot(1, old)).unwrap();
            encoder.push(snapshot(2, new)).unwrap();
            let length = encoder.newest().bytes.len();
            for limit in [length, length - 1] {
                let mut decoder = Decoder::new();
                round_trip(&Encoder::new(snapshot(1, old)).unwrap(), &mut decoder, None);
                decoder.limit = limit;
                let rebuilt = decoder.decode(&encoder.encode(Some(1)));
                if limit == length {
                    assert_eq!(rebuilt.unwrap().snapshot(), encoder.newest().bytes);
                } else {
                    assert_eq!(
                        rebuilt.err(),
                        Some(Error::Damaged("a snapshot longer than the limit"))
                    );
                }
            }
        }
    }

    #[test]
    fn errors_say_what_happened() {
        let all = [
            (
                Error::NotASnapshot,
                "these bytes aren't a snapshot of `World::save`",
            ),
            (
                Error::NotNewer { tick: 2, newest: 3 },
                "a snapshot of tick 2 after one of tick 3",
            ),
            (
                Error::NoBaseline { tick: 4 },
                "the snapshot of tick 4 isn't kept",
            ),
            (Error::Damaged("x"), "a damaged packet: x"),
        ];
        for (error, text) in all {
            assert_eq!(error.to_string(), text);
        }
    }
}
