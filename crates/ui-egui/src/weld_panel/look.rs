//! Process textures and the six spot appearance specimens.
use super::*;
use crate::tool_form::{Accessory, Content, Control, Field, Numeric, Report, Swatch};
use crate::weld_panel::symbol::{bead_colour, hex, look as symbol_look};

/// The colours a click picks, after the usual one.
const COLOURS: [(&str, [u8; 3]); 8] = [
    ("Steel", [138, 145, 153]),
    ("Black", [32, 34, 38]),
    ("White", [240, 242, 245]),
    ("Yellow", [245, 203, 45]),
    ("Orange", [240, 130, 30]),
    ("Red", [200, 30, 30]),
    ("Green", [47, 150, 82]),
    ("Purple", [130, 80, 180]),
];

/// The swatches of colour box `id`: the `usual` colour, which leaves the box empty, then
/// [`COLOURS`].
fn swatches(id: &str, current: Option<[u8; 3]>, usual: (&str, [u8; 3])) -> Vec<Swatch> {
    let swatch = |name: &str, [r, g, b]: [u8; 3], selected: bool| Swatch {
        key: format!("{id}:{name}"),
        rgba: [r, g, b, 255],
        tip: name.into(),
        enabled: true,
        selected,
        target: Some(format!("{id}:{name}")),
    };
    std::iter::once(swatch(usual.0, usual.1, current.is_none()))
        .chain(COLOURS.iter().map(|(name, c)| swatch(name, *c, current == Some(*c))))
        .collect()
}

/// The colour box's text after a swatch was clicked (`chosen`), or the colour field moved from
/// `before` to `after`.
fn take_colour(text: &mut String, id: &str, chosen: Option<&str>, before: [u8; 3], after: [u8; 3]) {
    if let Some(name) = chosen.and_then(|key| key.strip_prefix(id)).and_then(|key| key.strip_prefix(':')) {
        // the usual colour is none of the list
        *text = COLOURS.iter().find(|(n, _)| *n == name).map(|(_, c)| hex(*c)).unwrap_or_default();
    } else if after != before {
        *text = hex(after);
    }
}

// Name, stable ISO 4063 number, process family, by number: the order the picker lists them in.
// Checked-only proposals are excluded.
const PROCESSES: &[(&str, &str, &str)] = &[
    ("ui.weld.process.15", "15", "ui.weld.process.group.arc"),
    ("ui.weld.process.21", "21", "ui.weld.process.group.resistance"),
    ("ui.weld.process.22", "22", "ui.weld.process.group.resistance"),
    ("ui.weld.process.23", "23", "ui.weld.process.group.resistance"),
    ("ui.weld.process.24", "24", "ui.weld.process.group.resistance"),
    ("ui.weld.process.25", "25", "ui.weld.process.group.resistance"),
    ("ui.weld.process.41", "41", "ui.weld.process.group.solid"),
    ("ui.weld.process.42", "42", "ui.weld.process.group.solid"),
    ("ui.weld.process.fsw", "43", "ui.weld.process.group.solid"),
    ("ui.weld.process.45", "45", "ui.weld.process.group.solid"),
    ("ui.weld.process.47", "47", "ui.weld.process.group.solid"),
    ("ui.weld.process.48", "48", "ui.weld.process.group.solid"),
    ("ui.weld.process.51", "51", "ui.weld.process.group.beam"),
    ("ui.weld.process.laser", "52", "ui.weld.process.group.beam"),
    ("ui.weld.process.71", "71", "ui.weld.process.group.other"),
    ("ui.weld.process.72", "72", "ui.weld.process.group.other"),
    ("ui.weld.process.78", "78", "ui.weld.process.group.stud"),
    ("ui.weld.process.stick", "111", "ui.weld.process.group.arc"),
    ("ui.weld.process.114", "114", "ui.weld.process.group.arc"),
    ("ui.weld.process.saw", "121", "ui.weld.process.group.arc"),
    ("ui.weld.process.131", "131", "ui.weld.process.group.arc"),
    ("ui.weld.process.135", "135", "ui.weld.process.group.arc"),
    ("ui.weld.process.136", "136", "ui.weld.process.group.arc"),
    ("ui.weld.process.138", "138", "ui.weld.process.group.arc"),
    ("ui.weld.process.tig", "141", "ui.weld.process.group.arc"),
    ("ui.weld.process.185", "185", "ui.weld.process.group.arc"),
    ("ui.weld.process.311", "311", "ui.weld.process.group.gas"),
    ("ui.weld.process.425", "425", "ui.weld.process.group.solid"),
    ("ui.weld.process.441", "441", "ui.weld.process.group.solid"),
    ("ui.weld.process.442", "442", "ui.weld.process.group.solid"),
    ("ui.weld.process.451", "451", "ui.weld.process.group.solid"),
    ("ui.weld.process.493", "493", "ui.weld.process.group.solid"),
];

