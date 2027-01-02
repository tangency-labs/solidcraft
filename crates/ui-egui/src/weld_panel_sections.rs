//! Compositions of kit controls using the weld board's spacing, expressed in theme metrics.
use super::*;
use crate::dialogs::tool_body::{FieldsSink, ToolBody};
use crate::tool_form::{Content, Control, Field, Numeric, Report};
use crate::ui_kit::{self as kit, BackingTooltipExt as _, Button, Container};
use crate::weld_figures::SizeFigure;
use egui::{Sense, vec2};
use solidcraft_ui_intent::form::PickTone;
use solidcraft_ui_intent::form::weld::{SizeRow, SizeSection};

#[path = "weld_panel/chrome.rs"]
pub(super) mod chrome;
#[path = "weld_panel/look.rs"]
pub(super) mod look;
#[path = "weld_panel/papers.rs"]
pub(super) mod papers;
#[path = "weld_panel/projection.rs"]
pub(super) mod projection;
#[path = "weld_panel/size.rs"]
pub(super) mod size;
#[path = "weld_panel/symbol_form.rs"]
pub(super) mod symbol_form;
#[path = "weld_panel/testing.rs"]
pub(super) mod testing;

fn card_width(t: &Tokens) -> f32 {
    t.form_card_width + 2.0 * (t.space_24 + t.space_16)
}
fn rule(ui: &Ui, t: &Tokens, y: f32) {
    t.secondary_hline(ui.painter(), ui.max_rect().x_range(), y, t.dialog_rule);
}

fn group(host: &mut impl ToolBody, key: &'static str, add: impl FnOnce(&mut FieldsSink<'_>)) {
    let title = format!("ui.weld.section.{key}");
    host.block(key, solidcraft_ui_text::tr_by_id(&title), key == "type", add);
}

/// A section whose heading is not in the message catalogs yet (English for now).
fn group_titled(host: &mut impl ToolBody, key: &'static str, title: &str, add: impl FnOnce(&mut FieldsSink<'_>)) {
    host.block(key, title, false, add);
}

fn render<'a>(fields: &mut FieldsSink<'_>, items: impl IntoIterator<Item = Field<'a>>) -> bool {
    fields(items.into_iter().collect())
}

fn at_button(ui: &mut Ui, m: &mut Measurements, rect: Rect, key: &str, text: &str, tone: Button) -> egui::Response {
    // Anchored controls cannot move the already allocated band's flow cursor.
    let mut control = crate::tool_form::groups::region(ui, rect, key);
    let response = kit::button_at(&mut control, key, rect, text, tone);
    m.widgets.push(response.rect);
    response
}

fn types(host: &mut impl ToolBody, state: &mut WeldPanelState, event: &mut WeldPanelEvent) {
    group(host, "type", |sink| {
        let groups = ["ui.weld.kind.line", "ui.weld.kind.hole", "ui.weld.kind.point", "ui.weld.kind.ring", "ui.weld.kind.area"];
        // a groove weld is shown by the symbol of the groove it is made with
        let groove = state.groove;
        let items = TYPES
            .iter()
            .map(|info| crate::tool_form::PaletteItem {
                key: info.icon,
                label: tr(info.label),
                icon: if info.weld_type == WeldType::Butt { groove_icon(groove) } else { info.icon },
                group: groups.get(info.family).map_or("", |key| tr(key)),
                // weld playground: every type in the row, none behind "More types", so the type
                // the clicks chose is always seen lit
                featured: true,
                badge: if info.look_tbd {
                    Some(tr!("ui.weld.look_tbd"))
                } else if info.soon {
                    Some(tr!("ui.weld.soon"))
                } else {
                    None
                },
            })
            .collect();
        let mut chosen = None;
        render(
            sink,
            [Field::accessory(
                "weld_type",
                crate::tool_form::Accessory::Palette {
                    items,
                    current: state.weld_type.info().icon,
                    more: tr!("ui.weld.more_types"),
                    hint: tr!("ui.weld.keep_type"),
                    open: &mut state.type_picker_open,
                    chosen: &mut chosen,
                },
            )],
        );
        if let Some(info) = chosen.and_then(|key| TYPES.iter().find(|info| info.icon == key)) {
            state.pick_type(info.weld_type);
            *event = WeldPanelEvent::TypePicked(info.weld_type);
        }
        let description = format!("{}.desc", state.weld_type.info().label);
        // the chosen type by name first, as the row's icons have no words (what a spot or a seam
        // builds as for its process is the choice just below, and a line under Process)
        let named = format!("{}: {}", tr(state.weld_type.info().label), solidcraft_ui_text::tr_by_id(&description));
        let rows = [Report::Note("type_description".into(), named)];
        render(sink, [Field::content("type_description", Content::Report(&rows))]);
        // weld playground (English only): the welds a type builds as, by name. A groove's is its
        // shape: chosen on a sketch, read from the plates on parts (15 Dec)
        match state.weld_type {
            WeldType::Butt if state.groove_read => {
                let read = format!("{} (read from the plates)", symbol_form::GROOVE_NAMES.get(state.groove).copied().unwrap_or("V"));
                render(sink, [Field::value("builds_as", "Builds as", &read)]);
            }
            WeldType::Butt => symbol_form::groove_choice(sink, "builds_as", "Builds as", &mut state.groove),
            WeldType::Surfacing => {
                let mut rows = usize::from(state.surfacing_rows);
                render(sink, [Field::choice("builds_as", "Builds as", &mut rows, &["One smooth layer", "Separate rows"])]);
                state.surfacing_rows = rows == 1;
            }
            WeldType::Tack => {
                let modes = [tr!("ui.weld.tack.pitch"), tr!("ui.weld.tack.count"), tr!("ui.weld.tack.points")];
                render(sink, [Field::choice("builds_as", "Builds as", &mut state.tack_mode, &modes)]);
            }
            _ => {}
        }
        // a spot's, a seam's or a stud's is made by its process: choosing one sets the number
        let kinds: &[(&str, &str)] = match state.weld_type {
            WeldType::Spot => {
                &[("Resistance spot", "21"), ("Projection weld", "23"), ("Fusion lap spot (arc)", "141"), ("Fusion lap spot (beam)", "52")]
            }
            WeldType::Seam => &[
                ("Resistance seam", "22"),
                ("Ultrasonic seam", "41"),
                ("Friction stir seam", "43"),
                ("Fusion lap seam", "141"),
                ("Fusion seam (beam), a stake weld over a web", "52"),
            ],
            // (a weld-on part's collar is its table's: another process there would change nothing)
            WeldType::Stud if state.of_weld_on_part => &[],
            WeldType::Stud => &[("Drawn arc", "78"), ("Short-cycle drawn arc", "784"), ("Tip ignition", "786")],
            _ => &[],
        };
        if state.weld_type == WeldType::Stud && !kinds.is_empty() {
            let current = kinds.iter().rposition(|(_, process)| state.process.starts_with(process)).unwrap_or(0);
            let mut selected = current;
            let labels: Vec<&str> = kinds.iter().map(|(label, _)| *label).collect();
            render(sink, [Field::choice("builds_as", "Builds as", &mut selected, &labels)]);
            if selected != current
                && let Some((_, process)) = kinds.get(selected)
            {
                state.process = (*process).into();
            }
        } else if !kinds.is_empty() {
            let p = state.process.as_str();
            let current = if p.starts_with("23") && state.weld_type == WeldType::Spot {
                1
            } else if p.starts_with("51") || p.starts_with("52") {
                kinds.len() - 1
            } else if p.starts_with('1') {
                kinds.len() - 2
            } else if state.weld_type == WeldType::Seam && (p.starts_with("41") || p.starts_with("43")) {
                kinds.iter().position(|(_, process)| p.starts_with(process)).unwrap_or(0)
            } else {
                0
            };
            let mut selected = current;
            let labels: Vec<&str> = kinds.iter().map(|(label, _)| *label).collect();
            render(sink, [Field::choice("builds_as", "Builds as", &mut selected, &labels)]);
            if selected != current
                && let Some((_, process)) = kinds.get(selected)
            {
                state.process = (*process).into();
            }
            if state.projects() {
                projection::shape(sink, state);
            }
        }
    });
}

pub(crate) fn picks(state: &mut WeldPanelState) -> &mut Vec<String> {
    if state.weld_type == WeldType::Butt {
        return &mut state.picks.groove;
    }
    match state.where_kind() {
        WhereKind::Line => &mut state.picks.line,
        WhereKind::Point => &mut state.picks.point,
        WhereKind::Hole => &mut state.picks.hole,
        WhereKind::Ring => &mut state.picks.ring,
        WhereKind::Area => &mut state.picks.area,
    }
}

