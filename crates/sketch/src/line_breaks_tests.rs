//! Where wrapped text breaks. One character is one wide here, so a width says how many fit; the fonts
//! are checked where the lines are set (`paper_text_tests`, `rich_text_tests`).

use super::*;

fn lines(text: &str, breaks: LineBreaks, room: usize) -> Vec<String> {
    let set = |line: &Line| Ok(((), line.text.chars().count() as f64));
    break_lines(text, breaks, room as f64, set).unwrap().into_iter().map(|(line, ())| line.text).collect()
}

fn by_script(text: &str, room: usize) -> Vec<String> {
    lines(text, LineBreaks::ByScript, room)
}

/// The rule every saved text has: at spaces only, a longer word alone on its line, several spaces one.
#[test]
fn at_spaces_only_a_space_breaks_a_line() {
    assert_eq!(lines("Break  all edges", LineBreaks::AtSpaces, 9), ["Break all", "edges"]);
    assert_eq!(lines("すべての角を面取りすること", LineBreaks::AtSpaces, 5), ["すべての角を面取りすること"]);
    assert_eq!(lines("", LineBreaks::AtSpaces, 5), [""]);
    assert_eq!(lines("   ", LineBreaks::AtSpaces, 5), [""]);
}

#[test]
fn japanese_and_chinese_break_between_characters() {
    assert_eq!(by_script("すべての角を面取りすること", 5), ["すべての角", "を面取りす", "ること"]);
    assert_eq!(by_script("未注倒角均为一毫米", 4), ["未注倒角", "均为一毫", "米"]);
    assert_eq!(by_script("", 5), [""]);
}

/// No line starts with a closing mark, a small kana or a long-vowel mark, and none ends with an opening bracket.
#[test]
fn marks_stay_with_the_character_they_belong_to() {
    assert_eq!(by_script("角を取る。次に磨く", 4), ["角を取", "る。次に", "磨く"]);
    assert_eq!(by_script("穴「上面」加工", 2), ["穴", "「上", "面」", "加工"]);
    assert_eq!(by_script("シャフト", 1), ["シャ", "フ", "ト"]);
    assert_eq!(by_script("カバー図", 2), ["カ", "バー", "図"]);
    assert_eq!(by_script("公差（注）", 3), ["公差", "（注）"]);
    assert_eq!(by_script("注意……完成", 3), ["注", "意……", "完成"]);
}

/// Latin words, part numbers, numbers with their units and Korean words stay whole.
#[test]
fn a_word_or_a_number_among_them_stays_whole() {
    assert_eq!(by_script("部品SC-1042A/B用", 6), ["部品", "SC-1042A/B", "用"]);
    assert_eq!(by_script("穴径12.5mmとM10×1.5のねじ", 6), ["穴径", "12.5mm", "と", "M10×1.5", "のねじ"]);
    assert_eq!(by_script("温度２５．５℃以下", 3), ["温度", "２５．５℃", "以下"]);
    assert_eq!(by_script("尺度１：２", 2), ["尺度", "１：２"]);
    assert_eq!(by_script("材料 S45C 焼入れ", 5), ["材料", "S45C", "焼入れ"]);
    assert_eq!(by_script("모든 모서리를 깎을것", 3), ["모든", "모서리를", "깎을것"]);
}

/// A box narrower than one character has a character a line, each with its marks, and ends.
#[test]
fn a_box_narrower_than_a_character_has_one_a_line() {
    assert_eq!(by_script("面取り。", 0), ["面", "取", "り。"]);
    let set = |line: &Line| Ok(((), line.text.chars().count() as f64));
    assert_eq!(break_lines("面取り", LineBreaks::ByScript, -5.0, set).unwrap().len(), 3);
}

#[test]
fn each_byte_names_the_byte_it_came_from() {
    let text = "角  を面 A取り";
    let set = |line: &Line| Ok(((), line.text.chars().count() as f64));
    for room in 0..9 {
        for (line, ()) in break_lines(text, LineBreaks::ByScript, f64::from(room), set).unwrap() {
            let from: Vec<u8> = line.source.iter().map(|i| text.as_bytes()[*i]).collect();
            assert_eq!(from, line.text.as_bytes(), "{room}");
        }
    }
}

mod random {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        /// Whatever is mixed and however narrow the box: nothing is lost, a line past the width is one that
        /// can't be broken, and no line starts or ends with a mark that never does.
        #[test]
        fn every_line_keeps_the_rules(text in "[a-c0-9.,()面取角穴ァィっーかなカナ々、。」）「（％ㇰ가나]{0,40}", room in 0usize..14) {
            let lines = by_script(&text, room);
            prop_assert_eq!(lines.concat(), text.clone());
            for (i, line) in lines.iter().enumerate() {
                let mut chars = line.chars();
                let (first, last) = (chars.next(), line.chars().last());
                prop_assert!(i == 0 || !first.is_some_and(never_starts_a_line), "{:?}", lines);
                prop_assert!(i + 1 == lines.len() || !last.is_some_and(never_ends_a_line), "{:?}", lines);
                prop_assert!(line.chars().count() <= room || by_script(line, 0).len() == 1, "{:?} in {}", line, room);
            }
        }

        /// Text with no Japanese or Chinese in it breaks as it always did.
        #[test]
        fn other_text_breaks_as_before(text in "[a-zäß0-9.,/() \u{5d0}-\u{5d5}\u{628}-\u{62c}가-갛-]{0,60}", room in 0usize..20) {
            prop_assert_eq!(by_script(&text, room), lines(&text, LineBreaks::AtSpaces, room));
            prop_assert!(!has_script_breaks(&text));
        }
    }
}