pub(in crate::weld_panel) fn numbers(kind: WeldType) -> &'static [&'static str] {
    match kind {
        WeldType::Fillet => &["111", "114", "121", "131", "135", "136", "138", "141", "15", "311", "51", "52"],
        WeldType::Butt => &[
            "111", "114", "121", "131", "135", "136", "138", "141", "15", "311", "51", "52", "42", "43", "185", "24", "25", "45", "47", "48", "71",
            "72",
        ],
        WeldType::Edge => &["141", "131", "135", "311", "15", "52"],
        WeldType::Plug | WeldType::Tack => &["111", "131", "135", "141"],
        WeldType::Spot => &["21", "23", "52", "51", "41", "135", "141"],
        WeldType::Seam => &["22", "52", "51", "41", "43", "135", "141"],
        WeldType::Stud => &["78"],
        // (the processes that weld the whole face at once; 42 stands for its variants 421 to 426)
        WeldType::Interface => &["24", "25", "42", "425", "45", "451", "47", "48", "185", "441", "442", "493"],
        WeldType::Surfacing => &["111", "114", "121", "131", "135", "136", "138", "141", "15", "52", "441"],
    }
}

/// The processes a weld of this kind can be made with, as (ISO 4063 number, name), in the order
/// the process picker lists them.
pub(in crate::weld_panel) fn named(kind: WeldType) -> Vec<(&'static str, &'static str)> {
    let allowed = numbers(kind);
    PROCESSES.iter().filter(|(_, number, _)| allowed.contains(number)).map(|(name, number, _)| (*number, tr(name))).collect()
}

pub(super) fn process(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    group(host, "process", |sink| {
        let allowed = numbers(state.weld_type);
        let current = PROCESSES.iter().find(|(_, number, _)| *number == state.process).map_or(state.process.as_str(), |(name, _, _)| tr(name));
        // Keep the process family visible within the common searchable picker.
        let names: Vec<_> = PROCESSES
            .iter()
            .filter(|(_, number, _)| allowed.contains(number))
            .map(|(name, number, family)| (*number, format!("{} · {}", tr(name), tr(family))))
            .collect();
        let options = names.iter().map(|(number, name)| (*number, name.as_str(), None)).collect();
        let mut chosen = None;
        render(
            sink,
            [Field::control(
                "process",
                Control::Search {
                    id: "process",
                    label: tr!("ui.weld.section.process"),
                    current,
                    filter: &mut state.process_search,
                    options,
                    custom: None,
                    pending: None,
                    font_preview: None,
                    chosen: &mut chosen,
                },
            )
            .with_help(tr!("ui.weld.process.search"))],
        );
        if let Some(number) = chosen {
            state.process = number;
        }
        if let Some(id) = builds_as(state.weld_type, &state.process) {
            render(sink, [Field::hint("builds_as", tr(id))]);
        }
    });
}

