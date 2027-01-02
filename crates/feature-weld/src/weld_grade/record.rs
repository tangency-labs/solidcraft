//! What the weld check reads of a weld's record (#24180 W69): its quality level against the design's execution
//! class, and what is not filled in. Nothing of the weld is changed for either.

use super::{Finding, Grade};
use crate::weld::{ExecutionClass, TestResult, WeldSettings, WeldSpans, WeldTest};
use crate::weld_build::{WeldNotice, level};
use crate::weld_fillet::FilletNotice;
use crate::weld_tolerance::Level;

/// Where an execution class's quality level comes from. (Its exceptions: at EXC2 level D for undercut, overlap,
/// stray arc and end crater pipe; at EXC4 the additional limits of Table 17, which with level B make B+.)
const BY_CLASS: &str = "BS EN 1090-2:2008+A1:2011 7.6";

/// A weld's quality level lower than the design's execution class asks for: both levels and the class, by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BelowClass {
    pub has: &'static str,
    /// `B+` at EXC4, of which only B can be checked: a weld has no level B+.
    pub asked: &'static str,
    pub class: &'static str,
}

/// Whether the ISO 5817 level of the weld of `settings` is lower than `class` asks for. A weld that names no level, or
/// another standard's, is not compared: the clause refers to ISO 5817 only.
pub fn below_class(settings: &WeldSettings, class: ExecutionClass) -> Option<BelowClass> {
    if !names_iso_5817(settings) {
        return None;
    }
    let asked = match class {
        ExecutionClass::Exc1 => "D",
        ExecutionClass::Exc2 => "C",
        ExecutionClass::Exc3 => "B",
        ExecutionClass::Exc4 => "B+",
    };
    let (has, lower) = match level(settings) {
        Level::B => ("B", false),
        Level::C => ("C", asked.starts_with('B')),
        Level::D => ("D", asked != "D"),
    };
    lower.then_some(BelowClass { has, asked, class: class.name() })
}

fn names_iso_5817(settings: &WeldSettings) -> bool {
    settings.quality.as_deref().is_some_and(|q| q.starts_with("ISO 5817-"))
}

impl BelowClass {
    /// In words, as the weld check and `weld.status` say it.
    pub fn text(self) -> String {
        let Self { has, asked, class } = self;
        let more = match asked {
            "B+" => " B+ is level B with the additional limits of Table 17, which are not checked.",
            "C" => " It takes level D for undercut, overlap, stray arc and end crater pipe.",
            _ => "",
        };
        format!(
            "Quality level {has} is lower than the level {asked} the design's execution class {class} asks for ({BY_CLASS}): a notice only, the \
             weld is not changed for it.{more}"
        )
    }
}

/// Whether `notice` is told of a weld in a design of the execution class `class`: where there is one, its clause says that
/// "Incorrect toe" (505) is not to be taken into account, so a convex face's toe angle is told without a class only.
pub fn counts(notice: &WeldNotice, class: Option<ExecutionClass>) -> bool {
    class.is_none() || !matches!(notice, WeldNotice::Fillet(FilletNotice::ToeAngleUnderStandard { .. }))
}

/// `words`, the builder's `notices` in words, without those that do not count ([`counts`]).
pub fn words_that_count(words: Vec<String>, notices: &[WeldNotice], class: Option<ExecutionClass>) -> Vec<String> {
    let left_out: Vec<String> = notices.iter().filter(|n| !counts(n, class)).filter_map(WeldNotice::text).collect();
    words.into_iter().filter(|said| !left_out.contains(said)).collect()
}

/// The rows of the weld check on the record of the weld of `settings`, in a design of the execution class `class`.
/// `procedures`: whether the user has entered a weld procedure. Before that nothing says that a WPS is missing
/// (AlexanderMech, 22 Dec 2026).
pub fn of_record(settings: &WeldSettings, class: Option<ExecutionClass>, procedures: bool) -> Vec<Finding> {
    let row = |grade, text| Finding { source: Some(BY_CLASS), ..Finding::plain("quality_level", grade, text) };
    let mut found = Vec::new();
    if let Some(below) = class.and_then(|class| below_class(settings, class)) {
        found.push(row(Grade::Notice, below.text()));
    } else if class == Some(ExecutionClass::Exc4) && names_iso_5817(settings) {
        let text = "The design's execution class EXC4 asks for quality level B+: only B is checked here, not the additional limits of Table 17.";
        found.push(row(Grade::Ok, text.to_owned()));
    }
    let wps = procedures && settings.wps.is_none();
    let record = [("quality level", settings.quality.is_none()), ("process", settings.process.is_none()), ("WPS", wps)];
    let empty: Vec<&str> = record.into_iter().filter(|(_, empty)| *empty).map(|(name, _)| name).collect();
    if !empty.is_empty() {
        found.push(Finding::plain("record_empty", Grade::Ok, format!("Not filled in: {}.", empty.join(", "))));
    }
    found
}

