//! The rows of Edit Welds for the shape of the welds: their sizes, their finish and their intermittent lengths. They are
//! there for welds of one type that all have what a row is about, none with an other side of its own.
use super::{Field, Map, ToolBody, Value, WeldSettings, json, tr_by_id};
use crate::length_input;
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::weld::{SIZE_KEYS, WeldRecord};

/// The finishes to choose from; the last is a fillet's alone, as a groove has to be deep enough for it.
const FINISHES: [(&str, &str); 3] = [("flat", "ui.weld.flat"), ("convex", "ui.weld.convex"), ("concave", "ui.weld.concave")];

#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    Size(&'static str),
    Finish,
    Length,
    Pitch,
}

impl What {
    /// It on a weld, as its row shows it; none where the weld has none, or it is not set by itself.
    fn on(self, doc: &Document, weld: &WeldSettings) -> Option<String> {
        let size = |letter: &str| weld.size.get(letter).copied();
        let mm = match self {
            Self::Finish => {
                let whole = weld.face2.is_none() && !weld.different_halves && !weld.blend_toes;
                return (whole && matches!(weld.weld_type.as_str(), "fillet" | "butt" | "edge" | "plug")).then(|| weld.face.clone());
            }
            // (how many tacks there are is no length)
            Self::Size("n") => None,
            // (a flat face has no height)
            Self::Size(letter @ ("h" | "h2")) => size(letter).filter(|_| weld.face != "flat"),
            // (the depth is the first of those along the weld)
            Self::Size("s") => size("s").filter(|_| weld.depths.is_empty()),
            Self::Size(letter @ ("a" | "z")) if weld.weld_type == "fillet" => {
                size(letter).filter(|_| size("z1").is_none() && weld.size_by_leg == (letter == "z"))
            }
            Self::Size(letter) => size(letter),
            Self::Length => weld.spans.as_ref().map(|spans| spans.length_mm),
            Self::Pitch => weld.spans.as_ref().map(|spans| spans.pitch_mm),
        };
        Some(length_input::shown(doc, mm?))
    }

    fn id(self) -> String {
        match self {
            Self::Size(letter) => format!("size_{letter}"),
            Self::Finish => "face".to_owned(),
            Self::Length => "length_mm".to_owned(),
            Self::Pitch => "pitch_mm".to_owned(),
        }
    }

    fn label(self) -> String {
        match self {
            Self::Size(letter) => format!("{} {letter}", tr!("ui.weld.section.size")),
            Self::Finish => tr!("ui.design_properties.finish").to_owned(),
            Self::Length => tr!("ui.length").to_owned(),
            Self::Pitch => tr!("ui.weld.pitch").to_owned(),
        }
    }
}

#[derive(Clone, Debug)]
struct Cell {
    what: What,
    /// What all the welds have; none where they differ.
    shared: Option<String>,
    /// What stands in the row; none: they differ, and nobody changed it.
    now: Option<String>,
}

impl Cell {
    /// What the welds are to have instead. A row emptied changes nothing: a weld is not without its size.
    fn changed(&self) -> Option<&str> {
        self.now.as_deref().filter(|_| self.now != self.shared).map(str::trim).filter(|text| !text.is_empty())
    }

    fn finish(&mut self, host: &mut impl ToolBody, fillet: bool) {
        let mut listed: Vec<(Option<String>, String)> = Vec::new();
        if self.shared.is_none() {
            listed.push((None, tr!("ui.weld.several.differs").to_owned()));
        }
        let offered = FINISHES.iter().filter(|(face, _)| fillet || *face != "concave");
        listed.extend(offered.map(|(face, name)| (Some((*face).to_owned()), tr_by_id(name).to_owned())));
        // (one the welds have and that is not offered stays in the list: an edge weld's standard one, a dipped groove)
        if let Some(own) = &self.shared
            && !listed.iter().any(|(face, _)| face.as_ref() == Some(own))
        {
            let name = FINISHES.iter().find(|(face, _)| face == own).map_or("ui.weld.face.standard", |(_, name)| *name);
            listed.push((Some(own.clone()), tr_by_id(name).to_owned()));
        }
        let names: Vec<&str> = listed.iter().map(|(_, name)| name.as_str()).collect();
        let before = listed.iter().position(|(face, _)| *face == self.now).unwrap_or(0);
        let mut selected = before;
        host.show([Field::choice(&self.what.id(), &self.what.label(), &mut selected, &names)]);
        if selected != before
            && let Some((face, _)) = listed.get(selected)
        {
            self.now.clone_from(face);
        }
    }

    fn text(&mut self, host: &mut impl ToolBody) -> bool {
        let mut text = self.now.clone().unwrap_or_default();
        let before = text.clone();
        let blank = self.shared.as_deref().unwrap_or(tr!("ui.weld.several.differs"));
        let enter = host.show([Field::text(&self.what.id(), &self.what.label(), &mut text, blank)]);
        if text != before {
            self.now = Some(text);
        }
        enter
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Shape {
    fillets: bool,
    cells: Vec<Cell>,
}

impl Shape {
    pub(super) fn read(doc: &Document, welds: &[&WeldRecord]) -> Self {
        let Some(first) = welds.first().map(|w| &w.settings) else { return Self::default() };
        if welds.iter().any(|w| w.settings.weld_type != first.weld_type || w.settings.other_side.is_some()) {
            return Self::default();
        }
        let cell = |what: What| {
            let all: Vec<String> = welds.iter().map(|w| what.on(doc, &w.settings)).collect::<Option<_>>()?;
            let shared = all.first().filter(|one| all.iter().all(|text| text == *one)).cloned();
            Some(Cell { what, now: shared.clone(), shared })
        };
        let sizes = SIZE_KEYS.iter().map(|letter| What::Size(letter));
        let cells = sizes.chain([What::Finish, What::Length, What::Pitch]).filter_map(cell).collect();
        Self { fillets: first.weld_type == "fillet", cells }
    }

    pub(super) fn rows(&mut self, host: &mut impl ToolBody) -> bool {
        let mut enter = false;
        for cell in &mut self.cells {
            if cell.what == What::Finish {
                cell.finish(host, self.fillets);
            } else {
                enter |= cell.text(host);
            }
        }
        enter
    }

    /// What `weld.edit` is to set; empty where nothing was changed.
    pub(super) fn set(&self, doc: &Document) -> Map<String, Value> {
        let (mut set, mut size, mut spans) = (Map::new(), Map::new(), Map::new());
        for cell in &self.cells {
            let Some(text) = cell.changed() else { continue };
            // (a bare number is in the design's unit, as in the Weld panel)
            let length = || json!(length_input::expression(doc, text, ValueKind::Length));
            match cell.what {
                What::Size(letter) => drop(size.insert(letter.to_owned(), length())),
                What::Finish => drop(set.insert("face".to_owned(), json!(text))),
                What::Length | What::Pitch => drop(spans.insert(cell.what.id(), length())),
            }
        }
        for (key, parts) in [("size", size), ("spans", spans)] {
            if !parts.is_empty() {
                set.insert(key.to_owned(), Value::Object(parts));
            }
        }
        set
    }
}
