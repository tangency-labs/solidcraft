//! Process textures and the six spot appearance specimens.
use super::*;
use crate::tool_form::{Accessory, Content, Control, Field, Report, Swatch};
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

// Name, stable ISO 4063 number, process family. Checked-only proposals are excluded.
const PROCESSES: &[(&str, &str, &str)] = &[
    ("ui.weld.process.stick", "111", "ui.weld.process.group.arc"),
    ("ui.weld.process.114", "114", "ui.weld.process.group.arc"),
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
    ("ui.weld.process.24", "24", "ui.weld.process.group.resistance"),
    ("ui.weld.process.25", "25", "ui.weld.process.group.resistance"),
    ("ui.weld.process.41", "41", "ui.weld.process.group.solid"),
    ("ui.weld.process.42", "42", "ui.weld.process.group.solid"),
    ("ui.weld.process.fsw", "43", "ui.weld.process.group.solid"),
    ("ui.weld.process.441", "441", "ui.weld.process.group.solid"),
    ("ui.weld.process.45", "45", "ui.weld.process.group.solid"),
    ("ui.weld.process.47", "47", "ui.weld.process.group.solid"),
    ("ui.weld.process.48", "48", "ui.weld.process.group.solid"),
    ("ui.weld.process.71", "71", "ui.weld.process.group.other"),
    ("ui.weld.process.72", "72", "ui.weld.process.group.other"),
    ("ui.weld.process.78", "78", "ui.weld.process.group.stud"),
    ("ui.weld.process.311", "311", "ui.weld.process.group.gas"),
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
        WeldType::Seam => &["22", "23", "52", "51", "41", "43", "135", "141"],
        WeldType::Stud => &["78"],
        WeldType::Surfacing => &["111", "114", "121", "131", "135", "136", "138", "141", "15", "52", "441"],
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

/// A groove weld built pass by pass: the toggle and its layout, shown under Advanced.
pub(super) fn passes(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    render(sink, [Field::toggle("passes", "Multiple passes", &mut state.passes_shown)]);
    if state.passes_shown {
        // a first layout to see passes at once: three layers stacked up through the groove
        if state.passes_layout.trim().is_empty() {
            state.passes_layout = "3".into();
        }
        render(
            sink,
            [
                Field::text("passes_layout", "Layers", &mut state.passes_layout, "3"),
                Field::hint(
                    "passes_layout_hint",
                    "One number: that many layers, one pass each, root first. A list (1, 2, 3): the passes side by side in each layer.",
                ),
            ],
        );
    }
}

/// How a spot looks; the other types have nothing to choose here (their bead is as built).
pub(super) fn show(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    state.penetration_shown = false;
    if state.weld_type != WeldType::Butt {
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

/// How the beads look: a colour of their own (W68) and their process's texture (W73). English for
/// now, as the rest of the panel's new rows.
pub(super) fn bead(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    const ID: &str = "weld:bead_colour";
    let usual = solidcraft_engine::doc::weld_process::BLUE;
    let current = bead_colour(state).ok().flatten();
    let before = current.unwrap_or(usual);
    let mut rgb = before;
    let caption = current.map_or_else(|| "Weld blue".to_owned(), hex);
    let (mut texture, mut chosen, mut dragged) = (!state.plain_texture, None, None);
    let rows = vec![
        Field::accessory(
            "bead_swatches",
            Accessory::Swatches { items: swatches(ID, current, ("Weld blue", usual)), chosen: &mut chosen, dragged: &mut dragged },
        ),
        Field::accessory("bead_colour", Accessory::Paint { rgb: &mut rgb, alpha: None, label: "Other colour", caption: &caption }),
        Field::toggle("bead_texture", "Process texture", &mut texture),
    ];
    host.show([Field::section("bead_look", "Bead look", true, rows)]);
    state.plain_texture = !texture;
    take_colour(&mut state.bead_colour, ID, chosen.as_deref(), before, rgb);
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
    const ID: &str = "weld:symbol_colour";
    let ink = solidcraft_theme::Tokens::get().text;
    let usual = [ink.r(), ink.g(), ink.b()];
    let current = symbol_look(state).ok().and_then(|look| look.colour);
    let before = current.unwrap_or(usual);
    let mut rgb = before;
    let caption = current.map_or_else(|| "Default".to_owned(), hex);
    let (mut chosen, mut dragged) = (None, None);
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
        Field::accessory(
            "symbol_swatches",
            Accessory::Swatches { items: swatches(ID, current, ("Default", usual)), chosen: &mut chosen, dragged: &mut dragged },
        ),
        Field::accessory("symbol_colour", Accessory::Paint { rgb: &mut rgb, alpha: None, label: "Other colour", caption: &caption }),
        Field::choice("symbol_font", "Font", &mut font, &FONT_LABELS),
        Field::choice("symbol_font_size", "Font size", &mut size, &FONT_SIZE_LABELS),
        Field::choice("symbol_line_width", "Line width", &mut line, &LINE_WIDTH_LABELS),
        Field::action("symbol_look_reset", "Use the design's default", true, &mut reset),
        Field::action("symbol_look_default", "Make this the design's default", true, &mut make_default),
    ];
    host.show([Field::section("symbol_look", "Symbol look", false, rows)]);
    take_colour(&mut state.symbol_colour, ID, chosen.as_deref(), before, rgb);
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