/// The row of the weld check on the results entered on a weld (W71): the last one of each method counts, for a repair is
/// tested again. Nothing is judged here: rejected and repaired are the user's words, and a weld with none says nothing.
pub fn of_tests(tests: &[WeldTest]) -> Option<Finding> {
    let counted: Vec<&WeldTest> = last_of_each(tests).collect();
    let grade = |test: &&WeldTest| match test.result {
        TestResult::Accepted => Grade::Ok,
        TestResult::Repaired => Grade::Notice,
        TestResult::Rejected => Grade::Fault,
    };
    let worst = counted.iter().map(grade).max()?;
    let said: Vec<String> = counted.iter().map(|test| format!("{} {}", test.method, test.result.name())).collect();
    let more = if worst == Grade::Notice { " A repair is not tested again yet." } else { "" };
    Some(Finding::plain("test_result", worst, format!("Test results entered: {}.{more}", said.join(", "))))
}

/// The last test of each method.
fn last_of_each(tests: &[WeldTest]) -> impl Iterator<Item = &WeldTest> {
    tests.iter().enumerate().filter(|(at, test)| !tests[at + 1..].iter().any(|later| later.method == test.method)).map(|(_, test)| test)
}

/// What the weld of `settings` is, in the words a test of it keeps: the type, sizes, finish and lengths of each side, its
/// From/To and its process. Not what only the symbol or a list says, nor which joint it is on: an edit may write its
/// picks anew though the weld stays.
pub fn as_tested(settings: &WeldSettings) -> String {
    let mm = |v: f64| ((v * 1000.0).round() / 1000.0).to_string();
    let side = |s: &WeldSettings, spans: Option<&WeldSpans>| {
        let mut words = vec![s.weld_type.clone()];
        words.extend((s.weld_type == "butt").then(|| format!("{} {}", s.groove, s.penetration)));
        words.extend(s.size.iter().map(|(letter, v)| format!("{letter} {}", mm(*v))));
        words.push(s.face.clone());
        words.extend(spans.map(|row| format!("{} x {} at {}", row.count, mm(row.length_mm), mm(row.pitch_mm))));
        words.join(" ")
    };
    let mut said = match settings.sides_apart() {
        Some((arrow, other)) => format!("{}; other side {}", side(&arrow, arrow.spans.as_ref()), side(&other, other.spans.as_ref())),
        None => side(settings, settings.spans.as_ref()) + if settings.both_sides { " on both sides" } else { "" },
    };
    if let Some([from, length]) = settings.extent_typed() {
        said += &format!(", from {} {} long", mm(from), mm(length));
    }
    if settings.all_around {
        said += ", all around";
    }
    if let Some(process) = &settings.process {
        said += &format!(", process {process}");
    }
    said
}

