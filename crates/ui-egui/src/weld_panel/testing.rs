//! The tests planned for a weld beside looking at it (#24180 W71): the extent the standard asks for the row of its table
//! the user picks, put on the weld with a click. Nothing is planned by itself, and nothing here changes the bead.
//! Under it the results of a saved weld's tests, which the dialog saves with `weld.inspection`.
use super::*;
use solidcraft_engine::doc::weld::{ExecutionClass, MAX_TESTS, NDT_METHODS, TestResult, WeldTest};
use solidcraft_feature_weld::weld_ndt::{ExtentRow, LEAST_LENGTH, SOURCE, first_joints};

/// A test result as the panel holds it: the one at `at` of the weld's, or one entered here.
#[derive(Clone, Default)]
struct ResultRow {
    at: Option<usize>,
    method: Option<&'static str>,
    result: Option<TestResult>,
    date: String,
    report: String,
    remark: String,
}

impl ResultRow {
    fn of(at: usize, test: &WeldTest) -> Self {
        let text = |own: &Option<String>| own.clone().unwrap_or_default();
        Self {
            at: Some(at),
            method: NDT_METHODS.iter().copied().find(|own| *own == test.method),
            result: Some(test.result),
            date: text(&test.date),
            report: text(&test.report),
            remark: text(&test.remark),
        }
    }

    /// What is saved of it, or why it cannot be.
    fn test(&self) -> Result<WeldTest, String> {
        let text = |typed: &str| Some(typed.trim().to_owned()).filter(|own| !own.is_empty());
        let (Some(method), Some(result)) = (self.method, self.result) else {
            return Err(tr!("ui.weld.testing.results.incomplete").to_owned());
        };
        let (date, report, remark) = (text(&self.date), text(&self.report), text(&self.remark));
        // (what the weld is then is noted as it is saved)
        let test = WeldTest { method: method.to_owned(), result, date, report, remark, of: None };
        test.validate()?;
        Ok(test)
    }

    fn name(&self, k: usize) -> String {
        let result = self.result.map_or(tr!("ui.weld.testing.results.none_chosen"), crate::browser::test_label);
        let words = [self.method.unwrap_or_default(), result, self.date.trim()].into_iter().filter(|own| !own.is_empty());
        format!("{}. {}", k + 1, words.collect::<Vec<_>>().join(" "))
    }
}

/// What the suggestion goes by, none of it the weld's and none saved, and the results of the edited weld's tests.
#[derive(Clone, Default)]
pub struct Testing {
    /// The saved weld edited, and the results it has in the design ([`Testing::follow`]).
    weld: Option<u64>,
    saved: Vec<WeldTest>,
    /// The results shown, and which of them is open.
    rows: Vec<ResultRow>,
    open: usize,
    /// The design's execution class. The dialog fills it.
    pub(crate) class: Option<ExecutionClass>,
    /// The class asked about in a design that has none.
    asked: Option<ExecutionClass>,
    row: Option<ExtentRow>,
    /// The method whose extent is typed here, and the text of it (%).
    method: Option<&'static str>,
    share: String,
}

/// The extent (%) `typed`: `Some(None)` for none, `None` for one that no test has.
fn share(typed: &str) -> Option<Option<f64>> {
    let number = typed.trim().trim_end_matches('%').trim_end().replace(',', ".");
    if number.is_empty() {
        return Some(None);
    }
    number.parse().ok().filter(|percent: &f64| *percent > 0.0 && *percent <= 100.0).map(Some)
}

impl std::fmt::Debug for Testing {
    /// Without the results: a problem report prints the open dialog, and a name may have been typed there.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Testing").field("class", &self.class).field("asked", &self.asked).field("row", &self.row).finish_non_exhaustive()
    }
}

impl Testing {
    /// Show the results of the weld edited, its identity and those it has now; none for a weld not saved yet. One entered
    /// here stays where the design's change meanwhile, by the weld's menu.
    pub(crate) fn follow(&mut self, weld: Option<(u64, &[WeldTest])>) {
        let (id, now) = weld.map_or((None, &[][..]), |(id, tests)| (Some(id), tests));
        if self.weld == id && self.saved == now {
            return;
        }
        let same = self.weld == id;
        let entered: Vec<ResultRow> = self.rows.drain(..).filter(|row| same && row.at.is_none()).collect();
        self.rows = now.iter().enumerate().map(|(at, test)| ResultRow::of(at, test)).chain(entered).collect();
        self.open = self.rows.len().saturating_sub(1);
        (self.weld, self.saved) = (id, now.to_vec());
    }

