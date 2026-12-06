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
//! found inside a single-quoted string of the header section (everything
//! between `HEADER;` and the first `ENDSEC;`) with a fixed sentinel. The DATA
//! section and the rest of the file are byte-for-byte untouched. The result
//! is only ever used for cache keys: the parser still sees the original
//! bytes, so the geometry import is unaffected. Imports that could differ
//! still get different keys; imports that cannot differ now collide on one
//! entry.
//!
//! Anything unreadable is returned unchanged: a cache key may fall back to
//! the raw bytes, but must never be wrong about them.

use std::borrow::Cow;

/// The bytes written in place of a header timestamp. Not a real date.
const PINNED_TIMESTAMP: &[u8] = b"1980-01-01T00:00:00";

/// Replace every ISO-8601 date or date-time inside a single-quoted string of
/// the STEP header with [`PINNED_TIMESTAMP`].
///
/// Returns the input borrowed when there is no header to normalize, no
/// timestamp to pin, or anything unexpected in the header layout.
pub fn normalize_header_timestamps(bytes: &[u8]) -> Cow<'_, [u8]> {
    let Some(header_end) = header_end(bytes) else {
        return Cow::Borrowed(bytes);
    };
    let header = &bytes[..header_end];

    let mut out: Option<Vec<u8>> = None;
    let mut segment_start = 0usize;
    let mut i = 0usize;
    while i < header.len() {
        if header[i] != b'\'' {
            i += 1;
            continue;
        }
        // One single-quoted string; a doubled quote inside is an escaped quote.
        let content_start = i + 1;
        let mut j = content_start;
        loop {
            match header.get(j) {
                None => return Cow::Borrowed(bytes),
                Some(b'\'') if header.get(j + 1) == Some(&b'\'') => j += 2,
                Some(b'\'') => break,
                Some(_) => j += 1,
            }
        }
        let close_quote = j;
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

/// End offset (just past `ENDSEC;`) of the header section, case-insensitively.
fn header_end(bytes: &[u8]) -> Option<usize> {
    let header = find_ci(bytes, b"HEADER;", 0)?;
    let endsec = find_ci(bytes, b"ENDSEC;", header + b"HEADER;".len())?;
    Some(endsec + b"ENDSEC;".len())
}

/// Case-insensitive byte search for `needle` in `hay` starting at `from`.
fn find_ci(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    let first = needle[0].to_ascii_lowercase();
    let mut i = from;
    while i + needle.len() <= hay.len() {
        if hay[i].to_ascii_lowercase() == first && hay[i..i + needle.len()].eq_ignore_ascii_case(needle) {
            return Some(i);
        }
        i += 1;
    }
    None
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
        // The DATA section copy keeps its bytes; the FILE_NAME copy is pinned.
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
}