/// That the weld of `settings` is another one than its last test of some method was of. Nothing of a result entered before
/// that was noted. Whether it has to be tested again is not judged.
pub fn changed_since(tests: &[WeldTest], settings: &WeldSettings) -> Option<Finding> {
    let now = as_tested(settings);
    let old = |test: &WeldTest| {
        let was = test.of.as_ref().filter(|was| **was != now)?;
        let day = test.date.as_ref().map(|day| format!(" of {day}")).unwrap_or_default();
        Some(format!("{}{day} was of \"{was}\"", test.method))
    };
    let said: Vec<String> = last_of_each(tests).filter_map(old).collect();
    (!said.is_empty()).then(|| {
        let text = format!("Changed after its test: {}, the weld is \"{now}\" now. Whether to test it again is yours to say.", said.join(", "));
        Finding::plain("test_outdated", Grade::Notice, text)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// W71: MT rejected, repaired, accepted: red, yellow, green; VT accepted beside it changes nothing.
    #[test]
    fn the_last_result_of_each_test_counts_w71() {
        let test = |method: &str, result| WeldTest { method: method.into(), result, date: None, report: None, remark: None, of: None };
        let mut tests = Vec::new();
        assert_eq!(of_tests(&tests), None);
        let told = |tests: &[WeldTest]| of_tests(tests).map(|f| (f.grade, f.text)).unwrap();
        tests.push(test("MT", TestResult::Rejected));
        tests.push(test("VT", TestResult::Accepted));
        assert_eq!(told(&tests), (Grade::Fault, "Test results entered: MT rejected, VT accepted.".into()));
        tests.push(test("MT", TestResult::Repaired));
        assert_eq!(told(&tests).0, Grade::Notice);
        tests.push(test("MT", TestResult::Accepted));
        assert_eq!(told(&tests), (Grade::Ok, "Test results entered: VT accepted, MT accepted.".into()));
    }

    /// BS EN 1090-2:2008+A1:2011 7.6: EXC1 level D, EXC2 generally C, EXC3 B, EXC4 B+, with reference to EN ISO 5817. A
    /// weld at a higher level is as good, one of another standard or with none named is not compared.
    #[test]
    fn a_level_lower_than_the_execution_class_asks_for_is_a_notice_w69() {
        use ExecutionClass::{Exc1, Exc2, Exc3, Exc4};
        let weld = |quality: Option<&str>| WeldSettings {
            quality: quality.map(str::to_owned),
            process: Some("135".into()),
            wps: Some("WPS 1".into()),
            ..WeldSettings::default()
        };
        let asked = |quality: &str| ExecutionClass::ALL.map(|class| below_class(&weld(Some(quality)), class).map(|b| (b.asked, b.class)));
        assert_eq!(asked("ISO 5817-D"), [None, Some(("C", "EXC2")), Some(("B", "EXC3")), Some(("B+", "EXC4"))]);
        assert_eq!(asked("ISO 5817-C"), [None, None, Some(("B", "EXC3")), Some(("B+", "EXC4"))]);
        assert_eq!(asked("ISO 5817-B"), [None; 4]);
        assert_eq!(asked("ISO 10042-D"), [None; 4]);

        let rows = |quality, class| of_record(&weld(quality), class, true).into_iter().map(|f| (f.rule, f.grade)).collect::<Vec<_>>();
        assert_eq!(rows(Some("ISO 5817-D"), Some(Exc2)), [("quality_level", Grade::Notice)]);
        assert!(rows(Some("ISO 5817-B"), Some(Exc3)).is_empty());
        assert_eq!(rows(Some("ISO 5817-B"), Some(Exc4)), [("quality_level", Grade::Ok)], "says that B+ is not checked");
        assert!(rows(Some("ISO 5817-D"), None).is_empty(), "no class named: nothing asked");
        assert_eq!(rows(None, Some(Exc1)), [("record_empty", Grade::Ok)]);
        // a WPS is missed only by who has entered a procedure
        let empty = |process: Option<&str>, procedures| {
            let quality = Some("ISO 5817-C".to_owned());
            let settings = WeldSettings { quality, process: process.map(str::to_owned), wps: None, ..WeldSettings::default() };
            of_record(&settings, None, procedures).into_iter().map(|f| f.text).collect::<Vec<_>>()
        };
        assert_eq!(empty(None, true), ["Not filled in: process, WPS."]);
        assert_eq!(empty(None, false), ["Not filled in: process."]);
        assert_eq!(empty(Some("135"), true), ["Not filled in: WPS."]);
        assert!(empty(Some("135"), false).is_empty());
    }

    /// The Weld panel's words: with a class the toe angle's are left out, the others stay.
    #[test]
    fn a_toe_angle_does_not_count_in_a_design_with_a_class_w69() {
        let toe = FilletNotice::ToeAngleUnderStandard { joint: 1, degrees: 93.9, least: 100.0, source: "ISO 5817:2023", half: None };
        let notices = [WeldNotice::Fillet(toe), WeldNotice::PlugGap { gap: 1.5 }];
        let words: Vec<String> = notices.iter().filter_map(WeldNotice::text).collect();
        assert_eq!(words.len(), 2);
        assert_eq!(words_that_count(words.clone(), &notices, None), words);
        assert_eq!(words_that_count(words.clone(), &notices, Some(ExecutionClass::Exc1)), words[1..]);
    }
}
