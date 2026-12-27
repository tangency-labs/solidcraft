//! Byte-level normalization of volatile header fields in STEP (ISO 10303-21)
//! text, used to key the import caches.
//!
//! Every import cache in SolidCraft (the kernel's converted-import store and
//! the design-level import cache) keys on the file's bytes. A STEP file
//! rewritten by the same generator with unchanged geometry differs from run to
//! run only in the header — every writer stamps the wall-clock time into
//! `FILE_NAME` — so without normalization every rebuild is a full cold
//! re-import even though nothing the import produces has changed.
//!
//! [`normalize_header_timestamps`] replaces every ISO-8601 date or date-time
//! found inside a single-quoted string of the header section (the region
//! between `HEADER;` and the matching `ENDSEC;`) with a fixed sentinel. The
//! DATA section and the rest of the file are byte-for-byte untouched. The
//! result is only ever used for cache keys: the parser still sees the
//! original bytes, so the geometry import is unaffected. Imports that could
//! differ still get different keys; imports that cannot differ now collide on
//! one entry.
//!
//! Only files that carry the `ISO-10303-21;` magic are normalized at all;
//! anything else (JSON linked designs, random bytes, …) is returned
//! unchanged. Comments are skipped when locating the header boundaries;
//! date-like text inside a comment is left as written. Anything unreadable is
//! passed through unchanged — a cache key may fall back to the raw bytes, but
//! must never be wrong about them.

use std::borrow::Cow;

/// The bytes written in place of a header timestamp. Not a real date.
const PINNED_TIMESTAMP: &[u8] = b"1980-01-01T00:00:00";

/// Replace every ISO-8601 date or date-time inside a single-quoted string of
/// the STEP header with [`PINNED_TIMESTAMP`].
///
/// Returns the input borrowed when the file is not STEP, has no readable
/// header, or contains no timestamp to pin.
pub fn normalize_header_timestamps(bytes: &[u8]) -> Cow<'_, [u8]> {
    let Some(header_end) = header_end(bytes) else {
        return Cow::Borrowed(bytes);
    };
    let header = &bytes[..header_end];

    let mut out: Option<Vec<u8>> = None;
    let mut segment_start = 0usize;
    let mut i = 0usize;
    while i < header.len() {
        match header[i] {
            b'/' if header.get(i + 1) == Some(&b'*') => {
                i = skip_comment(header, i).unwrap_or(header.len());
                continue;
            }
            b'\'' => {}
            _ => {
                i += 1;
                continue;
            }
        }
        // One single-quoted string; a doubled quote inside is an escaped quote.
        let Some((content_start, close_quote, _)) = scan_quoted(header, i) else {
            return Cow::Borrowed(bytes);
        };
        let content = &header[content_start..close_quote];
        if is_iso_datetime(content) && content != PINNED_TIMESTAMP {
            let out = out.get_or_insert_with(|| Vec::with_capacity(bytes.len()));
            out.extend_from_slice(&bytes[segment_start..content_start]);
            out.extend_from_slice(PINNED_TIMESTAMP);
            segment_start = close_quote;
        }
        i = close_quote + 1;
    }

    match out {
        None => Cow::Borrowed(bytes),
        Some(mut out) => {
            out.extend_from_slice(&bytes[segment_start..]);
            Cow::Owned(out)
        }
    }
}

/// End offset (just past the header's terminating `ENDSEC…;`), or `None` when
/// the bytes are not a readable STEP file.
fn header_end(bytes: &[u8]) -> Option<usize> {
    if !has_step_magic(bytes) {
        return None;
    }
    let mut i = 0;
    let mut header_seen = false;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = skip_comment(bytes, i)?;
                continue;
            }
            b'\'' => {
                i = skip_string(bytes, i)?;
                continue;
            }
            _ => {}
        }
        if !header_seen {
            if let Some(end) = section_keyword_end(bytes, i, b"HEADER") {
                header_seen = true;
                i = end;
                continue;
            }
        } else if let Some(end) = section_keyword_end(bytes, i, b"ENDSEC") {
            return Some(end);
        }
        i += 1;
    }
    None
}

