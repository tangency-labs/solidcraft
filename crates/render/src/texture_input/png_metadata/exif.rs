//! Allocation-free EXIF/TIFF IFD validation for PNG `eXIf` chunks.
use crate::texture_input::{Result, invalid};

#[derive(Clone, Copy)]
pub(super) struct ExifIfd {
    pub(super) next: usize,
    pub(super) remaining: u16,
    pub(super) little: bool,
    pub(super) orientation_seen: bool,
}

fn word(bytes: &[u8], at: usize, length: usize, little: bool) -> Result<u32> {
    let end = at.checked_add(length).ok_or_else(|| invalid("PNG EXIF offset overflow"))?;
    let value = bytes.get(at..end).ok_or_else(|| invalid("PNG EXIF is truncated"))?;
    let mut output = 0_u32;
    for (index, byte) in value.iter().enumerate() {
        let shift = if little { index } else { length - index - 1 };
        output |= u32::from(*byte) << (shift * 8);
    }
    Ok(output)
}

pub(super) fn parse_header(exif: &[u8]) -> Result<ExifIfd> {
    let little = match exif.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return Err(invalid("PNG EXIF byte order is invalid")),
    };
    if word(exif, 2, 2, little)? != 42 {
        return Err(invalid("PNG EXIF TIFF header is invalid"));
    }
    let start = word(exif, 4, 4, little)? as usize;
    if start < 8 {
        return Err(invalid("PNG EXIF IFD offset is invalid"));
    }
    let count = word(exif, start, 2, little)? as u16;
    let next = start.checked_add(2).ok_or_else(|| invalid("PNG EXIF IFD overflow"))?;
    let end = usize::from(count)
        .checked_mul(12)
        .and_then(|n| next.checked_add(n))
        .and_then(|n| n.checked_add(4))
        .ok_or_else(|| invalid("PNG EXIF IFD overflow"))?;
    if end > exif.len() {
        return Err(invalid("PNG EXIF IFD is truncated"));
    }
    Ok(ExifIfd { next, remaining: count, little, orientation_seen: false })
}

pub(super) fn check_entry(exif: &[u8], mut state: ExifIfd) -> Result<ExifIfd> {
    if word(exif, state.next, 2, state.little)? == 0x112 {
        if state.orientation_seen || word(exif, state.next + 2, 2, state.little)? != 3 || word(exif, state.next + 4, 4, state.little)? != 1 {
            return Err(invalid("PNG EXIF orientation tag is invalid"));
        }
        if word(exif, state.next + 8, 2, state.little)? != 1 {
            return Err(invalid("texture orientation must be normalized before admission"));
        }
        state.orientation_seen = true;
    }
    state.next += 12;
    state.remaining -= 1;
    Ok(state)
}
