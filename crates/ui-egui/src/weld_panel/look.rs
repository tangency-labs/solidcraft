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

pub(super) fn show(host: &mut impl ToolBody, state: &mut WeldPanelState) {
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
        } else {
            render(
                sink,
                [Field::accessory(
                    "weld_texture",
                    crate::tool_form::Accessory::WeldTexture {
                        label: tr!("ui.weld.texture"),
                        pattern: texture_index(&state.process),
                        note: tr!("ui.weld.from_process"),
                    },
                )],
            );
            // weld playground: passes are built in a groove weld only, and nothing draws the
            // penetration yet, so neither is offered where it would change nothing
            if state.weld_type == WeldType::Butt {
                render(sink, [Field::toggle("passes", tr!("ui.weld.passes"), &mut state.passes_shown)]);
            } else {
                state.passes_shown = false;
            }
            state.penetration_shown = false;
            if state.passes_shown {
                // a first layout to see passes at once: three layers stacked up through the groove
                if state.passes_layout.trim().is_empty() {
                    state.passes_layout = "3".into();
                }
                render(
                    sink,
                    [
                        Field::text("passes_layout", "Layers", &mut state.passes_layout, "3"),
                        Field::hint("passes_layout_hint", "One number: that many layers, one pass each, root first. A list (1, 2, 3): the passes side by side in each layer."),
                    ],
                );
            }
        }
    });
}