/// How to place the chosen weld, as short numbered steps (English for now; they move to the
/// message catalogs before the weld tool ships).
fn how_to(state: &WeldPanelState) -> &'static [&'static str] {
    let beam = state.process.starts_with("51") || state.process.starts_with("52");
    if state.floating && state.weld_type.floats() {
        return match state.weld_type {
            WeldType::Surfacing => {
                &["1. Click inside a closed contour of the sketch, or the lines round it.", "2. More contours of the same sketch: click each one."]
            }
            WeldType::Tack if state.tack_mode == 2 => {
                &["1. Click the sketch points where the tacks go.", "2. Click the sketch's lines too, to lay the tacks along them."]
            }
            _ => &["1. Click the sketch's lines, or inside a closed contour to go round it.", "2. The weld follows the sketch when it changes."],
        };
    }
    match state.weld_type {
        WeldType::Fillet => &[
            "1. Click the edge where the two parts meet. One face of the standing part works too.",
            "2. More joints: click each one. Click a picked face or edge again to take it out.",
        ],
        WeldType::Butt => &[
            "1. Click one bevel, or one face inside the groove. The other plate is found.",
            "2. The bead fills the groove as the plates are modelled.",
        ],
        WeldType::Edge => &[
            "1. Click an edge or a face at the flush ends of the two plates.",
            "2. More edges: click each one. Edges that meet at a corner become one weld round it; all the edges round the plates give a weld all around.",
        ],
        WeldType::Plug => &[
            "1. Click the hole or the slot: its wall, its rim, or the face of the plate round it.",
            "2. The part underneath is found; its face seen through the hole can be clicked too.",
            "3. A plate with several holes: the hole nearest the click is filled.",
        ],
        WeldType::Spot if state.process.starts_with("23") => {
            &["1. Click the sheet with the projections, once on each projection.", "2. The sheet underneath is found."]
        }
        WeldType::Spot => &[
            "1. Click the top sheet where each spot goes. A pale spot follows the pointer.",
            "2. Corners and sketch points can be clicked as places too.",
            "3. A sheet with nothing under it gets the spot's mark.",
        ],
        WeldType::Seam if beam => &[
            "1. Click the top sheet over the part standing under it: the weld runs along that part's middle.",
            "2. Or click the seam's start and its end on the top sheet.",
        ],
        WeldType::Seam => &[
            "1. Click the top sheet once: the seam runs through the click, along the nearest straight edge.",
            "2. Or click the seam's start and its end on the top sheet.",
        ],
        WeldType::Stud if !state.editing && !state.stud_picked => &[
            "1. Click the stud's foot edge or its side: it is welded to the part it stands on.",
            "2. No stud part yet: click the plate. Weld-on Parts opens and places a stud with its weld.",
        ],
        WeldType::Stud => &[
            "1. Click the stud's foot edge or its side: it is welded to the part it stands on.",
            "2. No stud part yet: click the plate where a stud of diameter d goes.",
        ],
        WeldType::Surfacing => &[
            "1. Click the face to build up.",
            "2. More faces of the same part: click each one.",
            "3. Only part of a flat face: click inside a closed contour of a sketch too.",
        ],
        WeldType::Interface => &[
            "1. Click one part, then the other: any face of each.",
            "2. The faces that touch are found. The weld covers the whole area between them, with a line round its rim.",
        ],
        WeldType::Tack if state.tack_mode == 2 => &[
            "1. Click a face or an edge at the joint of the two parts.",
            "2. Click the corners or sketch points where the tacks go.",
            "3. With no parts: click the sketch points alone, or with the sketch's lines.",
        ],
        WeldType::Tack => {
            &["1. Click an edge or a face at the joint of the two parts.", "2. The tacks are spread along that joint. More joints: click each one."]
        }
    }
}

fn where_section(host: &mut impl ToolBody, state: &mut WeldPanelState, can_pick: bool, event: &mut WeldPanelEvent) {
    group(host, "where", |sink| {
        // (a saved row of spots follows its edge: the steps place spots one by one)
        let steps = if state.weld_type == WeldType::Spot && state.spot_row.is_some() { &[][..] } else { how_to(state) };
        for (step, id) in steps.iter().zip(["how_to_1", "how_to_2", "how_to_3"]) {
            render(sink, [Field::hint(id, step)]);
        }
        let kind = state.where_kind();
        let groove = state.weld_type == WeldType::Butt;
        let stud = state.weld_type == WeldType::Stud;
        let pick_label = match kind {
            WhereKind::Point => "ui.weld.pick.points",
            WhereKind::Hole => "ui.weld.pick.hole",
            WhereKind::Ring => "ui.weld.pick.stud",
            WhereKind::Line | WhereKind::Area => "ui.weld.pick.geometry",
        };
        let hint = if state.weld_type == WeldType::Tack && kind == WhereKind::Point {
            "ui.weld.where.tack_points"
        } else if groove {
            "ui.weld.where.groove"
        } else {
            match kind {
                WhereKind::Line => "ui.weld.where.line",
                WhereKind::Point => "ui.weld.where.point",
                WhereKind::Hole => "ui.weld.where.hole",
                WhereKind::Ring if stud => "ui.weld.where.stud",
                WhereKind::Ring => "ui.weld.where.ring",
                WhereKind::Area => "ui.weld.where.area",
            }
        };
        // a box per part the picks are read as, each listing its picks in its own colour (the
        // colour they are drawn with in the view); the boxes do not route the clicks: the picks
        // go to their part in pick order, as weld.create reads them
        // (no backing strip box: a backing strip is no longer offered, 8a)
        let roles: &[&str] = match state.weld_type {
            WeldType::Stud => &["Stud", "Plate"],
            _ => &["Geometry"],
        };
        let help = tr(if can_pick { hint } else { "ui.weld.create.local_picks" });
        let prompt = tr(pick_label).to_owned();
        let plate = tr!("ui.weld.pick.plate");
        let in_role: Vec<usize> = state.pick_roles.clone();
        let sketch_chain = state.sketch_chain;
        let lost = state.picks_lost.clone();
        let selected = picks(state);
        let mut hovered = None;
        for (role, name) in roles.iter().enumerate() {
            // the picks of this box, as their places in the whole list
            let mine: Vec<usize> = (0..selected.len()).filter(|&i| in_role.get(i).copied().unwrap_or(0).min(roles.len() - 1) == role).collect();
            let item_label = |index: usize| mine.get(index).and_then(|&i| selected.get(i)).cloned().unwrap_or_default();
            let is_lost = |index: usize| mine.get(index).is_some_and(|row| lost.contains(row));
            let detail = |index: usize| is_lost(index).then(|| tr!("ui.weld.pick.part_gone").to_owned());
            let tone = |index: usize| if is_lost(index) { PickTone::Error } else { PickTone::Normal };
            let count = mine.len();
            let pick = solidcraft_ui_intent::form::GeometryPick {
                label: solidcraft_ui_text::tr_label(name),
                // (the second box is a stud's plate)
                prompt: if role == 1 { plate } else { &prompt },
                help: if role == 1 && can_pick { plate } else { help },
                active: false,
                filled: count > 0,
                available: can_pick,
                clearable: count > 0,
                expanded: None,
                chain: sketch_chain.filter(|_| role == 0),
                listed: (count > 0).then_some(solidcraft_ui_intent::form::PickList {
                    count,
                    label: &item_label,
                    detail: Some(&detail),
                    tone: Some(&tone),
                    missing: 0,
                    locates: false,
                    lit: None,
                    turn: None,
                    flip: false,
                    // (a long chain of edges leaves the rest of the panel in sight, W107)
                    rows: Some(4),
                }),
                colour: Some(crate::weld_panel::pick_ink(role)),
            };
            let mut outcome = solidcraft_ui_intent::form::PickOutcome::default();
            let (id, target) = if role == 0 {
                ("pick_geometry".to_owned(), "dialog:action:pick_geometry".to_owned())
            } else {
                (format!("pick_geometry_{role}"), format!("dialog:action:pick_geometry_{role}"))
            };
            render(sink, [Field::accessory(&id, crate::tool_form::Accessory::GeometryPick(&pick, &mut outcome)).target(&target)]);
            hovered = hovered.or(outcome.hovered.and_then(|index| mine.get(index).copied()));
            if outcome.clear {
                // (a row taken out is left empty, so the others keep their places: `chips` drops its pick)
                for &i in &mine {
                    selected[i].clear();
                }
                *event = WeldPanelEvent::PicksChanged;
            } else if let Some(&i) = outcome.removed.and_then(|index| mine.get(index)) {
                selected[i].clear();
                *event = WeldPanelEvent::PicksChanged;
            } else if let Some(on) = outcome.chain {
                *event = WeldPanelEvent::SketchChain(on);
            } else if outcome.activate {
                *event = WeldPanelEvent::Pick(kind);
            }
            if matches!(event, WeldPanelEvent::PicksChanged) {
                break;
            }
        }
        state.pick_hovered = hovered;
        joins(sink, state);
        // a point of a sketch picked for welds at points: all its points at once (pg2 task 8)
        let at_points = matches!(state.weld_type, WeldType::Spot | WeldType::Stud) || state.where_kind() == WhereKind::Point;
        if state.sketch_points && at_points {
            let mut clicked = false;
            render(sink, [Field::action("all_sketch_points", "All points of this sketch", true, &mut clicked)]);
            if clicked {
                *event = WeldPanelEvent::AllSketchPoints;
            }
        }
        // on a sketch (T79): left or right of the path where the two differ, and above or below it
        if state.floating && state.weld_type.floats() {
            if path_sided(state) {
                let (sides, targets) = (["Left of the path", "Right of the path"], ["weld:side:left", "weld:side:right"]);
                render(sink, [Field::segments("side", "Side", &mut state.side, &sides, &targets)]);
            } else {
                state.side = 0;
            }
            render(sink, [Field::toggle("flip_up", "Below the sketch", &mut state.flip_up)]);
            // (an edge weld's are below, with those on parts)
            if state.weld_type == WeldType::Fillet {
                corners_choice(sink, state, true);
            }
        } else if sided(state) && state.no_other_side.is_none() {
            // the side is a choice only where the bead can be built on either: a fillet's corner on
            // the other side of the standing part, a groove weld from the plates' other face
            side_choice(sink, state, "side", "Side");
            let side_hint = if !state.joint_unread && cut_one_way(state) {
                "Both: the groove's bead and a backing run on its back. The other side alone has no groove to fill."
            } else if !state.joint_unread && state.weld_type == WeldType::Butt && state.mitre_joint {
                "Other side: the opposite seam of the mitre. Both: one bead on each seam."
            } else if state.fills_relief() {
                "Other side: the face on the inside of the corner. Both: a face on each side."
            } else if state.weld_type == WeldType::Butt && state.t_one_face {
                "Other side: the same bead in the bevel, the arrow on the stem's flat face (the symbol under the line). Both: the bevel, and a fillet of its own size behind the stem."
            } else if state.joint_unread {
                "The joint picked is still being read: its side, corners and ends can be set once that is done."
            } else if flares(state) {
                "Other side: the channel on the far side of the round. Both: one bead in each channel."
            } else if state.hollow_joint || (state.weld_type == WeldType::Fillet && state.other_inside && !state.closed_run && !state.all_around) {
                "Other side: inside the tube or box section. Both: inside and outside."
            } else if groove && state.groove_name() == "square" {
                "Other side: welded from the opposite face. Both: the gap welded from each face, with a finish on both."
            } else if groove {
                "Other side: welded from the opposite face. Both: one bead from each face of the double groove."
            } else if state.weld_type == WeldType::Fillet && (state.closed_run || state.all_around) {
                "Other side: inside the tube or box section, or the far face where the part goes through. Both: one bead on each."
            } else if state.weld_type == WeldType::Edge && state.mitre_joint {
                "Other side: the opposite seam of the mitre. Both: one bead on each seam."
            } else if state.weld_type == WeldType::Edge {
                "Other side: the plates' far ends, behind the joint. Both: one bead at each end."
            } else {
                "Other side: the corner on the far side of the standing part. Both: one bead on each side."
            };
            render(sink, [Field::hint("side_hint", side_hint)]);
            own_weld_rows(sink, state);
        }
        // (elsewhere the side set in the symbol editor is kept: the editor says what the parts
        // cannot build)
        // a closed run is all around as it is: the mark sets only its symbol's circle, which a weld in
        // lengths has none of (ISO 2553:2019 4.5.2, W127)
        let in_lengths = laid_in_lengths(state);
        let no_mark = state.closed_run && in_lengths;
        // a fillet all around its joint: a bead on each side of the standing part; a run that
        // is closed by itself (a ring round a stud, a rod or a tube) is all around as it is
        // (a sketch has no joint to go round)
        // (nor a relief filled, whose one corner has nothing to go round)
        if state.weld_type == WeldType::Fillet && !state.floating && !state.fills_relief() {
            if state.all_around && !no_mark || !(state.no_way_around || no_mark) {
                let read = !state.joint_unread;
                render(sink, [Field::toggle("all_around", tr!("ui.weld.all_around"), &mut state.all_around).enabled(read)]);
            }
            let hint = if state.closed_run && in_lengths {
                Some("This joint runs closed (a ring): what is set under Length is laid round it, each length with its own two ends.")
            } else if state.closed_run {
                Some("This joint runs closed (a ring): the bead goes all the way round, with no ends. All around sets only the circle in its symbol.")
            } else if state.all_around && state.side_kept.is_some() {
                Some(
                    "All around: the bead runs round the standing part's foot, so it is on both its sides already. The side you chose comes back when All around is off.",
                )
            } else if state.all_around {
                Some("All around: the bead runs round the standing part's foot, its ends too.")
            } else {
                None
            };
            if let Some(hint) = hint {
                render(sink, [Field::hint("all_around_hint", hint)]);
            }
            // how two beads meet round an outside corner of the path (English for now, as the
            // edge weld's choice below)
            if !state.round_gap {
                corners_choice(sink, state, !state.bead_unread);
            }
        }
        // a box section's end is welded round all its walls, or on the ones clicked
        if state.weld_type == WeldType::Butt && !state.floating && state.hollow_joint {
            render(sink, [Field::toggle("all_around", tr!("ui.weld.all_around"), &mut state.all_around)]);
        }
        // (main's both-sides toggle is the side choice above here)
        if state.weld_type == WeldType::Edge {
            // on from the edges picked round the plates, where they run on in one loop (W639): edges that close it
            // themselves are all around as they are. On and laid in no loop, it can be taken off
            let goes_on = !state.no_way_around && !picks(state).is_empty();
            if !state.floating && (goes_on || (state.all_around && !state.closed_run)) {
                let read = !state.joint_unread;
                render(sink, [Field::toggle("all_around", tr!("ui.weld.all_around"), &mut state.all_around).enabled(read)]);
            }
            // how the cap turns a corner of its path: a mitre (following the material), rounded
            // like a bent bar, or wrapped round. English for now, as the Length section.
            corners_choice(sink, state, !state.bead_unread);
        }
        // the corners clicked in the view one by one (pg2 W2) undone at once, all wrapped
        // (offered while a corner may be turned another way: one clicked, or all by the Corners choice)
        let turned = !state.corners_at.is_empty() || (state.corner_default() != "wrapped" && state.preview_corners.iter().any(|corner| corner.2));
        if matches!(state.weld_type, WeldType::Fillet | WeldType::Edge) && turned {
            let mut clicked = false;
            render(sink, [Field::action("wrap_all_corners", tr!("ui.weld.wrap_all_corners"), true, &mut clicked)]);
            if clicked {
                state.wrap_all_corners();
            }
        }
    });
}

