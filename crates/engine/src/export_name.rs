//! File names for exports from a template: `{design}` stands for the design's name, `{part_number}`,
//! `{revision}` and the other properties for their values. The window's Export file name preference
//! and `file.export_parts` read their templates here.

use solidcraft_doc::Metadata;
use solidcraft_doc::metadata::{Owner, keys};

/// Placeholder name for the design's name.
pub const DESIGN: &str = "design";
/// Placeholder name for the exported body's name.
pub const BODY: &str = "body";
/// Placeholder name for the explicitly exported component.
pub const COMPONENT: &str = "component";
/// Placeholder name for the name, without extension, of the file the export was imported from.
pub const SOURCE: &str = "source";

/// Longest name offered, in characters.
pub const MAX_CHARS: usize = 200;
/// Longest name offered, in UTF-8 bytes: common file systems (ext4, APFS, NTFS's UTF-16 aside)
/// allow 255 bytes for a file name, and this leaves room for the extension an export adds.
pub const MAX_BYTES: usize = 240;

/// Windows device names: a file named after one, with any extension (`CON.step`), can't be made.
const WINDOWS_DEVICES: &[&str] = &[
    "AUX", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "CON", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7",
    "LPT8", "LPT9", "NUL", "PRN",
];

/// What the placeholders of a template stand for in one export.
pub struct Names<'a> {
    pub design: &'a str,
    /// The exported body (the first one when an export holds several; `None` when the design has
    /// no body, and `{body}` then reads as the design's name).
    pub body: Option<&'a str>,
    /// The explicitly exported component, or the usual export name.
    pub component: Option<&'a str>,
    /// The name, without extension, of the file the exported body was imported from (else the
    /// design's first import); `None` when nothing was imported, and `{source}` then reads as the
    /// design's name.
    pub source: Option<&'a str>,
    /// The design's properties (File › Design Properties); one that is not set reads as empty.
    pub metadata: &'a Metadata,
}

impl Names<'_> {
    /// The value of placeholder `name`, or `None` when it is no placeholder.
    pub fn value(&self, name: &str) -> Option<&str> {
        match name {
            DESIGN => Some(self.design),
            BODY => Some(self.body.unwrap_or(self.design)),
            COMPONENT => Some(self.component.unwrap_or(self.design)),
            SOURCE => Some(self.source.unwrap_or(self.design)),
            _ => keys(Owner::Design).find(|k| k.name == name).map(|k| self.metadata.text(k.name).unwrap_or_default()),
        }
    }
}

/// The file name, without extension, offered for an export. `legacy` is the name offered with an
/// empty template, or when the template leaves nothing usable as a file name.
pub fn stem(template: &str, names: &Names, legacy: &str) -> String {
    if template.trim().is_empty() {
        return legacy.to_string();
    }
    file_name(&fill(template, |name| names.value(name))).unwrap_or_else(|| legacy.to_string())
}

/// `named` as a file name every common file system takes, without extension: what one refuses is a
/// `_`, a long name is cut short. `None` when nothing usable is left.
pub fn file_name(named: &str) -> Option<String> {
    let mut safe = String::new();
    for c in named.chars().map(|c| if forbidden(c) { '_' } else { c }).take(MAX_CHARS) {
        if safe.len() + c.len_utf8() > MAX_BYTES {
            break;
        }
        safe.push(c);
    }
    // Windows drops trailing dots and spaces; leading ones hide the file or read as a mistake.
    let safe = safe.trim_matches(|c: char| c.is_whitespace() || c == '.');
    if safe.chars().all(|c| c == '_') {
        None
    } else if is_windows_device(safe) {
        // The `_` in front counts too: the name stays within the byte limit, cut between characters.
        let mut cut = safe.len().min(MAX_BYTES - 1);
        while !safe.is_char_boundary(cut) {
            cut -= 1;
        }
        let kept = safe.get(..cut).unwrap_or_default().trim_end_matches(|c: char| c.is_whitespace() || c == '.');
        Some(format!("_{kept}"))
    } else {
        Some(safe.to_string())
    }
}

/// Whether Windows reserves `name` for a device: its part before the first dot, without trailing
/// spaces, is one of [`WINDOWS_DEVICES`] in any case (`con`, `NUL.tar`, `Com1 .x`).
fn is_windows_device(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or_default().trim_end();
    WINDOWS_DEVICES.iter().any(|device| device.eq_ignore_ascii_case(base))
}

/// `template` with each `{placeholder}` replaced, in one pass: a value that holds braces itself
/// (a body named `{revision}`) is kept as it is. Other text in braces is kept as typed, and a stray `{` does not hide the placeholders after it.
pub fn fill<'v>(template: &str, mut value: impl FnMut(&str) -> Option<&'v str>) -> String {
    let mut out = String::with_capacity(template.len());
    // `copied`: the start of the text not yet written; `open`: the last `{` not yet closed. One forward pass,
    // so a long run of `{` before a `}` is not scanned again for each of them.
    let (mut copied, mut open) = (0, None);
    for (i, byte) in template.bytes().enumerate() {
        match (byte, open) {
            // A `{` while another is open: the earlier one is stray and stays as typed, the text after this one is read again.
            (b'{', _) => open = Some(i),
            (b'}', Some(start)) => {
                out.push_str(&template[copied..start]);
                let name = &template[start + 1..i];
                match value(name) {
                    Some(value) => out.push_str(value),
                    None => out.push_str(&template[start..=i]),
                }
                copied = i + 1;
                open = None;
            }
            _ => {}
        }
    }
    out.push_str(&template[copied..]);
    out
}

/// A character no common file system takes in a file name.
fn forbidden(c: char) -> bool {
    c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
}
