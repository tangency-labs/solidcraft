//! Process textures and the six spot appearance specimens.
use super::*;
use crate::tool_form::{Content, Control, Field, Report};

// Name, stable ISO 4063 number, process family. Checked-only proposals are excluded.
const PROCESSES: &[(&str, &str, &str)] = &[
    ("ui.weld.process.stick", "111", "ui.weld.process.group.arc"),
    ("ui.weld.process.saw", "121", "ui.weld.process.group.arc"),
    ("ui.weld.process.131", "131", "ui.weld.process.group.arc"),
    ("ui.weld.process.135", "135", "ui.weld.process.group.arc"),
    ("ui.weld.process.136", "136", "ui.weld.process.group.arc"),
    ("ui.weld.process.138", "138", "ui.weld.process.group.arc"),
    ("ui.weld.process.tig", "141", "ui.weld.process.group.arc"),
    ("ui.weld.process.15", "15", "ui.weld.process.group.arc"),
    ("ui.weld.process.185", "185", "ui.weld.process.group.arc"),
    ("ui.weld.process.51", "51", "ui.weld.process.group.beam"),
    ("ui.weld.process.laser", "52", "ui.weld.process.group.beam"),
    ("ui.weld.process.21", "21", "ui.weld.process.group.resistance"),
    ("ui.weld.process.22", "22", "ui.weld.process.group.resistance"),
    ("ui.weld.process.23", "23", "ui.weld.process.group.resistance"),
    ("ui.weld.process.41", "41", "ui.weld.process.group.solid"),
    ("ui.weld.process.42", "42", "ui.weld.process.group.solid"),
    ("ui.weld.process.fsw", "43", "ui.weld.process.group.solid"),
    ("ui.weld.process.441", "441", "ui.weld.process.group.solid"),
    ("ui.weld.process.78", "78", "ui.weld.process.group.stud"),
    ("ui.weld.process.311", "311", "ui.weld.process.group.gas"),
];

pub(in crate::weld_panel) fn numbers(kind: WeldType) -> &'static [&'static str] {
    match kind {
        WeldType::Fillet => &["111", "121", "131", "135", "136", "138", "141", "311", "51", "52"],
        WeldType::Butt => &["111", "121", "131", "135", "136", "138", "141", "311", "51", "52", "42", "43", "185"],
        WeldType::Edge => &["141", "131", "135", "311", "15", "52"],
        WeldType::Plug | WeldType::Tack => &["111", "131", "135", "141"],
        WeldType::Spot => &["21", "23", "52", "51", "41", "135", "141"],
        WeldType::Seam => &["22", "23", "52", "51", "41", "43", "135", "141"],
        WeldType::Stud => &["78"],
        WeldType::Surfacing => &["111", "121", "131", "135", "136", "138", "141", "15", "52", "441"],
    }
}

