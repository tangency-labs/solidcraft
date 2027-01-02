//! From/To's two limits in the Weld panel (#24180 W32): what the weld runs from and to, each picked in the
//! view and followed, with the length left unwelded at it. The number of an end with a limit is what
//! the preview measured; it is shown and not typed (English for now, as the rest of the panel).

use serde_json::{Value, json};
use solidcraft_ui_intent::form::{Accessory, Field, GeometryPick, PickList, PickOutcome};

use super::WeldPanelState;
use crate::dialogs::tool_body::FieldsSink;

/// The length sent beside a start typed where To has a limit, which gives it: weld.create does not read it.
const NOT_READ: &str = "1 mm";

/// One end's limit.
#[derive(Clone, Debug, Default)]
pub struct LimitBox {
    /// What was picked, as weld.create takes it, but for its offset.
    pub picked: Option<Value>,
    /// The same in words.
    pub name: String,
    /// The length left unwelded at it, an expression in the design's unit; empty: none.
    pub offset: String,
    /// The pick itself, lit in the view.
    pub sel: Option<solidcraft_engine::Sel>,
    /// Whether the last preview told that it is gone.
    pub lost: bool,
}

/// The From and To of the panel.
#[derive(Clone, Debug, Default)]
pub struct LimitPicks {
    pub from: LimitBox,
    pub to: LimitBox,
    /// The box that takes the next pick: From (false) or To.
    pub active: Option<bool>,
    /// The box clicked this frame, for the dialog to arm.
    pub clicked: Option<bool>,
    /// The Length box as the preview last filled it in, where the weld runs on to its path's end.
    measured: String,
}

impl LimitPicks {
    pub fn at(&mut self, to: bool) -> &mut LimitBox {
        if to { &mut self.to } else { &mut self.from }
    }

    pub fn any(&self) -> bool {
        self.from.picked.is_some() || self.to.picked.is_some()
    }
}

impl WeldPanelState {
    /// Whether From alone has a limit and no length was typed since the preview filled it in: the weld runs on to
    /// its path's end.
    fn runs_to_end(&self) -> bool {
        let length = self.extent_length.trim();
        self.limits.from.picked.is_some() && self.limits.to.picked.is_none() && (length.is_empty() || length == self.limits.measured)
    }

    /// The limits as saved, `from` and `to` as [`LimitBox::picked`] with what they are called.
    pub fn take_limits(&mut self, from: LimitBox, to: LimitBox, to_end: bool) {
        let measured = if to_end { self.extent_length.clone() } else { String::new() };
        self.limits = LimitPicks { from, to, measured, ..LimitPicks::default() };
        self.extent |= self.limits.any();
    }

    /// From is picked: with no length typed yet the weld runs on to its path's end.
    pub fn limit_picked(&mut self, to: bool, picked: Value, name: String) {
        if !to && self.limits.from.picked.is_none() && self.covers_all() {
            self.limits.measured = self.extent_length.trim().to_owned();
        }
        let end = self.limits.at(to);
        (end.picked, end.name, end.lost) = (Some(picked), name, false);
    }

    /// The limits to light in the view beside the joint's picks: not one that is gone, whose place another face may have.
    pub fn limits_lit(&self) -> impl Iterator<Item = &solidcraft_engine::Sel> {
        let shown = self.extent && self.extent_built() && !self.edits_other();
        [&self.limits.from, &self.limits.to].into_iter().filter(move |end| shown && !end.lost).filter_map(|end| end.sel.as_ref())
    }

    /// Whether From/To, with no limit yet, covers its whole path, as ticking it fills it in.
    fn covers_all(&self) -> bool {
        self.path_length.is_none_or(|path| self.covered_length(path) >= path - 1e-6)
    }

    /// The numbers its limits measured, as the preview told them, put in their boxes.
    pub fn limits_told(&mut self) {
        use solidcraft_engine::doc::weld_build::WeldNotice;
        for to in [false, true] {
            self.limits.at(to).lost = self.built.iter().any(|told| matches!(told, WeldNotice::LimitLost { to: end, .. } if *end == to));
        }
        let Some([start, length]) = solidcraft_engine::doc::weld_build::measured(&self.built) else { return };
        let to_end = self.runs_to_end();
        if self.limits.from.picked.is_some() {
            self.extent_start = self.shown(start);
        }
        if self.limits.to.picked.is_some() || to_end {
            self.extent_length = self.shown(length);
        }
        if to_end {
            self.limits.measured.clone_from(&self.extent_length);
        }
    }

