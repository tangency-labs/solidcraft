//! Process textures and the six spot appearance specimens.
use super::*;
use crate::tool_form::{Accessory, Content, Control, Field, Numeric, Report, Swatch};
use crate::weld_panel::symbol::{bead_colour, hex, look as symbol_look};

/// The colours a click picks, after the usual one.
const COLOURS: [(&str, &str, [u8; 3]); 8] = [
    ("Steel", "ui.weld_label.steel", [138, 145, 153]),
    ("Black", "sketch.brush_3d.black", [32, 34, 38]),
    ("White", "sketch.brush_3d.white", [240, 242, 245]),
    ("Yellow", "sketch.brush_3d.yellow", [245, 203, 45]),
    ("Orange", "ui.weld_label.orange", [240, 130, 30]),
    ("Red", "color.red", [200, 30, 30]),
    ("Green", "color.green", [47, 150, 82]),
    ("Purple", "ui.weld_label.purple", [130, 80, 180]),
];

/// The swatches of colour box `id`: the `usual` colour, which leaves the box empty, then
/// [`COLOURS`].
fn swatches(id: &str, current: Option<[u8; 3]>, usual: (&str, &str, [u8; 3])) -> Vec<Swatch> {
    let swatch = |name: &str, tip: &str, [r, g, b]: [u8; 3], selected: bool| Swatch {
        key: format!("{id}:{name}"),
        rgba: [r, g, b, 255],
        tip: solidcraft_ui_text::tr_by_id(tip).into(),
        enabled: true,
        selected,
        target: Some(format!("{id}:{name}")),
    };
    std::iter::once(swatch(usual.0, usual.1, usual.2, current.is_none()))
        .chain(COLOURS.iter().map(|(name, tip, c)| swatch(name, tip, *c, current == Some(*c))))
        .collect()
}

/// The colour box's text after a swatch was clicked (`chosen`), or the colour field moved from
/// `before` to `after`.
fn take_colour(text: &mut String, id: &str, chosen: Option<&str>, before: [u8; 3], after: [u8; 3]) {
    if let Some(name) = chosen.and_then(|key| key.strip_prefix(id)).and_then(|key| key.strip_prefix(':')) {
        // the usual colour is none of the list
        *text = COLOURS.iter().find(|(n, ..)| *n == name).map(|(.., c)| hex(*c)).unwrap_or_default();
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
    ("ui.weld.process.441", "441", "ui.weld.process.group.solid"),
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
fn builds_as(kind: WeldType, process: &str) -> Option<&'static str> {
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
        solidcraft_ui_text::format("ui.weld_label.passes_layout", &[("layout", state.passes_layout.trim())])
    } else if !state.pass_height.trim().is_empty() {
        solidcraft_ui_text::format("ui.weld_label.passes_layers", &[("height", state.pass_height.trim()), ("unit", &state.unit.0)])
    } else {
        tr!("ui.weld_label.passes_by_standard").to_owned()
    };
    let placeholder = limits.map(|l| format!("{:.0}", l.fill)).unwrap_or_default();
    group_titled(host, "passes", tr!("ui.weld_label.multiple_passes"), |sink| {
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
                solidcraft_ui_text::format("ui.weld_label.pass_fillet", &[("fillet", &format!("{:.0}", l.fillet)), ("table", l.table)])
            }
            Some(l) => solidcraft_ui_text::format(
                "ui.weld_label.pass_root",
                &[("root", &format!("{:.0}", l.root)), ("fill", &format!("{:.0}", l.fill)), ("table", l.table)],
            ),
            None => tr!("ui.weld_label.pass_no_limit").to_owned(),
        };
        render(
            sink,
            [
                Field::hint("passes_standard", &standard),
                Field::text("pass_height", tr!("ui.weld_label.pass_height"), &mut state.pass_height, &placeholder),
                Field::choice(
                    "passes_vertical",
                    tr!("ui.weld_label.layers"),
                    &mut state.passes_vertical,
                    &[tr!("ui.weld_label.stacked_horizontal"), tr!("ui.weld_label.side_by_side_vertical")],
                ),
                Field::toggle("passes", tr!("ui.weld_label.set_passes"), &mut state.passes_shown),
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
                    Field::text("passes_layout", tr!("ui.weld_label.number_of_passes"), &mut state.passes_layout, "3"),
                    Field::hint("passes_layout_hint", tr!("ui.weld_label.passes_layout_hint")),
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
            render(sink, [Field::toggle("spots_grouped", tr!("ui.weld_label.one_symbol_spot_row"), &mut state.spots_grouped)]);
        }
    });
}