/// The processes a weld of this kind can be made with, as (ISO 4063 number, name), in the order
/// the process picker lists them.
pub(in crate::weld_panel) fn named(kind: WeldType) -> Vec<(&'static str, &'static str)> {
    let allowed = numbers(kind);
    PROCESSES.iter().filter(|(_, number, _)| allowed.contains(number)).map(|(name, number, _)| (*number, tr(*name))).collect()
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

/// What a spot or seam builds as for its ISO 4063 process (T293's dispatch): 23 projection;
/// 1x arc, 51 electron beam and 52 laser a fusion weld (a fusion seam over a web: stake);
/// 2x resistance.
fn builds_as(kind: WeldType, process: &str) -> Option<&'static str> {
    if !matches!(kind, WeldType::Spot | WeldType::Seam) {
        return None;
    }
    let seam = kind == WeldType::Seam;
    let group = process.split(['+', '-']).next().unwrap_or("").trim();
    Some(if group == "23" {
        "ui.weld.builds_as.projection"
    } else if group.starts_with('1') || group.starts_with("51") || group.starts_with("52") {
        if seam { "ui.weld.builds_as.fusion_seam" } else { "ui.weld.builds_as.fusion" }
    } else if group.is_empty() || group.starts_with('2') {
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
        format!("Multiple passes: layers {} mm", state.pass_height.trim())
    } else {
        "Multiple passes: by the standard".to_owned()
    };
    let placeholder = limits.map(|l| format!("{:.0}", l.fill)).unwrap_or_default();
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
        render(
            sink,
            [
                Field::hint("passes_standard", &standard),
                Field::text("pass_height", "Pass height", &mut state.pass_height, &placeholder),
                Field::choice("passes_vertical", "Layers", &mut state.passes_vertical, &["Stacked (horizontal)", "Side by side (vertical)"]),
                Field::toggle("passes", "Set the passes", &mut state.passes_shown),
            ],
        );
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

/// How a spot looks; the other types have nothing to choose here (their bead is as built).
pub(super) fn show(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    state.penetration_shown = false;
    if !state.passes_shown_for() {
        state.passes_shown = false;
    }
    if state.weld_type != WeldType::Spot {
        return;
    }
    group(host, "look", |sink| {
        // the six looks are a resistance spot's; a projection or a fusion spot has its own shape
        let resistance = state.process.starts_with('2') && !state.process.starts_with("23");
        if state.weld_type == WeldType::Spot && !resistance {
            let notes = [Report::Note("ui.weld.spot.two_sheets".to_owned(), tr!("ui.weld.spot.two_sheets").to_owned())];
            render(sink, [Field::content("spot_notes", Content::Report(&notes))]);
        } else if state.weld_type == WeldType::Spot {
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
                [Field::accessory("spot_looks", crate::tool_form::Accessory::SpotLooks { labels: &labels, selected: &mut state.spot_look })],
            );
            let notes = [Report::Note("ui.weld.spot.two_sheets".to_owned(), tr!("ui.weld.spot.two_sheets").to_owned())];
            render(sink, [Field::content("spot_notes", Content::Report(&notes))]);
        }
        // one symbol per spot, or one for an even row of them, d ○ n (e) (ISO 2553:2019 5.8;
        // English for now, as the rest of the panel's new rows)
        if state.weld_type == WeldType::Spot && state.spot_points.len() > 1 {
            render(sink, [Field::toggle("spots_grouped", "One symbol for the row of spots", &mut state.spots_grouped)]);
        }
    });
}

/// The 3D symbol's look sizes the panel offers, screen points (any size in range comes by
/// `weld.symbol.look`).
const FONT_SIZES: [f64; 8] = [10.0, 12.0, 14.0, 16.0, 20.0, 24.0, 32.0, 48.0];
const FONT_SIZE_LABELS: [&str; 9] = ["Default", "10 pt", "12 pt", "14 pt", "16 pt", "20 pt", "24 pt", "32 pt", "48 pt"];
const LINE_WIDTHS: [f64; 6] = [0.5, 1.0, 1.5, 2.0, 3.0, 4.0];
const LINE_WIDTH_LABELS: [&str; 7] = ["Default", "0.5 pt", "1 pt", "1.5 pt", "2 pt", "3 pt", "4 pt"];
const FONT_LABELS: [&str; 3] = ["Default", "Proportional", "Monospace"];

/// The choice standing for `value` among `values`, after "Default": the nearest.
fn nearest(values: &[f64], value: Option<f64>) -> usize {
    value.map_or(0, |v| 1 + (0..values.len()).min_by(|&a, &b| (values[a] - v).abs().total_cmp(&(values[b] - v).abs())).unwrap_or(0))
}

/// The 3D symbol's look (W79): colour, font, font size (which scales the whole symbol) and line
/// width; "Default" takes the design's default look. English for now, as the rest of the panel's
/// new rows.
pub(super) fn symbol(host: &mut impl ToolBody, state: &mut WeldPanelState, event: &mut WeldPanelEvent) {
    use solidcraft_engine::doc::weld_symbol_place::Font;
    let look = &mut state.symbol_look;
    let mut font = match look.font {
        None => 0,
        Some(Font::Proportional) => 1,
        Some(Font::Monospace) => 2,
    };
    let (mut size, mut line) = (nearest(&FONT_SIZES, look.font_size), nearest(&LINE_WIDTHS, look.line_width));
    let shown = (font, size, line);
    let (mut reset, mut make_default) = (false, false);
    let rows = vec![
        Field::text("symbol_colour", "Colour", &mut state.symbol_colour, "Default (#RRGGBB)"),
        Field::choice("symbol_font", "Font", &mut font, &FONT_LABELS),
        Field::choice("symbol_font_size", "Font size", &mut size, &FONT_SIZE_LABELS),
        Field::choice("symbol_line_width", "Line width", &mut line, &LINE_WIDTH_LABELS),
        Field::action("symbol_look_reset", "Use the design's default", true, &mut reset),
        Field::action("symbol_look_default", "Make this the design's default", true, &mut make_default),
    ];
    host.show([Field::section("symbol_look", "Symbol look", false, rows)]);
    // only what was changed is written back: a size set by command stays as it is
    if font != shown.0 {
        look.font = [None, Some(Font::Proportional), Some(Font::Monospace)].get(font).copied().flatten();
    }
    if size != shown.1 {
        look.font_size = size.checked_sub(1).and_then(|i| FONT_SIZES.get(i)).copied();
    }
    if line != shown.2 {
        look.line_width = line.checked_sub(1).and_then(|i| LINE_WIDTHS.get(i)).copied();
    }
    if reset {
        *look = Default::default();
        state.symbol_colour.clear();
    }
    if make_default {
        *event = WeldPanelEvent::SymbolLookDefault;
    }
}
