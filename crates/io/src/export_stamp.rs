//! An export's provenance stamp (owner request 2026-12-04): what design, and which version of it,
//! a drawing PDF, SVG or PNG, a STEP file or an OBJ mesh was made from, so the file can be checked
//! against the design later (`file.verify_export`).
//!
//! - **What it says:** the design's name, the drawing revision, the design's content fingerprint
//!   ([`crate::design_content_sha256`]: SHA-256 of its document and every authoritative part, the
//!   content a signature binds), the head of its provenance chain (SHA-256 of the newest signed
//!   record) when it has one, the signer when that record covers exactly the content exported, and
//!   the SolidCraft version. Every digest is lowercase hex.
//! - **Where:** a PDF carries it as an XMP packet (ISO 16684-1) in the catalog's `Metadata` stream
//!   and as Info dictionary entries; an SVG in its `<metadata>`; a STEP file as extra
//!   `FILE_DESCRIPTION` strings (ISO 10303-21 allows a list), each `solidcraft:<key>=<value>`; an
//!   OBJ file as leading `# solidcraft:<key>=<value>` comment lines. A PNG carries only the
//!   visible line. All of them are read back by [`read`].
//! - **What it is not:** a signature of the export. Anyone can edit the stamp; a check compares
//!   the stamped fingerprint with the design's own, and the design's signature says who signed
//!   that content. Nothing is fetched or sent anywhere, and the design itself is never embedded.

use std::fmt::Write as _;

/// The XML namespace of the stamp's elements: a name only, never fetched.
pub const NAMESPACE: &str = "urn:solidcraft:export-stamp:1";
/// How many hex digits of a digest the visible line shows.
pub const SHORT: usize = 12;
/// The longest design name or signer the stamp keeps, in characters.
const MAX_TEXT_CHARS: usize = 120;
/// The longest file a check reads looking for a stamp.
pub const MAX_STAMPED_BYTES: usize = 512 << 20;
/// How far into a STEP file its header may run before the stamp is no longer looked for.
const STEP_HEADER_BYTES: usize = 64 << 10;
/// How far into an OBJ file its leading comments and records are checked when recognising an OBJ.
const OBJ_HEADER_BYTES: usize = 64 << 10;

/// What an export was made from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportStamp {
    /// The design's name.
    pub design: String,
    /// The drawing the export shows, for a drawing export.
    pub drawing: Option<String>,
    /// The drawing's newest revision, for a drawing export with revisions.
    pub revision: Option<String>,
    /// The design's content fingerprint, 64 hex digits.
    pub design_hash: String,
    /// The head of the design's provenance chain, 64 hex digits, when it has one.
    pub provenance_head: Option<String>,
    /// Who signed exactly this content: the OpenPGP user id, or the key's short id.
    pub signer: Option<String>,
    /// That signer's key fingerprint.
    pub signer_fingerprint: Option<String>,
    /// The SolidCraft version that wrote the export.
    pub version: String,
}

/// The stamp's keys, as every format writes them.
const KEYS: [&str; 8] = ["design", "drawing", "revision", "design-hash", "provenance-head", "signer", "signer-fingerprint", "version"];

impl ExportStamp {
    /// The stamp for a design version, written by this build.
    pub fn new(design: &str, design_hash: &str) -> ExportStamp {
        ExportStamp {
            design: clip(design),
            design_hash: design_hash.to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            ..ExportStamp::default()
        }
    }

    fn get(&self, key: &str) -> Option<&str> {
        match key {
            "design" => Some(self.design.as_str()),
            "drawing" => self.drawing.as_deref(),
            "revision" => self.revision.as_deref(),
            "design-hash" => Some(self.design_hash.as_str()),
            "provenance-head" => self.provenance_head.as_deref(),
            "signer" => self.signer.as_deref(),
            "signer-fingerprint" => self.signer_fingerprint.as_deref(),
            "version" => Some(self.version.as_str()),
            _ => None,
        }
    }

    fn set(&mut self, key: &str, value: String) {
        match key {
            "design" => self.design = value,
            "drawing" => self.drawing = Some(value),
            "revision" => self.revision = Some(value),
            "design-hash" => self.design_hash = value,
            "provenance-head" => self.provenance_head = Some(value),
            "signer" => self.signer = Some(value),
            "signer-fingerprint" => self.signer_fingerprint = Some(value),
            "version" => self.version = value,
            _ => {}
        }
    }