    /// Why a result cannot be saved, if one cannot.
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.method.is_some() && share(&self.share).is_none() {
            return Err(tr!("ui.weld.testing.share.wrong").to_owned());
        }
        self.rows.iter().try_for_each(|row| row.test().map(|_| ()))
    }

    /// The box shows what is `planned` of the method now picked, `was` before; a text that is no extent is left to be put right.
    fn show_planned(&mut self, was: Option<&'static str>, planned: &std::collections::BTreeMap<String, f64>) {
        let now = self.method.and_then(|method| planned.get(method)).copied();
        if self.method != was || share(&self.share).is_some_and(|typed| typed != now) {
            self.share = now.map(|percent| percent.to_string()).unwrap_or_default();
        }
    }

    /// The method picked is `planned` with the extent typed; with none typed it is not planned.
    fn plan(&self, planned: &mut std::collections::BTreeMap<String, f64>) {
        match (self.method, share(&self.share)) {
            (Some(method), Some(Some(percent))) => _ = planned.insert(method.to_owned(), percent),
            (Some(method), Some(None)) => _ = planned.remove(method),
            _ => {}
        }
    }

    /// What `weld.inspection` is asked for to save the results shown: those changed first, then those taken away from the
    /// last on, so that no place moves before it is used, then those entered.
    pub(crate) fn steps(&self) -> Vec<serde_json::Value> {
        use serde_json::json;
        let Some(id) = self.weld else { return Vec::new() };
        let (mut steps, mut gone) = (Vec::new(), Vec::new());
        for (at, own) in self.saved.iter().enumerate() {
            match self.rows.iter().find(|row| row.at == Some(at)).map(ResultRow::test) {
                None => gone.push(json!({ "ids": [id], "at": at })),
                Some(Ok(test)) if test != (WeldTest { of: None, ..own.clone() }) => steps.push(json!({ "ids": [id], "at": at, "test": test })),
                Some(_) => {}
            }
        }
        steps.extend(gone.into_iter().rev());
        let entered = self.rows.iter().filter(|row| row.at.is_none()).filter_map(|row| row.test().ok());
        steps.extend(entered.map(|test| json!({ "ids": [id], "test": test })));
        steps
    }

    /// The results shown are saved: they are read from the design again.
    pub(crate) fn let_go(&mut self) {
        (self.weld, self.open) = (None, 0);
        self.saved.clear();
        self.rows.clear();
    }

    /// A result entered as by a click and the fields after it.
    #[cfg(test)]
    pub(crate) fn enter(&mut self, method: &'static str, result: TestResult, report: &str) {
        self.rows.push(ResultRow { method: Some(method), result: Some(result), report: report.into(), ..Default::default() });
    }

    fn results(&mut self, sink: &mut FieldsSink<'_>) {
        if self.weld.is_none() {
            return;
        }
        let names: Vec<String> = self.rows.iter().enumerate().map(|(k, row)| row.name(k)).collect();
        if !names.is_empty() {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            render(sink, [Field::choice("testing_result", tr!("ui.weld.testing.results.results"), &mut self.open, &names)]);
        }
        let (mut take, mut add) = (false, false);
        if let Some(row) = self.rows.get_mut(self.open) {
            row.method = pick(sink, "testing_result_method", tr!("ui.weld.testing.results.method"), NDT_METHODS, |own| own, row.method);
            let label = tr!("ui.weld.testing.results.result");
            row.result = pick(sink, "testing_result_result", label, &TestResult::ALL, crate::browser::test_label, row.result);
            render(
                sink,
                [
                    Field::text("testing_result_date", tr!("ui.weld.testing.results.date"), &mut row.date, "2026-12-31"),
                    Field::text("testing_result_report", tr!("ui.weld.testing.results.report"), &mut row.report, ""),
                    Field::text("testing_result_remark", tr!("ui.weld.testing.results.remark"), &mut row.remark, ""),
                    Field::hint("testing_result_who_reads", tr!("ui.weld.testing.results.who_reads")),
                    Field::action("testing_result_take", tr!("ui.weld.testing.results.take"), true, &mut take),
                ],
            );
        }
        let room = self.rows.len() < MAX_TESTS;
        render(sink, [Field::action("testing_result_add", tr!("ui.weld.testing.results.add"), room, &mut add)]);
        if take {
            self.rows.remove(self.open);
            self.open = self.open.min(self.rows.len().saturating_sub(1));
        }
        if add {
            let day = crate::revision_dialog::Date::today();
            self.open = self.rows.len();
            self.rows.push(ResultRow { date: format!("{:04}-{:02}-{:02}", day.year, day.month, day.day), ..Default::default() });
        }
    }
}