/// Whether the file starts with the ISO 10303-21 magic line (optional BOM and
/// whitespace allowed).
fn has_step_magic(bytes: &[u8]) -> bool {
    let mut i = 0;
    if bytes.starts_with(b"\xEF\xBB\xBF") {
        i = 3;
    }
    while matches!(bytes.get(i), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        i += 1;
    }
    let magic = b"ISO-10303-21";
    if bytes.len() < i + magic.len() || !bytes[i..i + magic.len()].eq_ignore_ascii_case(magic) {
        return false;
    }
    i += magic.len();
    while matches!(bytes.get(i), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        i += 1;
    }
    bytes.get(i) == Some(&b';')
}

/// If `bytes[i..]` begins with the section keyword `kw` (case-insensitive),
/// followed by optional whitespace and comments and then `;`, return the
/// offset just past the `;`. The keyword must not be part of a longer
/// identifier (`MYENDSEC;` does not match).
fn section_keyword_end(bytes: &[u8], i: usize, kw: &[u8]) -> Option<usize> {
    if i > 0 && is_ident_continue(bytes[i - 1]) {
        return None;
    }
    if bytes.len() < i + kw.len() || !bytes[i..i + kw.len()].eq_ignore_ascii_case(kw) {
        return None;
    }
    let mut j = i + kw.len();
    loop {
        match bytes.get(j)? {
            b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c => j += 1,
            b'/' if bytes.get(j + 1) == Some(&b'*') => j = skip_comment(bytes, j)?,
            b';' => return Some(j + 1),
            _ => return None,
        }
    }
}

/// Scan a single-quoted string starting at `start` (the opening quote). Returns
/// `(content_start, content_end, next)`, where `next` is just past the closing quote.
fn scan_quoted(bytes: &[u8], start: usize) -> Option<(usize, usize, usize)> {
    let mut j = start + 1;
    loop {
        match bytes.get(j)? {
            b'\'' => {
                if bytes.get(j + 1) == Some(&b'\'') {
                    j += 2;
                } else {
                    return Some((start + 1, j, j + 1));
                }
            }
            _ => j += 1,
        }
    }
}

/// Index just past `start`, skipping whitespace and whole comments.
fn skip_ws_comments(bytes: &[u8], mut i: usize) -> usize {
    loop {
        match bytes.get(i) {
            Some(b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c) => i += 1,
            Some(b'/') if bytes.get(i + 1) == Some(&b'*') => match skip_comment(bytes, i) {
                Some(next) => i = next,
                None => return i,
            },
            _ => return i,
        }
    }
}

/// Whether STEP text can hold a `..._MEASURE_WITH_UNIT` as a record of a complex instance
/// (`#6=(LENGTH_MEASURE_WITH_UNIT()MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#5));`), the form of a
/// unit's conversion factor that imports read by its first record before #33773. Never misses one;
/// one inside a string or beside a comment can count too. Text without any reads the same either way.
pub fn complex_measures(text: &str) -> bool {
    text.match_indices("MEASURE_WITH_UNIT").any(|(at, _)| {
        let before = text.get(..at).unwrap_or_default();
        let before = before.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
        !before.trim_end().ends_with('=')
    })
}

/// How far past a unit's name [`short_units`] looks for its attributes: no file it can be given
/// makes it read the same bytes more than this many times.
const UNIT_WINDOW: usize = 1024;