/// What a spot or seam builds as for its ISO 4063 process (T293's dispatch): 23 projection
/// (spots only); 1x arc, 51 electron beam and 52 laser a fusion weld (a fusion seam over a web:
/// stake), as a friction stir seam (43) does; 2x resistance, as 41 ultrasonic does.
pub(in crate::weld_panel) fn builds_as(kind: WeldType, process: &str) -> Option<&'static str> {
    if !matches!(kind, WeldType::Spot | WeldType::Seam) {
        return None;
    }
    let seam = kind == WeldType::Seam;
    let group = process.split(['+', '-']).next().unwrap_or("").trim();
    Some(if group == "23" {
        if seam { "ui.weld.builds_as.none" } else { "ui.weld.builds_as.projection" }
    } else if group.starts_with('1') || group.starts_with("51") || group.starts_with("52") || (seam && group.starts_with("43")) {
        if seam { "ui.weld.builds_as.fusion_seam" } else { "ui.weld.builds_as.fusion" }
    } else if group.is_empty() || group.starts_with('2') || group.starts_with("41") {
        "ui.weld.builds_as.resistance"
    } else {
        "ui.weld.builds_as.none"
    })
}

#[allow(dead_code)]
fn texture_index(number: &str) -> Option<usize> {
    match number {
        "111" => Some(2),
        "121" => Some(3),
        "131" | "135" | "136" | "138" => Some(0),
        "141" => Some(1),
        "51" | "52" => Some(4),
        "42" | "43" => Some(5),
        _ => None,
    }
}

/// A fillet or groove weld built pass by pass, a section of its own closed until asked for (pg2
/// group 5): the pass height, the number of passes and how the layers lie. With none set, a weld
/// taller than one pass lays is laid in passes by itself, from the standard's limits
/// (`solidcraft_engine::doc::weld_passes::pass_limits`), and says so in a notice.
pub(super) fn passes(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    if !state.passes_shown_for() {
        return;
    }
    // what the standard lets one pass lay with this process and position, for the closed row
    // and the pass height's placeholder (English for now)
    let fillet = state.weld_type == WeldType::Fillet;
    let position = (!state.position.trim().is_empty()).then_some(state.position.trim());
    let limits = solidcraft_engine::doc::weld_passes::pass_limits(Some(&state.process), position, fillet);
    let label = if state.passes_shown && !state.passes_layout.trim().is_empty() {
        format!("Multiple passes: {}", state.passes_layout.trim())
    } else if !state.pass_height.trim().is_empty() {
        format!("Multiple passes: layers {} {}", state.pass_height.trim(), state.unit.0)
    } else {
        "Multiple passes: by the standard".to_owned()
    };
    let placeholder = limits.map(|l| state.shown(l.fill)).unwrap_or_default();
    group_titled(host, "passes", "Multiple passes", |sink| {
        render(
            sink,
            [Field::accessory("passes_open", crate::tool_form::Accessory::Disclosure { label: &label, expanded: &mut state.passes_open })
                .target("weld:passes")],
        );
        if !state.passes_open {
            return;
        }
        let standard = match limits {
            Some(l) if fillet => {
                format!("One pass lays a fillet leg of up to {:.0} mm here ({}); a larger weld is laid in passes by itself.", l.fillet, l.table)
            }
            Some(l) => format!(
                "One pass lays up to {:.0} mm at the root and {:.0} mm a layer over it here ({}); a taller weld is laid in passes by itself.",
                l.root, l.fill, l.table
            ),
            None => "The standard gives no single-pass limit for this process: the weld is one pass unless set here.".to_owned(),
        };
        // how the layers lie is asked of a weld that is more than one pass, stacked or side by side; set side
        // by side, which may leave one pass, it can be set back
        let layered = state.passes_vertical == 1 || state.layers_matter;
        let mut rows = vec![Field::hint("passes_standard", &standard)];
        // (passes set by their number are as high as that makes them)
        if !state.passes_shown {
            rows.push(Field::text("pass_height", "Pass height", &mut state.pass_height, &placeholder));
        }
        if layered {
            let ways = &["Stacked (horizontal)", "Side by side (vertical)"];
            rows.push(Field::choice("passes_vertical", "Layers", &mut state.passes_vertical, ways));
        }
        rows.push(Field::toggle("passes", "Set the passes", &mut state.passes_shown));
        render(sink, rows);
        if state.passes_shown {
            // a first layout to see passes at once: three layers stacked up through the weld
            if state.passes_layout.trim().is_empty() {
                state.passes_layout = if fillet { "1, 2" } else { "3" }.into();
            }
            render(
                sink,
                [
                    Field::text("passes_layout", "Number of passes", &mut state.passes_layout, "3"),
                    Field::hint(
                        "passes_layout_hint",
                        "One number: that many layers, one pass each, root first. A list (1, 2, 3): the passes side by side in each layer.",
                    ),
                ],
            );
        }
    });
}

