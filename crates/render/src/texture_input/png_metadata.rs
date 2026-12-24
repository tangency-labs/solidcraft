//! Allocation-free PNG metadata policy and cooperative source validation.
//! The CPU worker checks every original chunk CRC before opening its row codec.
//! Header admission uses the same ICC/EXIF/order policy without decoding pixels.
use super::{MapRole, Result, invalid};

mod budget;
mod exif;
mod srgb;

pub(crate) use srgb::validate_srgb_declarations;

pub(crate) const BLOCK_BYTES: usize = 4096;
const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const BEFORE_DATA: [[u8; 4]; 15] = [
    *b"cHRM", *b"cICP", *b"gAMA", *b"mDCV", *b"cLLI", *b"sBIT", *b"sRGB", *b"bKGD", *b"hIST", *b"tRNS", *b"pHYs", *b"sPLT", *b"PLTE", *b"eXIf",
    *b"iCCP",
];

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut value = i as u32;
        let mut bit = 0;
        while bit < 8 {
            value = (value >> 1) ^ (0xedb8_8320_u32.wrapping_mul(value & 1));
            bit += 1;
        }
        table[i] = value;
        i += 1;
    }
    table
}

const CRC_TABLE: [u32; 256] = crc_table();

fn be32(bytes: &[u8], at: usize) -> Result<u32> {
    let end = at.checked_add(4).ok_or_else(|| invalid("PNG metadata offset overflow"))?;
    let value: [u8; 4] =
        bytes.get(at..end).ok_or_else(|| invalid("PNG metadata is truncated"))?.try_into().map_err(|_| invalid("PNG metadata word"))?;
    Ok(u32::from_be_bytes(value))
}

#[derive(Clone, Copy)]
enum Phase {
    Header,
    Bytes { next: usize, crc: u32 },
    ExifHeader,
    ExifEntry(exif::ExifIfd),
    Done,
}

/// Fixed metadata only. No byte copy, map decode, recursion or caller-owned lease.
pub(crate) struct PngMetadata {
    phase: Phase,
    position: usize,
    kind: [u8; 4],
    data_start: usize,
    data_end: usize,
    chunk_end: usize,
    data_seen: bool,
    data_ended: bool,
    palette_seen: bool,
    exif_seen: bool,
    time_seen: bool,
    cpu: bool,
    verify_crc: bool,
    srgb: bool,
    color_seen: u8,
    raw_capacity: u64,
    exif_bytes: u64,
    text_payload: u64,
    text_counts: [u64; 3],
}

impl PngMetadata {
    pub(crate) fn new(cpu: bool, verify_crc: bool) -> Self {
        Self {
            phase: Phase::Header,
            position: 8,
            kind: [0; 4],
            data_start: 0,
            data_end: 0,
            chunk_end: 0,
            data_seen: false,
            data_ended: false,
            palette_seen: false,
            exif_seen: false,
            time_seen: false,
            cpu,
            verify_crc,
            srgb: false,
            color_seen: 0,
            raw_capacity: 128,
            exif_bytes: 0,
            text_payload: 0,
            text_counts: [0; 3],
        }
    }

    /// Apply role-specific declarations during the existing bounded header steps.
    pub(crate) fn with_role(mut self, role: MapRole) -> Self {
        self.srgb = role == MapRole::BaseColor;
        self
    }