    fn entries(&self) -> impl Iterator<Item = (&'static str, &str)> {
        KEYS.into_iter().filter_map(|key| self.get(key).filter(|value| !value.is_empty()).map(|value| (key, value)))
    }

    /// The visible line, for a sheet's footer: `Bracket | Rev B | ID 3f9a1c07e2b4 | Prov
    /// 9b0c44d1a7e3 | Signed: Jane Doe (key 89ABCDEF)`. The signer shows by name only, never the
    /// email address in its user id, with the last 8 hex digits of its key's fingerprint; the full
    /// user id and fingerprint are in the metadata alone ([`Self::xmp`], [`Self::into_svg`]). A
    /// design without a provenance chain says `Unsigned`; one whose newest signature covers another
    /// version says `Prov <head> | Not signed`. The words are the sheet's own, in English as a
    /// sheet's fixed words are.
    pub fn line(&self, revision: Option<&str>) -> String {
        let mut line = self.design.clone();
        if let Some(revision) = revision.filter(|r| !r.trim().is_empty()) {
            let _ = write!(line, " | Rev {}", clip(revision.trim()));
        }
        let _ = write!(line, " | ID {}", short(&self.design_hash));
        match (&self.provenance_head, &self.signer) {
            (None, _) => line.push_str(" | Unsigned"),
            (Some(head), Some(_)) => {
                let _ = write!(line, " | Prov {} | {}", short(head), self.visible_signer());
            }
            (Some(head), None) => {
                let _ = write!(line, " | Prov {} | Not signed", short(head));
            }
        }
        line
    }

    /// `Signed: <name> (key <last 8 hex>)` for the visible line: the user id's name, the part before
    /// ` <`, and never an email address (a user id that is only an address shows the key alone); a
    /// name that is only the start of the key's own id (an Ed25519 key's short id) is left out too.
    fn visible_signer(&self) -> String {
        let key: String = self.signer_fingerprint.as_deref().unwrap_or_default().chars().filter(char::is_ascii_hexdigit).collect();
        let key = key.get(key.len().saturating_sub(8)..).unwrap_or_default().to_ascii_uppercase();
        let name = self.signer.as_deref().unwrap_or_default();
        let name = name.split(" <").next().unwrap_or_default().trim();
        let fingerprint = self.signer_fingerprint.as_deref().unwrap_or_default().to_ascii_lowercase();
        let shown = !name.is_empty() && !name.contains('@') && !name.starts_with('<') && !fingerprint.starts_with(&name.to_ascii_lowercase());
        match (shown, key.is_empty()) {
            (true, false) => format!("Signed: {name} (key {key})"),
            (true, true) => format!("Signed: {name}"),
            (false, false) => format!("Signed: key {key}"),
            (false, true) => "Signed".to_owned(),
        }
    }

    /// The stamp's elements, `<sc:key>value</sc:key>`, one a line.
    fn elements(&self) -> String {
        let mut out = String::new();
        for (key, value) in self.entries() {
            let _ = writeln!(out, "<sc:{key}>{}</sc:{key}>", escape_xml(value));
        }
        out
    }

    /// The XMP packet a PDF carries in its catalog's `Metadata` stream.
    pub fn xmp(&self) -> Vec<u8> {
        let mut out = String::from("<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n");
        out.push_str("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n");
        let _ = writeln!(out, "<rdf:Description rdf:about=\"\" xmlns:sc=\"{NAMESPACE}\">");
        out.push_str(&self.elements());
        out.push_str("</rdf:Description>\n</rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"r\"?>");
        out.into_bytes()
    }

    /// The PDF Info dictionary entries: `SolidCraft` and the key in title case.
    pub fn info(&self) -> Vec<(String, String)> {
        self.entries().map(|(key, value)| (info_key(key), value.to_owned())).collect()
    }