/// One own tolerance value as its box shows it.
struct OwnValue {
    key: &'static str,
    name: &'static str,
    unit: String,
    /// The standard's value, greyed in the empty box; a word where that goes by the parts' sizes.
    placeholder: String,
    /// The row of the standard the empty box stands for.
    help: String,
    text: String,
}

/// The weld's own tolerance values (Q190, W645), a section closed until asked for: how far off the joint, or its face,
/// may be before the weld tells, in place of its standard's.
pub(super) fn tolerances(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    use solidcraft_engine::doc::weld_tolerance::Deviation;
    let length = if state.unit.0 == "mm" { tr!("ui.weld.mm").to_owned() } else { state.unit.0.clone() };
    let value = |(deviation, weld_type, groove): (Deviation, &'static str, &'static str)| {
        let weld = solidcraft_engine::doc::weld::WeldSettings {
            weld_type: weld_type.to_owned(),
            groove: groove.to_owned(),
            symbol_standard: state.symbol_standard.clone(),
            quality: Some(state.quality.trim().to_owned()).filter(|quality| !quality.is_empty()),
            ..Default::default()
        };
        let (silent, source) = weld.standard_band(deviation).unwrap_or((None, ""));
        let tilt = deviation == Deviation::Tilt;
        let shown = silent.map(|v| if tilt { format!("{v}") } else { state.shown(v) });
        OwnValue {
            key: deviation.key(),
            name: tr(match deviation {
                Deviation::Gap => "ui.weld.tolerances.gap",
                Deviation::Overlap => "ui.weld.tolerances.overlap",
                Deviation::Tilt => "ui.weld.tolerances.tilt",
                Deviation::Drift => "ui.weld.tolerances.drift",
                Deviation::Toe => "ui.weld.tolerances.toe",
                Deviation::Misalignment => "ui.weld.tolerances.misalignment",
                Deviation::Convexity => "ui.weld.tolerances.convexity",
                Deviation::Concavity => "ui.weld.tolerances.concavity",
            }),
            unit: if tilt { "°".to_owned() } else { length.clone() },
            placeholder: shown.unwrap_or_else(|| tr!("ui.weld.tolerances.empty").to_owned()),
            help: tr!("ui.weld.tolerances.empty_is", source = source),
            text: state.tolerances.get(deviation.key()).cloned().unwrap_or_default(),
        }
    };
    let mut values: Vec<OwnValue> = state.tolerances_asked().into_iter().map(value).collect();
    if values.is_empty() {
        return;
    }
    let own: Vec<String> = values.iter().filter(|v| !v.text.trim().is_empty()).map(|v| format!("{} {} {}", v.name, v.text.trim(), v.unit)).collect();
    let label =
        if own.is_empty() { tr!("ui.weld.tolerances.by_standard").to_owned() } else { tr!("ui.weld.tolerances.own", values = &own.join(", ")) };
    group(host, "tolerances", |sink| {
        render(
            sink,
            [Field::accessory("tolerances_open", Accessory::Disclosure { label: &label, expanded: &mut state.tolerances_open })
                .target("weld:tolerances")],
        );
        if !state.tolerances_open {
            return;
        }
        render(sink, [Field::hint("tolerances_hint", tr!("ui.weld.tolerances.hint"))]);
        for v in &mut values {
            let id = format!("tolerance_{}", v.key);
            let edited = Accessory::Dimension { label: Some(v.name), value: &mut v.text, placeholder: &v.placeholder, unit: &v.unit, focus: false };
            render(sink, [Field::accessory(&id, edited).with_help(&v.help)]);
            // (one emptied stays, empty: it takes a saved weld's value off)
            if !v.text.is_empty() || state.tolerances.contains_key(v.key) {
                state.tolerances.insert(v.key.to_owned(), v.text.clone());
            }
        }
    });
}