/// How the bead turns the corners of its path: wrapped round them, and the other ways that turn one of the corners
/// read otherwise than that. With no other way there is nothing to choose, and no row; before the corners are read
/// every way is there.
fn corners_choice(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState, read: bool) {
    let told = &state.preview_corners;
    let mitres = told.is_empty() || told.iter().any(|corner| corner.2);
    let rounds = told.is_empty() || told.iter().any(|corner| corner.3);
    // (each way by its place in the panel's own list: an edge weld's and a fillet's differ)
    let (id, set, wrapped, all) = if state.weld_type == WeldType::Edge {
        ("corners", &mut state.corners, 2, vec![(0, "Mitred", mitres), (1, "Rounded", rounds), (2, "Wrapped", true)])
    } else {
        ("fillet_corners", &mut state.fillet_corners, 0, vec![(0, "Wrapped", true), (1, "Mitred", mitres)])
    };
    let ways: Vec<(usize, &str)> = all.into_iter().filter(|way| way.2).map(|(place, name, _)| (place, name)).collect();
    if state.no_corners || ways.len() < 2 {
        return;
    }
    let names: Vec<&str> = ways.iter().map(|way| way.1).collect();
    // (one that is not there is built wrapped)
    let place = |way: usize| ways.iter().position(|(place, _)| *place == way);
    let current = place(*set).or(place(wrapped)).unwrap_or(0);
    let mut selected = current;
    render(sink, [Field::choice(id, "Corners", &mut selected, &names).enabled(read)]);
    if selected != current
        && let Some((way, _)) = ways.get(selected)
    {
        *set = *way;
    }
}

/// The parts the weld joins (W40): the picked ones, then those its bead was found to lie on. That it
/// joins one part only is said once its bead is read, and not of a weld that is made on one part.
fn joins(sink: &mut FieldsSink<'_>, state: &WeldPanelState) {
    let alone = state.joins.len() == 1;
    if state.joins.is_empty() || (alone && matches!(state.weld_type, WeldType::Surfacing | WeldType::Stud)) {
        return;
    }
    let named = |(part, found): &(String, bool)| if *found { tr!("ui.weld.joins.found", part = part) } else { part.clone() };
    let text = match state.joins.as_slice() {
        [(part, _)] if state.joins_read => tr!("ui.weld.joins.only", part = part),
        parts => parts.iter().map(named).collect::<Vec<_>>().join(", "),
    };
    render(sink, [Field::value("joins", tr!("ui.weld.joins"), &text)]);
    // the found part is another once both are picked by a face
    let picked = state.joins.iter().filter(|(_, found)| !found).count();
    if !alone && picked == 1 && matches!(state.weld_type, WeldType::Fillet | WeldType::Butt) {
        render(sink, [Field::hint("joins_change", tr!("ui.weld.joins.change"))]);
    }
}

/// Whether the weld is laid in lengths, a From/To or intermittent ones: each has two ends, on a ring
/// too.
fn laid_in_lengths(state: &WeldPanelState) -> bool {
    state.extent_built() && state.extent || state.in_rows(false) || state.in_rows(true)
}

/// Whether a floating weld lies otherwise on the left of its path than on the right: a fillet's first
/// leg, and a groove with one plate prepared (that plate).
fn path_sided(state: &WeldPanelState) -> bool {
    match state.weld_type {
        WeldType::Fillet => true,
        WeldType::Butt => matches!(state.groove_name(), "bevel" | "hy" | "j" | "k" | "jj" | "flare_bevel"),
        _ => false,
    }
}

/// Whether the bead can be built on the arrow side, the other side or both: a fillet (all around
/// its joint too, 12 Dec: the other side is the inside of a tube or a box section), and a groove
/// weld: a gap or a double groove from either face, a single one from both (B20-U3, W97), a mitre on
/// either seam, a flare in either channel beside its round (B21-U3); not a relief filled, whose fill goes
/// through the sheet.
pub(super) fn sided(state: &WeldPanelState) -> bool {
    match state.weld_type {
        WeldType::Fillet => true,
        // (an edge weld's other side: the plates' far ends behind the joint)
        WeldType::Edge => true,
        WeldType::Butt => !state.fills_relief() || state.fills_to_a_depth(),
        _ => false,
    }
}

/// Whether the weld is a butt weld in a groove cut from one face of the plates only: the other side
/// alone is refused there (W97). Not on a T, where the side follows the model (pg2 W2, 14 Dec), nor on a
/// mitre, whose two seams are its sides.
pub(super) fn cut_one_way(state: &WeldPanelState) -> bool {
    state.weld_type == WeldType::Butt
        && !state.t_one_face
        && !state.mitre_joint
        && !state.fills_relief()
        && matches!(state.groove_name(), "v" | "bevel" | "u" | "j" | "y" | "hy")
}

/// Said of the other side alone there.
pub(super) const CUT_ONE_WAY: &str =
    "This groove is open on the other face only, so there is nothing to fill from this side. Both gives it a backing run.";

/// Whether the weld is a flare weld on parts: a round beside a flat, or two rounds.
fn flares(state: &WeldPanelState) -> bool {
    state.weld_type == WeldType::Butt && !state.floating && solidcraft_engine::doc::weld::FLARE_GROOVES.contains(&state.groove_name())
}

/// The side choice's options, as their hover text (catalog keys).
pub(super) const SIDE_LABELS: [&str; 3] = ["ui.weld.arrow", "ui.weld.other", "ui.weld.both_sides"];

/// Arrow side, other side or both sides, as one control of three icons (the words did not fit
/// the panel: they are the icons' hover text). Both sides is kept as `both_sides` with the arrow
/// side: the document knows the two sides only, and a flag for both. Not shown where the parts
/// give the weld no other side ([`WeldPanelState::no_other_side`], W116).
pub(super) fn side_choice(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState, id: &'static str, label: &str) {
    if state.both_sides {
        state.side = 0;
    }
    let current = if state.both_sides { 2 } else { state.side.min(1) };
    let mut selected = current;
    let off = cut_one_way(state).then_some((1, CUT_ONE_WAY));
    let field = Field::control(
        id,
        Control::Icons {
            leading: None,
            label,
            labels: &SIDE_LABELS,
            icons: &["weld_side_arrow", "weld_side_other", "weld_side_both"],
            selected: &mut selected,
            off,
        },
    )
    .enabled(!state.joint_unread);
    render(sink, [field]);
    if selected != current {
        state.both_sides = selected == 2;
        state.side = usize::from(selected == 1);
    }
}