fn named(row: ExtentRow) -> &'static str {
    match row {
        ExtentRow::ButtTensionHigh => tr!("ui.weld.testing.row.butt_tension_high"),
        ExtentRow::ButtTensionLow => tr!("ui.weld.testing.row.butt_tension_low"),
        ExtentRow::ButtCruciform => tr!("ui.weld.testing.row.butt_cruciform"),
        ExtentRow::ButtTee => tr!("ui.weld.testing.row.butt_tee"),
        ExtentRow::FilletLarge => tr!("ui.weld.testing.row.fillet_large"),
        ExtentRow::FilletSmall => tr!("ui.weld.testing.row.fillet_small"),
        ExtentRow::CraneGirder => tr!("ui.weld.testing.row.crane_girder"),
        ExtentRow::Longitudinal => tr!("ui.weld.testing.row.longitudinal"),
    }
}

/// A list of `options` under "Not set", the one that is `now` chosen: what is chosen after it.
fn pick<T: Copy + PartialEq>(
    sink: &mut FieldsSink<'_>,
    id: &str,
    label: &str,
    options: &[T],
    name: impl Fn(T) -> &'static str,
    now: Option<T>,
) -> Option<T> {
    let names: Vec<&str> = std::iter::once(tr!("ui.weld.testing.not_set")).chain(options.iter().map(|option| name(*option))).collect();
    let mut selected = options.iter().position(|option| Some(*option) == now).map_or(0, |at| at + 1);
    render(sink, [Field::choice(id, label, &mut selected, &names)]);
    selected.checked_sub(1).and_then(|at| options.get(at)).copied()
}

