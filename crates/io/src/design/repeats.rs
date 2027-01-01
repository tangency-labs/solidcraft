//! Repeats taken out of a long run of bytes before it is deflated.
//!
//! Deflate finds a repeat at most 32 KB back. A saved model holds the body after every feature,
//! one after the other, and most of each repeats the one before it, often megabytes back.
//! [`pack`] writes each such repeat as a place and a length, and leaves the rest for Deflate.
//!
//! The packed bytes are the length of the copies (eight bytes, little-endian), the copies, and
//! the bytes no copy gives. A copy is three numbers, each in seven-bit groups, the lowest first,
//! with the high bit set on all but the last: how many plain bytes come before it, how many bytes
//! it copies, and how far back they start. The plain bytes left over end the data.

/// The shortest repeat worth a copy, and how much is hashed to find one.
const SHORTEST: usize = 16;
/// Every place that is a multiple of this is remembered, so a repeat of `SHORTEST + STEP - 1`
/// bytes of a remembered stretch is always seen.
const STEP: usize = 16;
/// The places remembered, by hash: 2^20 of four bytes each. A later place takes an earlier one's.
const TABLE_BITS: u32 = 20;
/// The rolling hash's multiplier (odd, so it has an inverse and no byte is lost).
const MULTIPLIER: u64 = 0x9E37_79B9_7F4A_7C15;

/// The hash of the [`SHORTEST`] bytes at a place, rolled along the data byte by byte.
struct Rolling {
    hash: u64,
    /// The multiplier of the byte that leaves.
    leaving: u64,
}

impl Rolling {
    fn new(bytes: &[u8]) -> Self {
        let hash = bytes.iter().fold(0_u64, |h, &b| h.wrapping_mul(MULTIPLIER).wrapping_add(u64::from(b) + 1));
        let leaving = bytes.iter().skip(1).fold(1_u64, |p, _| p.wrapping_mul(MULTIPLIER));
        Self { hash, leaving }
    }

    fn roll(&mut self, out: u8, into: u8) {
        self.hash =
            self.hash.wrapping_sub((u64::from(out) + 1).wrapping_mul(self.leaving)).wrapping_mul(MULTIPLIER).wrapping_add(u64::from(into) + 1);
    }

    /// The place in the table of the hash: its high bits, mixed once more.
    fn slot(&self) -> usize {
        usize::try_from(self.hash.wrapping_mul(0xD6E8_FEB8_6659_FD93) >> (u64::BITS - TABLE_BITS)).unwrap_or(0)
    }
}

/// `data` with its repeats taken out ([`unpack`] gives it back). The same data gives the same
/// bytes. Linear in the data's length, with a table of 4 MB beside the result.
pub(super) fn pack(data: &[u8]) -> Vec<u8> {
    let mut copies = Vec::new();
    let mut plain = Vec::new();
    // The end of the last copy: the bytes from here on are not written yet.
    let mut written = 0;
    if let Some(first) = data.get(..SHORTEST) {
        let mut table = vec![0_u32; 1 << TABLE_BITS];
        let mut rolling = Rolling::new(first);
        let mut at = 0;
        // A window at `at` is whole while its last byte is there.
        while at + SHORTEST <= data.len() {
            let slot = rolling.slot();
            // Places are kept as their number of steps plus one: 0 is none.
            let seen = table.get(slot).and_then(|n| n.checked_sub(1)).and_then(|n| usize::try_from(n).ok()).map(|n| n * STEP);
            if at.is_multiple_of(STEP)
                && let (Some(kept), Ok(n)) = (table.get_mut(slot), u32::try_from(at / STEP + 1))
            {
                *kept = n;
            }
            let found = seen.filter(|&from| from < at && same(data, from, at) >= SHORTEST);
            let Some(from) = found else {
                if let (Some(&out), Some(&into)) = (data.get(at), data.get(at + SHORTEST)) {
                    rolling.roll(out, into);
                }
                at += 1;
                continue;
            };
            let before = same_before(data, from, at, at - written);
            let (start, end) = (at - before, at + same(data, from, at));
            plain.extend_from_slice(data.get(written..start).unwrap_or_default());
            for n in [start - written, end - start, at - from] {
                put(&mut copies, n);
            }
            // The copied stretch is remembered too: it is the nearest place for the next repeat.
            for n in at / STEP + 1..=(end.saturating_sub(SHORTEST)) / STEP {
                if let Some(bytes) = data.get(n * STEP..n * STEP + SHORTEST)
                    && let (Some(kept), Ok(n)) = (table.get_mut(Rolling::new(bytes).slot()), u32::try_from(n + 1))
                {
                    *kept = n;
                }
            }
            written = end;
            at = end;
            if let Some(bytes) = data.get(at..at + SHORTEST) {
                rolling = Rolling::new(bytes);
            }
        }
    }
    let mut packed = Vec::with_capacity(8 + copies.len() + plain.len() + (data.len() - written));
    packed.extend_from_slice(&(copies.len() as u64).to_le_bytes());
    packed.extend_from_slice(&copies);
    packed.extend_from_slice(&plain);
    packed.extend_from_slice(data.get(written..).unwrap_or_default());
    packed
}