/// Under Both: whether the other side has a weld of its own (W62), and which of the two Type, Size and
/// Finish set. English for now, as the Length section.
fn own_weld_rows(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    if !state.both_sides || state.fills_relief() {
        return;
    }
    // (a T cut from one face has a fillet behind its groove, never the same weld: nothing to tick)
    if !(state.weld_type == WeldType::Butt && state.t_one_face) {
        let mut own = state.other.is_some();
        let read = !state.joint_unread;
        render(sink, [Field::toggle("other_own", "Different weld on the other side", &mut own).enabled(read)]);
        if own != state.other.is_some() {
            // it starts as the arrow side's weld, its boxes shown to be changed
            state.other = own.then(|| Box::new(WeldPanelState { other: None, ..state.clone() }));
            state.editing_other = own;
            state.other_in_step();
        }
    }
    if state.other.is_none() {
        return;
    }
    let mut at = usize::from(state.editing_other);
    render(
        sink,
        [
            Field::segments(
                "editing_side",
                "Editing",
                &mut at,
                &[tr!("ui.weld.arrow"), tr!("ui.weld.other")],
                &["weld:editing:arrow", "weld:editing:other"],
            ),
            Field::hint(
                "editing_hint",
                "Type, Size, Finish and the intermittent lengths are this side's own. Everything else is the same on both sides.",
            ),
        ],
    );
    state.editing_other = at == 1;
}

/// The type of the other side's own weld, where the palette stands for the arrow side's.
fn other_type(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    let types = state.other_types.clone();
    let Some(mut other) = state.other.take() else { return };
    group(host, "type", |sink| symbol_form::side_shape(sink, &mut other, types.as_deref()));
    // (another type's draft has an overlap of its own; this one is both sides')
    other.overlap.clone_from(&state.overlap);
    state.other = Some(other);
}

/// `draw` a section for the side being edited. The overlap of blended toes is shared by both sides.
fn of_side(state: &mut WeldPanelState, draw: impl FnOnce(&mut WeldPanelState)) {
    if !state.edits_other() {
        draw(state);
    } else if let Some(mut other) = state.other.take() {
        draw(&mut other);
        state.overlap.clone_from(&other.overlap);
        state.other = Some(other);
    }
}

/// The finishes a bead can be built with: its face, whether its toes are blended, its name (a
/// catalog key, or English for now) and its contour mark ([`finish_icon`]).
static FINISHES: [(Face, bool, &str, &str); 5] = [
    (Face::Standard, false, "ui.weld.face.standard", "none"),
    (Face::Flat, false, "ui.weld.face.flat_flush", "flat"),
    (Face::Convex, false, "ui.weld.convex", "convex"),
    (Face::Concave, false, "ui.weld.concave", "concave"),
    (Face::Convex, true, "Blended toes", "blended"),
];

/// A finish's icon: its contour mark (ISO 2553's supplementary symbol) drawn on the symbol of the
/// weld it finishes, as it stands in the weld symbol. On a fillet the mark lies along the slanted
/// side, on the others level above.
pub(super) fn finish_icon(weld_type: WeldType, mark: &str) -> &'static str {
    match (weld_type, mark) {
        (WeldType::Fillet, "flat") => "weld_contour_fillet_flat",
        (WeldType::Fillet, "convex") => "weld_contour_fillet_convex",
        (WeldType::Fillet, "blended") => "weld_contour_fillet_blended",
        (WeldType::Fillet, "concave") => "weld_contour_fillet_concave",
        (WeldType::Fillet, _) => "weld_contour_fillet_none",
        (WeldType::Edge, "flat") => "weld_contour_edge_flat",
        (WeldType::Edge, "convex") => "weld_contour_edge_convex",
        (WeldType::Edge, "concave") => "weld_contour_edge_concave",
        // (on a mitre, where it is the groove weld's bead: that one's mark)
        (WeldType::Edge, "blended") => "weld_contour_butt_blended",
        (WeldType::Edge, _) => "weld_contour_edge_none",
        (WeldType::Plug, "flat") => "weld_contour_plug_flat",
        (WeldType::Plug, "convex") => "weld_contour_plug_convex",
        (WeldType::Plug, "concave") => "weld_contour_plug_concave",
        (WeldType::Plug, _) => "weld_contour_plug_none",
        (_, "flat") => "weld_contour_butt_flat",
        (_, "convex") => "weld_contour_butt_convex",
        (_, "concave") => "weld_contour_butt_concave",
        (_, "blended") => "weld_contour_butt_blended",
        _ => "weld_contour_butt_none",
    }
}

/// The types whose bead takes a finish.
pub(super) fn finished(weld_type: WeldType) -> bool {
    matches!(weld_type, WeldType::Fillet | WeldType::Butt | WeldType::Edge | WeldType::Plug)
}