    /// One header, at most 4096 CRC bytes, EXIF header, or one IFD entry.
    /// The owner debits and checks cancellation before each call.
    pub(crate) fn step(&mut self, bytes: &[u8]) -> Result<bool> {
        match self.phase {
            Phase::Done => return Ok(true),
            Phase::Header => {
                if bytes.len() > super::MAX_TEXTURE_BYTES {
                    return Err(invalid("texture input must contain at most 16 MiB"));
                }
                if bytes.get(..8) != Some(SIGNATURE.as_slice()) {
                    return Err(invalid("PNG signature missing"));
                }
                let length = be32(bytes, self.position)? as usize;
                let type_start = self.position.checked_add(4).ok_or_else(|| invalid("PNG chunk offset overflow"))?;
                self.data_start = type_start.checked_add(4).ok_or_else(|| invalid("PNG chunk offset overflow"))?;
                self.kind = bytes
                    .get(type_start..self.data_start)
                    .ok_or_else(|| invalid("PNG chunk type missing"))?
                    .try_into()
                    .map_err(|_| invalid("PNG chunk type"))?;
                self.data_end = self.data_start.checked_add(length).ok_or_else(|| invalid("PNG chunk size overflow"))?;
                self.chunk_end = self.data_end.checked_add(4).filter(|end| *end <= bytes.len()).ok_or_else(|| invalid("PNG chunk exceeds source"))?;
                if !self.kind.iter().all(u8::is_ascii_alphabetic) || !self.kind[2].is_ascii_uppercase() {
                    return Err(invalid("PNG chunk type is invalid"));
                }
                if (self.position == 8 && (self.kind != *b"IHDR" || length != 13)) || (self.position != 8 && self.kind == *b"IHDR") {
                    return Err(invalid("PNG requires one first IHDR"));
                }
                if self.srgb {
                    let data = bytes.get(self.data_start..self.data_end).ok_or_else(|| invalid("PNG color metadata missing"))?;
                    srgb::validate_srgb_chunk(&self.kind, data, &mut self.color_seen)?;
                }
                // Refuse presence, not just a successfully decoded ICC profile. png can
                // ignore an inflate error after a large temporary allocation.
                if self.kind == *b"iCCP" {
                    return Err(invalid("embedded ICC profiles need explicit color conversion before admission"));
                }
                if self.cpu && [*b"acTL", *b"fcTL", *b"fdAT"].contains(&self.kind) {
                    return Err(invalid("CPU row preparation requires a static PNG"));
                }
                if self.kind[0].is_ascii_uppercase() && ![*b"IHDR", *b"PLTE", *b"IDAT", *b"IEND"].contains(&self.kind) {
                    return Err(invalid("PNG has an unknown critical chunk"));
                }
                if !self.data_seen && self.kind != *b"IDAT" {
                    self.codec_storage(length)?;
                }
                if self.kind == *b"IDAT" {
                    if self.data_ended {
                        return Err(invalid("PNG IDAT chunks must be consecutive"));
                    }
                    self.data_seen = true;
                } else if self.data_seen {
                    self.data_ended = true;
                    if BEFORE_DATA.contains(&self.kind) {
                        return Err(invalid("PNG metadata must precede IDAT"));
                    }
                }
                if self.kind == *b"PLTE" {
                    if self.palette_seen || length == 0 || length > 768 || !length.is_multiple_of(3) {
                        return Err(invalid("PNG palette is invalid"));
                    }
                    self.palette_seen = true;
                }
                if self.kind == *b"eXIf" {
                    if self.exif_seen {
                        return Err(invalid("PNG has duplicate EXIF metadata"));
                    }
                    self.exif_seen = true;
                }
                if self.kind == *b"tIME" {
                    if self.time_seen || length != 7 {
                        return Err(invalid("PNG time metadata is invalid"));
                    }
                    self.time_seen = true;
                }
                if self.kind == *b"IEND" && (length != 0 || self.chunk_end != bytes.len() || !self.data_seen) {
                    return Err(invalid("PNG requires one final IEND after image data"));
                }
                self.phase = Phase::Bytes { next: type_start, crc: u32::MAX };
            }
            Phase::Bytes { next, mut crc } => {
                let end = if self.verify_crc { next.saturating_add(BLOCK_BYTES).min(self.data_end) } else { self.data_end };
                if self.verify_crc {
                    for byte in bytes.get(next..end).ok_or_else(|| invalid("PNG CRC range"))? {
                        crc = (crc >> 8) ^ CRC_TABLE[((crc ^ u32::from(*byte)) & 255) as usize];
                    }
                }
                if end != self.data_end {
                    self.phase = Phase::Bytes { next: end, crc };
                } else {
                    if self.verify_crc && !crc != be32(bytes, self.data_end)? {
                        return Err(invalid("PNG chunk CRC is invalid"));
                    }
                    self.position = self.chunk_end;
                    self.phase = if self.kind == *b"IEND" {
                        Phase::Done
                    } else if self.kind == *b"eXIf" {
                        Phase::ExifHeader
                    } else {
                        Phase::Header
                    };
                }
            }
            Phase::ExifHeader => {
                let exif = bytes.get(self.data_start..self.data_end).ok_or_else(|| invalid("PNG EXIF range"))?;
                self.phase = Phase::ExifEntry(exif::parse_header(exif)?);
            }
            Phase::ExifEntry(state) => {
                if state.remaining == 0 {
                    self.phase = Phase::Header;
                    return Ok(false);
                }
                let exif = bytes.get(self.data_start..self.data_end).ok_or_else(|| invalid("PNG EXIF range"))?;
                self.phase = Phase::ExifEntry(exif::check_entry(exif, state)?);
            }
        }
        Ok(matches!(self.phase, Phase::Done))
    }

    #[cfg(test)]
    pub(crate) fn phase_name(&self) -> &'static str {
        match self.phase {
            Phase::Header => "metadata_header",
            Phase::Bytes { .. } => "metadata_bytes",
            Phase::ExifHeader => "metadata_exif_header",
            Phase::ExifEntry(_) => "metadata_ifd",
            Phase::Done => "metadata_done",
        }
    }
}

/// Shared capture policy: check unsupported metadata before a codec can allocate.
/// Pixel/CRC decode remains a distinct later operation, as before.
pub(crate) fn validate(bytes: &[u8]) -> Result<()> {
    let mut scan = PngMetadata::new(false, false);
    while !scan.step(bytes)? {}
    Ok(())
}
