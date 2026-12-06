//! Compositions of kit controls using the weld board's spacing, expressed in theme metrics.
use super::*;
use crate::dialogs::tool_body::{FieldsSink, ToolBody};
use crate::tool_form::{Content, Control, Field, Report};
use crate::ui_kit::{self as kit, BackingTooltipExt as _, Button, Container};
use crate::weld_figures::SizeFigure;
use egui::{Sense, vec2};

#[path = "weld_panel/chrome.rs"]
pub(super) mod chrome;
#[path = "weld_panel/look.rs"]
pub(super) mod look;
#[path = "weld_panel/size.rs"]
pub(super) mod size;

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

fn render<'a>(fields: &mut FieldsSink<'_>, items: impl IntoIterator<Item = Field<'a>>) -> bool {
    fields(items.into_iter().collect())
}

fn grey(host: &mut impl ToolBody, key: &'static str, text: &str) {
    let target = format!("weld:inactive:{key}");
    host.show([Field::accessory(key, crate::tool_form::Accessory::InactiveGroup(text)).target(&target)]);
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
        let items = TYPES
            .iter()
            .map(|info| crate::tool_form::PaletteItem {
                key: info.icon,
                label: tr(info.label),
                icon: info.icon,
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
        // the chosen type by name first, as the row's icons have no words
        // weld playground (English only, never shipped): what the process number builds as
        let builds_as = match state.weld_type {
            WeldType::Spot => " Process 21: resistance spot. 23: projection weld (click each projection on one face). 135/141: fusion spot through a lap. 51/52: beam fusion spot.",
            WeldType::Seam => " Process 22: resistance seam. 135/141/51/52: fusion lap seam; over a web standing under the sheet it builds as a stake weld.",
            _ => "",
        };
        let named = format!("{}: {}{builds_as}", tr(state.weld_type.info().label), solidcraft_ui_text::tr_by_id(&description));
        let rows = [Report::Note("type_description".into(), named)];
        render(sink, [Field::content("type_description", Content::Report(&rows))]);
        // weld playground (English only): the welds a spot or a seam builds as, by name; choosing
        // one sets the process number that makes it
        let kinds: &[(&str, &str)] = match state.weld_type {
            WeldType::Spot => &[("Resistance spot", "21"), ("Projection weld", "23"), ("Fusion lap spot (arc)", "141"), ("Fusion lap spot (beam)", "52")],
            WeldType::Seam => &[("Resistance seam", "22"), ("Fusion lap seam", "141"), ("Stake weld (beam seam over a web)", "52")],
            _ => &[],
        };
        if !kinds.is_empty() {
            let p = state.process.as_str();
            let current = if p.starts_with("23") && state.weld_type == WeldType::Spot {
                1
            } else if p.starts_with("51") || p.starts_with("52") {
                kinds.len() - 1
            } else if p.starts_with('1') {
                kinds.len() - 2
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
    match state.weld_type {
        WeldType::Fillet => &[
            "1. Click the edge where the two parts meet. One face of the standing part works too.",
            "2. More joints: click each one. Click a picked face or edge again to take it out.",
        ],
        WeldType::Butt => &[
            "1. Click one bevel, or one face inside the groove. The other plate is found.",
            "2. The bead fills the groove as the plates are modelled.",
        ],
        WeldType::Edge => &["1. Click an edge or a face at the flush ends of the two plates.", "2. More edges: click each one."],
        WeldType::Plug => &["1. Click the wall of the hole or the slot (a slot's flat side works too).", "2. The part underneath is found."],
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
        WeldType::Stud => &[
            "1. Click the stud's foot edge or its side: it is welded to the part it stands on.",
            "2. No stud part yet: click the plate where a stud of diameter d goes.",
        ],
        WeldType::Surfacing => &["1. Click the face to build up.", "2. More faces of the same part: click each one."],
        WeldType::Tack if state.tack_mode == 2 => {
            &["1. Click a face or an edge at the joint of the two parts.", "2. Click the corners or sketch points where the tacks go."]
        }
        WeldType::Tack => &["1. Click an edge or a face at the joint of the two parts.", "2. The tacks are spread along that joint. More joints: click each one."],
    }
}

fn where_section(host: &mut impl ToolBody, state: &mut WeldPanelState, can_pick: bool, event: &mut WeldPanelEvent) {
    group(host, "where", |sink| {
        for (step, id) in how_to(state).iter().zip(["how_to_1", "how_to_2", "how_to_3"]) {
            render(sink, [Field::hint(id, step)]);
        }
        if state.weld_type == WeldType::Tack {
            render(
                sink,
                [Field::segments(
                    "tack_mode",
                    "",
                    &mut state.tack_mode,
                    &[tr!("ui.weld.tack.pitch"), tr!("ui.weld.tack.count"), tr!("ui.weld.tack.points")],
                    &["ui.weld.tack.pitch", "ui.weld.tack.count", "ui.weld.tack.points"],
                )],
            );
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
        let expanded = state.picks_expanded;
        let selected = picks(state);
        let count = selected.len();
        let summary = if count == 0 { tr(pick_label).to_owned() } else { tr!("dialog.selected_count", count = &count.to_string()).to_string() };
        let help = tr(if can_pick { hint } else { "ui.weld.create.local_picks" });
        let item_label = |index| selected.get(index).cloned().unwrap_or_default();
        let pick = solidcraft_panel_layout::form::GeometryPick {
            label: solidcraft_ui_text::tr_label("Geometry"),
            prompt: &summary,
            help,
            active: false,
            filled: count > 0,
            available: can_pick,
            clearable: count > 0,
            expanded: Some(expanded),
            chain: None,
            listed: (count > 0 && expanded).then_some(solidcraft_panel_layout::form::PickList { count, label: &item_label, missing: 0 }),
        };
        let mut outcome = solidcraft_panel_layout::form::PickOutcome::default();
        render(
            sink,
            [Field::accessory("pick_geometry", crate::tool_form::Accessory::GeometryPick(&pick, &mut outcome)).target("dialog:action:pick_geometry")],
        );
        if outcome.clear {
            selected.clear();
            *event = WeldPanelEvent::PicksChanged;
        } else if let Some(index) = outcome.removed.filter(|&index| index < selected.len()) {
            selected.remove(index);
            *event = WeldPanelEvent::PicksChanged;
        } else if outcome.activate {
            *event = WeldPanelEvent::Pick(kind);
        }
        if outcome.toggle {
            state.picks_expanded = !expanded;
        }
        // the side is a choice only where the bead can be built on either: a fillet's corner on
        // the other side of a standing plate, a groove's face on its root side
        if matches!(state.weld_type, WeldType::Fillet | WeldType::Butt) {
            render(
                sink,
                [Field::segments("side", "", &mut state.side, &[tr!("ui.weld.arrow"), tr!("ui.weld.other")], &["ui.weld.arrow", "ui.weld.other"])],
            );
            let side_hint = if groove {
                "Other side: the bead's face on the root side, where the joint is open there."
            } else {
                "Other side: the corner on the far side of the standing plate."
            };
            render(sink, [Field::hint("side_hint", side_hint)]);
        } else {
            state.side = 0;
        }
    });
}

fn face(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    if state.weld_type == WeldType::Spot {
        grey(host, "face", tr!("ui.weld.face.spot"));
        return;
    }
    if matches!(state.weld_type, WeldType::Surfacing | WeldType::Stud | WeldType::Seam | WeldType::Tack) {
        grey(host, "face", tr!("ui.weld.face.unused"));
        return;
    }
    group(host, "face", |sink| {
        // only the finishes this type's bead can be built with, as named buttons, the chosen one
        // lit (the finish icons have no pictures yet)
        let all = [
            (Face::Standard, "ui.weld.face.standard"),
            (Face::Flat, "ui.weld.face.flat_flush"),
            (Face::Convex, "ui.weld.convex"),
            (Face::Concave, "ui.weld.concave"),
        ];
        // an edge weld builds flat (flush) or with its natural crown (convex); no concave
        let count = match state.weld_type {
            WeldType::Edge => 3,
            _ => 4,
        };
        let faces = &all[..count];
        if !faces.iter().any(|(face, _)| *face == state.face) {
            state.face = if state.weld_type == WeldType::Edge { Face::Flat } else { Face::Standard };
        }
        let current = faces.iter().position(|(face, _)| *face == state.face).unwrap_or(0);
        let mut selected = current;
        let keys: Vec<&str> = faces.iter().map(|(_, key)| *key).collect();
        let icons = &["weld_face_standard", "weld_face_flat", "weld_face_convex", "weld_face_concave"][..count];
        render(
            sink,
            [Field::control("face_profile", Control::Icons { leading: None, label: tr!("ui.weld.section.face"), labels: &keys, icons, selected: &mut selected })],
        );
        // the chosen finish by name under the icons
        render(sink, [Field::hint("face_chosen", tr(keys.get(current).copied().unwrap_or("ui.weld.face.standard")))]);
        if selected != current
            && let Some((face, _)) = faces.get(selected)
        {
            state.face = *face;
        }
        // blended toes are built on a groove weld's cap only
        if state.weld_type == WeldType::Butt {
            render(
                sink,
                [
                    Field::toggle("blend_toes", tr!("ui.weld.blend"), &mut state.blend_toes),
                    Field::hint("blend_hint", "A convex cap that runs out smoothly over the plates, by the toe overlap under Advanced."),
                ],
            );
        } else {
            state.blend_toes = false;
        }
    });
}

fn extent(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    if state.where_kind() != WhereKind::Line {
        let id = if state.weld_type == WeldType::Tack {
            "ui.weld.extent.tack_points".into()
        } else if state.where_kind() == WhereKind::Point {
            "ui.weld.extent.spot".into()
        } else {
            format!("ui.weld.extent.{}", state.weld_type.info().label.trim_start_matches("ui.weld.type."))
        };
        grey(host, "extent", solidcraft_ui_text::tr_by_id(&id));
        return;
    }
    // weld playground: the bead builder makes no spans and no second side for any weld yet, so
    // neither is offered (a control that changes nothing, or stops the bead building, is worse)
    const SPANS_BUILT: bool = false;
    if !SPANS_BUILT {
        state.spans = false;
        state.both_sides = false;
        grey(host, "extent", tr!("ui.weld.extent.whole_hint"));
        return;
    }
    group(host, "extent", |sink| {
        let mut selected = usize::from(state.staggered);
        render(
            sink,
            [
                Field::hint("whole_extent_hint", tr!("ui.weld.extent.whole_hint")),
                Field::toggle("spans", tr!("ui.weld.spans_short"), &mut state.spans),
                Field::segments(
                    "span_pattern",
                    "",
                    &mut selected,
                    &[tr!("ui.weld.chain"), tr!("ui.weld.staggered")],
                    &["ui.weld.chain", "ui.weld.staggered"],
                ),
            ],
        );
        state.staggered = selected == 1;
        if state.spans {
            let focus = state.focus_dimension == Some("n");
            render(
                sink,
                [Field::accessory(
                    "span_count",
                    crate::tool_form::Accessory::Dimension {
                        label: Some(tr!("ui.weld.spans.n")),
                        value: &mut state.span_count,
                        placeholder: "",
                        unit: "",
                        focus,
                    },
                )],
            );
            if focus {
                state.focus_dimension = None;
            }
            dimension_row(sink, "l", &mut state.span_length, &mut state.focus_dimension);
            dimension_row(sink, "e", &mut state.span_pitch, &mut state.focus_dimension);
        }
        render(sink, [Field::toggle("both_sides", tr!("ui.weld.both_sides"), &mut state.both_sides)]);
        render(
            sink,
            [Field::hint("extent_corners_hint", tr!("ui.weld.extent.corners_hint")), Field::hint("corner_hint", tr!("ui.weld.corner_hint"))],
        );
    });
}

fn notices(host: &mut impl ToolBody, state: &WeldPanelState, event: &mut WeldPanelEvent) {
    group(host, "notices", |sink| {
        if state.notices.is_empty() {
            let rows = [Report::Note("no_notices".into(), tr!("ui.weld.no_notices").into())];
            render(sink, [Field::content("no_notices", Content::Report(&rows))]);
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
            use solidcraft_panel_layout::form::ResultSeverity;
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
                        message: tr(notice.message),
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

/// A size box with its meaning spelled out as its label.
fn named_row(sink: &mut FieldsSink<'_>, id: &'static str, label: &str, value: &mut String, placeholder: &str) {
    render(
        sink,
        [Field::accessory(id, crate::tool_form::Accessory::Dimension { label: Some(label), value, placeholder, unit: tr!("ui.weld.mm"), focus: false })],
    );
}

fn advanced(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    // only the types with something under Advanced that changes the bead (or its mass)
    if !matches!(state.weld_type, WeldType::Fillet | WeldType::Butt | WeldType::Edge | WeldType::Plug | WeldType::Surfacing) {
        return;
    }
    render(
        sink,
        [Field::accessory(
            "advanced",
            crate::tool_form::Accessory::Disclosure { label: tr!("ui.weld.section.advanced"), expanded: &mut state.advanced_open },
        )
        .target("weld:advanced")],
    );
    if !state.advanced_open {
        return;
    }
    // The main sketch above also carries the advanced letters and redraws with these values.
    match state.weld_type {
        WeldType::Fillet => {
            render(sink, [Field::hint("legs_hint", "Unequal legs: fill in one or both. An empty one keeps the size above.")]);
            named_row(sink, "z1", "Leg on the first part (z1)", &mut state.size.z1, "");
            named_row(sink, "z2", "Leg on the second part (z2)", &mut state.size.z2, "");
            // (deep penetration s and the root gap b do not change the bead: not offered)
            state.size.s.clear();
            state.root_gap.clear();
        }
        WeldType::Butt => {
            named_row(sink, "overlap", "Toe overlap (blended toes)", &mut state.overlap, "2");
            // the root's shape under a full-penetration weld; a backing strip is a part of its own,
            // clicked as a third part
            render(
                sink,
                [
                    Field::choice(
                        "root",
                        tr!("ui.weld.root"),
                        &mut state.root,
                        &[
                            tr!("ui.weld.root.as_welded"),
                            tr!("ui.weld.root.melt_through"),
                            tr!("ui.weld.root.backing_run"),
                            tr!("ui.weld.root.backing_permanent"),
                            tr!("ui.weld.root.backing_removable"),
                        ],
                    ),
                    Field::hint(
                        "root_hint",
                        "Melt-through and backing run add a root bead under the plates. Backing strip: click the strip as a third part.",
                    ),
                ],
            );
            // (an added fillet and the root gap b do not change the bead: not offered; the gap is
            // the gap between the plates as modelled)
            state.add_fillet = false;
            state.root_gap.clear();
        }
        WeldType::Surfacing => {
            render(
                sink,
                [Field::hint("rows_hint", "Leave the row width empty for one smooth layer. With a width the layer is laid as rows side by side.")],
            );
            named_row(sink, "w", "Width of one row", &mut state.size.w, "");
            named_row(sink, "o", "Overlap between rows", &mut state.overlap, "half a row");
        }
        // (a plug's or a stud's pitch e and a seam's length l are in the symbol only: not offered)
        WeldType::Edge | WeldType::Plug | WeldType::Tack | WeldType::Spot | WeldType::Seam | WeldType::Stud => {}
    }
    if matches!(state.weld_type, WeldType::Fillet | WeldType::Butt | WeldType::Edge | WeldType::Plug) {
        render(
            sink,
            [Field::accessory(
                "density",
                crate::tool_form::Accessory::Dimension {
                    label: Some(tr!("ui.weld.density")),
                    value: &mut state.density,
                    placeholder: "",
                    unit: tr!("ui.weld.kg_m3"),
                    focus: false,
                },
            )],
        );
        render(sink, [Field::hint("no_mass_hint", tr!("ui.weld.no_mass_hint"))]);
    }
    // only a fillet's bead takes end shapes
    if state.weld_type == WeldType::Fillet {
        render(
            sink,
            [Field::choice("ends", tr!("ui.weld.ends"), &mut state.ends, &[tr!("ui.weld.square"), tr!("ui.weld.tapered"), tr!("ui.weld.rounded")])],
        );
    }
    // (the reference plane had one choice and changed nothing: not offered)
}

fn dimension_row(sink: &mut FieldsSink<'_>, letter: &'static str, value: &mut String, focus: &mut Option<&'static str>) {
    let requested = *focus == Some(letter);
    let label = if letter == "b" { "ui.weld.root_gap".into() } else { format!("ui.weld.dim.{letter}") };
    render(
        sink,
        [Field::accessory(
            letter,
            crate::tool_form::Accessory::Dimension {
                label: Some(solidcraft_ui_text::tr_by_id(&label)),
                value,
                placeholder: "",
                unit: tr!("ui.weld.mm"),
                focus: requested,
            },
        )],
    );
    if requested {
        *focus = None;
    }
}
pub(super) fn fields(host: &mut impl ToolBody, state: &mut WeldPanelState, can_pick: bool) -> WeldPanelEvent {
    let mut event = WeldPanelEvent::None;
    types(host, state, &mut event);
    where_section(host, state, can_pick, &mut event);
    size::show(host, state);
    face(host, state);
    extent(host, state);
    look::process(host, state);
    look::show(host, state);
    notices(host, state, &mut event);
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
        more_button: find("weld_type:more"),
        ..Default::default()
    };
    for key in ["type", "where", "size", "advanced", "face", "extent", "process", "look", "notices"] {
        let rect = if key == "advanced" {
            find("weld:advanced")
        } else {
            find(&format!("dialog:group:{key}")).or_else(|| find(&format!("weld:inactive:{key}")))
        };
        if let Some(rect) = rect {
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
    // Two pinned rows: the live symbol (click to define it), then the shared Cancel / OK bar.
    if chrome::symbol_band(ui, symbol_height, state, t, &mut measured) {
        event = WeldPanelEvent::DefineSymbol;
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