/// The finishes this type's bead can be built with, as icons with the chosen one lit. Returns
/// the chosen finish's name. Blended toes is a choice where the bead has them
/// ([`WeldPanelState::blends`]): a convex face whose toes run out smoothly over the parts.
pub(super) fn finish_choice(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState, id: &'static str, label: &str) -> &'static str {
    let (weld_type, mitre, blends) = (state.weld_type, state.mitre_joint, state.blends());
    let level = state.level_only;
    let choices: Vec<&(Face, bool, &str, &str)> = FINISHES
        .iter()
        .filter(|(face, blended, ..)| match weld_type {
            // no concave face on a touching mitre (B18, AlexanderMech 18 Dec)
            WeldType::Butt | WeldType::Edge if mitre && *face == Face::Concave => false,
            // the level face alone round a tube as wide as the round one it stands on (H128)
            WeldType::Butt if level && !matches!(face, Face::Standard | Face::Flat) => false,
            _ => blends || !*blended,
        })
        .collect();
    let find =
        |state: &WeldPanelState| choices.iter().position(|(face, blended, ..)| *blended == state.blend_toes && (*blended || *face == state.face));
    let current = match find(state) {
        Some(index) => index,
        None => {
            state.blend_toes = false;
            state.face = if weld_type == WeldType::Edge { Face::Flat } else { Face::Standard };
            find(state).unwrap_or(0)
        }
    };
    let mut selected = current;
    let labels: Vec<&'static str> = choices.iter().map(|choice| choice.2).collect();
    let icons: Vec<&'static str> = choices.iter().map(|choice| finish_icon(weld_type, choice.3)).collect();
    // (nothing to hollow out: greyed with its reason, w451)
    let off = state.no_hollow.filter(|_| weld_type == WeldType::Butt).and_then(|why| Some((choices.iter().position(|c| c.0 == Face::Concave)?, why)));
    render(sink, [Field::control(id, Control::Icons { leading: None, label, labels: &labels, icons: &icons, selected: &mut selected, off })]);
    if selected != current
        && let Some((face, blended, ..)) = choices.get(selected)
    {
        state.face = *face;
        state.blend_toes = *blended;
    }
    choices.get(selected).or(choices.first()).map_or("", |choice| choice.2)
}

/// The bead's finish: its face, as icons. Shown for the types whose bead takes one.
fn finish(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    if !state.blends() {
        state.blend_toes = false;
    }
    if !finished(state.weld_type) {
        return;
    }
    group_titled(host, "face", tr!("ui.design_properties.finish"), |sink| {
        let chosen = finish_choice(sink, state, "face_profile", tr!("ui.weld.section.face"));
        // the chosen finish by name under the icons, and what blended toes are
        render(sink, [Field::hint("face_chosen", tr(chosen))]);
        if state.blend_toes {
            let hint = if state.weld_type == WeldType::Fillet {
                "A convex face whose toes run out smoothly over the parts. Its height and its overlap are under Size."
            } else {
                "A convex cap that runs out smoothly over the plates. Its height and its overlap are under Size."
            };
            render(sink, [Field::hint("blend_hint", hint)]);
        }
        // (the other side's own weld has no root and no end shapes of its own)
        if state.is_other {
            return;
        }
        // the root's shape under a full-penetration weld (a backing strip is not offered: 8a). A
        // groove welded from both sides has its root inside the weld: no root to choose; nor on a flare,
        // whose root side is the far channel (B21-U2)
        if state.weld_type == WeldType::Butt && (state.both_sides || flares(state)) {
            state.root = 0;
        } else if state.weld_type == WeldType::Butt && state.floating && matches!(state.groove_name(), "x" | "k" | "uu" | "jj") {
            // (a sketched groove open on both faces is always welded from both)
            state.root = 0;
        } else if state.weld_type == WeldType::Butt {
            render(
                sink,
                [
                    Field::choice(
                        "root",
                        tr!("ui.weld.root"),
                        &mut state.root,
                        &[tr!("ui.weld.root.as_welded"), tr!("ui.weld.root.melt_through"), tr!("ui.weld.root.backing_run")],
                    ),
                    // (the back run is on the root side of any fusion weld, ISO 2553:2019 3.13; on a
                    // T joint ISO 9692-1:2003 Table 2 No. 2.10 lays it in the corner behind the stem)
                    Field::hint(
                        "root_hint",
                        "Melt-through and backing run add a root bead on the root side: under the plates of a butt joint, in the corner behind the stem of a T joint.",
                    ),
                ],
            );
            // how high a melt-through is asked, which its sign on the symbol gives
            if state.root == 1 {
                let basic = state.shown(solidcraft_engine::doc::weld_build::ROOT_BEAD);
                let label = tr!("ui.weld.root_height", unit = &state.unit.0);
                let hint = if symbol::convention(state) == Ok(solidcraft_feature_weld::symbol_drawing::Convention::AwsA2_4_2020) {
                    tr!("ui.weld.root_height.aws", height = &basic, unit = &state.unit.0)
                } else {
                    tr!("ui.weld.root_height.iso", height = &basic, unit = &state.unit.0)
                };
                render(sink, [Field::text("root_height", &label, &mut state.root_height, &basic), Field::hint("root_height_hint", &hint)]);
            }
        }
        // what lies in the root before welding: on the symbol and in the weld list, never drawn in the model (W878)
        if let Some(offered) = state.root_insert_offered() {
            let (label, hint) = if offered == "spacer" {
                (tr!("ui.weld.root_insert.spacer"), tr!("ui.weld.root_insert.spacer_hint"))
            } else {
                (tr!("ui.weld.root_insert.consumable"), tr!("ui.weld.root_insert.consumable_hint"))
            };
            let was = state.root_insert() == Some(offered);
            let mut on = was;
            render(sink, [Field::toggle("root_insert", label, &mut on)]);
            if on != was {
                state.root_insert = if on { offered.to_owned() } else { String::new() };
            }
            if on {
                let note = &mut state.root_insert_note;
                render(sink, [Field::text("root_insert_note", tr!("ui.weld.root_insert.note"), note, ""), Field::hint("root_insert_hint", hint)]);
                symbol_form::one_line(&mut state.root_insert_note, 128);
            }
        }
        // the order of the two, which the symbol shows (ISO 2553:2019 Table 3 No. 5 a and b)
        if state.weld_type == WeldType::Butt && state.root == 2 {
            let orders = [tr!("ui.weld.back_run.before"), tr!("ui.weld.back_run.after")];
            render(sink, [Field::choice("back_run_after", tr!("ui.weld.back_run"), &mut state.back_run_after, &orders)]);
        }
        // a fillet's and an edge weld's bead take end shapes, its start's and its last end's
        // each (6c; a fillet closed round its joint has no ends). English for now, as the Length
        // section.
        // (nor one all around, 12 Dec; a length of either has two, B13 U1)
        let round = state.closed_run || state.round_gap || state.all_around;
        // (an edge weld's cap round a tab in its slot, or round the plates, neither: B7-U7)
        let round = if state.weld_type == WeldType::Edge { state.closed_run || (state.all_around && state.path_closes) } else { round };
        // (a sketch path says itself whether it closes: B27-U8)
        let round = if state.floating { state.path_closes } else { round };
        let ring = round && !laid_in_lengths(state);
        // (nor a relief filled, which ends against the bends and the walls all round)
        if matches!(state.weld_type, WeldType::Fillet | WeldType::Edge) && !ring && !state.fills_relief() {
            let shapes = [tr!("ui.weld.square"), tr!("ui.weld.tapered"), tr!("ui.weld.rounded")];
            // (some edge welds are known to close only by their bead)
            let read = if state.weld_type == WeldType::Edge { !state.bead_unread } else { !state.joint_unread };
            render(
                sink,
                [
                    Field::choice("ends", "Start end", &mut state.ends, &shapes).enabled(read),
                    Field::choice("last_end", "Last end", &mut state.last_end, &shapes).enabled(read),
                ],
            );
            if state.spans && state.extent_built() {
                render(
                    sink,
                    [Field::hint(
                        "ends_hint",
                        "Every intermittent length takes both: the start end's shape where it starts, the last end's where it ends.",
                    )],
                );
            }
        }
    });
}

/// From/To (6a): the part of its path the weld covers, a start after the path's start and a
/// length. Only the types whose bead it cuts have it (English for now, as the rest of the panel).
fn length(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    // tacks and spots: only which ones to leave out (pg2-4)
    if state.instances_built() {
        if !one_alone(state) {
            group_titled(host, "instances", "Instances", |sink| skip_row(sink, state));
        }
        return;
    }
    if state.edits_other() {
        other_length(host, state);
        return;
    }
    if state.rows_separate() {
        row_lengths(host, state);
        return;
    }
    if !state.extent_built() {
        return;
    }
    // lengths in mm shown in the design's unit (item 18)
    let (k, unit) = (state.unit.1, state.unit.0.clone());
    let suffix = format!(" {unit}");
    group_titled(host, "length", "Length", |sink| {
        if let Some(path) = state.path_length.filter(|l| l.is_finite() && *l > 0.0) {
            // how much of the path is welded: typed shorter it is a From/To from the same start,
            // and the whole path again it is none
            let covered = state.covered_length(path);
            let mut length = covered / k;
            if state.limits.to.picked.is_some() {
                // (To gives it)
                render(sink, [Field::value("path_length_measured", "Path length", &format!("{}{suffix}", state.shown(covered)))]);
            } else {
                let (range, step) = (path.min(0.1) / k..=path / k, 1.0 / k.max(1.0));
                render(sink, [Field::numeric("path_length", Numeric::Number("Path length", &mut length, range, step, &suffix))]);
            }
            if (length * k - covered).abs() > 1e-9 {
                state.cover_length(path, length * k);
            }
            if state.joint_paths.iter().any(|paths| paths.len() > 1) {
                let hint = "Several joints: the length shown is the longest one's. From/To and intermittent lengths start anew on each joint.";
                render(sink, [Field::hint("joints_hint", hint)]);
            }
        }
        let whole = !state.extent;
        render(sink, [Field::toggle("extent", "From/To length", &mut state.extent)]);
        // switched on it covers what the weld covers now, the whole path: nothing moves until one
        // of its boxes or arrows does
        if whole
            && state.extent
            && let Some(path) = state.path_length.filter(|l| l.is_finite() && *l > 0.0)
        {
            state.extent_start = "0".into();
            state.cover_length(path, path);
        }
        if state.extent {
            // (no label here is wider than "Weld process", which every type has: a wider one takes the room
            // of every box in the panel, and then widens the panel)
            limits::ends(sink, state);
        }
        intermittent(sink, state);
        let in_rows = state.in_rows(false) || state.in_rows(true);
        rows_edited(sink, state, in_rows);
    });
}

/// The Length section of a surfacing layer's bead rows (W89): their intermittent lengths, whole rows
/// unless ticked. A layer has no path, so no From/To.
fn row_lengths(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    group_titled(host, "length", "Length", |sink| {
        intermittent(sink, state);
        if state.spans {
            let hint = "Every row is laid in these lengths, counted along the longest one. Layers below the rows stay whole.";
            render(sink, [Field::hint("row_lengths_hint", hint)]);
        }
    });
}

/// The Length section of the other side's own weld: its intermittent lengths (W62 Q2; AWS A2.4:2012
/// Figure 10(B)). From/To is both sides', under the arrow side.
fn other_length(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    let Some(mut other) = state.other.take() else { return };
    if other.extent_built() {
        group_titled(host, "length", "Length", |sink| {
            intermittent(sink, &mut other);
            let in_rows = other.spans || state.in_rows(false);
            rows_edited(sink, state, in_rows);
        });
    }
    state.other = Some(other);
}

/// The lengths set on their own, both sides', where a side is laid `in_rows`; none is picked where
/// neither is.
fn rows_edited(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState, in_rows: bool) {
    if in_rows {
        section_rows(sink, state);
    } else {
        (state.section_picked, state.skipping) = (None, false);
    }
}

/// Intermittent lengths (6b): weld length and gap or pitch, from the path's start (or the From/To
/// start), as many as fit unless a count is typed.
fn intermittent(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    render(sink, [Field::toggle("spans", "Intermittent", &mut state.spans)]);
    if !state.spans {
        return;
    }
    let unit = state.unit.0.clone();
    let (gap_label, pitch_label, weld_label) = (format!("Gap, {unit}"), format!("Pitch, {unit}"), format!("Weld, {unit}"));
    let (length_hint, gap_hint) = (state.shown(10.0), state.shown(30.0));
    let count = state.span_count.clone();
    render(
        sink,
        [
            Field::text("span_length", &weld_label, &mut state.span_length, &length_hint),
            Field::text("span_count", "Count", &mut state.span_count, "as many as fit"),
        ],
    );
    // (under Count, so that its box stays where it is while 12 is typed)
    if !state.one_length_asked() {
        let spaced = state.span_by_gap;
        render(sink, [Field::choice("span_by_gap", "Spacing", &mut state.span_by_gap, &["Pitch (centre to centre)", "Gap (end to start)"])]);
        if state.span_by_gap != spaced {
            state.respaced();
        }
        let (key, label, text) = if state.span_by_gap == 1 {
            ("span_gap", gap_label.as_str(), &mut state.span_gap)
        } else {
            ("span_pitch", pitch_label.as_str(), &mut state.span_pitch)
        };
        render(sink, [Field::text(key, label, text, &gap_hint)]);
    }
    // a count typed is built: the gap gives way where it is too wide for it
    if state.span_count != count {
        state.fit_spans();
    }
    if let Some(why) = state.spans_problem().or_else(|| state.spans_short()) {
        render(sink, [Field::warning("spans_why", &why)]);
    }
    if state.staggered_shown() {
        let staggered = state.staggered;
        render(sink, [Field::toggle("staggered", "Staggered (other side in the gaps)", &mut state.staggered)]);
        if state.staggered != staggered {
            state.fit_spans();
        }
    }
}

/// A weld's end shapes as saved, in the order of the panel's choices.
const END_SHAPES: [&str; 3] = ["square", "tapered", "rounded"];

/// A length of the row set on its own by more than its skip (6d).
fn section_edited(e: &solidcraft_engine::doc::weld::WeldSection) -> bool {
    e.start.is_some() || e.length.is_some() || e.ends.is_some() || e.last_end.is_some()
}

/// Numbers of lengths of the row by side, "2, 3, 1 (other side)".
fn section_numbers<'a>(sections: impl Iterator<Item = &'a solidcraft_engine::doc::weld::WeldSection>) -> String {
    let mut keys: Vec<(bool, u32)> = sections.map(|e| (e.other_side, e.number)).collect();
    keys.sort_unstable();
    keys.iter().map(|(other, n)| if *other { format!("{n} (other side)") } else { n.to_string() }).collect::<Vec<_>>().join(", ")
}