/// What a resistance seam shows (T353): its marks, the nugget between its two sheets, or both, and
/// how deep the nugget goes. English for now, as the rest of the panel's new rows.
fn seam_look(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    // the spot's looks that say the same: A marks, C marks and ball, B ball
    const AS_SPOT: [usize; 3] = [0, 2, 1];
    let current = AS_SPOT.iter().position(|look| *look == state.spot_look).unwrap_or(0);
    let mut selected = current;
    render(sink, [Field::choice("seam_look", "Look", &mut selected, &["Marks", "Marks + nugget", "Nugget"])]);
    if selected != current {
        state.spot_look = AS_SPOT.get(selected).copied().unwrap_or(0);
    }
    if state.nugget_drawn() {
        render(sink, [Field::text("nugget_depth", "Nugget depth, % of each sheet", &mut state.nugget_depth, "50")]);
    }
}

/// How a resistance seam is laid (Q110): one band, or single spots at a pitch.
fn seam_laid(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    let ways = [tr!("ui.weld.seam_row.band"), tr!("ui.weld.seam_row.spots")];
    render(sink, [Field::choice("seam_row", tr!("ui.weld.seam_row"), &mut state.seam_row, &ways)]);
    if state.seam_row == 1 {
        let unit = if state.unit.0 == "mm" { tr!("ui.weld.mm").to_owned() } else { state.unit.0.clone() };
        let pitch =
            Accessory::Dimension { label: Some(tr!("ui.weld.seam_pitch")), value: &mut state.seam_pitch, placeholder: "", unit: &unit, focus: false };
        render(sink, [Field::accessory("seam_pitch", pitch).with_help(tr!("ui.weld.seam_pitch.help"))]);
    }
}

/// The melted zone of a fusion spot or seam: its shape, by its process unless chosen (Q132), and how deep
/// it reaches into the last sheet (Q133).
fn fusion_zone(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    let shapes = [tr!("ui.weld.fusion_shape.straight"), tr!("ui.weld.fusion_shape.tapered")];
    // (an arc's own is straight, a beam's and friction stir's tapered: shown chosen, and kept as the process's)
    let own = usize::from(!state.process.trim().starts_with('1'));
    let built = state.fusion_shape.checked_sub(1).unwrap_or(own);
    let mut selected = built;
    render(sink, [Field::choice("fusion_shape", tr!("ui.weld.fusion_shape"), &mut selected, &shapes)]);
    if selected != built {
        state.fusion_shape = if selected == own { 0 } else { selected + 1 };
    }
    if state.fusion_depth_offered() {
        render(
            sink,
            [Field::text("fusion_depth", tr!("ui.weld.fusion_depth"), &mut state.fusion_depth, "50").with_help(tr!("ui.weld.fusion_depth.help"))],
        );
    }
}