/// The attributes, as written, of each unit STEP text can hold as a simple instance
/// (`#5=SI_UNIT(*,.CENTI.,.METRE.);`), and whether it is an `SI_UNIT` rather than a
/// `CONVERSION_BASED_UNIT`. Such a unit lists its dimensions before the attributes a record of a
/// complex instance has. Reads a name as the exchange's parser does: in either case, by its ISO
/// short name too, comments and line ends before its bracket. Never misses one; one that cannot be
/// told apart within the next [`UNIT_WINDOW`] bytes (then without its attributes), or is inside a
/// string, counts too.
fn short_units(text: &str) -> impl Iterator<Item = (bool, &str)> {
    let bytes = text.as_bytes();
    let in_name = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-');
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < bytes.len() {
            if !in_name(&bytes[at]) {
                at += 1;
                continue;
            }
            let end = bytes[at..].iter().position(|b| !in_name(b)).map_or(bytes.len(), |n| at + n);
            let name = &bytes[at..end];
            at = end;
            let is = |names: [&str; 2]| names.iter().any(|n| name.eq_ignore_ascii_case(n.as_bytes()));
            let si = is(["SI_UNIT", "SUNT"]);
            if !si && !is(["CONVERSION_BASED_UNIT", "CNBSUN"]) {
                continue;
            }
            let next = &bytes[end..bytes.len().min(end + UNIT_WINDOW)];
            let open = skip_ws_comments(next, 0);
            let cut = open + 1 >= next.len() || next[open..].starts_with(b"/*");
            if !cut && next[open] != b'(' {
                continue;
            }
            let Some(close) = next[open..].iter().position(|b| *b == b')').filter(|_| !cut) else {
                return Some((si, ""));
            };
            let attributes = &text[end + open + 1..end + open + close];
            let long = if si {
                attributes.split(',').count() == 2 && !attributes.contains(['(', '\'', '/'])
            } else {
                // A name, then the factor.
                let name = skip_ws_comments(next, open + 1);
                let factor = scan_quoted(next, name).filter(|_| next.get(name) == Some(&b'\'')).map(|(.., after)| skip_ws_comments(next, after));
                factor.is_some_and(|comma| next.get(comma) == Some(&b',') && next.get(skip_ws_comments(next, comma + 1)) == Some(&b'#'))
            };
            if !long {
                return Some((si, attributes));
            }
        }
        None
    })
}

/// Whether STEP text can hold a unit as a simple instance, which imports gave no size before
/// #42451. Text without any reads the same either way.
pub fn short_form_units(text: &str) -> bool {
    short_units(text).next().is_some()
}

/// Whether a unit STEP text holds as a simple instance ([`short_form_units`]) can have another size
/// than the 1 imports took it for before #42451: not a millimetre, a radian or a unit of neither
/// length nor angle.
pub fn short_form_sizes(text: &str) -> bool {
    short_units(text).any(|(si, attributes)| {
        let mut last = attributes.rsplit(',').map(str::trim);
        let (base, prefix) = (last.next().unwrap_or_default(), last.next().unwrap_or_default());
        let is = |value: &str, name: &str| value.eq_ignore_ascii_case(name);
        let as_one = if is(base, ".METRE.") {
            is(prefix, ".MILLI.")
        } else if is(base, ".RADIAN.") {
            prefix == "$"
        } else {
            base.len() > 2 && base.starts_with('.') && base.ends_with('.')
        };
        !(si && as_one)
    })
}

/// The FILE_NAME `time_stamp` string of a STEP file, if it has one. Doubled quotes are
/// unescaped. Reads only the header; anything it cannot parse answers `None`.
///
/// Cache hits use this to report the time stamp of the file being read, rather than the one
/// the cached import happened to be built from.
pub fn file_name_timestamp(bytes: &[u8]) -> Option<String> {
    let header = &bytes[..header_end(bytes)?];
    let mut i = 0;
    while i < header.len() {
        match header[i] {
            b'/' if header.get(i + 1) == Some(&b'*') => {
                i = skip_comment(header, i)?;
                continue;
            }
            b'\'' => {
                i = scan_quoted(header, i)?.2;
                continue;
            }
            _ => {}
        }
        if header.len() >= i + b"FILE_NAME".len()
            && header[i..i + b"FILE_NAME".len()].eq_ignore_ascii_case(b"FILE_NAME")
            && (i == 0 || !is_ident_continue(header[i - 1]))
        {
            let mut j = skip_ws_comments(header, i + b"FILE_NAME".len());
            if header.get(j) != Some(&b'(') {
                return None;
            }
            j = skip_ws_comments(header, j + 1);
            // First argument (the file name); skip it.
            let (_, _, after_name) = scan_quoted(header, j)?;
            j = skip_ws_comments(header, after_name);
            if header.get(j) != Some(&b',') {
                return None;
            }
            j = skip_ws_comments(header, j + 1);
            let (content_start, content_end, _) = scan_quoted(header, j)?;
            let mut out = Vec::with_capacity(content_end - content_start);
            let mut k = content_start;
            while k < content_end {
                if header[k] == b'\'' && header.get(k + 1) == Some(&b'\'') {
                    out.push(b'\'');
                    k += 2;
                } else {
                    out.push(header[k]);
                    k += 1;
                }
            }
            return String::from_utf8(out).ok();
        }
        i += 1;
    }
    None
}