/// The data [`pack`] made `packed` of, which is `length` bytes long; `None` where `packed` is not
/// the packed form of that many bytes. It never makes more than `length` bytes, so a damaged or
/// hostile file cannot ask for more than its reader allows.
pub(super) fn unpack(packed: &[u8], length: usize) -> Option<Vec<u8>> {
    let (head, rest) = packed.split_first_chunk::<8>()?;
    let (mut copies, mut plain) = rest.split_at_checked(usize::try_from(u64::from_le_bytes(*head)).ok()?)?;
    let mut data = Vec::new();
    data.try_reserve_exact(length).ok()?;
    while !copies.is_empty() {
        let (before, count, back) = (take(&mut copies)?, take(&mut copies)?, take(&mut copies)?);
        let (now, later) = plain.split_at_checked(before)?;
        plain = later;
        if count == 0 || now.len().checked_add(count)? > length.checked_sub(data.len())? {
            return None;
        }
        data.extend_from_slice(now);
        let from = data.len().checked_sub(back).filter(|_| back > 0)?;
        // A copy may run on into what it writes: each round then has twice as much to give.
        let mut left = count;
        while left > 0 {
            let step = left.min(data.len() - from);
            data.extend_from_within(from..from + step);
            left -= step;
        }
    }
    // Checked before it is appended, so the data never grows past what was reserved.
    if plain.len() != length.checked_sub(data.len())? {
        return None;
    }
    data.extend_from_slice(plain);
    Some(data)
}

/// How long the data [`pack`] made `packed` of is, without unpacking it; `None` where `packed` is no
/// packed form.
pub(super) fn unpacked_length(packed: &[u8]) -> Option<usize> {
    let (head, rest) = packed.split_first_chunk::<8>()?;
    let (mut copies, plain) = rest.split_at_checked(usize::try_from(u64::from_le_bytes(*head)).ok()?)?;
    let mut length = plain.len();
    while !copies.is_empty() {
        let (_, count, _) = (take(&mut copies)?, take(&mut copies)?, take(&mut copies)?);
        length = length.checked_add(count)?;
    }
    Some(length)
}

/// How many bytes are the same from `a` and from `b` on, `a < b`.
fn same(data: &[u8], a: usize, b: usize) -> usize {
    let (from, at) = (data.get(a..).unwrap_or_default(), data.get(b..).unwrap_or_default());
    from.iter().zip(at).take_while(|(x, y)| x == y).count()
}

/// How many bytes are the same just before `a` and just before `b`, `most` at most.
fn same_before(data: &[u8], a: usize, b: usize, most: usize) -> usize {
    let (from, at) = (data.get(..a).unwrap_or_default(), data.get(..b).unwrap_or_default());
    from.iter().rev().zip(at.iter().rev()).take(most).take_while(|(x, y)| x == y).count()
}