/// The intermittent row's lengths set on their own (6d; English for now): the length picked in
/// the view gets a box with its number of N, Previous and Next to the one before and after, its start, length
/// and end shapes (none set: the weld's), and Back to the row; the edited ones are listed with
/// Reset all sections; the Instances to skip field puts a checkbox on each length in the view.
fn section_rows(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    if let Some((side, number)) = state.section_picked
        && let Some(span) = state.section_span(side, number)
    {
        let row = state.section_runs.iter().flat_map(|(_, row)| row.iter());
        let numbers: Vec<u32> = row.filter(|s| s.other_side == side).map(|s| s.number).collect();
        let before = numbers.iter().copied().filter(|n| *n < number).max();
        let after = numbers.iter().copied().filter(|n| *n > number).min();
        let title = format!("Section {number} of {}", span.of);
        let edit = state.sections.iter().find(|e| e.number == number && e.other_side == side).cloned().unwrap_or_default();
        let shape = |own: &Option<String>, weld: usize| own.as_deref().and_then(|e| END_SHAPES.iter().position(|s| *s == e)).unwrap_or(weld);
        let (mut ends, mut last_end) = (shape(&edit.ends, state.ends), shape(&edit.last_end, state.last_end));
        let shown = (ends, last_end);
        let shapes = [tr!("ui.weld.square"), tr!("ui.weld.tapered"), tr!("ui.weld.rounded")];
        // mm, shown in the design's unit (item 18)
        let (k, suffix) = (state.unit.1, format!(" {}", state.unit.0));
        let ([low, high], (mut start, mut length)) = (span.room.map(|v| v / k), (span.start / k, span.length / k));
        let (step, shortest) = (0.5 / k.max(1.0), 0.1 / k);
        let (mut previous, mut next, mut back) = (false, false, false);
        render(
            sink,
            [
                Field::content("section_title", Content::Heading(&title)),
                Field::control(
                    "section_step",
                    Control::Actions {
                        buttons: vec![
                            ("weld:section previous", tr!("ui.weld.section_previous"), before.is_some(), &mut previous),
                            ("weld:section next", tr!("ui.weld.section_next"), after.is_some(), &mut next),
                        ],
                    },
                ),
                Field::numeric("section_start", Numeric::Number("Start", &mut start, low..=(high - span.length / k).max(low), step, &suffix)),
                Field::numeric(
                    "section_length",
                    Numeric::Number("Length", &mut length, shortest..=(high - span.start / k).max(shortest), step, &suffix),
                ),
                Field::choice("section_ends", "Start end", &mut ends, &shapes),
                Field::choice("section_last_end", "Last end", &mut last_end, &shapes),
                Field::action("section_back", "Back to the row", true, &mut back),
                Field::hint("section_hint", "Esc or a click off the weld: back to the whole row."),
            ],
        );
        let (weld_ends, weld_last) = (state.ends, state.last_end);
        let own = |chosen: usize, weld: usize| END_SHAPES.get(chosen).filter(|_| chosen != weld).map(|s| (*s).to_owned());
        let (start, length) = (start * k, length * k);
        if (start - span.start).abs() > 1e-9 {
            state.section_mut(side, number).start = Some(start);
        }
        if (length - span.length).abs() > 1e-9 {
            state.section_mut(side, number).length = Some(length);
        }
        if ends != shown.0 {
            state.section_mut(side, number).ends = own(ends, weld_ends);
        }
        if last_end != shown.1 {
            state.section_mut(side, number).last_end = own(last_end, weld_last);
        }
        state.section_picked = match (previous, next, back) {
            (_, _, true) => None,
            (true, ..) => before.map(|n| (side, n)),
            (_, true, _) => after.map(|n| (side, n)),
            _ => state.section_picked,
        };
    }
    // skips alone are cleared by their own field
    let edited = section_numbers(state.sections.iter().filter(|e| section_edited(e)));
    if !edited.is_empty() {
        let text = format!("Edited: section {edited}");
        let mut reset = false;
        render(sink, [Field::hint("section_edited", &text), Field::action("section_reset", "Reset all sections", true, &mut reset)]);
        if reset {
            state.sections.clear();
        }
    }
    if !one_alone(state) {
        skip_row(sink, state);
    }
}

/// Whether the weld is one spot, tack or length, which cannot be left out: a weld of none is refused. Not while
/// it is left out already or is being ticked, so that it can be taken back.
fn one_alone(state: &WeldPanelState) -> bool {
    let laid: usize = state.section_runs.iter().map(|(_, row)| row.len()).sum();
    laid == 1 && !state.skipping && !state.sections.iter().any(|e| e.skip)
}

/// The Instances to skip field: while active, each length (tack, spot) has a checkbox in the view.
fn skip_row(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    let skipped = section_numbers(state.sections.iter().filter(|e| e.skip));
    let text = match (skipped.is_empty(), state.skipping) {
        (false, _) => skipped.as_str(),
        (true, true) => "Tick them in the view",
        (true, false) => "None",
    };
    let (mut pick, mut clear) = (false, false);
    // (its name on a line of its own: as the box's label it takes the room of every box in the panel)
    let name = tr!("ui.pattern_skip");
    let tip = format!("{name}: click, then tick in the view the ones to leave out");
    render(sink, [Field::hint("section_skip_label", name)]);
    render(
        sink,
        [Field::control(
            "section_skip",
            Control::Pick {
                label: "",
                text,
                active: state.skipping,
                filled: !skipped.is_empty(),
                tip: &tip,
                clear_tip: "Skip none",
                handles: ["weld:section skip", "weld:section skip clear"],
                pick: &mut pick,
                clear: &mut clear,
            },
        )],
    );
    if pick {
        state.skipping = !state.skipping;
    }
    if clear {
        state.sections.iter_mut().for_each(|e| e.skip = false);
        state.sections.retain(section_edited);
    }
}

/// What a weld problem says is listed only when there is one.
fn notices(host: &mut impl ToolBody, state: &WeldPanelState, event: &mut WeldPanelEvent) {
    let symbol_only = symbol::told(state);
    let of_standard = symbol::standard_told(state);
    if state.notices.is_empty() && symbol_only.is_none() && of_standard.is_empty() {
        return;
    }
    group(host, "notices", |sink| {
        if let Some(text) = &symbol_only {
            render(sink, [Field::hint("weld_symbol_only", text)]);
        }
        for (n, text) in of_standard.iter().enumerate() {
            render(sink, [Field::hint(&format!("weld_symbol_standard_{n}"), text)]);
        }
        // Stable sort retains source order among notices of equal severity.
        let mut order: Vec<_> = state.notices.iter().enumerate().collect();
        order.sort_by_key(|(_, n)| match n.kind {
            NoticeKind::Refusal | NoticeKind::Lost => 0,
            NoticeKind::Clash => 1,
            NoticeKind::Warn => 2,
            NoticeKind::Info => 3,
        });
        for (index, notice) in order {
            use solidcraft_ui_intent::form::ResultSeverity;
            let severity = match notice.kind {
                NoticeKind::Warn | NoticeKind::Clash => ResultSeverity::Warning,
                NoticeKind::Refusal | NoticeKind::Lost => ResultSeverity::Error,
                NoticeKind::Info => ResultSeverity::Normal,
            };
            let key = format!("weld_notice_{index}");
            let action_key = format!("{key}:action");
            let actions = match &notice.action {
                Some(NoticeAction::UseFit(value)) => vec![(action_key.clone(), tr!("ui.weld.use_fit", value = value))],
                Some(NoticeAction::PickAgain) => vec![(action_key.clone(), tr!("ui.weld.pick_again").to_owned())],
                Some(NoticeAction::Stretches(chips)) => {
                    chips.iter().enumerate().map(|(i, label)| (format!("{key}:stretch:{i}"), tr(label).to_owned())).collect()
                }
                None => Vec::new(),
            };
            let mut inspected = false;
            let mut chosen = None;
            render(
                sink,
                [Field::accessory(
                    &key,
                    crate::tool_form::Accessory::Notice {
                        message: notice.text.as_deref().unwrap_or_else(|| tr(notice.message)),
                        icon: icon_name(notice.kind),
                        severity,
                        inspected: &mut inspected,
                        actions,
                        chosen: &mut chosen,
                    },
                )],
            );
            if inspected {
                *event = WeldPanelEvent::InspectNotice(index);
            }
            if let Some(action) = chosen {
                *event = match notice.action {
                    Some(NoticeAction::UseFit(_)) => WeldPanelEvent::UseFit(index),
                    Some(NoticeAction::PickAgain) => WeldPanelEvent::PickAgain(index),
                    Some(NoticeAction::Stretches(_)) => WeldPanelEvent::WeldStretch(index, action),
                    None => WeldPanelEvent::None,
                };
            }
        }
    });
}

fn icon_name(kind: NoticeKind) -> &'static str {
    match kind {
        NoticeKind::Warn => "weld_state_tight",
        NoticeKind::Clash => "weld_state_clash",
        NoticeKind::Refusal | NoticeKind::Lost => "weld_state_lost_reference",
        NoticeKind::Info => "weld_state_no_mass",
    }
}

/// The rare things, closed until asked for. Only the types with something there have the section.
fn advanced(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    // (a root gap does not change the bead: never kept; the gap is the gap between the plates as modelled)
    // (nothing picked yet: the gap copied from a floating groove waits for its sketch, W61)
    if !state.floating && !state.pick_list().is_empty() {
        state.root_gap.clear();
    }
    // what is inside, said on the closed row (English for now). Density is not in the panel (7 Dec,
    // weld playground): it goes in the weld table; a saved weld's density is kept as it is.
    // (a butt weld's passes have a section of their own: [`passes`])
    // While the other side is edited: its own penetration and halves (W62).
    let of_other = state.edits_other();
    let inside = match state.side_edited().weld_type {
        // (a relief filled is through the sheet already, and its halves meet at one height)
        _ if state.fills_relief() => return,
        WeldType::Fillet => "Penetration, shape per half",
        WeldType::Butt
        | WeldType::Edge
        | WeldType::Plug
        | WeldType::Surfacing
        | WeldType::Spot
        | WeldType::Seam
        | WeldType::Stud
        | WeldType::Tack
        | WeldType::Interface => return,
    };
    group(host, "advanced", |sink| {
        render(
            sink,
            [Field::accessory("advanced", crate::tool_form::Accessory::Disclosure { label: inside, expanded: &mut state.advanced_open })
                .target("weld:advanced")],
        );
        if !state.advanced_open {
            return;
        }
        let unit = if state.unit.0 == "mm" { tr!("ui.weld.mm") } else { state.unit.0.as_str() };
        // (it can be welded, so it is asked for on a sketch too: ruling of 21 Dec)
        let hint = if state.floating {
            "ui.weld.size.penetration_sketch"
        } else {
            "The throat (a) plus the depth fused past the corner, so larger than the throat. Drawn inside the parts: seen in a section."
        };
        let rows = vec![SizeRow {
            name: "s",
            label: "Throat with penetration",
            letter: Some("s"),
            value: match state.other.as_mut() {
                Some(other) if of_other => &mut other.size.s,
                _ => &mut state.size.s,
            },
            placeholder: "",
            unit,
            hint: Some(hint),
        }];
        render(
            sink,
            [Field::accessory(
                "advanced_values",
                crate::tool_form::Accessory::WeldSize(SizeSection { sketch: None, rows, focus: &mut state.focus_dimension, reveal: false }),
            )],
        );
        match state.other.as_deref_mut() {
            Some(other) if of_other => second_half(sink, other),
            _ => second_half(sink, state),
        }
    });
}