    /// `svg` with the stamp in a `<metadata>` element just inside its root element. An SVG with
    /// no root element is returned as it is.
    pub fn into_svg(&self, svg: Vec<u8>) -> Vec<u8> {
        let Some(at) = find(&svg, b"<svg").and_then(|start| svg[start..].iter().position(|b| *b == b'>').map(|end| start + end + 1)) else {
            return svg;
        };
        let metadata = format!("\n<metadata>\n<sc:stamp xmlns:sc=\"{NAMESPACE}\">\n{}</sc:stamp>\n</metadata>", self.elements());
        let mut out = Vec::with_capacity(svg.len() + metadata.len());
        out.extend_from_slice(&svg[..at]);
        out.extend_from_slice(metadata.as_bytes());
        out.extend_from_slice(&svg[at..]);
        out
    }

    /// `step` with the stamp as extra strings of its `FILE_DESCRIPTION` list. A file whose header
    /// can't be read that way is refused rather than written unstamped.
    pub fn into_step(&self, step: &str) -> Result<String, String> {
        let open = step.find("FILE_DESCRIPTION((").ok_or("the STEP header has no FILE_DESCRIPTION")? + "FILE_DESCRIPTION((".len();
        let close = open + strings_end(&step[open..]).ok_or("the STEP FILE_DESCRIPTION could not be read")?;
        let mut out = String::with_capacity(step.len() + 512);
        out.push_str(&step[..close]);
        for (key, value) in self.entries() {
            out.push(',');
            out.push_str(&p21_string(&format!("solidcraft:{key}={value}")));
        }
        out.push_str(&step[close..]);
        Ok(out)
    }

    /// `obj` with the stamp written as `# solidcraft:<key>=<value>` comment lines at its head.
    /// Control characters in any value are replaced with spaces so a stamp entry is always one
    /// comment line.
    #[must_use]
    pub fn into_obj(&self, obj: &str) -> String {
        let mut out = String::with_capacity(obj.len() + 512);
        for (key, value) in self.entries() {
            let clean: String = value.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
            let _ = writeln!(out, "# solidcraft:{key}={clean}");
        }
        out.push_str(obj);
        out
    }
}

/// The first [`SHORT`] digits of a digest.
pub fn short(digest: &str) -> &str {
    digest.get(..SHORT).unwrap_or(digest)
}

fn clip(text: &str) -> String {
    let flat: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if flat.chars().count() <= MAX_TEXT_CHARS { flat } else { flat.chars().take(MAX_TEXT_CHARS - 1).chain(['…']).collect() }
}

fn info_key(key: &str) -> String {
    let mut out = String::from("SolidCraft");
    for word in key.split('-') {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

fn unescape_xml(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// A Part 21 string literal: printable ASCII as it is (`'` and `\` doubled), anything else as
/// `\X2\` UTF-16 hex, or `\X4\` for a character past the basic plane.
fn p21_string(text: &str) -> String {
    let mut out = String::from("'");
    let mut wide = String::new();
    let flush = |out: &mut String, wide: &mut String| {
        if !wide.is_empty() {
            let _ = write!(out, "\\X2\\{wide}\\X0\\");
            wide.clear();
        }
    };
    for c in text.chars() {
        match c {
            ' '..='~' => {
                flush(&mut out, &mut wide);
                if c == '\'' || c == '\\' {
                    out.push(c);
                }
                out.push(c);
            }
            c if u32::from(c) <= 0xFFFF => {
                let _ = write!(wide, "{:04X}", u32::from(c));
            }
            c => {
                flush(&mut out, &mut wide);
                let _ = write!(out, "\\X4\\{:08X}\\X0\\", u32::from(c));
            }
        }
    }
    flush(&mut out, &mut wide);
    out.push('\'');
    out
}

/// Decode a Part 21 string's contents (between its quotes, `''` already undoubled by the scanner).
fn p21_decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let (width, tag) = if rest.starts_with("\\X2\\") {
            (4, 4)
        } else if rest.starts_with("\\X4\\") {
            (8, 4)
        } else if rest.starts_with("\\\\") {
            out.push('\\');
            rest = &rest[2..];
            continue;
        } else {
            out.push('\\');
            rest = &rest[1..];
            continue;
        };
        rest = &rest[tag..];
        let end = rest.find("\\X0\\").unwrap_or(rest.len());
        let hex = &rest[..end];
        let mut units = Vec::new();
        // The file's own text: a run that is not hex digits (a character of several bytes) ends
        // the digits read, never splits a character.
        let mut i = 0;
        while let Some(digits) = hex.get(i..i + width) {
            if let Ok(n) = u32::from_str_radix(digits, 16) {
                units.push(n);
            }
            i += width;
        }
        if width == 4 {
            let utf16: Vec<u16> = units.into_iter().filter_map(|n| u16::try_from(n).ok()).collect();
            out.push_str(&String::from_utf16_lossy(&utf16));
        } else {
            out.extend(units.into_iter().filter_map(char::from_u32));
        }
        rest = rest.get(end + 4..).unwrap_or("");
    }
    out.push_str(rest);
    out
}

/// The strings of a Part 21 list whose `(` was just passed, and where its `)` is: None when it
/// isn't a list of strings.
fn strings(text: &str) -> Option<(Vec<String>, usize)> {
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    loop {
        while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        match bytes.get(i)? {
            b')' => return Some((out, i)),
            b',' => i += 1,
            b'\'' => {
                i += 1;
                let mut value = String::new();
                let start = i;
                loop {
                    match bytes.get(i)? {
                        b'\'' if bytes.get(i + 1) == Some(&b'\'') => i += 2,
                        b'\'' => break,
                        _ => i += 1,
                    }
                }
                value.push_str(&text[start..i].replace("''", "'"));
                out.push(value);
                i += 1;
            }
            _ => return None,
        }
    }
}

fn strings_end(text: &str) -> Option<usize> {
    strings(text).map(|(_, end)| end)
}

/// Which kind of file a stamp was read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StampedKind {
    Pdf,
    Svg,
    Step,
    Obj,
}

