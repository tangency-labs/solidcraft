//! TEXT and MTEXT value decoding: what a person typed, from the value a file holds.
//! Caller supplies raw values and encoded/decoded byte caps. Output is never rescanned.
//! MTEXT's group 3 chunks and group 1 tail are joined before decoding once, because an
//! escape may straddle a chunk boundary. Written by @0xlillith (#5321).
//!
//! MTEXT formatting (font, height, colour, width, tracking, oblique, alignment and paragraph
//! codes, underline/overline/strike toggles, groups in braces, stacked fractions, non-breaking
//! spaces, column breaks) is read as the text it formats. The style itself is not kept.

use crate::{IoError, Result};

fn invalid(reason: impl std::fmt::Display) -> IoError {
    IoError::Invalid(format!("DXF text value: {reason}"))
}

fn push(out: &mut String, ch: char, max_bytes: usize) -> Result<()> {
    let needed = out.len().checked_add(ch.len_utf8()).ok_or_else(|| invalid("decoded size overflow"))?;
    if needed > max_bytes {
        return Err(invalid("decoded byte budget exceeded"));
    }
    out.try_reserve(ch.len_utf8()).map_err(|error| invalid(format!("cannot reserve decoded text: {error}")))?;
    out.push(ch);
    Ok(())
}

fn cif(chars: &mut impl Iterator<Item = char>) -> Result<char> {
    if chars.next() != Some('+') {
        return Err(invalid("malformed CIF Unicode prefix"));
    }
    let mut code = 0_u32;
    for _ in 0..4 {
        let digit = chars.next().and_then(|ch| ch.to_digit(16)).ok_or_else(|| invalid("CIF Unicode escape requires four hexadecimal digits"))?;
        code = code * 16 + digit;
    }
    let ch = char::from_u32(code).ok_or_else(|| invalid("CIF Unicode escape is not a scalar value; surrogate pairs are unsupported"))?;
    if ch.is_control() {
        return Err(invalid("not supported yet: a control character encoded as CIF"));
    }
    Ok(ch)
}

fn percent(chars: &mut impl Iterator<Item = char>, mtext: bool) -> Result<char> {
    match chars.next() {
        Some('%') if !mtext => Ok('%'),
        Some('d') => Ok('°'),
        Some('p') => Ok('±'),
        Some('c' | 'C') => Ok('⌀'),
        _ => Err(invalid("not supported yet: percent formatting code")),
    }
}

fn decode(value: &str, mtext: bool, max_decoded_bytes: usize) -> Result<String> {
    let mut out = String::new();
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        let decoded = match ch {
            // A paragraph is admitted only through MTEXT's explicit escape below.
            c if c.is_control() => return Err(invalid("not supported yet: raw text control character")),
            '\\' => match chars.peek().copied() {
                Some('U') => {
                    chars.next();
                    cif(&mut chars)?
                }
                Some('\\' | '{' | '}') if mtext => chars.next().ok_or_else(|| invalid("incomplete MTEXT escape"))?,
                Some('P' | 'N') if mtext => {
                    chars.next();
                    '\n'
                }
                Some('~') if mtext => {
                    chars.next();
                    '\u{a0}'
                }
                Some('L' | 'l' | 'O' | 'o' | 'K' | 'k') if mtext => {
                    chars.next();
                    continue;
                }
                Some('f' | 'F' | 'H' | 'C' | 'c' | 'Q' | 'W' | 'T' | 'A' | 'p') if mtext => {
                    chars.next();
                    // The code's value runs to its `;`; a raw control character in it is refused
                    // as it is anywhere else in the text.
                    loop {
                        match chars.next() {
                            Some(';') => break,
                            Some(c) if c.is_control() => return Err(invalid("not supported yet: raw text control character")),
                            Some(_) => {}
                            None => return Err(invalid("MTEXT formatting code without its closing `;`")),
                        }
                    }
                    continue;
                }
                Some('S') if mtext => {
                    chars.next();
                    stacked(&mut chars, &mut out, max_decoded_bytes)?;
                    continue;
                }
                _ if mtext => return Err(invalid("not supported yet: MTEXT formatting escape")),
                _ => '\\',
            },
            '%' if chars.peek() == Some(&'%') => {
                chars.next();
                percent(&mut chars, mtext)?
            }
            // A formatting group: its codes end with it, its text stays.
            '{' | '}' if mtext => continue,
            c => c,
        };
        push(&mut out, decoded, max_decoded_bytes)?;
    }
    Ok(out)
}