impl WeldPanelState {
    /// The tests planned, any method with its extent, the results of a saved weld's and, for a weld the table has a row for,
    /// the extent suggested; under the symbol's tail.
    pub(crate) fn testing_group(&mut self, host: &mut impl ToolBody) {
        // (12.4.1: generally UT or RT for butt welds, PT or MT for fillet welds)
        let (rows, methods) = match self.weld_type {
            WeldType::Butt => (ExtentRow::of_butt(self.partial_penetration), ["UT", "RT"]),
            WeldType::Fillet => (ExtentRow::FILLET, ["MT", "PT"]),
            _ => (&[][..], ["MT", "PT"]),
        };
        group_titled(host, "testing", tr!("ui.weld.testing"), |sink| {
            let planned = self.ndt_methods.iter().map(|(method, percent)| format!("{method} {percent} %")).collect::<Vec<_>>().join(", ");
            let shown = if planned.is_empty() { tr!("ui.weld.testing.not_set") } else { planned.as_str() };
            render(sink, [Field::value("testing_planned", tr!("ui.weld.testing.planned"), shown)]);
            if !planned.is_empty() {
                let mut clear = false;
                render(sink, [Field::action("testing_clear", tr!("ui.weld.testing.clear"), true, &mut clear)]);
                if clear {
                    self.ndt_methods.clear();
                }
            }
            let was = self.testing.method;
            self.testing.method = pick(sink, "testing_method", tr!("ui.weld.testing.method"), NDT_METHODS, |own| own, was);
            self.testing.show_planned(was, &self.ndt_methods);
            if self.testing.method.is_some() {
                render(sink, [Field::text("testing_share", tr!("ui.weld.testing.share"), &mut self.testing.share, "10")]);
                self.testing.plan(&mut self.ndt_methods);
                if share(&self.testing.share).is_none() {
                    render(sink, [Field::hint("testing_share_wrong", tr!("ui.weld.testing.share.wrong"))]);
                }
            }
            self.testing.results(sink);
            if rows.is_empty() {
                return;
            }
            if self.testing.class.is_none() {
                let label = tr!("ui.weld.testing.class");
                self.testing.asked = pick(sink, "testing_class", label, &ExecutionClass::ALL, ExecutionClass::name, self.testing.asked);
                render(sink, [Field::hint("testing_class_hint", tr!("ui.weld.testing.class.hint"))]);
            }
            self.testing.row = pick(sink, "testing_row", tr!("ui.weld.testing.row"), rows, named, self.testing.row);
            render(sink, [Field::hint("testing_row_hint", tr!("ui.weld.testing.row.hint"))]);
            let (Some(class), Some(row)) = (self.testing.class.or(self.testing.asked), self.testing.row) else { return };
            let Some(percent) = row.percent(class) else {
                let said = tr!("ui.weld.testing.unless_specified", class = class.name(), source = SOURCE);
                render(sink, [Field::hint("testing_extent", &said)]);
                return;
            };
            let extent = percent.to_string();
            let said = if percent > 0.0 {
                tr!("ui.weld.testing.extent", class = class.name(), percent = &extent, source = SOURCE)
            } else {
                tr!("ui.weld.testing.none", class = class.name(), source = SOURCE)
            };
            let first = tr!("ui.weld.testing.first", percent = &first_joints(percent).to_string(), length = &LEAST_LENGTH.to_string());
            render(sink, [Field::hint("testing_extent", &said), Field::hint("testing_first", &first)]);
            // (a weld's record takes no extent of 0)
            for method in methods.into_iter().filter(|_| percent > 0.0) {
                let label = tr!("ui.weld.testing.plan", method = method, percent = &extent);
                let other = self.ndt_methods.get(method) != Some(&percent);
                let mut plan = false;
                render(sink, [Field::action(&format!("testing_plan_{method}"), &label, other, &mut plan)]);
                if plan {
                    self.ndt_methods.insert(method.to_owned(), percent);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// N6: VT picked, 100 typed: planned beside the MT that is there. Taken out of the box it is not planned. A text that is no
    /// extent holds OK and leaves the plan; another method picked shows its own; the plan cleared by its button empties the box.
    #[test]
    fn any_method_is_planned_with_the_extent_typed_n6() {
        crate::i18n::install();
        let mut planned = std::collections::BTreeMap::from([("MT".to_owned(), 10.0)]);
        let mut own = Testing { method: Some("VT"), ..Default::default() };
        own.show_planned(None, &planned);
        assert_eq!(own.share, "");
        for (typed, vt, fits) in
            [("100", Some(100.0), true), ("0", Some(100.0), false), ("101", Some(100.0), false), ("12,5 %", Some(12.5), true), ("", None, true)]
        {
            own.share = typed.into();
            own.plan(&mut planned);
            own.show_planned(own.method, &planned);
            assert_eq!((planned.get("VT").copied(), own.check().is_ok(), own.share.as_str()), (vt, fits, typed));
        }
        own.method = Some("MT");
        own.show_planned(Some("VT"), &planned);
        assert_eq!(own.share, "10");
        planned.clear();
        own.show_planned(own.method, &planned);
        assert!(own.share.is_empty());
    }

    /// W71: of three results the first gets a report's number, the last two are taken away, and one is entered: a change at
    /// 0, then 2 before 1, then the new one. One without a result chosen or on no real day is refused. The weld's menu
    /// taking one away meanwhile leaves the one entered here. A problem report has none of it.
    #[test]
    fn results_are_changed_then_taken_away_from_the_last_then_added_w71() {
        crate::i18n::install();
        let of = || Some("fillet a 3 flat".to_owned());
        let test = |method: &str, result| WeldTest { method: method.into(), result, date: None, report: None, remark: None, of: of() };
        let saved = [test("VT", TestResult::Accepted), test("MT", TestResult::Rejected), test("MT", TestResult::Repaired)];
        let mut own = Testing::default();
        own.follow(Some((7, &saved)));
        assert!(own.steps().is_empty() && own.check().is_ok() && own.rows.len() == 3);
        own.rows[0].report = " R-12 ".into();
        own.rows.truncate(1);
        own.enter("UT", TestResult::Accepted, "");
        let steps = [
            json!({"ids": [7], "at": 0, "test": {"method": "VT", "result": "accepted", "report": "R-12"}}),
            json!({"ids": [7], "at": 2}),
            json!({"ids": [7], "at": 1}),
            json!({"ids": [7], "test": {"method": "UT", "result": "accepted"}}),
        ];
        assert_eq!(own.steps(), steps);
        assert!(!format!("{own:?}").contains("R-12"));
        own.follow(Some((7, &saved[..2])));
        assert_eq!(own.rows.iter().map(|row| row.at).collect::<Vec<_>>(), [Some(0), Some(1), None]);
        own.rows[2].date = "2026-02-30".into();
        assert!(own.check().is_err());
        (own.rows[2].date, own.rows[2].result) = ("2026-02-28".into(), None);
        assert!(own.check().is_err());
        own.follow(None);
        assert!(own.rows.is_empty() && own.steps().is_empty());
    }
}