impl StampedKind {
    pub fn name(self) -> &'static str {
        match self {
            StampedKind::Pdf => "pdf",
            StampedKind::Svg => "svg",
            StampedKind::Step => "step",
            StampedKind::Obj => "obj",
        }
    }
}

/// The stamp an exported file carries: its kind, and the stamp when it has one. None for a file
/// that is no PDF, SVG, STEP or OBJ file.
pub fn read(bytes: &[u8]) -> Option<(StampedKind, Option<ExportStamp>)> {
    if bytes.starts_with(b"%PDF-") {
        let packet = find(bytes, b"<?xpacket begin").and_then(|start| find(&bytes[start..], b"<?xpacket end").map(|end| &bytes[start..start + end]));
        return Some((StampedKind::Pdf, packet.and_then(|packet| from_elements(&String::from_utf8_lossy(packet)))));
    }
    if bytes.starts_with(b"ISO-10303-21;") {
        let header = &bytes[..bytes.len().min(STEP_HEADER_BYTES)];
        let text = String::from_utf8_lossy(header);
        let found =
            text.find("FILE_DESCRIPTION((").and_then(|at| strings(&text[at + "FILE_DESCRIPTION((".len()..])).map(|(list, _)| from_step(&list));
        return Some((StampedKind::Step, found.flatten()));
    }
    let head = crate::without_byte_order_mark(&bytes[..bytes.len().min(4096)]);
    if head.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'<') && find(head, b"<svg").is_some() {
        let text = String::from_utf8_lossy(bytes);
        let block = text.find("<metadata>").and_then(|start| text[start..].find("</metadata>").map(|end| &text[start..start + end]));
        return Some((StampedKind::Svg, block.and_then(from_elements)));
    }
    read_obj(bytes).map(|stamp| (StampedKind::Obj, stamp))
}