/// How a resistance spot or seam looks; the other types have nothing to choose here (their bead is
/// as built).
pub(super) fn show(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    state.penetration_shown = false;
    if !state.passes_shown_for() {
        state.passes_shown = false;
    }
    let told = state.nugget_told();
    if state.row_offered() || state.nugget_offered() || told.is_some() {
        group(host, "look", |sink| {
            if state.row_offered() {
                seam_laid(sink, state);
            }
            if state.nugget_offered() {
                seam_look(sink, state);
            }
            if let Some(told) = told {
                render(sink, [Field::hint("seam_marks_only", told)]);
            }
        });
    }
    if state.melts_sheets() {
        group(host, "look", |sink| fusion_zone(sink, state));
    }
    // n (e) on the symbol of studs and round plugs, as of spots below (ISO 2553:2019 5.6, 5.11)
    if symbol::laid_in_a_row(state) {
        group(host, "look", |sink| {
            render(sink, [Field::toggle("spots_grouped", tr!("ui.weld.one_symbol_row"), &mut state.spots_grouped)]);
        });
    }
    if state.weld_type != WeldType::Spot {
        return;
    }
    // the six looks are a resistance spot's; a projection or a fusion spot has its own shape
    let resistance = state.presses_sheets();
    // (spots that lie unevenly have a symbol each: there is nothing to choose)
    let in_a_row = symbol::spots_in_a_row(state);
    if !resistance && !in_a_row {
        return;
    }
    group(host, "look", |sink| {
        if resistance {
            // a ball is drawn between two sheets only (B, C)
            let off: &[usize] = if state.stack_sheets.is_some_and(|n| n > 2) { &[1, 2] } else { &[] };
            let looks = [
                "ui.weld.spot.marks",
                "ui.weld.spot.ball",
                "ui.weld.spot.marks_ball",
                "ui.weld.spot.marks_pin",
                "ui.weld.spot.pin",
                "ui.weld.spot.dent",
            ];
            let labels = looks.map(tr);
            render(
                sink,
                [Field::accessory("spot_looks", crate::tool_form::Accessory::SpotLooks { labels: &labels, selected: &mut state.spot_look, off })],
            );
            let notes = [Report::Note("ui.weld.spot.two_sheets".to_owned(), tr!("ui.weld.spot.two_sheets").to_owned())];
            render(sink, [Field::content("spot_notes", Content::Report(&notes))]);
        }
        // one symbol per spot, or one for an even row of them, d ○ n (e) (ISO 2553:2019 5.8;
        // English for now, as the rest of the panel's new rows)
        if in_a_row {
            render(sink, [Field::toggle("spots_grouped", "One symbol for the row of spots", &mut state.spots_grouped)]);
        }
    });
}

/// How the beads look: a colour of their own (W68) and their process's texture (W73). English for
/// now, as the rest of the panel's new rows.
pub(super) fn bead(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    const ID: &str = "weld:bead_colour";
    let usual = state.standard_bead.unwrap_or(solidcraft_engine::doc::weld_process::BLUE);
    let name = if state.standard_bead.is_some() { "Standard" } else { "Weld blue" };
    let current = bead_colour(state).ok().flatten();
    let before = current.unwrap_or(usual);
    let mut rgb = before;
    let items = swatches(ID, current, (name, usual));
    let own_selected = !items.iter().any(|swatch| swatch.selected);
    let (mut texture, mut chosen) = (!state.plain_texture, None);
    let mut rows = vec![Field::accessory(
        "bead_swatches",
        Accessory::ColourGrid { items, chosen: &mut chosen, own: &mut rgb, own_selected, own_tip: tr!("ui.weld.bead.custom_color_help") },
    )];
    // (a process with no look of its own, a resistance spot's, has no texture to take off)
    let kind = state.weld_type.info().label.strip_prefix("ui.weld.type.").unwrap_or_default();
    if solidcraft_engine::doc::weld_process::look_for(kind, &state.process).is_some() {
        rows.push(Field::toggle("bead_texture", "Process texture", &mut texture));
    }
    host.show([Field::section("bead_look", "Bead look", true, rows)]);
    state.plain_texture = !texture;
    take_colour(&mut state.bead_colour, ID, chosen.as_deref(), before, rgb);
}

