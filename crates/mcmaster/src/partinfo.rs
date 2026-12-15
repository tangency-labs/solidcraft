//! What a saved McMaster-Carr file is: its part number and description, read from the file name
//! McMaster suggests (`91251A540_Black-Oxide Alloy Steel Socket Head Screw.STEP`), the page it
//! was saved from (`mcmaster.com/91251A540/`) and that page's title. Pure functions.
//!
//! The rules follow luwi8011's McMaster for SolidCraft (`src/partinfo.ts`, MIT), restated in
//! Rust: the file name's part number first, then the page's, then the title's; the file name's
//! description first, then the title's.

/// A McMaster part number: digits, one or two letters, digits (`91251A542`, `5972K91`,
/// `47065T101`).
pub fn is_part_number(text: &str) -> bool {
    let b = text.as_bytes();
    let lead = b.iter().take_while(|c| c.is_ascii_digit()).count();
    let letters = b[lead..].iter().take_while(|c| c.is_ascii_alphabetic()).count();
    let tail = &b[lead + letters..];
    (2..=6).contains(&lead) && (1..=2).contains(&letters) && (1..=5).contains(&tail.len()) && tail.iter().all(u8::is_ascii_digit)
}

/// Whether a file name is a STEP file (`.step` or `.stp`, any case).
pub fn is_step_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".step") || lower.ends_with(".stp")
}

/// Whether `url` is a page of mcmaster.com (https only).
pub fn is_mcmaster_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    // A user-info part (`https://mcmaster.com@evil.example/`) is not mcmaster.com.
    if host.contains('@') {
        return false;
    }
    let host = host.split(':').next().unwrap_or("").to_ascii_lowercase();
    host == "mcmaster.com" || host.ends_with(".mcmaster.com")
}

/// A part number and a description, each when one could be read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PartInfo {
    pub part_number: Option<String>,
    pub description: Option<String>,
}

fn strip_step(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    for ext in [".step", ".stp"] {
        if lower.ends_with(ext) {
            return &name[..name.len() - ext.len()];
        }
    }
    name
}

fn clean(text: &str) -> Option<String> {
    let t = text.replace('_', " ").split_whitespace().collect::<Vec<_>>().join(" ");
    (!t.is_empty()).then_some(t)
}

/// `<part number>[ _-]<rest>`: the part number and the rest, when the text starts with one.
fn leading_part_number(text: &str) -> Option<(String, Option<String>)> {
    let text = text.trim();
    let end = text.find(|c: char| c.is_whitespace() || c == '_' || c == '-').unwrap_or(text.len());
    let (head, rest) = text.split_at(end);
    if !is_part_number(head) {
        return None;
    }
    let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '_' || c == '-');
    Some((head.to_ascii_uppercase(), clean(rest)))
}

/// `<part number>_<description>.STEP` gives both; any other name neither.
pub fn from_file_name(name: &str) -> PartInfo {
    match leading_part_number(strip_step(name)) {
        Some((part_number, description)) => PartInfo { part_number: Some(part_number), description },
        None => PartInfo::default(),
    }
}

/// The first path segment that is a part number (`mcmaster.com/91251A542/`), else the
/// `#91251A542` fragment.
pub fn from_url(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let (before_hash, hash) = rest.split_once('#').unwrap_or((rest, ""));
    let path = before_hash.split('?').next().unwrap_or("");
    let mut segments = path.split('/').skip(1);
    segments.find(|s| is_part_number(s)).or_else(|| is_part_number(hash).then_some(hash)).map(str::to_ascii_uppercase)
}

/// `Socket Head Screw | McMaster-Carr` gives the description; a title that is only the site's
/// name gives nothing.
pub fn from_title(title: &str) -> PartInfo {
    let mut t = title.trim();
    for sep in ['|', '\u{2013}', '\u{2014}', '-'] {
        if let Some((head, tail)) = t.rsplit_once(sep) {
            if tail.trim().eq_ignore_ascii_case("McMaster-Carr") {
                t = head.trim_end();
                break;
            }
        }
    }
    let Some(t) = clean(t) else { return PartInfo::default() };
    if t.eq_ignore_ascii_case("McMaster-Carr") {
        return PartInfo::default();
    }
    match leading_part_number(&t) {
        Some((part_number, description)) => PartInfo { part_number: Some(part_number), description },
        None => PartInfo { part_number: None, description: Some(t) },
    }
}

