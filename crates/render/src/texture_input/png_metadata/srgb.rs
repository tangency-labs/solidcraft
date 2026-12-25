//! Role-aware PNG sRGB color declaration validation.
use super::be32;
use crate::texture_input::{Result, invalid};

/// Role-aware encoded declaration check, separate from the common data/CRC policy.
/// Untagged bytes are explicitly interpreted as sRGB by the caller's base-color role.
pub(crate) fn validate_srgb_declarations(bytes: &[u8]) -> Result<()> {
    let mut offset = 8usize;
    let mut seen = 0u8;
    while offset < bytes.len() {
        let length = be32(bytes, offset)? as usize;
        let kind_start = offset.checked_add(4).ok_or_else(|| invalid("PNG color metadata offset overflow"))?;
        let start = kind_start.checked_add(4).ok_or_else(|| invalid("PNG color metadata offset overflow"))?;
        let end = start.checked_add(length).filter(|end| *end <= bytes.len()).ok_or_else(|| invalid("PNG color metadata exceeds source"))?;
        let kind = bytes.get(kind_start..start).ok_or_else(|| invalid("PNG color metadata kind missing"))?;
        let data = bytes.get(start..end).ok_or_else(|| invalid("PNG color metadata missing"))?;
        validate_srgb_chunk(kind, data, &mut seen)?;
        offset = end.checked_add(4).filter(|end| *end <= bytes.len()).ok_or_else(|| invalid("PNG color metadata trailer missing"))?;
    }
    Ok(())
}

pub(super) fn validate_srgb_chunk(kind: &[u8], data: &[u8], seen: &mut u8) -> Result<()> {
    let (bit, valid) = match kind {
        b"gAMA" => (1, data.len() == 4 && be32(data, 0)? == 45_455),
        b"cHRM" => {
            let standard = [31_270, 32_900, 64_000, 33_000, 30_000, 60_000, 15_000, 6_000];
            let valid = data.len() == 32 && standard.into_iter().enumerate().all(|(i, value)| be32(data, i * 4).is_ok_and(|actual| actual == value));
            (2, valid)
        }
        b"sRGB" => (4, data.len() == 1 && data.first().is_some_and(|intent| *intent <= 3)),
        // H.273: BT.709 primaries, IEC61966-2-1 transfer, RGB identity matrix,
        // full range. Other transfer/primaries require an explicit conversion.
        b"cICP" => (8, data == [1, 13, 0, 1]),
        b"mDCV" | b"cLLI" => (16, false),
        _ => (0, true),
    };
    if !valid || (bit != 0 && *seen & bit != 0) {
        return Err(invalid(
            "base-color PNG requires normalized sRGB gAMA/cHRM/cICP declarations without conflicting, duplicate or HDR metadata; normalize the image before import",
        ));
    }
    *seen |= bit;
    Ok(())
}
