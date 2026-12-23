//! Opt-in WebHID discovery and bounded tap correlation. Never writes device reports.
use serde::Deserialize;
use solidcraft_ui_egui::pen_detection::Capabilities;
use std::collections::BTreeMap;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Collection {
    usage_page: u16,
    usage: u16,
    children: Vec<Collection>,
    input_reports: Vec<Report>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Report {
    report_id: u8,
    items: Vec<Item>,
}

#[derive(Default, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(default, rename_all = "camelCase")]
struct Item {
    is_constant: bool,
    is_range: bool,
    usages: Vec<u32>,
    usage_minimum: u32,
    usage_maximum: u32,
    report_size: u32,
    report_count: u32,
    is_array: bool,
}

impl Item {
    fn has(&self, usage: u16) -> bool {
        let usage = (0x0D_u32 << 16) | u32::from(usage);
        !self.is_constant
            && (if self.is_range {
                (self.usage_minimum..=self.usage_maximum).contains(&usage) && self.usage_minimum >> 16 == 0x0D && self.usage_maximum >> 16 == 0x0D
            } else {
                self.usages.contains(&usage)
            })
    }
}

/// WebHID exposes parsed descriptor dictionaries, including children and usage ranges.
fn descriptor(text: &str) -> Option<Capabilities> {
    if text.len() > 262_144 {
        return None;
    }
    let collections: Vec<Collection> = serde_json::from_str(text).ok()?;
    let mut caps = Capabilities::default();
    let mut found = false;
    let mut pending: Vec<_> = collections.iter().map(|c| (c, false)).collect();
    let mut visited = 0;
    while let Some((collection, parent_pen)) = pending.pop() {
        visited += 1;
        if visited > 1024 {
            return None;
        }
        let pen = match (collection.usage_page, collection.usage) {
            // Touchscreen, touchpad, puck and finger collections are not pen capabilities,
            // even when nested under a shared digitizer collection.
            (0x0D, 0x04 | 0x05 | 0x21 | 0x22) | (0xFF00..=0xFFFF, _) => false,
            (0x0D, 0x01 | 0x02 | 0x20) => true,
            _ => parent_pen,
        };
        if pen {
            found |= collection.usage_page == 13 && matches!(collection.usage, 2 | 32);
            // Ancestor reports include child items. Subtract each immediate child's
            // multiset so identical fields declared here still count once per occurrence.
            let mut child_items = BTreeMap::<(u8, &Item), usize>::new();
            for report in collection.children.iter().flat_map(|child| &child.input_reports) {
                for item in &report.items {
                    *child_items.entry((report.report_id, item)).or_default() += 1;
                }
            }
            for report in &collection.input_reports {
                for item in &report.items {
                    if let Some(copies) = child_items.get_mut(&(report.report_id, item))
                        && *copies > 0
                    {
                        *copies -= 1;
                        continue;
                    }
                    caps.barrel |= item.has(0x44);
                    caps.secondary_barrel |= item.has(0x5A);
                    caps.eraser |= item.has(0x45);
                    caps.invert |= item.has(0x3C);
                    caps.in_range |= item.has(0x32);
                    caps.pressure |= item.has(0x30);
                    found |= caps != Capabilities::default() || item.has(0x42);
                }
            }
        }
        pending.extend(collection.children.iter().map(|c| (c, pen)));
    }
    found.then_some(caps)
}

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
pub use browser::install;

/// Both Chrome desktop backends share top-level collection filtering.
fn chooser_options(page_only: bool) -> serde_json::Value {
    if page_only { serde_json::json!({"filters": [{"usagePage": 13}]}) } else { serde_json::json!({"filters": [{"usagePage": 13, "usage": 2}]}) }
}

#[derive(Clone, Copy, Debug)]
struct Signal {
    report_id: u8,
    bit: u32,
    size: u32,
    tip: bool,
}

/// Input report offsets exclude the report ID, as WebHID's DataView does.
fn signals(text: &str) -> Vec<Signal> {
    if text.len() > 262_144 {
        return Vec::new();
    }
    let Ok(collections) = serde_json::from_str::<Vec<Collection>>(text) else {
        return Vec::new();
    };
    // Identify pen-owned fields before assigning offsets in top-level reports.
    // Parent reports repeat children, but touchscreen fields must never confirm a pen.
    let mut pen_items = Vec::new();
    let mut pending: Vec<_> = collections.iter().map(|c| (c, false)).collect();
    let mut visited = 0;
    while let Some((collection, parent_pen)) = pending.pop() {
        visited += 1;
        if visited > 1024 {
            return Vec::new();
        }
        let pen = match (collection.usage_page, collection.usage) {
            (13, 4 | 5 | 33 | 34) | (0xFF00..=0xFFFF, _) => false,
            (13, 1 | 2 | 32) => true,
            _ => parent_pen,
        };
        if pen {
            let mut child_items = BTreeMap::<(u8, &Item), usize>::new();
            for report in collection.children.iter().flat_map(|c| &c.input_reports) {
                for item in &report.items {
                    *child_items.entry((report.report_id, item)).or_default() += 1;
                }
            }
            for report in &collection.input_reports {
                for item in &report.items {
                    if let Some(count) = child_items.get_mut(&(report.report_id, item))
                        && *count > 0
                    {
                        *count -= 1;
                        continue;
                    }
                    pen_items.push((report.report_id, item));
                }
            }
        }
        pending.extend(collection.children.iter().map(|c| (c, pen)));
    }
    let mut signals = Vec::new();
    for collection in &collections {
        if collection.usage_page != 13 || !matches!(collection.usage, 1 | 2 | 32) {
            continue;
        }
        for report in &collection.input_reports {
            let mut offset = 0u32;
            for item in &report.items {
                let Some(bits) = item.report_size.checked_mul(item.report_count) else {
                    return Vec::new();
                };
                if bits > 524_288 {
                    return Vec::new();
                }
                let Some(next) = offset.checked_add(bits).filter(|n| *n <= 524_288) else {
                    return Vec::new();
                };
                if !item.is_array && (1..=32).contains(&item.report_size) && pen_items.contains(&(report.report_id, item)) {
                    for field in 0..item.report_count.min(4096) {
                        let usage = if item.is_range {
                            item.usage_minimum.checked_add(field).filter(|u| *u <= item.usage_maximum)
                        } else {
                            item.usages.get(field as usize).copied()
                        };
                        if !item.is_constant
                            && let Some(usage) = usage
                            && matches!(usage, 0x000D0042 | 0x000D0032)
                        {
                            // A duplicated tip field (e.g. a finger nested beside a pen) is
                            // ambiguous, so this layout cannot confirm a pen.
                            if signals.iter().any(|s: &Signal| s.report_id == report.report_id && s.tip == (usage == 0x000D0042)) {
                                return Vec::new();
                            }
                            signals.push(Signal {
                                report_id: report.report_id,
                                bit: offset + field * item.report_size,
                                size: item.report_size,
                                tip: usage == 0x000D0042,
                            });
                        }
                    }
                }
                offset = next;
            }
        }
    }
    signals
}

fn signal_value(signal: Signal, bytes: &[u8]) -> Option<bool> {
    let mut value = 0u32;
    for bit in 0..signal.size {
        let position = signal.bit.checked_add(bit)?;
        value |= u32::from((bytes.get((position / 8) as usize)? >> (position % 8)) & 1) << bit;
    }
    Some(value != 0)
}

#[derive(Default)]
struct TapMatcher {
    pointers: Vec<(f64, i32, Option<bool>)>,
    reports: Vec<(usize, f64, bool)>,
    last_tip: BTreeMap<usize, bool>,
    last_range: BTreeMap<usize, bool>,
}

impl TapMatcher {
    fn candidate_opened(&mut self) {
        self.pointers.clear();
        self.reports.clear();
    }

    fn pointer(&mut self, time: f64, id: i32, down: Option<bool>) {
        if time.is_finite() && self.pointers.len() < 32 {
            self.pointers.push((time, id, down));
        }
    }

    fn report(&mut self, candidate: usize, time: f64, layout: &[Signal], report_id: u8, bytes: &[u8]) {
        if !time.is_finite() || self.reports.len() >= 256 {
            return;
        }
        // A digitizer may put proximity and contact in separate report IDs.
        for signal in layout.iter().filter(|s| !s.tip && s.report_id == report_id) {
            let Some(in_range) = signal_value(*signal, bytes) else {
                return;
            };
            self.last_range.insert(candidate, in_range);
        }
        let Some(tip) = layout.iter().find(|s| s.tip && s.report_id == report_id).and_then(|s| signal_value(*s, bytes)) else {
            return;
        };
        if tip && layout.iter().any(|s| !s.tip) && self.last_range.get(&candidate) != Some(&true) {
            return;
        }
        let previous = self.last_tip.insert(candidate, tip).unwrap_or(false);
        if previous != tip {
            self.reports.push((candidate, time, tip));
        }
    }

    fn winner(&self, candidates: usize) -> Option<usize> {
        // A complete down/up tap must have matching report transitions; hover or a
        // steady report stream is insufficient. All timestamps use performance.now().
        let mut pending = BTreeMap::new();
        let mut taps = Vec::new();
        for &(time, id, down) in &self.pointers {
            match down {
                Some(true) => {
                    pending.insert(id, time);
                }
                Some(false) => {
                    if let Some(start) = pending.remove(&id) {
                        taps.push((start, time));
                    }
                }
                None => {
                    pending.remove(&id);
                }
            }
        }
        for (down_time, up_time) in taps.into_iter().rev() {
            if up_time <= down_time || up_time - down_time > 2000.0 {
                continue;
            }
            let mut winners = (0..candidates).filter(|candidate| {
                let mut report_down = None;
                self.reports.iter().any(|(c, time, tip)| {
                    if c != candidate {
                        return false;
                    }
                    if *tip {
                        report_down = Some(*time);
                        return false;
                    }
                    report_down.is_some_and(|contact| *time > contact && (contact - down_time).abs() <= 80.0 && (time - up_time).abs() <= 80.0)
                })
            });
            if let Some(first) = winners.next() {
                return winners.next().is_none().then_some(first);
            }
        }
        None
    }
}

fn combined_capabilities(caps: impl Iterator<Item = Capabilities>) -> Capabilities {
    caps.fold(Capabilities::default(), |mut all, caps| {
        all.barrel |= caps.barrel;
        all.secondary_barrel |= caps.secondary_barrel;
        all.eraser |= caps.eraser;
        all.invert |= caps.invert;
        all.in_range |= caps.in_range;
        all.pressure |= caps.pressure;
        all
    })
}

/// Permissions supply the candidate set. Descriptor equality is only safe when unique:
/// WebHID intentionally exposes no persistent per-device identifier to a website.
fn remembered_index(saved: &str, descriptors: &[String]) -> Option<usize> {
    let mut matches = descriptors.iter().enumerate().filter(|(_, text)| text.as_str() == saved);
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

fn tap_result(caps: Vec<Capabilities>, winner: Option<usize>, refused: bool) -> solidcraft_ui_egui::pen_detection::Reply {
    use solidcraft_ui_egui::pen_detection::Reply;
    match winner.and_then(|index| caps.get(index)).copied() {
        Some(caps) => Reply::Matched(caps),
        None => Reply::Choices { candidates: caps, refused },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_finds_unpressed_pen_buttons_and_axes_in_children() {
        let caps = descriptor(r#"[{"usagePage":13,"usage":2,"children":[{"usagePage":13,"usage":32,"inputReports":[{"items":[{"usages":[852036,852058,852037,852028,852018,852016]}]}]}]}]"#).unwrap();
        assert_eq!(caps, Capabilities { barrel: true, secondary_barrel: true, eraser: true, invert: true, in_range: true, pressure: true });
    }

    #[test]
    fn shared_digitizer_does_not_assign_finger_or_puck_axes_to_a_pen() {
        // WebHID repeats each child's items in the ancestor's reports.
        let caps = descriptor(r#"[{"usagePage":13,"usage":1,"inputReports":[{"reportId":7,"items":[{"usages":[852016]},{"usages":[852018]},{"usages":[852028]},{"usages":[852036]}]}],"children":[{"usagePage":13,"usage":34,"inputReports":[{"reportId":7,"items":[{"usages":[852016]}]}]},{"usagePage":13,"usage":33,"inputReports":[{"reportId":7,"items":[{"usages":[852018]}]}]},{"usagePage":65280,"usage":1,"inputReports":[{"reportId":7,"items":[{"usages":[852028]}]}]},{"usagePage":13,"usage":32,"inputReports":[{"reportId":7,"items":[{"usages":[852036]}]}]}]}]"#).unwrap();
        assert_eq!(caps, Capabilities { barrel: true, ..Default::default() });
        assert_eq!(descriptor(r#"[{"usagePage":13,"usage":33,"inputReports":[{"items":[{"usages":[852018]}]}]}]"#), None);
    }

    #[test]
    fn subtracting_child_copies_preserves_identical_direct_pen_fields() {
        let caps = descriptor(r#"[{"usagePage":13,"usage":2,"inputReports":[{"reportId":7,"items":[{"usages":[852016]},{"usages":[852016]},{"usages":[852036]}]}],"children":[{"usagePage":13,"usage":34,"inputReports":[{"reportId":7,"items":[{"usages":[852016]}]}]},{"usagePage":13,"usage":32,"inputReports":[{"reportId":7,"items":[{"usages":[852036]}]}]}]}]"#).unwrap();
        assert_eq!(caps, Capabilities { barrel: true, pressure: true, ..Default::default() });
    }

    #[test]
    fn selected_interfaces_keep_their_own_capabilities() {
        use solidcraft_ui_egui::pen_detection::Reply;
        let touch = r#"[{"usagePage":13,"usage":4,"inputReports":[{"items":[{"usages":[852016]}]}]}]"#;
        let barrel = r#"[{"usagePage":13,"usage":2,"inputReports":[{"items":[{"usages":[852036]}]}]}]"#;
        let secondary = r#"[{"usagePage":13,"usage":2,"inputReports":[{"items":[{"usages":[852058,852037]}]}]}]"#;
        assert_eq!(descriptor(touch), None);
        let caps = vec![descriptor(barrel).unwrap(), descriptor(secondary).unwrap()];
        assert_eq!(tap_result(caps.clone(), Some(0), false), Reply::Matched(Capabilities { barrel: true, ..Default::default() }));
        assert_eq!(tap_result(caps, Some(1), false), Reply::Matched(Capabilities { secondary_barrel: true, eraser: true, ..Default::default() }));
    }

    #[test]
    fn descriptor_handles_ranges_but_ignores_padding_touch_and_vendor_usages() {
        let caps = descriptor(r#"[{"usagePage":13,"usage":1,"inputReports":[{"items":[{"isRange":true,"usageMinimum":852036,"usageMaximum":852037},{"isConstant":true,"usages":[852058]},{"usages":[4294901850]}]}]},{"usagePage":13,"usage":4,"inputReports":[{"items":[{"usages":[852058]}]}]}]"#).unwrap();
        assert!(caps.barrel && caps.eraser);
        assert!(!caps.secondary_barrel);
        assert_eq!(descriptor("[]"), None);
        assert_eq!(descriptor("bad"), None);
        assert_eq!(descriptor(&" ".repeat(262_145)), None);
    }
    #[test]
    fn chooser_filters_are_collection_usage_then_page_only() {
        assert_eq!(chooser_options(false), serde_json::json!({"filters":[{"usagePage":13,"usage":2}]}));
        assert_eq!(chooser_options(true), serde_json::json!({"filters":[{"usagePage":13}]}));
    }

    fn tap_layout() -> Vec<Signal> {
        signals(
            r#"[{"usagePage":13,"usage":2,"inputReports":[{"reportId":3,"items":[{"isConstant":true,"reportSize":3,"reportCount":1},{"reportSize":1,"reportCount":2,"usages":[852034,852018]}]}]}]"#,
        )
    }

    #[test]
    fn tap_requires_tip_edges_in_range_and_both_pointer_edges() {
        let layout = tap_layout();
        let mut matcher = TapMatcher::default();
        matcher.pointer(1000.0, 1, Some(true));
        matcher.pointer(1100.0, 1, Some(false));
        matcher.report(0, 1005.0, &layout, 3, &[0b0001_1000]);
        assert_eq!(matcher.winner(2), None);
        matcher.report(0, 1095.0, &layout, 3, &[0b0001_0000]);
        assert_eq!(matcher.winner(2), Some(0));
        matcher.report(1, 1005.0, &layout, 3, &[0b0001_1000]);
        matcher.report(1, 1095.0, &layout, 3, &[0b0001_0000]);
        assert_eq!(matcher.winner(2), None, "simultaneous candidates are ambiguous");
    }

    #[test]
    fn hover_wrong_report_short_packet_and_distant_activity_do_not_match() {
        for (report_id, data, time) in
            [(3, vec![16], 1005.0), (4, vec![24], 1005.0), (3, vec![], 1005.0), (3, vec![8], 1005.0), (3, vec![24], 1300.0)]
        {
            let mut matcher = TapMatcher::default();
            matcher.pointer(1000.0, 1, Some(true));
            matcher.pointer(1100.0, 1, Some(false));
            matcher.report(0, time, &tap_layout(), report_id, &data);
            matcher.report(0, 1100.0, &tap_layout(), 3, &[16]);
            assert_eq!(matcher.winner(1), None);
        }
    }

    #[test]
    fn open_refusal_returns_separate_descriptor_choices_without_guessing() {
        use solidcraft_ui_egui::pen_detection::{Reply, label_key};
        let caps = vec![Capabilities { barrel: true, secondary_barrel: true, eraser: true, ..Default::default() }, Capabilities::default()];
        assert_eq!(tap_result(caps.clone(), None, true), Reply::Choices { candidates: caps.clone(), refused: true });
        assert_eq!(label_key(caps[0]), "ui.pen_tap_label_2_eraser");
        assert_eq!(label_key(caps[1]), "ui.pen_tap_label_0");
        assert_eq!(tap_result(caps.clone(), Some(0), false), Reply::Matched(caps[0]));
        for (barrel, secondary_barrel, eraser, key) in [
            (true, false, false, "ui.pen_tap_label_1"),
            (true, true, false, "ui.pen_tap_label_2"),
            (false, false, true, "ui.pen_tap_label_0_eraser"),
            (false, true, true, "ui.pen_tap_label_1_eraser"),
        ] {
            assert_eq!(label_key(Capabilities { barrel, secondary_barrel, eraser, ..Default::default() }), key);
        }
    }

    #[test]
    fn restore_requires_a_unique_current_permission_descriptor() {
        assert_eq!(remembered_index("pen", &["touch".into(), "pen".into()]), Some(1));
        assert_eq!(remembered_index("pen", &["touch".into()]), None);
        assert_eq!(remembered_index("pen", &["pen".into(), "pen".into()]), None);
    }
    #[test]
    fn touch_tip_and_hostile_report_offsets_cannot_confirm_a_pen() {
        let touch = r#"[{"usagePage":13,"usage":2,"inputReports":[{"items":[{"reportSize":1,"reportCount":1,"usages":[852034]}]}],"children":[{"usagePage":13,"usage":34,"inputReports":[{"items":[{"reportSize":1,"reportCount":1,"usages":[852034]}]}]}]}]"#;
        assert!(signals(touch).is_empty());
        let hostile =
            r#"[{"usagePage":13,"usage":2,"inputReports":[{"items":[{"reportSize":4294967295,"reportCount":4294967295,"usages":[852034]}]}]}]"#;
        assert!(signals(hostile).is_empty());
        assert_eq!(descriptor(r#"[{"usagePage":13,"usage":2}]"#), Some(Capabilities::default()));
    }
    #[test]
    fn a_release_before_the_reported_press_is_not_a_complete_tap() {
        let mut matcher = TapMatcher::default();
        matcher.pointer(1000.0, 1, Some(true));
        matcher.pointer(1010.0, 1, Some(false));
        matcher.report(0, 900.0, &tap_layout(), 3, &[24]);
        matcher.report(0, 940.0, &tap_layout(), 3, &[16]);
        matcher.report(0, 1070.0, &tap_layout(), 3, &[24]);
        assert_eq!(matcher.winner(1), None, "two different contacts must not be joined across the pointer tap");
    }
    #[test]
    fn proximity_in_a_separate_report_must_confirm_contact() {
        let layout = [Signal { report_id: 3, bit: 0, size: 1, tip: true }, Signal { report_id: 4, bit: 0, size: 1, tip: false }];
        for in_range in [false, true] {
            let mut matcher = TapMatcher::default();
            matcher.pointer(1000.0, 1, Some(true));
            matcher.pointer(1100.0, 1, Some(false));
            matcher.report(0, 900.0, &layout, 4, &[u8::from(in_range)]);
            matcher.report(0, 1005.0, &layout, 3, &[1]);
            matcher.report(0, 1095.0, &layout, 3, &[0]);
            assert_eq!(matcher.winner(1), in_range.then_some(0));
        }
    }
    #[test]
    fn wide_unrelated_fields_preserve_the_contact_bit_offsets() {
        let layout = signals(
            r#"[{"usagePage":13,"usage":2,"inputReports":[{"reportId":3,"items":[{"isConstant":true,"reportSize":64,"reportCount":1},{"reportSize":1,"reportCount":2,"usages":[852034,852018]}]}]}]"#,
        );
        let mut matcher = TapMatcher::default();
        matcher.pointer(1000.0, 1, Some(true));
        matcher.pointer(1100.0, 1, Some(false));
        matcher.report(0, 1005.0, &layout, 3, &[0, 0, 0, 0, 0, 0, 0, 0, 3]);
        matcher.report(0, 1095.0, &layout, 3, &[0, 0, 0, 0, 0, 0, 0, 0, 2]);
        assert_eq!(matcher.winner(1), Some(0));
    }
    #[test]
    fn a_later_tap_can_disambiguate_interfaces() {
        let mut matcher = TapMatcher::default();
        matcher.pointer(1000.0, 1, Some(true));
        matcher.pointer(1100.0, 1, Some(false));
        for candidate in 0..2 {
            matcher.report(candidate, 1005.0, &tap_layout(), 3, &[24]);
            matcher.report(candidate, 1095.0, &tap_layout(), 3, &[16]);
        }
        assert_eq!(matcher.winner(2), None);
        matcher.pointer(2000.0, 1, Some(true));
        matcher.pointer(2100.0, 1, Some(false));
        matcher.report(0, 2005.0, &tap_layout(), 3, &[24]);
        matcher.report(0, 2095.0, &tap_layout(), 3, &[16]);
        assert_eq!(matcher.winner(2), Some(0));
    }

    #[test]
    fn cancelled_and_unrelated_pointer_edges_do_not_make_a_tap() {
        for cancelled in [false, true] {
            let mut matcher = TapMatcher::default();
            matcher.pointer(1000.0, 1, Some(true));
            if cancelled {
                matcher.pointer(1050.0, 1, None);
            }
            matcher.pointer(1100.0, if cancelled { 1 } else { 2 }, Some(false));
            matcher.report(0, 1005.0, &tap_layout(), 3, &[24]);
            matcher.report(0, 1095.0, &tap_layout(), 3, &[16]);
            assert_eq!(matcher.winner(1), None);
            matcher.pointer(2000.0, 2, Some(true));
            matcher.pointer(2100.0, 2, Some(false));
            matcher.report(0, 2005.0, &tap_layout(), 3, &[24]);
            matcher.report(0, 2095.0, &tap_layout(), 3, &[16]);
            assert_eq!(matcher.winner(1), Some(0));
        }
    }

    #[test]
    fn opening_another_interface_discards_early_taps_and_reports() {
        let mut matcher = TapMatcher::default();
        matcher.pointer(1000.0, 1, Some(true));
        matcher.report(0, 1005.0, &tap_layout(), 3, &[24]);
        matcher.candidate_opened();
        matcher.pointer(1100.0, 1, Some(false));
        matcher.report(0, 1095.0, &tap_layout(), 3, &[16]);
        assert_eq!(matcher.winner(2), None);
        matcher.pointer(2000.0, 1, Some(true));
        matcher.pointer(2100.0, 1, Some(false));
        for candidate in 0..2 {
            matcher.report(candidate, 2005.0, &tap_layout(), 3, &[24]);
            matcher.report(candidate, 2095.0, &tap_layout(), 3, &[16]);
        }
        assert_eq!(matcher.winner(2), None);
    }

    #[test]
    fn descriptor_detection_combines_selected_interfaces() {
        let caps = combined_capabilities(
            [
                Capabilities { barrel: true, pressure: true, ..Default::default() },
                Capabilities { secondary_barrel: true, eraser: true, ..Default::default() },
            ]
            .into_iter(),
        );
        assert_eq!(caps, Capabilities { barrel: true, pressure: true, secondary_barrel: true, eraser: true, ..Default::default() });
    }

    #[test]
    fn opening_another_candidate_keeps_the_current_proximity_state() {
        let layout = [Signal { report_id: 3, bit: 0, size: 1, tip: true }, Signal { report_id: 4, bit: 0, size: 1, tip: false }];
        let mut matcher = TapMatcher::default();
        matcher.report(0, 900.0, &layout, 4, &[1]);
        matcher.candidate_opened();
        matcher.pointer(1000.0, 1, Some(true));
        matcher.pointer(1100.0, 1, Some(false));
        matcher.report(0, 1005.0, &layout, 3, &[1]);
        matcher.report(0, 1095.0, &layout, 3, &[0]);
        assert_eq!(matcher.winner(2), Some(0));
    }
}
