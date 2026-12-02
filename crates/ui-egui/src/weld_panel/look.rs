//! Process textures and the six spot appearance specimens.
use super::*;
use crate::tool_form::{Content, Control, Field, Report, render};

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
        WeldType::Spot => &["21", "52", "51", "41", "135", "141"],
        WeldType::Seam => &["22", "52", "51", "41", "43"],
        WeldType::Stud => &["78"],
        WeldType::Surfacing => &["111", "121", "131", "135", "136", "138", "141", "15", "52", "441"],
    }
}

pub(super) fn process(ui: &mut Ui, state: &mut WeldPanelState, m: &mut Measurements) {
    measured_group(ui, m, "process", |ui, _| {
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
            ui,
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
    });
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

pub(super) fn show(ui: &mut Ui, state: &mut WeldPanelState, m: &mut Measurements) {
    measured_group(ui, m, "look", |ui, m| {
        if state.weld_type == WeldType::Spot {
            let looks = [
                "ui.weld.spot.marks",
                "ui.weld.spot.ball",
                "ui.weld.spot.marks_ball",
                "ui.weld.spot.marks_pin",
                "ui.weld.spot.pin",
                "ui.weld.spot.dent",
            ];
            let labels = looks.map(tr);
            render(ui, [Field::accessory("spot_looks", crate::tool_form::Accessory::SpotLooks { labels: &labels, selected: &mut state.spot_look })]);
            for index in 0..looks.len() {
                m.widgets.extend(solidcraft_ui_registry::rect_of(&format!("weld:look:{index}")));
            }
            let notes = [Report::Note("ui.weld.spot.two_sheets".to_owned(), tr!("ui.weld.spot.two_sheets").to_owned())];
            render(ui, [Field::content("spot_notes", Content::Report(&notes))]);
        } else {
            render(
                ui,
                [Field::accessory(
                    "weld_texture",
                    crate::tool_form::Accessory::WeldTexture {
                        label: tr!("ui.weld.texture"),
                        pattern: texture_index(&state.process),
                        note: tr!("ui.weld.from_process"),
                    },
                )],
            );
            render(
                ui,
                [
                    Field::toggle("passes", tr!("ui.weld.passes"), &mut state.passes_shown),
                    Field::toggle("penetration", tr!("ui.weld.penetration"), &mut state.penetration_shown),
                ],
            );
        }
    });
}
