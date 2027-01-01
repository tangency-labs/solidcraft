//! Original Radiance RGBE writer from the public format description: shared-exponent pixels in
//! run-length coded rows. No third-party implementation is incorporated.

use super::{HdrError, HdrErrorCode, Result};

/// Three channels with one exponent: the largest keeps 8 bits, the others the same absolute step.
fn pixel(rgb: [f32; 3]) -> [u8; 4] {
    let largest = rgb.into_iter().fold(0.0_f32, f32::max);
    if !largest.is_normal() {
        return [0; 4];
    }
    // largest = f · 2^exponent with f from 0.5 to 1, read from the number's own bits.
    let mut exponent = ((largest.to_bits() >> 23) & 255) as i32 - 126;
    // The largest may round up to 256, which takes the next exponent.
    if (f64::from(largest) * 2.0_f64.powi(8 - exponent)).round() >= 256.0 {
        exponent += 1;
    }
    let Ok(stored @ 1..) = u8::try_from(exponent + 128) else { return [0; 4] };
    let [r, g, b] = rgb.map(|v| (f64::from(v) * 2.0_f64.powi(8 - exponent)).round().clamp(0.0, 255.0) as u8);
    [r, g, b, stored]
}

/// One channel of a row: runs of four or more equal bytes, and the bytes between them.
fn packets(bytes: &[u8], out: &mut Vec<u8>) {
    let mut rest = bytes;
    while !rest.is_empty() {
        let same = |from: &[u8]| from.first().map_or(0, |first| from.iter().take(127).take_while(|b| *b == first).count());
        let run = same(rest);
        if run >= 4 {
            out.push(128 + run as u8);
            out.extend_from_slice(rest.get(..1).unwrap_or_default());
            rest = rest.get(run..).unwrap_or_default();
        } else {
            let end = (1..rest.len().min(128)).find(|&at| rest.get(at..).is_some_and(|from| same(from) >= 4)).unwrap_or(rest.len().min(128));
            out.push(end as u8);
            out.extend_from_slice(rest.get(..end).unwrap_or_default());
            rest = rest.get(end..).unwrap_or_default();
        }
    }
}

/// A complete .hdr file of linear sRGB/D65 `pixels`, rows from the top, with `notes` as its comment
/// lines. Row lengths of 8 to 32767 take the format's run-length coding.
pub(super) fn encode(width: u32, height: u32, pixels: &[[f32; 3]], notes: &[String], stop: &dyn Fn() -> bool) -> Result<Vec<u8>> {
    let columns = width as usize;
    if !(8..=32767).contains(&width) || height == 0 || pixels.len() as u64 != u64::from(width) * u64::from(height) {
        return Err(HdrError::new(HdrErrorCode::InvalidInput, "HDR output needs rows of 8 to 32767 pixels and all of them"));
    }
    let mut out = b"#?RADIANCE\n".to_vec();
    for note in notes {
        out.extend_from_slice(b"# ");
        out.extend(note.bytes().filter(|b| (b' '..=b'~').contains(b)));
        out.push(b'\n');
    }
    out.extend_from_slice(b"FORMAT=32-bit_rle_rgbe\nPRIMARIES=0.64 0.33 0.30 0.60 0.15 0.06 0.3127 0.3290\n\n");
    out.extend_from_slice(format!("-Y {height} +X {width}\n").as_bytes());
    let mut channel = Vec::with_capacity(columns);
    for row in pixels.chunks(columns) {
        if stop() {
            return Err(HdrError::new(HdrErrorCode::Cancelled, "HDR encoding cancelled"));
        }
        let row: Vec<[u8; 4]> = row.iter().copied().map(pixel).collect();
        out.extend_from_slice(&[2, 2, (width >> 8) as u8, (width & 255) as u8]);
        for at in 0..4 {
            channel.clear();
            channel.extend(row.iter().filter_map(|p| p.get(at)));
            packets(&channel, &mut out);
        }
    }
    Ok(out)
}