fn read_obj(bytes: &[u8]) -> Option<Option<ExportStamp>> {
    let raw = crate::without_byte_order_mark(bytes);
    let window = if raw.len() <= OBJ_HEADER_BYTES {
        raw
    } else {
        let slice = &raw[..OBJ_HEADER_BYTES];
        let nl = slice.iter().rposition(|b| *b == b'\n')?;
        &slice[..=nl]
    };
    if window.is_empty() || window.contains(&0) {
        return None;
    }
    let text = std::str::from_utf8(window).ok()?;
    let mut stamp = ExportStamp::default();
    let mut saw_record = false;
    let mut continuing = false;
    for line in crate::text_lines(text) {
        if continuing {
            let code = line.split('#').next().unwrap_or("").trim_end();
            continuing = code.ends_with('\\');
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(comment) = trimmed.strip_prefix('#') {
            if !saw_record
                && let Some((key, value)) = comment.trim_start().strip_prefix("solidcraft:").and_then(|rest| rest.split_once('='))
                && KEYS.contains(&key)
            {
                stamp.set(key, value.to_owned());
            }
            continue;
        }
        let code = trimmed.split('#').next().unwrap_or("").trim_end();
        let kw = code.split_whitespace().next()?;
        let has_args = code.len() > kw.len();
        match (kw, has_args) {
            (
                "v" | "vt" | "vn" | "vp" | "f" | "l" | "p" | "s" | "mg" | "usemtl" | "mtllib" | "cstype" | "deg" | "bmat" | "step" | "curv" | "curv2"
                | "surf" | "parm" | "trim" | "hole" | "scrv" | "sp" | "con" | "bevel" | "c_interp" | "d_interp" | "lod" | "shadow_obj" | "trace_obj"
                | "ctech" | "stech" | "call" | "csh",
                true,
            )
            | ("g" | "o", _) => {
                saw_record = true;
            }
            ("end", false) => {}
            _ => return None,
        }
        continuing = matches!(kw, "v" | "vn" | "vt" | "vp" | "f" | "l" | "p") && code.ends_with('\\');
    }
    if !saw_record {
        return None;
    }
    Some((!stamp.design_hash.is_empty()).then_some(stamp))
}

fn from_elements(text: &str) -> Option<ExportStamp> {
    if !text.contains(NAMESPACE) {
        return None;
    }
    let mut stamp = ExportStamp::default();
    for key in KEYS {
        let open = format!("<sc:{key}>");
        let close = format!("</sc:{key}>");
        if let Some(start) = text.find(&open) {
            let from = start + open.len();
            if let Some(end) = text[from..].find(&close) {
                stamp.set(key, unescape_xml(&text[from..from + end]));
            }
        }
    }
    (!stamp.design_hash.is_empty()).then_some(stamp)
}

fn from_step(list: &[String]) -> Option<ExportStamp> {
    let mut stamp = ExportStamp::default();
    for entry in list {
        let decoded = p21_decode(entry);
        if let Some((key, value)) = decoded.strip_prefix("solidcraft:").and_then(|rest| rest.split_once('='))
            && KEYS.contains(&key)
        {
            stamp.set(key, value.to_owned());
        }
    }
    (!stamp.design_hash.is_empty()).then_some(stamp)
}

/// A design container signed with a test Ed25519 key made from `seed`, appending to `chain`: for
/// tests that need a signed design without GnuPG.
#[cfg(any(test, feature = "test-support"))]
pub fn signed_container_for_tests(doc: &solidcraft_doc::Document, seed: u8, chain: &crate::ProvenanceChain) -> crate::Result<Vec<u8>> {
    struct Key(ed25519_dalek::SigningKey);
    impl crate::Signer for Key {
        fn public_key(&self) -> [u8; 32] {
            self.0.verifying_key().to_bytes()
        }
        fn sign(&self, message: &[u8]) -> crate::Result<[u8; 64]> {
            Ok(ed25519_dalek::Signer::sign(&self.0, message).to_bytes())
        }
    }
    let key = Key(ed25519_dalek::SigningKey::from_bytes(&[seed; 32]));
    let save = crate::ProvenanceSave {
        source: Some(crate::SignatureSource::Cose(&key)),
        chain,
        author: None,
        tool: Some("test"),
        note: None,
        created: None,
    };
    crate::write_design_container_with_provenance(doc, crate::DesignCompression::Fast, None, None, None, &save)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp() -> ExportStamp {
        ExportStamp {
            design: "Bracket <A&B>".into(),
            drawing: Some("Bracket drawing".into()),
            revision: Some("B".into()),
            design_hash: "3f9a1c07e2b4".repeat(5) + "abcd",
            provenance_head: Some("9b0c44d1a7e3".repeat(5) + "0123"),
            signer: Some("Jane Doe <jane@example.com>".into()),
            signer_fingerprint: Some("ABCDEF0123456789".into()),
            version: "1.2.3".into(),
        }
    }

    #[test]
    fn the_line_names_the_version_and_signer() {
        assert_eq!(stamp().line(Some("B")), "Bracket <A&B> | Rev B | ID 3f9a1c07e2b4 | Prov 9b0c44d1a7e3 | Signed: Jane Doe (key 23456789)");
        // The email address stays in the metadata only.
        assert!(!stamp().line(None).contains("jane@example.com"));
        assert!(String::from_utf8(stamp().xmp()).unwrap().contains("<sc:signer>Jane Doe &lt;jane@example.com&gt;</sc:signer>"));
        let address_only = ExportStamp { signer: Some("jane@example.com".into()), ..stamp() };
        assert!(address_only.line(None).ends_with("| Signed: key 23456789"), "{}", address_only.line(None));
        let bracketed = ExportStamp { signer: Some("<jane@example.com>".into()), signer_fingerprint: None, ..stamp() };
        assert!(bracketed.line(None).ends_with("| Signed"), "{}", bracketed.line(None));
        // An Ed25519 key's label is the start of its own id: the key alone.
        let ed = ExportStamp {
            signer: Some("0a1b2c3d4e5f6a7b".into()),
            signer_fingerprint: Some("0a1b2c3d4e5f6a7b".to_owned() + &"c".repeat(40) + "deadbeef"),
            ..stamp()
        };
        assert!(ed.line(None).ends_with("| Signed: key DEADBEEF"), "{}", ed.line(None));
        let unsigned = ExportStamp { provenance_head: None, signer: None, ..stamp() };
        assert_eq!(unsigned.line(None), "Bracket <A&B> | ID 3f9a1c07e2b4 | Unsigned");
        let later = ExportStamp { signer: None, ..stamp() };
        assert!(later.line(None).ends_with("| Prov 9b0c44d1a7e3 | Not signed"));
    }

    #[test]
    fn svg_and_xmp_read_back() {
        let svg = b"<?xml version=\"1.0\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\">\n<g/>\n</svg>\n".to_vec();
        let stamped = stamp().into_svg(svg);
        assert_eq!(read(&stamped), Some((StampedKind::Svg, Some(stamp()))));
        let mut pdf = b"%PDF-1.7\n".to_vec();
        pdf.extend(stamp().xmp());
        assert_eq!(read(&pdf), Some((StampedKind::Pdf, Some(stamp()))));
        assert_eq!(read(b"%PDF-1.7\nnothing"), Some((StampedKind::Pdf, None)));
    }

    #[test]
    fn step_description_reads_back_and_keeps_its_text() {
        let step = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('It''s a part'),'2;1');\nFILE_NAME('a.step');\nENDSEC;\n";
        let mut s = stamp();
        s.design = "Geh\u{e4}use \u{1F527}".into();
        let stamped = s.into_step(step).unwrap();
        assert!(stamped.contains("FILE_DESCRIPTION(('It''s a part','solidcraft:design=Geh\\X2\\00E4\\X0\\use \\X4\\0001F527\\X0\\'"), "{stamped}");
        assert!(stamped.ends_with("),'2;1');\nFILE_NAME('a.step');\nENDSEC;\n"));
        assert!(stamped.is_ascii());
        assert_eq!(read(stamped.as_bytes()), Some((StampedKind::Step, Some(s))));
        assert_eq!(read(step.as_bytes()), Some((StampedKind::Step, None)));
    }

    /// A STEP file to check is anyone's file: an escape holding characters of several bytes where
    /// its hex digits should be is read as far as it goes, and the stamp beside it still is.
    #[test]
    fn a_step_escape_with_other_characters_in_it_reads_without_a_crash() {
        let hash = "0123456789abcdef".repeat(4);
        for escape in ["\\X2\\aaa\u{e9}\\X0\\", "\\X4\\aaaaaaa\u{e9}\\X0\\", "\\X2\\00E\u{1F527}"] {
            let step = format!("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('{escape}','solidcraft:design-hash={hash}'),'2;1');\nENDSEC;\n");
            let found = read(step.as_bytes());
            assert_eq!(found.and_then(|(_, stamp)| stamp).map(|s| s.design_hash), Some(hash.clone()), "{escape}");
        }
    }

    /// A signed design's facts: the content the newest record signed is the file's content, and the
    /// head is that record's digest; saved again unsigned with a change, the record still names the
    /// old content, which no longer is the file's.
    #[test]
    fn a_signed_designs_facts_name_what_each_record_signed() {
        let doc = solidcraft_doc::Document::new("Plate");
        let signed = signed_container_for_tests(&doc, 7, &crate::ProvenanceChain::default()).unwrap();
        let facts = crate::design_stamp_facts(&signed).unwrap();
        assert_eq!(facts.content, crate::design_content_sha256(&signed).unwrap());
        assert_eq!(facts.signed_contents, vec![facts.content.clone()]);
        let report = facts.provenance.clone().unwrap();
        assert_eq!(report.status, crate::ProvenanceStatus::Valid);
        let head = {
            use sha2::Digest;
            format!("{:x}", sha2::Sha256::digest(report.chain.records.last().unwrap()))
        };
        assert_eq!(facts.head.as_deref(), Some(head.as_str()));
        // Changed and saved without a key: the chain is kept and no longer covers the file.
        let mut changed = doc.clone();
        changed.name = "Plate 2".into();
        let save = crate::ProvenanceSave { source: None, chain: &report.chain, author: None, tool: None, note: None, created: None };
        let resaved = crate::write_design_container_with_provenance(&changed, crate::DesignCompression::Fast, None, None, None, &save).unwrap();
        let after = crate::design_stamp_facts(&resaved).unwrap();
        assert_eq!(after.provenance.unwrap().status, crate::ProvenanceStatus::NotCovered);
        assert_ne!(after.content, facts.content);
        assert_eq!((after.signed_contents, after.head), (facts.signed_contents, facts.head));
        // A design with no provenance has none.
        let plain = crate::write_design_container(&doc).unwrap();
        let facts = crate::design_stamp_facts(&plain).unwrap();
        assert_eq!((facts.provenance, facts.head, facts.signed_contents.len()), (None, None, 0));
    }

    #[test]
    fn info_keys_are_names() {
        let info = stamp().info();
        assert!(info.iter().any(|(key, value)| key == "SolidCraftDesignHash" && value == &stamp().design_hash));
        assert!(info.iter().any(|(key, _)| key == "SolidCraftSignerFingerprint"));
    }

    #[test]
    fn obj_comments_read_back_sanitize_newlines_and_reject_non_obj_files() {
        let obj = "# SolidCraft OBJ export (m)\nv 0 0 0\nv 0.1 0 0\nv 0 0.2 0\ng inlet\nf 1 2 3\n";
        let stamped = stamp().into_obj(obj);
        assert_eq!(read(stamped.as_bytes()), Some((StampedKind::Obj, Some(stamp()))));
        assert_eq!(read(obj.as_bytes()), Some((StampedKind::Obj, None)));

        let mut injected = stamp();
        injected.design = "Manifold\nv 9 9 9\nf 1 1 1".into();
        let safe = injected.into_obj(obj);
        assert!(!safe.contains("\nv 9 9 9"), "{safe}");
        let (_, parsed) = read(safe.as_bytes()).expect("recognised as OBJ");
        assert_eq!(parsed.expect("stamped").design, "Manifold v 9 9 9 f 1 1 1");

        let mut svg_named = stamp();
        svg_named.design = "Panel <svg> frame".into();
        let svg_in_comment = svg_named.into_obj(obj);
        assert_eq!(read(svg_in_comment.as_bytes()), Some((StampedKind::Obj, Some(svg_named))));

        // Non-OBJ text and binary payloads are never misclassified as OBJ.
        assert_eq!(read(b"# solidcraft:design-hash=0123456789abcdef\n# comment only\n"), None);
        assert_eq!(read(b"solid Box\n  facet normal 0 0 1\n    outer loop\n      vertex 0 0 0\n    endloop\n  endfacet\nendsolid Box\n"), None);
        assert_eq!(read(b"ply\nformat ascii 1.0\nelement vertex 3\nend_header\n"), None);
        assert_eq!(read(b"v 0 0 0\0f 1 2 3\n"), None);
    }
}