/// Index just past a `/* ... */` comment starting at `start`.
fn skip_comment(bytes: &[u8], start: usize) -> Option<usize> {
    let mut j = start + 2;
    while j + 1 < bytes.len() {
        if bytes[j] == b'*' && bytes[j + 1] == b'/' {
            return Some(j + 2);
        }
        j += 1;
    }
    None
}

/// Index just past a single-quoted string starting at `start` (the opening
/// quote). A doubled quote inside the string is an escaped quote.
fn skip_string(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 1;
    loop {
        match bytes.get(i)? {
            b'\'' => {
                if bytes.get(i + 1) == Some(&b'\'') {
                    i += 2;
                } else {
                    return Some(i + 1);
                }
            }
            _ => i += 1,
        }
    }
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Whether `bytes` is an ISO-8601 date or date-time as STEP writers emit it:
/// `YYYY-MM-DD[Thh:mm[:ss[.fff]][Z|+hh:mm|+hhmm|+hh]]`. Checks the shape only,
/// not the calendar (month 13 matches; header dates are volatile either way).
fn is_iso_datetime(bytes: &[u8]) -> bool {
    fn digits(bytes: &[u8], i: usize, n: usize) -> Option<usize> {
        bytes.get(i..i + n).filter(|s| s.iter().all(u8::is_ascii_digit)).map(|_| i + n)
    }
    let Some(mut i) = digits(bytes, 0, 4) else { return false };
    if bytes.get(i) != Some(&b'-') {
        return false;
    }
    let Some(i2) = digits(bytes, i + 1, 2) else { return false };
    if bytes.get(i2) != Some(&b'-') {
        return false;
    }
    let Some(i3) = digits(bytes, i2 + 1, 2) else { return false };
    i = i3;
    if i == bytes.len() {
        return true; // date only
    }
    if !matches!(bytes[i], b'T' | b't' | b' ') {
        return false;
    }
    let Some(i4) = digits(bytes, i + 1, 2) else { return false };
    if bytes.get(i4) != Some(&b':') {
        return false;
    }
    let Some(mut i) = digits(bytes, i4 + 1, 2) else { return false };
    if bytes.get(i) == Some(&b':') {
        let Some(i5) = digits(bytes, i + 1, 2) else { return false };
        i = i5;
        if bytes.get(i) == Some(&b'.') {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j == i + 1 {
                return false;
            }
            i = j;
        }
    }
    // Optional zone: Z, or ±hh:mm / ±hhmm / ±hh.
    match bytes.get(i) {
        None => true,
        Some(b'Z') | Some(b'z') => i + 1 == bytes.len(),
        Some(b'+') | Some(b'-') => {
            let rest = &bytes[i + 1..];
            match rest.len() {
                2 | 4 => digits(rest, 0, rest.len()).is_some(),
                5 if rest[2] == b':' => digits(rest, 0, 2).is_some() && digits(rest, 3, 2).is_some(),
                _ => false,
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREFIX: &[u8] = b"ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('demo'),'2;1');\nFILE_NAME('part.step','";
    const SUFFIX: &[u8] = b"',('author'),('org'),'pre','sys','none');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n#1=CARTESIAN_POINT('P',(0.,0.,0.));\nENDSEC;\nEND-ISO-10303-21;\n";

    fn file_with_timestamp(ts: &str) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(PREFIX);
        v.extend_from_slice(ts.as_bytes());
        v.extend_from_slice(SUFFIX);
        v
    }

    #[test]
    fn pins_file_name_timestamp() {
        let one = file_with_timestamp("2026-12-06T14:12:52");
        let two = file_with_timestamp("1999-01-02T03:04:05");
        let a = normalize_header_timestamps(&one);
        let b = normalize_header_timestamps(&two);
        assert_eq!(a, b);
        assert!(a.windows(PINNED_TIMESTAMP.len()).any(|w| w == PINNED_TIMESTAMP));
    }

    #[test]
    fn leaves_geometry_bytes_untouched() {
        let input = file_with_timestamp("2026-12-06T14:12:52");
        let out = normalize_header_timestamps(&input);
        let data = b"DATA;\n#1=CARTESIAN_POINT('P',(0.,0.,0.));\nENDSEC;\nEND-ISO-10303-21;\n";
        assert!(out.windows(data.len()).any(|w| w == data));
    }

    #[test]
    fn data_section_datetimes_are_not_pinned() {
        let mut input = PREFIX.to_vec();
        input.extend_from_slice(b"2026-12-06T14:12:52");
        input.extend_from_slice(
            b"',('author'),('org'),'pre','sys','none');\nENDSEC;\nDATA;\n#1=PRODUCT('2026-12-06T14:12:52','x');\nENDSEC;\nEND-ISO-10303-21;\n",
        );
        let out = normalize_header_timestamps(&input);
        // The DATA section keeps its bytes; the FILE_NAME copy is pinned.
        assert!(out.windows(19).any(|w| w == b"2026-12-06T14:12:52"));
        assert_eq!(out.windows(PINNED_TIMESTAMP.len()).filter(|w| *w == PINNED_TIMESTAMP).count(), 1);
    }

    #[test]
    fn pins_every_header_datetime() {
        let input = b"ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('2024-03-04T00:00:00Z'),'2;1');\nFILE_NAME('p.step','2026-12-06T14:12:52',('a'),('o'),'p','s','n');\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";
        let out = normalize_header_timestamps(input);
        assert_eq!(out.windows(PINNED_TIMESTAMP.len()).filter(|w| *w == PINNED_TIMESTAMP).count(), 2);
    }

    #[test]
    fn multiline_file_name_is_pinned() {
        let input = b"ISO-10303-21;\nHEADER;\nFILE_NAME(\n  'part.step',\n  '2026-12-06T14:12:52',\n  ('a'),\n  ('o'),\n  'p',\n  's',\n  'n'\n);\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";
        let out = normalize_header_timestamps(input);
        assert!(out.windows(PINNED_TIMESTAMP.len()).any(|w| w == PINNED_TIMESTAMP));
        assert!(out.windows(b"'part.step'".len()).any(|w| w == b"'part.step'"));
    }

    #[test]
    fn escaped_quote_before_the_date_keeps_scanning() {
        let input = b"ISO-10303-21;\nHEADER;\nFILE_NAME('it''s','2026-12-06T14:12:52',('a'),('o'),'p','s','n');\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";
        let out = normalize_header_timestamps(input);
        assert!(out.windows(PINNED_TIMESTAMP.len()).any(|w| w == PINNED_TIMESTAMP));
        assert!(out.windows(b"'it''s'".len()).any(|w| w == b"'it''s'"));
    }

    #[test]
    fn already_pinned_input_is_returned_borrowed() {
        let input =
            b"ISO-10303-21;\nHEADER;\nFILE_NAME('p','1980-01-01T00:00:00',('a'),('o'),'p','s','n');\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";
        let out = normalize_header_timestamps(input);
        assert!(matches!(out, Cow::Borrowed(_)));
    }

    #[test]
    fn non_step_bytes_are_returned_untouched() {
        let input = b"\x00\x01garbage\xff";
        let out = normalize_header_timestamps(input);
        assert!(matches!(out, Cow::Borrowed(_)));
        assert_eq!(&*out, input);
    }

    #[test]
    fn iso_datetime_accepts_common_forms() {
        for ok in [
            &b"2026-12-06T14:12:52"[..],
            b"2026-12-06T14:12:52.123",
            b"2026-12-06T14:12:52Z",
            b"2026-12-06T14:12:52+02:00",
            b"2026-12-06 14:12:52",
            b"2026-12-06T14:12",
            b"2026-12-06",
        ] {
            assert!(is_iso_datetime(ok), "{}", String::from_utf8_lossy(ok));
        }
        for bad in [&b""[..], b"not-a-date", b"2026-12-06T", b"2026-12-06T14:12:52Zjunk"] {
            assert!(!is_iso_datetime(bad), "{}", String::from_utf8_lossy(bad));
        }
    }

    // --- Regression tests for review findings on PR #27485 ---

    #[test]
    fn spaced_endsec_keeps_data_out_of_the_normalization() {
        let input = b"ISO-10303-21;\nHEADER;\nFILE_NAME('p.step','2026-12-06T14:12:52',('a'),('o'),'p','s','n');\nENDSEC ;\nDATA;\n#1=PRODUCT('2026-01-02','x');\nENDSEC;\nEND-ISO-10303-21;\n";
        let out = normalize_header_timestamps(input);
        let text = String::from_utf8(out.into_owned()).unwrap();
        // Header pinned…
        assert!(text.contains("FILE_NAME('p.step','1980-01-01T00:00:00'"));
        // …but the DATA date is untouched.
        assert!(text.contains("#1=PRODUCT('2026-01-02','x')"), "{text}");
    }

    #[test]
    fn endsec_inside_a_header_string_does_not_end_the_header() {
        let input = b"ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('ENDSEC; marker','2024-03-04T00:00:00Z'),'2;1');\nFILE_NAME('p.step','2026-12-06T14:12:52',('a'),('o'),'p','s','n');\nENDSEC;\nDATA;\n#1=PRODUCT('2026-01-02','x');\nENDSEC;\nEND-ISO-10303-21;\n";
        let out = normalize_header_timestamps(input);
        let text = String::from_utf8(out.into_owned()).unwrap();
        // The header string carrying a pure datetime is pinned…
        assert!(text.contains("'1980-01-01T00:00:00'"), "{text}");
        // …the string that merely mentions ENDSEC; is untouched…
        assert!(text.contains("'ENDSEC; marker'"), "{text}");
        // …and the DATA date is not.
        assert!(text.contains("#1=PRODUCT('2026-01-02','x')"), "{text}");
    }

    #[test]
    fn comment_before_endsec_does_not_end_the_header() {
        let input = b"ISO-10303-21;\nHEADER;\n/* ENDSEC; */ FILE_NAME('p.step','2026-12-06T14:12:52',('a'),('o'),'p','s','n');\n/* trailing */ ENDSEC;\nDATA;\n#1=PRODUCT('2026-01-02','x');\nENDSEC;\nEND-ISO-10303-21;\n";
        let out = normalize_header_timestamps(input);
        let text = String::from_utf8(out.into_owned()).unwrap();
        assert!(text.contains("FILE_NAME('p.step','1980-01-01T00:00:00'"));
        assert!(text.contains("#1=PRODUCT('2026-01-02','x')"), "{text}");
    }

    #[test]
    fn keyword_must_not_be_part_of_a_longer_word() {
        // MYENDSEC is not ENDSEC: the string below must survive untouched and
        // the real ENDSEC (after it) still bounds the header.
        let input = b"ISO-10303-21;\nHEADER;\nFILE_NAME('MYENDSEC; ','2026-12-06T14:12:52',('a'),('o'),'p','s','n');\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";
        let out = normalize_header_timestamps(input);
        let text = String::from_utf8(out.into_owned()).unwrap();
        assert!(text.contains("MYENDSEC; '"), "{text}");
        assert!(text.contains("'2026-12-06T14:12:52'") || text.contains("'1980-01-01T00:00:00'"));
    }

    #[test]
    fn json_like_bytes_are_returned_untouched() {
        let input = br#"{"name": "HEADER; '2026-01-02T00:00:00' ENDSEC;", "rev": 2}"#;
        let out = normalize_header_timestamps(input);
        assert!(matches!(out, Cow::Borrowed(_)));
        assert_eq!(out.as_ref(), input);
    }

    #[test]
    fn lowercase_keywords_are_normalized() {
        let input = b"iso-10303-21;\nheader;\nFILE_NAME('p.step','2026-12-06T14:12:52',('a'),('o'),'p','s','n');\nendsec ;\nDATA;\n#1=PRODUCT('2026-01-02','x');\nENDSEC;\nEND-ISO-10303-21;\n";
        let out = normalize_header_timestamps(input);
        let text = String::from_utf8(out.into_owned()).unwrap();
        assert!(text.contains("'1980-01-01T00:00:00'"), "{text}");
        assert!(text.contains("#1=PRODUCT('2026-01-02','x')"), "{text}");
    }

    #[test]
    fn crlf_line_endings_are_supported() {
        let input = b"ISO-10303-21;\r\nHEADER;\r\nFILE_NAME('p.step','2026-12-06T14:12:52',('a'),('o'),'p','s','n');\r\nENDSEC ;\r\nDATA;\r\n#1=PRODUCT('2026-01-02','x');\r\nENDSEC;\r\nEND-ISO-10303-21;\r\n";
        let out = normalize_header_timestamps(input);
        let text = String::from_utf8(out.into_owned()).unwrap();
        assert!(text.contains("'1980-01-01T00:00:00'"), "{text}");
        assert!(text.contains("#1=PRODUCT('2026-01-02','x')"), "{text}");
    }
}

#[cfg(test)]
mod file_name_timestamp_tests {
    use super::*;

    const PREFIX: &[u8] = b"ISO-10303-21;\nHEADER;\nFILE_NAME('part.step','";
    const SUFFIX: &[u8] = b"',('a'),('o'),'p','s','n');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";

    fn file_with(ts: &str) -> Vec<u8> {
        [PREFIX, ts.as_bytes(), SUFFIX].concat()
    }

    #[test]
    fn reads_the_timestamp() {
        assert_eq!(file_name_timestamp(&file_with("2026-12-06T14:12:52")), Some("2026-12-06T14:12:52".into()));
    }

    #[test]
    fn empty_timestamp_is_empty_string() {
        assert_eq!(file_name_timestamp(&file_with("")), Some(String::new()));
    }

    #[test]
    fn timestamp_may_be_on_a_later_line() {
        let input = b"ISO-10303-21;\nHEADER;\nFILE_NAME(\n  'part.step',\n  '2026-12-06T14:12:52',\n  ('a'),\n  ('o'),\n  'p',\n  's',\n  'n'\n);\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";
        assert_eq!(file_name_timestamp(input).as_deref(), Some("2026-12-06T14:12:52"));
    }

    #[test]
    fn escaped_quotes_in_the_name_do_not_confuse_the_scan() {
        let input = b"ISO-10303-21;\nHEADER;\nFILE_NAME('it''s a part','2026-12-06T14:12:52',('a'),('o'),'p','s','n');\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";
        assert_eq!(file_name_timestamp(input).as_deref(), Some("2026-12-06T14:12:52"));
    }

    #[test]
    fn crlf_line_endings() {
        let input = b"ISO-10303-21;\r\nHEADER;\r\nFILE_NAME('p.step','2026-12-06T14:12:52',('a'),('o'),'p','s','n');\r\nENDSEC;\r\nDATA;\r\nENDSEC;\r\nEND-ISO-10303-21;\r\n";
        assert_eq!(file_name_timestamp(input).as_deref(), Some("2026-12-06T14:12:52"));
    }

    #[test]
    fn no_file_name_or_not_step() {
        assert_eq!(file_name_timestamp(b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n"), None);
        assert_eq!(file_name_timestamp(br#"{"name": "HEADER; '2026-01-02T00:00:00' ENDSEC;"}"#), None);
        assert_eq!(file_name_timestamp(b"not a step file"), None);
    }

    #[test]
    fn date_in_data_is_not_read() {
        let input = b"ISO-10303-21;\nHEADER;\nFILE_NAME('p.step','',('a'),('o'),'p','s','n');\nENDSEC;\nDATA;\n#1=PRODUCT('2026-01-02T03:04:05','x');\nENDSEC;\nEND-ISO-10303-21;\n";
        assert_eq!(file_name_timestamp(input).as_deref(), Some(""));
    }
}

#[cfg(test)]
mod endsec_comment_tests {
    use super::*;

    #[test]
    fn comment_between_endsec_and_its_semicolon() {
        // Both comment placements are legal before the terminating ';'.
        for terminator in
            ["ENDSEC /* end of header */;\n", "ENDSEC /* end of header */ ;\n", "ENDSEC/* end of header */;\n", "ENDSEC /* end of header */  \n  ;\n"]
        {
            let mut input = Vec::new();
            input.extend_from_slice(b"ISO-10303-21;\nHEADER;\nFILE_NAME('p.step','2026-12-06T14:12:52',('a'),('o'),'p','s','n');\n");
            input.extend_from_slice(terminator.as_bytes());
            input.extend_from_slice(b"DATA;\n#1=PRODUCT('2026-01-02','x');\nENDSEC;\nEND-ISO-10303-21;\n");
            let out = normalize_header_timestamps(&input);
            let text = String::from_utf8(out.into_owned()).unwrap();
            // Header is pinned, the DATA date is untouched.
            assert!(text.contains("FILE_NAME('p.step','1980-01-01T00:00:00'"), "{terminator:?}\n{text}");
            assert!(text.contains("#1=PRODUCT('2026-01-02','x')"), "{terminator:?}\n{text}");
        }
    }

    #[test]
    fn a_measure_in_a_complex_instance_is_found() {
        for simple in ["", "#6=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#5);", "#6 = \n LENGTH_MEASURE_WITH_UNIT ( LENGTH_MEASURE(25.4),#5);"] {
            assert!(!complex_measures(simple), "{simple}");
        }
        for complex in [
            "#6=(LENGTH_MEASURE_WITH_UNIT()MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#5));",
            "#6 = ( LENGTH_MEASURE_WITH_UNIT ( )\n MEASURE_WITH_UNIT ( LENGTH_MEASURE(25.4), #5 ) );",
            "#6=(A()MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#5));",
        ] {
            assert!(complex_measures(complex), "{complex}");
        }
    }

    #[test]
    fn a_unit_written_as_a_simple_instance_is_found() {
        for (text, held, sized) in [
            ("", false, false),
            ("#5=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.CENTI.,.METRE.));", false, false),
            ("#5=(CONVERSION_BASED_UNIT('INCH',#6)LENGTH_UNIT()NAMED_UNIT(*));", false, false),
            ("#5 = ( LENGTH_UNIT ( )\n SI_UNIT ( .CENTI., .METRE. ) );", false, false),
            ("#5=SI_UNIT(*,.MILLI.,.METRE.);#6=SI_UNIT(*,$,.RADIAN.);#7=SI_UNIT(*, $, .STERADIAN.);", true, false),
            ("#5=SI_UNIT(*,.CENTI.,.METRE.);", true, true),
            ("#5 = /* cm */ SI_UNIT ( * ,\n .CENTI. , .METRE. ) ;", true, true),
            ("#5=SI_UNIT(*,$,.METRE.);", true, true),
            ("#5=SI_UNIT(*,.MILLI.,.RADIAN.);", true, true),
            ("#5=CONVERSION_BASED_UNIT(#7,'INCH',#6);", true, true),
            ("#5=si_unit(*,.centi.,.metre.);", true, true),
            ("#5=si_unit(*,.milli.,.metre.);", true, false),
            ("#5=SUNT(*,.CENTI.,.METRE.);", true, true),
            ("#5=CNBSUN(#7,'INCH',#6);", true, true),
            ("#5=(SI_UNIT(*,.CENTI.,.METRE.));", true, true),
            ("#5=SI_UNIT/* ( */(*,.CENTI.,.METRE.);", true, true),
            ("#5=SI_UNIT(*,/* ) */.CENTI.,.METRE.);", true, true),
            ("#5=(LNGUNT()NMDUNT(*)SUNT(.CENTI.,.METRE.));", false, false),
            ("#5=(CNBSUN( 'INCH, (US)',#6)LNGUNT()NMDUNT(*));", false, false),
            ("#5=MY_SI_UNIT(*,.CENTI.,.METRE.);", false, false),
            ("#5=(CNBSUN('IT''S (US)' , #6)LNGUNT()NMDUNT(*));", false, false),
            ("#5=SI_UNIT(*,X(1),.METRE.);", true, true),
            ("#5=CONVERSION_BASED_UNIT('x','INCH',#6);", true, true),
            // Attributes too far away to be looked at count as a unit of any size.
            (&format!("#5=SI_UNIT/*{}*/(*,.MILLI.,.METRE.);", "é".repeat(UNIT_WINDOW)), true, true),
            (&format!("#5=SI_UNIT(*,.MILLI.,{}.METRE.);", " ".repeat(UNIT_WINDOW)), true, true),
            (&format!("#5=SI_UNIT{}/**/(*,.MILLI.,.METRE.);", " ".repeat(UNIT_WINDOW - 1)), true, true),
            (&format!("/*{}*/#5=SI_UNIT(*,.MILLI.,.METRE.);", "SUNT/*".repeat(100_000)), true, true),
        ] {
            assert_eq!((short_form_units(text), short_form_sizes(text)), (held, sized), "{text}");
        }
    }
}