/// The 3D symbol's look (W79): colour, font (any installed one), font size (which scales the whole symbol) and line
/// width, typed; what is not set takes the design's default look. English for now, as the rest of the panel's
/// new rows.
pub(super) fn symbol(host: &mut impl ToolBody, state: &mut WeldPanelState, event: &mut crate::weld_panel::WeldPanelEvent) {
    use solidcraft_engine::doc::weld_symbol_place::{FONT_SIZES, Font, LINE_WIDTHS};
    const PROPORTIONAL: &str = "Proportional";
    const MONOSPACE: &str = "Monospace";
    const ID: &str = "weld:symbol_colour";
    let ink = solidcraft_theme::Tokens::get().text;
    let usual = [ink.r(), ink.g(), ink.b()];
    let current = symbol_look(state).ok().and_then(|look| look.colour);
    let before = current.unwrap_or(usual);
    let mut rgb = before;
    let items = swatches(ID, current, ("Default", usual));
    let own_selected = !items.iter().any(|swatch| swatch.selected);
    let mut chosen = None;
    let families = host.font_families();
    // (a weld with no look of its own offers only to take the design's off again)
    let for_all = symbol::look_for_all(state).map(|look| if look.is_default() { tr!("ui.weld.look_all_reset") } else { tr!("ui.weld.look_all_use") });
    let mut use_for_all = false;
    let (may_jog, was_jogged) = (symbol::may_jog(state), symbol::jogged(state));
    let mut jogged = was_jogged;
    let look = &mut state.symbol_look;
    let font = match &look.font {
        None => "Default",
        Some(Font::Proportional) => PROPORTIONAL,
        Some(Font::Monospace) => MONOSPACE,
        Some(Font::Named(name)) => name.as_str(),
    };
    // the view's own two first, then every font installed
    let mut fonts = vec![("", "Default", None), (PROPORTIONAL, PROPORTIONAL, None), (MONOSPACE, MONOSPACE, None)];
    fonts.extend(families.iter().flat_map(|list| list.iter()).map(|name| (name.as_str(), name.as_str(), None)));
    let mut chosen_font = None;
    // what the view draws where the look sets none
    let body = f64::from(solidcraft_theme::Tokens::get().font_body);
    let mut size = look.font_size.unwrap_or(body);
    let mut line = look.line_width.unwrap_or(size / 10.0);
    let shown = (size, line);
    let (own_size, own_line) = (look.font_size.is_some(), look.line_width.is_some());
    let (mut reset_size, mut reset_line) = (false, false);
    let mut rows = vec![
        Field::accessory(
            "symbol_swatches",
            Accessory::ColourGrid { items, chosen: &mut chosen, own: &mut rgb, own_selected, own_tip: tr!("ui.weld.symbol.custom_color_help") },
        ),
        Field::control(
            "symbol_font",
            Control::Search {
                id: "weld_symbol_font",
                label: "Font",
                current: font,
                filter: &mut state.symbol_font_search,
                options: fonts,
                custom: None,
                pending: families.is_none().then(|| tr!("sketch_text.loading_fonts")),
                font_preview: Some(solidcraft_ui_intent::form::FontPreview::Weld),
                chosen: &mut chosen_font,
            },
        ),
        Field::numeric("symbol_font_size", Numeric::Resettable("Font size", &mut size, FONT_SIZES, 1.0, "pt", own_size, &mut reset_size)),
        Field::numeric("symbol_line_width", Numeric::Resettable("Line width", &mut line, LINE_WIDTHS, 0.1, "pt", own_line, &mut reset_line)),
    ];
    if may_jog {
        rows.push(Field::toggle("symbol_jogged", tr!("ui.weld.jogged"), &mut jogged));
    }
    if let Some(label) = for_all {
        rows.push(Field::labeled_action("symbol_look_all", tr!("ui.weld.look_all"), label, true, &mut use_for_all));
    }
    host.show([Field::section("symbol_look", "Symbol look", false, rows)]);
    if use_for_all {
        *event = crate::weld_panel::WeldPanelEvent::SymbolLookAll;
    }
    take_colour(&mut state.symbol_colour, ID, chosen.as_deref(), before, rgb);
    // only what was changed is written back: the rest stays the design's default
    if let Some(name) = chosen_font {
        look.font = match name.as_str() {
            "" => None,
            PROPORTIONAL => Some(Font::Proportional),
            MONOSPACE => Some(Font::Monospace),
            _ => Some(Font::Named(name)),
        };
        state.symbol_font_search.clear();
    }
    if size != shown.0 {
        look.font_size = Some(size);
    }
    if line != shown.1 {
        look.line_width = Some(line);
    }
    if reset_size {
        look.font_size = None;
    }
    if reset_line {
        look.line_width = None;
    }
    if jogged != was_jogged {
        symbol::set_jogged(state, jogged);
    }
}
