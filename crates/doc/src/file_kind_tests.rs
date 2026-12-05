use super::*;
use crate::Document;

fn tag(text: &str, position: TagPosition) -> NameTag {
    NameTag { text: text.to_string(), position }
}

#[test]
fn kinds_read_their_ids_and_nothing_else() {
    assert_eq!(FileKind::parse("part"), Some(FileKind::Part));
    assert_eq!(FileKind::parse(" Assembly "), Some(FileKind::Assembly));
    assert_eq!(FileKind::parse("drawing"), None);
    assert_eq!(FileKind::parse(""), None);
    for kind in FileKind::ALL {
        assert_eq!(FileKind::parse(kind.id()), Some(kind));
    }
}

#[test]
fn a_design_without_a_kind_is_hybrid_and_saves_no_kind() {
    let doc = Document::new("Lift table");
    assert_eq!(doc.kind, None);
    assert!(doc.kind_breaches().is_empty());
    let text = serde_json::to_string(&doc).unwrap();
    assert!(!text.contains("\"kind\""), "{text}");
}

#[test]
fn a_saved_kind_reads_back() {
    let mut doc = Document::new("Bracket");
    doc.kind = Some(FileKind::Part);
    let text = serde_json::to_string(&doc).unwrap();
    assert!(text.contains("\"kind\":\"part\""), "{text}");
    let back: Document = serde_json::from_str(&text).unwrap();
    assert_eq!(back.kind, Some(FileKind::Part));
}

#[test]
fn a_suffix_tag_goes_after_the_name_once() {
    let t = tag("_prt", TagPosition::Suffix);
    assert_eq!(t.apply("bracket"), "bracket_prt");
    assert_eq!(t.apply("bracket_prt"), "bracket_prt");
    assert_eq!(t.apply("bracket_PRT"), "bracket_PRT");
    assert_eq!(t.strip("bracket_prt"), Some("bracket"));
    assert_eq!(t.strip("Bracket_Prt"), Some("Bracket"));
    assert_eq!(t.strip("bracket"), None);
    // Only the tag is no name.
    assert_eq!(t.strip("_prt"), None);
}

#[test]
fn a_prefix_tag_goes_before_the_name_once() {
    let t = tag("PRT-", TagPosition::Prefix);
    assert_eq!(t.apply("bracket"), "PRT-bracket");
    assert_eq!(t.apply("prt-bracket"), "prt-bracket");
    assert_eq!(t.strip("PRT-bracket"), Some("bracket"));
    assert_eq!(t.strip("bracket-PRT-"), None);
}

#[test]
fn tags_with_characters_files_refuse_are_refused() {
    assert_eq!(tag("_prt", TagPosition::Suffix).problem(), None);
    for bad in ["", "  ", ".prt", "a/b", "a\\b", "a:b", "a*b", "a?b", "a\"b", "a<b", "a>b", "a|b", "a\u{7}"] {
        assert!(tag(bad, TagPosition::Suffix).problem().is_some(), "{bad:?}");
    }
    assert!(tag(&"x".repeat(MAX_TAG_CHARS + 1), TagPosition::Suffix).problem().is_some());
}

#[test]
fn hostile_stems_never_panic() {
    let tags = [tag("_é", TagPosition::Suffix), tag("é-", TagPosition::Prefix), tag("_prt", TagPosition::Suffix)];
    for t in &tags {
        for stem in ["", "é", "aé", "éa", "_é", "é-", "ab\u{301}", "😀_prt", "_prt😀"] {
            let _ = t.strip(stem);
            let _ = t.apply(stem);
        }
    }
}

#[test]
fn the_longer_matching_tag_names_the_kind() {
    let tags = KindTags { part: tag("_s", TagPosition::Suffix), assembly: tag("_sht", TagPosition::Suffix) };
    assert_eq!(tags.kind_of("cover_sht"), Some(FileKind::Assembly));
    assert_eq!(tags.kind_of("cover_s"), Some(FileKind::Part));
    assert_eq!(tags.kind_of("cover"), None);
    let tags = KindTags::default();
    assert_eq!(tags.kind_of("lift_asm"), Some(FileKind::Assembly));
    assert_eq!(tags.file_stem(Some(FileKind::Part), "bracket"), "bracket_prt");
    assert_eq!(tags.file_stem(None, "lift table"), "lift table");
    assert_eq!(tags.name_in(Some(FileKind::Assembly), "lift_asm"), "lift");
    assert_eq!(tags.name_in(Some(FileKind::Part), "lift_asm"), "lift_asm");
}