/// How the beads look: a colour of their own (W68) and their process's texture (W73). English for
/// now, as the rest of the panel's new rows.
pub(super) fn bead(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    const ID: &str = "weld:bead_colour";
    let usual = state.standard_bead.unwrap_or(solidcraft_engine::doc::weld_process::BLUE);
    let (name, tip) = if state.standard_bead.is_some() { ("Standard", "ui.standard") } else { ("Weld blue", "ui.weld_label.weld_blue") };
    let current = bead_colour(state).ok().flatten();
    let before = current.unwrap_or(usual);
    let mut rgb = before;
    let items = swatches(ID, current, (name, tip, usual));
    let own_selected = !items.iter().any(|swatch| swatch.selected);
    let (mut texture, mut chosen) = (!state.plain_texture, None);
    let rows = vec![
        Field::accessory(
            "bead_swatches",
            Accessory::ColourGrid { items, chosen: &mut chosen, own: &mut rgb, own_selected, own_tip: tr!("ui.weld.bead.custom_color_help") },
        ),
        Field::toggle("bead_texture", tr!("ui.weld_label.process_texture"), &mut texture),
    ];
    host.show([Field::section("bead_look", tr!("ui.weld_label.bead_look"), true, rows)]);
    state.plain_texture = !texture;
    take_colour(&mut state.bead_colour, ID, chosen.as_deref(), before, rgb);
}

/// The 3D symbol's look (W79): colour, font (any installed one), font size (which scales the whole symbol) and line
/// width, typed; what is not set takes the design's default look. English for now, as the rest of the panel's
/// new rows.
pub(super) fn symbol(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    use solidcraft_engine::doc::weld_symbol_place::{FONT_SIZES, Font, LINE_WIDTHS};
    const PROPORTIONAL: &str = "Proportional";
    const MONOSPACE: &str = "Monospace";
    const ID: &str = "weld:symbol_colour";
    let ink = solidcraft_theme::Tokens::get().text;
    let usual = [ink.r(), ink.g(), ink.b()];
    let current = symbol_look(state).ok().and_then(|look| look.colour);
    let before = current.unwrap_or(usual);
    let mut rgb = before;
    let items = swatches(ID, current, ("Default", "app_bar.default", usual));
    let own_selected = !items.iter().any(|swatch| swatch.selected);
    let mut chosen = None;
    let families = host.font_families();
    let look = &mut state.symbol_look;
    let font = match &look.font {
        None => tr!("app_bar.default"),
        Some(Font::Proportional) => tr!("ui.weld_label.proportional"),
        Some(Font::Monospace) => tr!("ui.weld_label.monospace"),
        Some(Font::Named(name)) => name.as_str(),
    };
    // the view's own two first, then every font installed
    let mut fonts = vec![
        ("", tr!("app_bar.default"), None),
        (PROPORTIONAL, tr!("ui.weld_label.proportional"), None),
        (MONOSPACE, tr!("ui.weld_label.monospace"), None),
    ];
    fonts.extend(families.iter().flat_map(|list| list.iter()).map(|name| (name.as_str(), name.as_str(), None)));
    let mut chosen_font = None;
    // what the view draws where the look sets none
    let body = f64::from(solidcraft_theme::Tokens::get().font_body);
    let mut size = look.font_size.unwrap_or(body);
    let mut line = look.line_width.unwrap_or(size / 10.0);
    let shown = (size, line);
    let (own_size, own_line) = (look.font_size.is_some(), look.line_width.is_some());
    let (mut reset_size, mut reset_line) = (false, false);
    let rows = vec![
        Field::accessory(
            "symbol_swatches",
            Accessory::ColourGrid { items, chosen: &mut chosen, own: &mut rgb, own_selected, own_tip: tr!("ui.weld.symbol.custom_color_help") },
        ),
        Field::control(
            "symbol_font",
            Control::Search {
                id: "weld_symbol_font",
                label: tr!("prefs.font"),
                current: font,
                filter: &mut state.symbol_font_search,
                options: fonts,
                custom: None,
                pending: families.is_none().then(|| tr!("sketch_text.loading_fonts")),
                font_preview: Some(solidcraft_ui_intent::form::FontPreview::Weld),
                chosen: &mut chosen_font,
            },
        ),
        Field::numeric(
            "symbol_font_size",
            Numeric::Resettable(tr!("ui.weld_label.font_size"), &mut size, FONT_SIZES, 1.0, "pt", own_size, &mut reset_size),
        ),
        Field::numeric(
            "symbol_line_width",
            Numeric::Resettable(tr!("navbar.line_width"), &mut line, LINE_WIDTHS, 0.1, "pt", own_line, &mut reset_line),
        ),
    ];
    host.show([Field::section("symbol_look", tr!("ui.weld_label.symbol_look"), false, rows)]);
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
}
