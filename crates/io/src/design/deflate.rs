//! Deflating a large part on several threads: the saved model of a big design is hundreds of
//! megabytes, and compressing it on one thread was the longest step of saving it again.
use super::{Result, cancelled, invalid};

/// A part is deflated in pieces of this many bytes, each from an empty window: matches reach at
/// most 32 KiB back, so a piece loses next to nothing of its compression.
const PIECE: usize = 4 << 20;
/// The most threads that deflate one part.
const THREADS: usize = 16;
/// Bytes compressed between checks for Cancel.
const STEP: usize = 1 << 20;

/// Whether a part of `length` bytes is worth deflating in pieces. A smaller one is one stream, as
/// is one a plain ZIP entry has no room for (`u32::MAX`, which stands for a ZIP64 size, or more).
pub(super) fn in_pieces(length: usize) -> bool {
    length > 2 * PIECE && u32::try_from(length).is_ok_and(|n| n < u32::MAX)
}

/// `bytes` as one raw Deflate stream at `level`, in pieces to be put one after another. The
/// pieces do not depend on how many threads made them.
pub(super) fn deflated(bytes: &[u8], level: u32) -> Result<Vec<Vec<u8>>> {
    let pieces: Vec<&[u8]> = bytes.chunks(PIECE).collect();
    let count = pieces.len();
    let work: Vec<(usize, &[u8])> = pieces.into_iter().enumerate().collect();
    solidcraft_kernel::map_on_threads(&work, THREADS, |(i, piece)| deflated_piece(piece, level, i + 1 == count))
        .into_iter()
        .map(|piece| piece.unwrap_or_else(|| Err(invalid("compression worker failed"))))
        .collect()
}

/// One piece: its blocks, ended on a byte boundary so the next piece's can follow, or as the
/// stream's end when it is the `last`.
fn deflated_piece(bytes: &[u8], level: u32, last: bool) -> Result<Vec<u8>> {
    use flate2::{Compress, Compression, FlushCompress, Status};
    let mut encoder = Compress::new(Compression::new(level), false);
    let mut out = Vec::with_capacity(bytes.len() / 4 + 64);
    let mut steps = bytes.chunks(STEP).peekable();
    while let Some(step) = steps.next() {
        if crate::safe_write::cancelled() {
            return Err(cancelled());
        }
        let flush = match (steps.peek().is_some(), last) {
            (true, _) => FlushCompress::None,
            (false, false) => FlushCompress::Sync,
            (false, true) => FlushCompress::Finish,
        };
        let mut rest = step;
        loop {
            out.reserve(STEP / 4);
            let before = encoder.total_in();
            let status = encoder.compress_vec(rest, &mut out, flush).map_err(invalid)?;
            let taken = usize::try_from(encoder.total_in() - before).map_err(invalid)?;
            rest = rest.get(taken..).unwrap_or_default();
            // Room left in `out` says the encoder has nothing more to write for this step.
            let done = rest.is_empty() && out.len() < out.capacity();
            if status == Status::StreamEnd || (done && !matches!(flush, FlushCompress::Finish)) {
                break;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read as _;

    /// Bytes that repeat within and across pieces, with a stretch that does not compress.
    fn sample(length: usize) -> Vec<u8> {
        let mut x = 0x2545_f491_4f6c_dd1d_u64;
        (0..length)
            .map(|i| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                if (i >> 20) % 3 == 1 { (x & 0xff) as u8 } else { ((i / 7) % 251) as u8 & (x as u8 | 0xf0) }
            })
            .collect()
    }

    /// The pieces are one Deflate stream that any reader inflates to the same bytes, whatever the
    /// length does at the pieces' and the steps' ends, and hardly larger than one encoder's.
    #[test]
    fn pieces_read_back_as_one_stream() {
        let samples: Vec<(usize, Vec<u8>)> =
            [1, STEP, PIECE - 1, PIECE, PIECE + 1, 2 * PIECE + 3 * STEP + 17].into_iter().map(|length| (length, sample(length))).collect();
        let mut cases = Vec::with_capacity(samples.len() * 3);
        for s_idx in 0..samples.len() {
            for level in [1u32, 6, 9] {
                cases.push((s_idx, level));
            }
        }
        let workers = std::thread::available_parallelism().map_or(1, usize::from).min(cases.len());
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    let next = &next;
                    let cases = &cases;
                    let samples = &samples;
                    std::thread::Builder::new()
                        .stack_size(8 * 1024 * 1024)
                        .spawn_scoped(scope, move || {
                            loop {
                                let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                let Some(&(s_idx, level)) = cases.get(idx) else { break };
                                let (length, bytes) = &samples[s_idx];
                                let stream = deflated(bytes, level).unwrap().concat();
                                let mut back = Vec::new();
                                let mut decoder = flate2::bufread::DeflateDecoder::new(stream.as_slice());
                                decoder.read_to_end(&mut back).unwrap();
                                assert!(back == *bytes, "{length} bytes at level {level}");
                                assert_eq!(decoder.total_in(), stream.len() as u64, "nothing follows the stream's end");
                                let mut one = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(level));
                                std::io::Write::write_all(&mut one, bytes).unwrap();
                                let one = one.finish().unwrap().len();
                                assert!(stream.len() <= one + one / 100 + 64, "{length} bytes at level {level}: {} against {one}", stream.len());
                            }
                        })
                        .expect("spawn deflate stream worker")
                })
                .collect();
            for h in handles {
                h.join().unwrap();
            }
        });
    }

    #[test]
    fn only_a_large_part_is_deflated_in_pieces() {
        assert!(!in_pieces(0) && !in_pieces(2 * PIECE) && in_pieces(2 * PIECE + 1));
        let most = u32::MAX as usize;
        assert!(in_pieces(most - 1) && !in_pieces(most) && !in_pieces(most + 1), "u32::MAX bytes or more need the ZIP64 form");
    }
}