    /// From/To as weld.create takes it: on the types that build it, with a length typed (an empty start is 0); of
    /// a number a limit gives, never what was measured, so that the same weld is asked for alike.
    pub fn extent_sent(&self) -> Option<Value> {
        let start = if self.extent_start.trim().is_empty() { "0" } else { self.extent_start.as_str() };
        if !(self.extent && self.extent_built()) {
            return None;
        }
        match (self.limits.from.picked.is_some(), self.limits.to.picked.is_some()) {
            (true, true) => None,
            (true, false) => (!self.runs_to_end()).then(|| json!(["0", self.extent_length])),
            (false, true) => (self.mm(start) != Some(0.0)).then(|| json!([start, NOT_READ])),
            (false, false) => (!self.extent_length.trim().is_empty()).then(|| json!([start, self.extent_length])),
        }
    }

    /// The limit of one end as weld.create takes it.
    pub fn limit_sent(&self, to: bool) -> Option<Value> {
        let end = if to { &self.limits.to } else { &self.limits.from };
        let mut sent = end.picked.clone().filter(|_| self.extent && self.extent_built())?;
        if !end.offset.trim().is_empty() {
            sent["offset"] = json!(end.offset);
        }
        Some(sent)
    }
}

/// From/To's boxes: the two limits, and the start and the length, typed where no limit gives them.
pub(super) fn ends(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    let unit = state.unit.0.clone();
    // (no label here is wider than "Weld process", which every type has: a wider one takes the room of every box
    // in the panel, and then widens the panel; so what the offset is stands on a line of its own above its box)
    let offset_label = format!("Offset, {unit}");
    let boxes = [
        (false, "From", ["extent_from", "extent_from_left", "extent_from_offset"]),
        (true, "To", ["extent_to", "extent_to_left", "extent_to_offset"]),
    ];
    for (to, title, [box_id, line_id, offset_id]) in boxes {
        let active = state.limits.active == Some(to);
        let end = state.limits.at(to);
        let filled = end.picked.is_some();
        let name = |_: usize| end.name.clone();
        let pick = GeometryPick {
            label: solidcraft_ui_text::tr_label(title),
            prompt: if active { "Pick a face, corner or plane" } else { "Click, then pick a face, corner or plane" },
            help: "What the weld runs from or to. The weld follows it. A flat face counts with its whole plane, a corner at the place of the weld nearest it.",
            active,
            filled,
            available: true,
            clearable: filled,
            expanded: None,
            chain: None,
            listed: filled.then_some(PickList {
                count: 1,
                label: &name,
                detail: None,
                tone: None,
                missing: usize::from(end.lost),
                locates: false,
                lit: None,
                turn: None,
                flip: false,
                rows: None,
            }),
            colour: None,
        };
        let mut outcome = PickOutcome::default();
        let target = format!("dialog:action:{box_id}");
        sink(vec![Field::accessory(box_id, Accessory::GeometryPick(&pick, &mut outcome)).target(&target)]);
        if filled {
            let help =
                "The length between it and the weld, along the path. Below 0 the weld goes past it. (Extrude's To offset is the other way round.)";
            sink(vec![
                Field::hint(line_id, "Left unwelded between it and the weld:"),
                Field::text(offset_id, &offset_label, &mut end.offset, "0").with_help(help),
            ]);
        }
        if outcome.clear || outcome.removed.is_some() {
            *end = LimitBox::default();
        }
        if outcome.activate {
            state.limits.clicked = Some(to);
        }
    }
    let (start_label, length_label) = (format!("Start, {unit}"), format!("Length, {unit}"));
    let length_hint = state.shown(100.0);
    let (from, to) = (state.limits.from.picked.is_some(), state.limits.to.picked.is_some());
    sink(vec![
        if from {
            Field::value("extent_start_measured", &start_label, &state.extent_start)
        } else {
            Field::text("extent_start", &start_label, &mut state.extent_start, "0")
        },
        if to {
            Field::value("extent_length_measured", &length_label, &state.extent_length)
        } else {
            Field::text("extent_length", &length_label, &mut state.extent_length, &length_hint)
        },
        Field::hint(
            "extent_hint",
            if from && !to {
                "With the length left empty the weld runs on to its path's end."
            } else {
                "Start is measured from the joint's end the weld keeps as its start. A length past the path's end stops there."
            },
        ),
    ]);
}