/// A fillet's halves set on their own (W23): each half's height and the second half's face, shown
/// while the switch is on.
fn second_half(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    let was_on = state.different_halves;
    render(sink, [Field::toggle("different_halves", tr!("ui.weld.different_halves"), &mut state.different_halves)]);
    if !state.different_halves {
        return;
    }
    // the second half starts as the first, so switching on changes nothing until it is set
    if !was_on {
        // (a standard face is built flat, and a half is flat, convex or concave)
        state.face2 = if curved(state.face) { state.face } else { Face::Flat };
    }
    // a flat half has no height: its field is greyed
    // the halves' heights in the design's unit (item 18)
    let unit = if state.unit.0 == "mm" { tr!("ui.weld.mm").to_owned() } else { state.unit.0.clone() };
    let half_height = state.shown(HALF_HEIGHT.parse::<f64>().unwrap_or(0.0));
    height(
        sink,
        "h1",
        tr!("ui.weld.h1"),
        &mut state.size.h1,
        if state.unit.0 == "mm" { HALF_HEIGHT } else { &half_height },
        curved(state.face),
        &unit,
    );
    let faces = [Face::Flat, Face::Convex, Face::Concave];
    // the standard face is not listed: it is built flat, the first one here
    let before = faces.iter().position(|face| *face == state.face2).unwrap_or(0);
    let mut selected = before;
    render(
        sink,
        [Field::control(
            "face2_profile",
            Control::Icons {
                leading: None,
                label: tr!("ui.weld.face_second"),
                labels: &["ui.weld.face.flat_flush", "ui.weld.convex", "ui.weld.concave"],
                icons: &["weld_face_flat", "weld_face_convex", "weld_face_concave"],
                selected: &mut selected,
                off: None,
            },
        )],
    );
    if selected != before
        && let Some(face) = faces.get(selected)
    {
        state.face2 = *face;
    }
    // an empty second half takes the first half's height (a flat first half's: the default)
    let placeholder = if state.second_follows_first() { state.second_height_default().to_owned() } else { half_height };
    height(sink, "h2", tr!("ui.weld.h2"), &mut state.size.h2, &placeholder, curved(state.face2), &unit);
}

/// A half's face height, greyed out unless `enabled`; empty, it takes the height shown greyed in
/// the field. `unit`: the design's, the panel's boxes read in it.
fn height(sink: &mut FieldsSink<'_>, key: &str, label: &str, value: &mut String, placeholder: &str, enabled: bool, unit: &str) {
    render(
        sink,
        [Field::accessory(key, crate::tool_form::Accessory::Dimension { label: Some(label), value, placeholder, unit, focus: false })
            .enabled(enabled)],
    );
}

/// One column of the symbol editor: `width` wide, its rows top down.
fn column(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_width(width);
        add(ui);
    });
}

/// The weld symbol's editor in a window of its own, over the model, laid out as the symbol is:
/// the marks, the two sides of the reference line, the tail, then the symbol and the section
/// drawn large. The same record as the bead. Closed by its header's cross or Esc.
pub(super) fn symbol_window(ctx: &egui::Context, state: &mut WeldPanelState, found: &[String]) -> WeldPanelEvent {
    let t = Tokens::get();
    use crate::dialogs::tool_body::desktop_fields;
    let host = Container::floating_card(kit::Surface::Panel);
    let screen = ctx.content_rect();
    let gap = t.space_16;
    let width = 3.0 * card_width(&t);
    let at = egui::pos2((screen.center().x - width / 2.0).max(screen.left()), screen.top() + t.space_24 * 2.0);
    let mut event = WeldPanelEvent::None;
    let mut close = false;
    // the size the window was dragged to: x the width of its body, y its height (0: as tall as
    // what is in it)
    let size_id = egui::Id::unique("weld_symbol_editor_size");
    let kept: Option<egui::Vec2> = ctx.data(|d| d.get_temp(size_id));
    host.area(egui::Id::unique("weld_symbol_editor")).order(egui::Order::Foreground).default_pos(at).movable(true).show(ctx, |ui| {
        let frame = host.frame(ctx, t.panel, kit::frame::Side::Left);
        Container::show_backing(ui, frame, |ui| {
            // three columns of the panel's own width until the window is dragged larger or
            // smaller, never wider than the screen
            let margin = frame.total_margin().sum().x;
            let narrowest = 3.0 * t.control_height * 4.0 + 2.0 * gap;
            let widest = (screen.width() - margin).max(narrowest);
            let natural = 3.0 * (card_width(&t) - margin) + 2.0 * gap;
            let tallest = (screen.height() * 0.9).max(160.0);
            let mut size = kept.unwrap_or(vec2(natural, 0.0));
            size.x = size.x.clamp(narrowest, widest);
            let col = (size.x - 2.0 * gap) / 3.0;
            // the drawn symbol grows with the window
            let grown = (size.x / natural).max(1.0);
            let height = if size.y > 0.0 { size.y.clamp(160.0, tallest) } else { (screen.height() * 0.8).max(160.0) };
            ui.set_width(size.x);
            kit::panel::header(ui, "weld", "Define weld", || close = true);
            // what the parts or the weld type cannot build, said above the editor: the editor hides
            // nothing for it but the types the other side's own weld cannot have
            let said = symbol_form::not_built(state).into_iter().chain(symbol::told(state)).chain(symbol::standard_told(state));
            let said: Vec<String> = said.chain(found.iter().cloned()).collect();
            if !said.is_empty() {
                desktop_fields(ui, |host| symbol_form::notice(host, &said));
            }
            let body =
                egui::ScrollArea::vertical().id_salt("weld_symbol_body").max_height(height).auto_shrink([false, size.y <= 0.0]).show(ui, |ui| {
                    crate::tool_form::groups::stack(ui, |ui| {
                        let between = (gap - ui.spacing().item_spacing.x).max(0.0);
                        desktop_fields(ui, |host| symbol_form::top(host, state));
                        // the symbol as the form: the marks at the arrow's corner, the two sides of
                        // the reference line with the line between them, the tail at its end
                        ui.horizontal_top(|ui| {
                            column(ui, col, |ui| desktop_fields(ui, |host| symbol_form::marks(host, state, &mut event)));
                            ui.add_space(between);
                            column(ui, col, |ui| {
                                desktop_fields(ui, |host| symbol_form::arrow_side(host, state));
                                desktop_fields(ui, |host| symbol_form::reference_line(host, state));
                                desktop_fields(ui, |host| symbol_form::other_side(host, state));
                            });
                            ui.add_space(between);
                            column(ui, col, |ui| desktop_fields(ui, |host| symbol_form::tail_block(host, state)));
                        });
                        // what the symbol says whatever the weld is, in the same three columns
                        ui.add_space(t.space_12);
                        desktop_fields(ui, |host| symbol_form::symbol_only(host, state));
                        if state.by_hand_open {
                            ui.horizontal_top(|ui| {
                                column(ui, col, |ui| desktop_fields(ui, |host| symbol_form::symbol_only_marks(host, state)));
                                for other in [false, true] {
                                    ui.add_space(between);
                                    column(ui, col, |ui| desktop_fields(ui, |host| symbol_form::symbol_only_side(host, state, other)));
                                }
                            });
                        }
                        ui.add_space(t.space_12);
                        // the symbol as it is drawn, large, and the weld's section beside it
                        ui.horizontal_top(|ui| {
                            let size = vec2(2.0 * col + gap, chrome::symbol_band_height(&t) * 1.6 * grown);
                            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                            ui.painter().rect_filled(rect, t.radius_sm, t.dialog_footer);
                            symbol::paint(ui, rect.shrink(t.space_8), state, &t);
                            ui.add_space(between);
                            column(ui, col, |ui| desktop_fields(ui, |host| symbol_form::section(host, state)));
                        });
                    });
                });
            // the corner to drag the window larger or smaller by
            let side = t.space_16;
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), side), Sense::hover());
            let corner = row.right_bottom();
            let grip = egui::Rect::from_min_max(corner - vec2(side, side), corner);
            let drag = ui.interact(grip, egui::Id::unique("weld_symbol_editor_grip"), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeNwSe);
            for step in 1..=3 {
                let d = step as f32 * side / 4.0;
                ui.painter().line_segment([corner - vec2(d, 0.0), corner - vec2(0.0, d)], egui::Stroke::new(1.0, t.form_ink));
            }
            if drag.dragged() {
                let by = drag.drag_delta();
                let tall = if size.y > 0.0 { height } else { body.inner_rect.height() };
                let to = vec2((size.x + by.x).clamp(narrowest, widest), (tall + by.y).clamp(160.0, tallest));
                ui.ctx().data_mut(|d| d.insert_temp(size_id, to));
            }
        });
    });
    if close {
        state.symbol_open = false;
    }
    event
}

/// The welds placed with this panel while it is open (New weld bead), first: each one opened in
/// the panel again by its Edit button, so several welds are made and changed in one use of the
/// tool. English for now (weld playground).
fn made(host: &mut impl ToolBody, state: &WeldPanelState, event: &mut WeldPanelEvent) {
    if state.made.is_empty() {
        return;
    }
    group_titled(host, "made", "Welds made", |sink| {
        let keys: Vec<String> = state.made.iter().map(|(id, ..)| format!("made_{id}")).collect();
        for ((id, name, current), key) in state.made.iter().zip(&keys) {
            let mut clicked = false;
            render(sink, [Field::labeled_action(key, name, if *current { "Editing" } else { "Edit" }, !*current, &mut clicked)]);
            if clicked {
                *event = WeldPanelEvent::EditMade(*id);
            }
        }
    });
}

