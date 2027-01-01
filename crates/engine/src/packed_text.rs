//! Texts the program embeds compressed and unpacks when they are first read: the licences and the
//! render library's JSON. The build script packs them (`package_inputs.rs`), which keeps about
//! 4.7 MB out of every program. Unpacking is synchronous, so a command can read them on any platform.

use std::io::Read;
use std::sync::OnceLock;

/// The bytes before the zlib stream: the text's length, little-endian.
const HEADER: usize = 8;

/// The text in `packed`, or why it can't be read. Never reads more than one byte past the length
/// recorded when it was packed.
pub(crate) fn unpack(packed: &[u8]) -> Result<String, String> {
    let (header, stream) = packed.split_first_chunk::<HEADER>().ok_or("built-in text has no length")?;
    let length = u64::from_le_bytes(*header);
    let mut text = String::new();
    flate2::read::ZlibDecoder::new(stream)
        .take(length.saturating_add(1))
        .read_to_string(&mut text)
        .map_err(|e| format!("built-in text can't be unpacked: {e}"))?;
    if text.len() as u64 != length {
        return Err(format!("built-in text unpacks to the wrong length (expected {length} bytes)"));
    }
    Ok(text)
}

/// A packed text that stays in memory once it has been read.
pub(crate) struct PackedText {
    packed: &'static [u8],
    text: OnceLock<Result<String, String>>,
}

impl PackedText {
    pub(crate) const fn new(packed: &'static [u8]) -> Self {
        Self { packed, text: OnceLock::new() }
    }

    pub(crate) fn get(&'static self) -> crate::Result<&'static str> {
        self.text.get_or_init(|| unpack(self.packed)).as_deref().map_err(|e| crate::EngineError::Other(e.clone()))
    }
}