/// Everything known about a download, best source first.
pub fn resolve(file_name: &str, urls: &[&str], page_title: Option<&str>) -> PartInfo {
    let file = from_file_name(file_name);
    let title = page_title.map(from_title).unwrap_or_default();
    let has_file_number = file.part_number.is_some();
    let part_number = file.part_number.or_else(|| urls.iter().find_map(|u| from_url(u))).or(title.part_number);
    // A file name without a part number is McMaster's own wording only when nothing better exists.
    let description = file.description.or(title.description).or_else(|| if has_file_number { None } else { clean(strip_step(file_name)) });
    PartInfo { part_number, description }
}

/// The component's name in the design: `91251A542 Socket Head Screw`, else the file name without
/// its extension.
pub fn component_name(info: &PartInfo, file_name: &str) -> String {
    let joined = [info.part_number.as_deref(), info.description.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" ");
    if joined.is_empty() { strip_step(file_name).to_string() } else { joined }
}

/// A file name safe to save in the parts folder: the last path component only, without control
/// characters or characters Windows refuses, and never empty, `.` or `..`.
pub fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String =
        base.chars().map(|c| if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') { '_' } else { c }).collect();
    let trimmed = cleaned.trim().trim_end_matches('.').to_string();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." { "part.step".to_string() } else { trimmed.chars().take(180).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_numbers_are_digits_letters_digits() {
        for yes in ["91251A542", "5972K91", "47065T101", "91251a542", "12AB3"] {
            assert!(is_part_number(yes), "{yes}");
        }
        for no in ["", "A542", "91251", "91251ABC2", "1A2", "91251A", "91251A54234567", "9125 1A542"] {
            assert!(!is_part_number(no), "{no}");
        }
    }

    #[test]
    fn the_file_name_gives_number_and_description() {
        let info = from_file_name("91251A540_Black-Oxide Alloy Steel Socket Head Screw.STEP");
        assert_eq!(info.part_number.as_deref(), Some("91251A540"));
        assert_eq!(info.description.as_deref(), Some("Black-Oxide Alloy Steel Socket Head Screw"));
        assert_eq!(from_file_name("bracket.step"), PartInfo::default());
    }

    #[test]
    fn the_page_gives_the_number_when_the_file_name_does_not() {
        assert_eq!(from_url("https://www.mcmaster.com/91251A540/").as_deref(), Some("91251A540"));
        assert_eq!(from_url("https://www.mcmaster.com/screws/#91251a540").as_deref(), Some("91251A540"));
        assert_eq!(from_url("https://www.mcmaster.com/screws/"), None);
        let info = resolve("Socket Head Screw.STEP", &["https://www.mcmaster.com/91251A540/"], Some("Socket Head Screw | McMaster-Carr"));
        assert_eq!(component_name(&info, "Socket Head Screw.STEP"), "91251A540 Socket Head Screw");
    }

    #[test]
    fn a_title_that_is_only_the_site_says_nothing() {
        assert_eq!(from_title("McMaster-Carr"), PartInfo::default());
        assert_eq!(from_title("Hex Nuts | McMaster-Carr").description.as_deref(), Some("Hex Nuts"));
    }

    #[test]
    fn a_name_with_nothing_known_is_the_file_name() {
        let info = resolve("download.stp", &[], None);
        assert_eq!(component_name(&info, "download.stp"), "download");
    }

    #[test]
    fn only_https_mcmaster_is_mcmaster() {
        assert!(is_mcmaster_url("https://www.mcmaster.com/91251A540/"));
        assert!(is_mcmaster_url("https://mcmaster.com"));
        assert!(!is_mcmaster_url("http://www.mcmaster.com/"));
        assert!(!is_mcmaster_url("https://mcmaster.com.evil.example/"));
        assert!(!is_mcmaster_url("https://www.mcmaster.com@evil.example/"));
        assert!(!is_mcmaster_url("https://notmcmaster.com/"));
    }

    #[test]
    fn saved_names_stay_in_the_folder() {
        assert_eq!(safe_file_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_file_name("..\\..\\x.step"), "x.step");
        assert_eq!(safe_file_name(".."), "part.step");
        assert_eq!(safe_file_name("a:b?.STEP"), "a_b_.STEP");
        assert_eq!(safe_file_name(""), "part.step");
    }
}