/// MTEXT's stacked text `\Sup^down;` (also `/` and `#` between): read as `up/down`. Only the
/// first divider divides; a later `^`, `/` or `#` is text. `\;`, `\^`, `\/` and `\#` are the
/// characters themselves.
fn stacked(chars: &mut std::iter::Peekable<impl Iterator<Item = char>>, out: &mut String, max_decoded_bytes: usize) -> Result<()> {
    let mut divided = false;
    while let Some(ch) = chars.next() {
        let decoded = match ch {
            ';' => return Ok(()),
            '^' | '/' | '#' if !divided => {
                divided = true;
                '/'
            }
            '\\' => chars.next().ok_or_else(|| invalid("incomplete MTEXT stacked text"))?,
            c => c,
        };
        if decoded.is_control() {
            return Err(invalid("not supported yet: raw text control character"));
        }
        push(out, decoded, max_decoded_bytes)?;
    }
    Err(invalid("MTEXT stacked text without its closing `;`"))
}

/// MTEXT as the sketch import reads it: decoded like the layered reader does when it can be,
/// else (a malformed or unknown code) `None`, and the caller reads only its paragraph breaks.
pub(super) fn mtext_or_raw(value: &str) -> Option<String> {
    decode(value, true, value.len().saturating_mul(4)).ok()
}

/// TEXT as the sketch import reads it: each `\P` is a line break, and the rest is decoded like the
/// layered reader does, else `None` as for [`mtext_or_raw`].
pub(super) fn text_or_raw(value: &str) -> Option<String> {
    let lines: Option<Vec<_>> = value.split(r"\P").map(|line| decode(line, false, line.len().saturating_mul(4)).ok()).collect();
    Some(lines?.join("\n"))
}

/// TEXT's untrimmed group 1 value.
pub(super) fn decode_text_value(value: &str, max_encoded_bytes: usize, max_decoded_bytes: usize) -> Result<String> {
    if value.len() > max_encoded_bytes {
        return Err(invalid("encoded byte budget exceeded"));
    }
    decode(value, false, max_decoded_bytes)
}

/// MTEXT's group 3 chunks, then its one group 1 tail, in stored order, joined and decoded once.
pub(super) fn decode_mtext_values<'a>(
    values: impl IntoIterator<Item = (i32, &'a str)>,
    max_encoded_bytes: usize,
    max_decoded_bytes: usize,
    max_chunks: usize,
) -> Result<String> {
    let mut joined = String::new();
    let mut tail_seen = false;
    let mut count = 0_usize;
    for (code, value) in values {
        count = count.checked_add(1).ok_or_else(|| invalid("MTEXT chunk count overflow"))?;
        if count > max_chunks {
            return Err(invalid("MTEXT chunk budget exceeded"));
        }
        if tail_seen {
            return Err(invalid("MTEXT text field follows its group 1 tail"));
        }
        match code {
            3 => {}
            1 => tail_seen = true,
            _ => return Err(invalid("MTEXT value combiner accepts groups 1 and 3 only")),
        }
        let needed = joined.len().checked_add(value.len()).ok_or_else(|| invalid("MTEXT encoded size overflow"))?;
        if needed > max_encoded_bytes {
            return Err(invalid("MTEXT encoded byte budget exceeded"));
        }
        joined.try_reserve(value.len()).map_err(|error| invalid(format!("cannot reserve MTEXT text: {error}")))?;
        joined.push_str(value);
    }
    if !tail_seen {
        return Err(invalid("MTEXT is missing its group 1 tail"));
    }
    decode(&joined, true, max_decoded_bytes)
}

