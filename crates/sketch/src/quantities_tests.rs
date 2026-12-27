use super::*;

/// `line` as it stands on paper, read from the left, the letters of a right-to-left piece turned round.
fn on_paper(line: &str, whole: bool) -> String {
    let info = in_order(line, None, whole);
    let mut out = String::new();
    for paragraph in &info.paragraphs {
        let (levels, runs) = info.visual_runs(paragraph, paragraph.range.clone());
        for run in runs {
            let text = &line[run.clone()];
            if levels[run.start].is_rtl() { out.extend(text.chars().rev()) } else { out.push_str(text) }
        }
    }
    out
}

fn found(line: &str) -> Vec<&str> {
    values(line).into_iter().map(|at| &line[at]).collect()
}

/// The general tolerances in Arabic: each value reads as it does in English, where the sentence has it.
#[test]
fn a_value_after_arabic_keeps_its_sign_and_unit() {
    let note = "ما لم يُذكر: خطي ±0.2 mm، الزوايا ±0.5°. اكسر الحواف الحادة 0.2 mm.";
    let (before, now) = (on_paper(note, false), on_paper(note, true));
    assert!(!before.contains("±0.2 mm") && !before.contains("±0.5°"), "what the algorithm alone gives: {before}");
    for value in ["±0.2 mm", "±0.5°"] {
        assert!(now.contains(value), "{value} in {now}");
    }
    assert!(now.starts_with(".0.2 mm") && now.find("±0.5°") < now.find("±0.2 mm"), "the sentence reads from the right still: {now}");
    let same: (Vec<char>, Vec<char>) = {
        let sorted = |text: &str| {
            let mut chars: Vec<char> = text.chars().collect();
            chars.sort_unstable();
            chars
        };
        (sorted(note), sorted(&now))
    };
    assert_eq!(same.0, same.1, "nothing is lost");
}

/// Every kind of value, in each script that reads from the right, before, between and after its words.
#[test]
fn every_value_is_whole_in_every_right_to_left_script() {
    let values = [
        "±0.2",
        "±0.5°",
        "0.2 mm",
        "0.29 kg",
        "-5 °C",
        "+0.1",
        "−0.1 mm",
        "10 ±0.2 mm",
        "10 +0.2/-0.1 mm",
        "80 × 50 × 8 mm",
        "80x50 mm",
        "50%",
        "≤ 1.6 µm",
        "Ø20 mm",
        "⌀6.6",
        "12 N/mm²",
        "7.85 g/cm³",
        "3/8\"",
        "2026-12-24",
        "24.12.2026",
        "1:2",
        "0.5-1.0 mm",
        "1,5 mm",
        "30′",
        "0.2\u{a0}mm",
    ];
    // Arabic, Persian, Urdu, Hebrew, Syriac, Thaana, N'Ko.
    for word in ["خطي", "پیچ", "ٹکڑا", "קידוח", "ܫܠܡܐ", "ދިވެހި", "ߒߞߏ"] {
        for value in values {
            for line in
                [format!("{word} {value}"), format!("{value} {word}"), format!("{word} {value} {word}"), format!("{word} {value}، {word} {value}.")]
            {
                assert_eq!(found(&line).first(), Some(&value), "{line}");
                assert!(on_paper(&line, true).contains(value), "`{value}` in `{}`", on_paper(&line, true));
            }
        }
        // Inside a line that starts from the left, too.
        let line = format!("Holes {word} ±0.2 mm, deburr");
        assert!(on_paper(&line, true).contains("±0.2 mm") && on_paper(&line, true).starts_with("Holes "), "{}", on_paper(&line, true));
    }
}

/// Digits alone, a part number and words aren't values, and a line with nothing that reads from the right is as it was.
#[test]
fn words_and_numbers_alone_are_left_to_the_algorithm() {
    for none in ["", "12", "M6", "A-12", "RAL 9016", "5 brackets", "x", "±", "- 5", "°C", "1.", "שלום 12", "خطي 12"] {
        assert!(found(none).is_empty(), "{none}: {:?}", found(none));
    }
    for line in ["Unless stated: linear ±0.2 mm, angles ±0.5°.", "指示なき限り：線形 ±0.2 mm", "خطي 12", "שמור בשם"] {
        assert_eq!(on_paper(line, true), on_paper(line, false), "{line}");
    }
}

/// Fuzz: any mix of letters, digits, signs and spaces keeps its characters, and each value found is one piece.
#[test]
fn any_line_keeps_its_characters_and_its_values_whole() {
    let letters: Vec<char> = "خ א0123456789±+-−.,:/ ×x°%mgk\u{a0}µ²\"()\n".chars().collect();
    let mut seed = 0x1901_2222_u64;
    let mut next = |below: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % below
    };
    for case in 0..20_000 {
        let length = next(24);
        let line: String = (0..length).map(|_| letters[next(letters.len())]).collect();
        let shown = on_paper(&line, true);
        assert_eq!(shown.chars().count(), line.chars().count(), "case {case}: {line:?}");
        let mut last = 0;
        for at in values(&line) {
            assert!(at.start >= last && at.end > at.start, "case {case}: {line:?}");
            last = at.end;
            let value = &line[at];
            assert!(!value.contains('\n') && value.contains(|c: char| c.is_ascii_digit()), "case {case}: {value:?} of {line:?}");
            assert!(shown.contains(value), "case {case}: {value:?} in {shown:?} of {line:?}");
        }
    }
}