/// Write `n` in seven-bit groups, the lowest first.
fn put(out: &mut Vec<u8>, mut n: usize) {
    while n >= 0x80 {
        out.push((n & 0x7f) as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

/// Read a number [`put`] wrote off the front of `bytes`; `None` past their end or past `usize`.
fn take(bytes: &mut &[u8]) -> Option<usize> {
    let mut n = 0_usize;
    for group in 0.. {
        let (&byte, rest) = bytes.split_first()?;
        *bytes = rest;
        let part = usize::from(byte & 0x7f);
        let shift = 7 * group;
        let placed = part.checked_shl(shift).filter(|p| p >> shift == part)?;
        n |= placed;
        if byte < 0x80 {
            break;
        }
    }
    Some(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes without repeats to find: a linear congruential generator's high bytes.
    fn noise(length: usize, seed: u64) -> Vec<u8> {
        let mut x = seed;
        (0..length)
            .map(|_| {
                x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (x >> 56) as u8
            })
            .collect()
    }

    fn round(data: &[u8]) -> usize {
        let packed = pack(data);
        assert_eq!(unpack(&packed, data.len()).as_deref(), Some(data));
        assert_eq!(unpacked_length(&packed), Some(data.len()));
        packed.len()
    }

    #[test]
    fn data_comes_back_as_it_was() {
        for length in [0, 1, 15, 16, 17, 31, 32, 33, 1000] {
            // Without a repeat, all it adds is the length of the copies.
            assert_eq!(round(&noise(length, 7)), length + 8);
            round(&vec![0; length]);
            round(&b"abc".repeat(length));
        }
        // A run of one byte is one copy, however long.
        assert!(round(&vec![9; 1 << 20]) < 64);
    }

    /// Two copies of 100,000 bytes, 100,000 apart, three times what Deflate looks back: the second
    /// is taken out whole but for the bytes changed in it. Each change splits a copy, and costs its
    /// own byte and a new copy's three numbers (at most ten bytes here) and what is not found again
    /// at once (at most a step and a window).
    #[test]
    fn a_far_repeat_with_changes_costs_its_changes() {
        let first = noise(100_000, 3);
        let mut data = first.clone();
        data.extend_from_slice(&first);
        assert!(round(&data) <= 100_000 + 8 + 10 + STEP + SHORTEST);
        for i in 0..50 {
            data[100_000 + 2_000 * i + 77] ^= 0x55;
        }
        assert!(round(&data) <= 100_000 + 8 + 51 * (1 + 10 + STEP + SHORTEST));
    }

    /// What is not a packed form of the length asked for is refused, whatever it says: each byte of
    /// a small one changed in turn, each end cut off, and numbers past every bound.
    #[test]
    fn damaged_data_is_refused_or_has_the_length_asked_for() {
        let mut data = noise(400, 5);
        data.extend_from_within(100..300);
        let packed = pack(&data);
        for length in [0, 1, data.len() - 1, data.len() + 1, usize::MAX] {
            assert!(unpack(&packed, length).is_none(), "{length}");
        }
        for end in 0..packed.len() {
            assert!(unpack(&packed[..end], data.len()).is_none(), "{end}");
        }
        for at in 0..packed.len() {
            for bit in 0..8 {
                let mut damaged = packed.clone();
                damaged[at] ^= 1 << bit;
                assert!(unpack(&damaged, data.len()).is_none_or(|d| d.len() == data.len()));
            }
        }
        let with = |copies: &[u8], plain: &[u8]| {
            let mut out = (copies.len() as u64).to_le_bytes().to_vec();
            out.extend_from_slice(copies);
            out.extend_from_slice(plain);
            out
        };
        // From before the data's start, from nowhere, of nothing, and a number past `usize`.
        assert!(unpack(&with(&[1, 4, 2], b"x"), 5).is_none());
        assert!(unpack(&with(&[1, 4, 0], b"x"), 5).is_none());
        assert!(unpack(&with(&[1, 0, 1], b"x"), 1).is_none());
        assert!(unpack(&with(&[0xff; 32], b"x"), 5).is_none());
        // A copy that fills the length, with bytes left over after it.
        assert!(unpack(&with(&[1, 3, 1], b"xy"), 4).is_none());
        assert_eq!(unpack(&with(&[1, 3, 1], b"x"), 4).as_deref(), Some(&b"xxxx"[..]));
        // A copy that runs on into what it writes.
        assert_eq!(unpack(&with(&[2, 5, 2], b"xyz"), 8).as_deref(), Some(&b"xyxyxyxz"[..]));
    }
}