#[cfg(test)]
mod tests {
    use super::{decode_mtext_values, decode_text_value};

    #[test]
    fn literals_percent_cif_and_decode_once_retain_text_semantics() {
        assert_eq!(decode_text_value("%%% %%d %%p %%c \\U+FFFF", 4096, 4096).unwrap(), "% ° ± ⌀ \u{ffff}");
        assert_eq!(decode_text_value("  \\U+0025\\U+0025d \\U+005CU+0041 \\P  ", 4096, 4096).unwrap(), "  %%d \\U+0041 \\P  ");
        assert_eq!(decode_text_value("trailing\\", 4096, 4096).unwrap(), "trailing\\");
    }

    #[test]
    fn diameter_codes_keep_letters_and_empty_sets_distinct() {
        let value = r"%%c6 %%C8 Ø ∅ \U+00D8 \U+2205 \U+2300 \U+0025\U+0025c";
        assert_eq!(decode_text_value(value, 4096, 4096).unwrap(), "⌀6 ⌀8 Ø ∅ Ø ∅ ⌀ %%c");
        assert_eq!(decode_mtext_values([(3, "%%"), (1, "c6 %%C8 Ø ∅")], 4096, 4096, 2).unwrap(), "⌀6 ⌀8 Ø ∅");
    }

    #[test]
    fn malformed_styles_surrogates_and_controls_still_refuse() {
        for value in [
            "\\U+", "\\U+XYZ0", "\\U+123", "\\U0041", "\\U+D800", "\\U+DC00", "%%", "%%q", "%%u", "%%123", "a\rb", "a\nb", "a\tb", "\\U+0000",
            "\\U+000A", "\\U+0085",
        ] {
            assert!(decode_text_value(value, 4096, 4096).is_err(), "{value}");
        }
    }

    #[test]
    fn encoded_and_decoded_budgets_are_separate_utf8_byte_bounds() {
        assert_eq!(decode_text_value("\\U+FFFF", 7, 3).unwrap(), "\u{ffff}");
        assert!(decode_text_value("\\U+FFFF", 6, 3).is_err());
        assert!(decode_text_value("\\U+FFFF", 7, 2).is_err());
        assert_eq!(decode_text_value("", 0, 0).unwrap(), "");
        // The general TEXT value decoder still preserves newer Unicode; the
        // current writer-compatible entity adapter separately refuses non-BMP.
        assert_eq!(decode_text_value("中𠀋", 7, 7).unwrap(), "中𠀋");
    }

    #[test]
    fn mtext_literals_and_paragraphs_decode_once_without_style_interpretation() {
        let fields = [(1, "\\U+0025 \\U+0025\\U+0025d \\U+00B0 \\\\P \\{x\\}\\Pnext")];
        assert_eq!(decode_mtext_values(fields, 4096, 4096, 1).unwrap(), "% %%d ° \\P {x}\nnext");
        assert_eq!(decode_mtext_values([(1, "\\\\U+0041")], 4096, 4096, 1).unwrap(), "\\U+0041");
    }

    #[test]
    fn mtext_joins_an_escape_across_a_250_byte_boundary_before_decoding() {
        let head = format!("{}\\U", "a".repeat(248));
        assert_eq!(head.len(), 250);
        assert_eq!(decode_mtext_values([(3, head.as_str()), (1, "+4E2Dz")], 256, 252, 2).unwrap(), format!("{}中z", "a".repeat(248)));
        let head = format!("{}\\", "a".repeat(249));
        assert_eq!(decode_mtext_values([(3, head.as_str()), (1, "\\P")], 4096, 4096, 2).unwrap(), format!("{}\\P", "a".repeat(249)));
        assert_eq!(decode_mtext_values([(3, "\\U+002"), (1, "5\\U+0025d")], 4096, 4096, 2).unwrap(), "%%d");
    }

