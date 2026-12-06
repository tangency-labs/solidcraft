//! Animated PNG (APNG) encoder built on the `png` crate (`png::Encoder`), encoding one RGBA frame
//! at a time so uncompressed frame working memory stays O(1) while compressed APNG bytes accumulate
//! in memory until finalized.

use std::io::Write;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

impl Write for SharedBuffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut guard = self.0.lock().map_err(|_| std::io::Error::other("APNG buffer lock poisoned"))?;
        guard.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Streaming animated PNG (APNG) encoder for straight-RGBA frames.
pub struct ApngEncoder {
    buf: Arc<Mutex<Vec<u8>>>,
    writer: png::Writer<SharedBuffer>,
    bytes: usize,
    frame_count: u32,
    written: u32,
}

impl ApngEncoder {
    /// Start an infinitely looping APNG stream for `frame_count` frames of size `width × height`.
    pub fn new(width: u32, height: u32, frame_count: u32) -> Option<Self> {
        if width == 0 || height == 0 || frame_count == 0 {
            return None;
        }
        let bytes = usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?.checked_mul(4)?;
        let buf = Arc::new(Mutex::new(Vec::with_capacity(4096)));
        let mut encoder = png::Encoder::new(SharedBuffer(Arc::clone(&buf)), width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_animated(frame_count, 0).ok()?;
        encoder.set_dispose_op(png::DisposeOp::Background).ok()?;
        encoder.set_blend_op(png::BlendOp::Source).ok()?;
        let writer = encoder.write_header().ok()?;
        Some(Self { buf, writer, bytes, frame_count, written: 0 })
    }

    /// Encode one straight-RGBA frame shown for `delay_num / delay_den` seconds.
    pub fn push_frame(&mut self, rgba: &[u8], delay_num: u16, delay_den: u16) -> Option<()> {
        if rgba.len() != self.bytes || self.written >= self.frame_count {
            return None;
        }
        self.writer.set_frame_delay(delay_num, delay_den).ok()?;
        self.writer.write_image_data(rgba).ok()?;
        self.written += 1;
        Some(())
    }

    /// Finalize the APNG stream and return its bytes (`None` if fewer than `frame_count` frames
    /// were pushed).
    pub fn finish(self) -> Option<Vec<u8>> {
        if self.written != self.frame_count {
            return None;
        }
        self.writer.finish().ok()?;
        let mut guard = self.buf.lock().ok()?;
        Some(std::mem::take(&mut *guard))
    }
}

/// Encode `frames` (straight RGBA) as an infinitely looping APNG with `delays_cs` in hundredths
/// of a second ([`crate::gif_delays`]).
pub fn apng(width: u32, height: u32, frames: &[Vec<u8>], delays_cs: &[u16]) -> Option<Vec<u8>> {
    let frame_count = u32::try_from(frames.len()).ok().filter(|&n| n > 0)?;
    if frames.len() != delays_cs.len() {
        return None;
    }
    let mut encoder = ApngEncoder::new(width, height, frame_count)?;
    for (frame, &delay) in frames.iter().zip(delays_cs) {
        encoder.push_frame(frame, delay, 100)?;
    }
    encoder.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_multi_frame_apng_preserving_delays_and_transparency() {
        let (w, h) = (4u32, 3u32);
        let transparent_bg = [0, 0, 0, 0];
        let red = [240, 20, 30, 255];
        let blue_half = [30, 60, 220, 128];

        let mut f0 = vec![0u8; (w * h * 4) as usize];
        f0[0..4].copy_from_slice(&red);
        f0[4..8].copy_from_slice(&transparent_bg);

        let mut f1 = vec![0u8; (w * h * 4) as usize];
        f1[4..8].copy_from_slice(&blue_half);

        let bytes = apng(w, h, &[f0.clone(), f1.clone()], &[4, 7]).expect("encode APNG");
        let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
        let mut reader = decoder.read_info().expect("decode APNG");
        let info = reader.info().clone();
        let ac = info.animation_control().expect("animation control");
        assert_eq!(ac.num_frames, 2);
        assert_eq!(ac.num_plays, 0);

        let fc0 = info.frame_control().expect("frame 0 fcTL");
        assert_eq!((fc0.delay_num, fc0.delay_den), (4, 100));
        let mut buf0 = vec![0u8; reader.output_buffer_size().expect("buf size")];
        reader.next_frame(&mut buf0).expect("frame 0 data");
        assert_eq!(buf0, f0);

        let mut buf1 = vec![0u8; reader.output_buffer_size().expect("buf size")];
        reader.next_frame(&mut buf1).expect("frame 1 data");
        let fc1 = reader.info().frame_control().expect("frame 1 fcTL");
        assert_eq!((fc1.delay_num, fc1.delay_den), (7, 100));
        assert_eq!(buf1, f1);
    }

    #[test]
    fn rejects_invalid_inputs_and_incomplete_streams() {
        assert!(ApngEncoder::new(0, 4, 2).is_none());
        assert!(ApngEncoder::new(4, 4, 0).is_none());
        assert!(apng(4, 4, &[], &[]).is_none());
        assert!(apng(4, 4, &[vec![0; 64]], &[4, 5]).is_none());
        let mut enc = ApngEncoder::new(2, 2, 2).expect("encoder");
        assert!(enc.push_frame(&[0; 15], 4, 100).is_none());
        enc.push_frame(&[0; 16], 4, 100).expect("first frame");
        assert!(enc.finish().is_none(), "incomplete stream returns None");
    }
}