/// A "Will create" row ("W3 Fillet · Edge 1, Edge 2") as the weld's name and its picks, the picks
/// cut to one line's worth of text.
pub(super) fn named_and_picks(row: &str) -> (&str, String) {
    const MOST: usize = 60;
    let (weld, picks) = row.split_once(" · ").unwrap_or((row, ""));
    let mut short: String = picks.chars().take(MOST).collect();
    if short.len() < picks.len() {
        short.push('…');
    }
    (weld, short)
}

/// Picks of several types (#24180 W7): every weld one OK makes, the one whose settings the panel
/// shows marked, each shown there by its Edit button; then the picks left out with why. English
/// for now (weld playground).
fn will_create(host: &mut impl ToolBody, state: &WeldPanelState, event: &mut WeldPanelEvent) {
    if state.will_create.is_empty() {
        return;
    }
    group_titled(host, "will_create", "Will create", |sink| {
        for (k, (row, current)) in state.will_create.iter().enumerate() {
            let mut clicked = false;
            let key = format!("will_create_{k}");
            // the picks go under the row, cut short: the card widens to fit its widest label, and
            // a long chain's picks as the label covered the view (W107)
            let (weld, picks) = named_and_picks(row);
            render(sink, [Field::labeled_action(&key, weld, if *current { "Editing" } else { "Edit" }, !*current, &mut clicked)]);
            if !picks.is_empty() {
                render(sink, [Field::hint(&format!("{key}_picks"), &picks)]);
            }
            if clicked {
                *event = WeldPanelEvent::EditRow(k);
            }
        }
        for (k, why) in state.left_out.iter().enumerate() {
            let key = format!("left_out_{k}");
            render(sink, [Field::warning(&key, &format!("Left out: {why}"))]);
        }
    });
}

/// The whole panel, top to bottom: what the weld is, where it goes, how big it is, how it is
/// finished and made, how it looks, then the rare things, its symbol, and what is wrong with it.
pub(super) fn fields(host: &mut impl ToolBody, state: &mut WeldPanelState, can_pick: bool) -> WeldPanelEvent {
    let mut event = WeldPanelEvent::None;
    will_create(host, state, &mut event);
    made(host, state, &mut event);
    state.other_in_step();
    if state.edits_other() {
        other_type(host, state);
    } else {
        types(host, state, &mut event);
    }
    where_section(host, state, can_pick, &mut event);
    of_side(state, |side| size::show(host, side, &mut event));
    length(host, state);
    of_side(state, |side| finish(host, side));
    advanced(host, state);
    look::passes(host, state);
    look::tolerances(host, state);
    notices(host, state, &mut event);
    // how it looks and how it is made, last (the symbol has a window of its own)
    look::show(host, state);
    look::process(host, state);
    look::bead(host, state);
    look::symbol(host, state, &mut event);
    // a box asked for that this pass did not show is not waited for
    state.focus_dimension = None;
    event
}

/// The standalone visual specimen records only the geometry emitted by its current pass.
/// Production tool definitions never read screen rectangles.
fn show_body_measured(ui: &mut Ui, state: &mut WeldPanelState, can_pick: bool) -> (WeldPanelEvent, Measurements) {
    #[cfg(test)]
    let start = solidcraft_ui_registry::rects("").len();
    let mut event = WeldPanelEvent::None;
    crate::tool_form::groups::stack(ui, |ui| {
        event = crate::dialogs::tool_body::desktop_fields(ui, |host| fields(host, state, can_pick));
    });
    #[cfg(test)]
    let m = measure_body(&solidcraft_ui_registry::rects("")[start..]);
    #[cfg(not(test))]
    let m = Measurements::default();
    (event, m)
}

#[cfg(test)]
fn measure_body(rects: &[(String, Rect)]) -> Measurements {
    let find = |key: &str| rects.iter().rev().find(|(k, _)| k == key).map(|(_, rect)| *rect);
    let mut m = Measurements {
        content: find("weld:size:content"),
        figure: find("weld:size:figure"),
        field_column: find("weld:size:column"),
        ..Default::default()
    };
    // the sections in the order the panel shows them; a type has only the ones it uses
    for key in ["type", "where", "size", "length", "face", "advanced", "passes", "tolerances", "notices", "look", "process", "symbol"] {
        if let Some(rect) = find(&format!("dialog:group:{key}")) {
            m.sections.push((key, rect));
        }
    }
    for info in TYPES.iter().filter(|info| info.visible) {
        let key = info.icon;
        if let (Some(button), Some(icon), Some(label), Some(lines)) =
            (find(key), find(&format!("{key}:icon")), find(&format!("{key}:label")), solidcraft_ui_registry::count_of(&format!("{key}:lines")))
        {
            m.widgets.push(button);
            m.type_choices.push(ChoiceMeasurements { button, icon, label, lines: lines as usize });
        }
    }
    for (name, rect) in rects {
        if name.starts_with("weld:size:row:") {
            m.fields.push(*rect);
        }
        if name.starts_with("weld:size:input:") || name.strip_prefix("weld:look:").is_some_and(|id| id.parse::<usize>().is_ok()) {
            m.widgets.push(*rect);
        }
        if let Some(index) = name.strip_prefix("weld_notice_").and_then(|id| id.strip_suffix(":action")).and_then(|id| id.parse().ok()) {
            m.notice_actions.push((index, *rect));
        }
    }
    m
}

pub(super) fn show_measured(ui: &mut Ui, state: &mut WeldPanelState, t: &Tokens) -> (WeldPanelEvent, Measurements) {
    let frame = kit::Panel::feature_frame(ui.ctx(), kit::LayoutMode::Floating, kit::frame::Side::Left);
    let height = ui.available_height();
    let shown = Container::show_backing(ui, frame, |ui| {
        ui.set_width(card_width(t) - frame.total_margin().sum().x);
        show_contents_measured(ui, state, t, height - frame.total_margin().sum().y, |_| {})
    });
    let (event, mut measured) = shown.inner;
    measured.card = Some(shown.response.rect);
    (event, measured)
}

/// Bounded host for the standalone weld specimen and its geometry/layout tests. The live
/// modeling tool supplies this same body to the shared feature panel and its fixed diagram slot.
pub(super) fn show_contents_measured(
    ui: &mut Ui,
    state: &mut WeldPanelState,
    t: &Tokens,
    height: f32,
    extra: impl FnOnce(&mut Ui),
) -> (WeldPanelEvent, Measurements) {
    let (card, _) = ui.allocate_exact_size(vec2(ui.available_width(), height.max(0.0)), Sense::hover());
    let mut content = crate::tool_form::groups::region(ui, card, "weld_card");
    let ui = &mut content;
    ui.set_clip_rect(ui.clip_rect().intersect(card));
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut event = WeldPanelEvent::None;
    let mut close = false;
    kit::panel::header(ui, "weld", tr!("ui.weld.title"), || close = true);
    let header = solidcraft_ui_registry::rect_of("dialog:header");
    let symbol_height = chrome::symbol_band_height(t);
    let body_height = (card.bottom() - ui.cursor().top() - symbol_height - t.form_footer_height).max(0.0);
    let scroll = egui::ScrollArea::vertical().id_salt("weld_body").max_height(body_height).min_scrolled_height(0.0).auto_shrink([false, false]).show(
        ui,
        |ui| {
            let result = show_body_measured(ui, state, true);
            extra(ui);
            result
        },
    );
    let (body_event, mut measured) = scroll.inner;
    if body_event != WeldPanelEvent::None {
        event = body_event;
    }
    measured.card = Some(card);
    measured.header = header;
    measured.body = Some(scroll.inner_rect);
    solidcraft_ui_registry::publish_rect("dialog:body:viewport", scroll.inner_rect);
    solidcraft_ui_registry::publish_count("dialog:body:scroll_y", f64::from(scroll.state.clamped_offset().y));
    // Two pinned rows: the live symbol (a click opens the Symbol section on the next pass), then
    // the shared Cancel / OK bar.
    let (open, reset) = chrome::symbol_band(ui, symbol_height, state, t, &mut measured);
    if open {
        state.symbol_requested.store(true, std::sync::atomic::Ordering::Relaxed);
        ui.ctx().request_repaint();
        event = WeldPanelEvent::DefineSymbol;
    } else if reset {
        event = WeldPanelEvent::SymbolPlaceReset;
    }
    // One pinned section: the symbol row and the shared bar share the fill, with no rule between.
    // New weld bead occupies the left slot; the normal Cancel / OK pair stays on the right.
    let footer = kit::footer_with_left(ui, tr("OK"), tr!("ui.weld.cancel"), true, kit::Footer { no_rule: true, ..Default::default() }, |ui| {
        let response =
            kit::icon_label_button(ui, tr!("ui.weld.new_bead"), "weld_new_bead", true, false).backing_on_hover_text(tr!("ui.weld.new_bead_tip"));
        solidcraft_ui_registry::publish_target("dialog:apply", response.rect);
        solidcraft_ui_registry::publish_handle(&format!("dialog:{}", tr!("ui.weld.new_bead")), response.rect.center());
        solidcraft_ui_registry::publish_count("dialog:apply:enabled", f64::from(response.enabled()));
        if response.clicked() {
            event = WeldPanelEvent::NewBead;
        }
    });
    measured.apply = solidcraft_ui_registry::rect_of("dialog:apply");
    measured.footer = solidcraft_ui_registry::rect_of("dialog:footer");
    measured.cancel = solidcraft_ui_registry::rect_of("dialog:cancel");
    measured.ok = solidcraft_ui_registry::rect_of("dialog:ok");
    if close || footer == kit::Action::Cancel {
        event = WeldPanelEvent::Cancel;
    } else if footer == kit::Action::Ok {
        event = WeldPanelEvent::Done;
    }
    (event, measured)
}