    #[test]
    fn mtext_keeps_an_empty_tail_and_the_spaces_between_chunks() {
        let full = "x".repeat(250);
        assert_eq!(decode_mtext_values([(3, full.as_str()), (1, "")], 250, 250, 2).unwrap(), full);
        assert_eq!(decode_mtext_values([(1, "")], 0, 0, 1).unwrap(), "");
        assert_eq!(decode_mtext_values([(3, "  one "), (1, " two  ")], 4096, 4096, 2).unwrap(), "  one  two  ");
    }

    #[test]
    fn mtext_formatting_and_malformed_escapes_are_refused_by_name() {
        // `\H2x;Hi`, `{styled}`, `\~` and `\Lline` read as their text now
        // (`mtext_formatting_reads_as_the_text_it_formats`); malformed codes are still refused.
        for value in ["\\", "%%%", "\\H2x", "\\Sa^b", "\\X", "\\M+1A0A0", "\\fAr\tial;x", "\\Sa\\\tb;"] {
            assert!(decode_mtext_values([(1, value)], 4096, 4096, 1).is_err(), "{value}");
        }
        for value in ["a\rb", "a\nb", "a\tb", "\\U+0000", "\\U+000A", "\\U+000D", "\\U+0085"] {
            assert!(decode_mtext_values([(1, value)], 4096, 4096, 1).is_err(), "{value}");
        }
    }

    #[test]
    fn mtext_formatting_reads_as_the_text_it_formats() {
        for (value, text) in [
            ("\\H2x;Hi", "Hi"),
            ("{styled}", "styled"),
            ("a\\~b", "a\u{a0}b"),
            ("\\Lline\\l \\Oover\\o \\Kstrike\\k", "line over strike"),
            ("{\\fArial|b1|i0|c0|p34;Bold} {\\C1;red} \\W0.8;\\T1.1;\\Q15;\\A1;x", "Bold red x"),
            ("\\pxi-3,l3,t4;Item\\PNext", "Item\nNext"),
            ("one\\Ntwo", "one\ntwo"),
            ("1\\S1^2; in \\S3/4; and \\S5#8;", "11/2 in 3/4 and 5/8"),
            ("\\S a\\;b^c;", " a;b/c"),
            ("{\\H0.7x;\\S1/2;}\\{kept\\}", "1/2{kept}"),
            ("\\S1/2#3;", "1/2#3"),
        ] {
            assert_eq!(decode_mtext_values([(1, value)], 4096, 4096, 1).unwrap(), text, "{value}");
        }
        // TEXT has no formatting codes: a backslash is a backslash.
        assert_eq!(decode_text_value("\\H2x;Hi", 4096, 4096).unwrap(), "\\H2x;Hi");
    }

    #[test]
    fn mtext_budgets_are_inclusive_and_chunks_must_end_with_one_tail() {
        assert_eq!(decode_mtext_values([(3, "\\U+"), (1, "FFFF")], 7, 3, 2).unwrap(), "\u{ffff}");
        assert!(decode_mtext_values([(3, "\\U+"), (1, "FFFF")], 6, 3, 2).is_err());
        assert!(decode_mtext_values([(3, "\\U+"), (1, "FFFF")], 7, 2, 2).is_err());
        assert!(decode_mtext_values([(3, "\\U+"), (1, "FFFF")], 7, 3, 1).is_err());
        assert!(decode_mtext_values([(1, "")], 0, 0, 0).is_err());
        assert!(decode_mtext_values([], 4096, 4096, 8).is_err());
        assert!(decode_mtext_values([(3, "text")], 4096, 4096, 8).is_err());
        assert!(decode_mtext_values([(1, "a"), (1, "b")], 4096, 4096, 8).is_err());
        assert!(decode_mtext_values([(1, "a"), (3, "b")], 4096, 4096, 8).is_err());
        assert!(decode_mtext_values([(8, "LAYER"), (1, "a")], 4096, 4096, 8).is_err());
    }
}
