//! `drawing.object.move`: anything placed on a drawing's sheets moved by the same way on paper, in one
//! undo step. It is the one move a drag on the sheet makes, of one thing or of a selection, and what
//! a script or an agent calls to do the same. Each kind of thing says how its place moves: a view's
//! centre (the views lined up with it follow, and what sits on it goes with it), a dimension's text
//! (as `drawing.dimension.edit`'s `text_to_mm` drags it) or a chain's or a set's line (as its
//! `line_through_mm` does), a note's, a balloon's, a frame's, a datum feature's, a weld annotation's, an
//! edge indication's, a revision tag's and a placed symbol's point, a table's corner (an anchored table keeps its anchor, its offset moved), an
//! image's rectangle and a view label's middle.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::drawing::RecordKind;
use solidcraft_doc::drawing::table::Place;
use solidcraft_doc::ids;
use solidcraft_kernel::api::Vec2;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::drawing_object::{MoveParams, MoveResult, NotMoved};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

pub(super) const MOVE: &str = "drawing.object.move";
const MOVE_CONTRACT: TypedContract<MoveParams> = TypedContract::new();

/// The most a call moves: the things of a busy sheet, and a bit.
const MOST_OBJECTS: usize = 10_000;
/// The furthest a call moves anything, in millimetres of paper either way: well past the largest sheet.
const FURTHEST_MM: f64 = 100_000.0;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(MOVE, "Move on Sheet", crate::checked!("drawing.object.move", move_objects))
    .icon("move")
    .in_drawing()
    .doc_only()
    .contract(&MOVE_CONTRACT)
    .output(output_schema_for::<MoveResult>)
    .params(
        "objects: ids of things on the open drawing's sheets: views, dimensions, notes (hole and hardware callouts are notes), balloons, \
         feature control frames, datum features, weld annotations, edge indications, tables, revision tags, placed symbols, images; labels?: ids of views whose label moves \
         (the view stays); by_mm: [x, y] on paper → {moved: [ids], not_moved?: [{object, why}]}. Each moves its own place by by_mm: a \
         view its centre (a view lined up with its parent moves along the line only, and the views lined up with it follow); what sits on \
         a view asked for goes with it, once, and a thing asked for on a view that only followed still ends by_mm from where it was; a dimension its text, as drawing.dimension.edit's text_to_mm drags it, and a chain or a set its line across, as \
         line_through_mm drags it; an anchored table \
         keeps its anchor. What can't move stays and says why in not_moved: a centre mark, line or pitch circle sits on what it marks, a sheet sketch \
         or fill moves by editing its sketch, a chain's or a set's texts sit on its members, a set's line stands outside what it measures, a note of the sheet's format stays as its template placed it. One undo step for them all, none when \
         nothing moves; no model is evaluated.",
    )];

/// `f` made on the record at `at` of `list`, if there is one there.
fn nudge<T: Clone>(list: &mut [Arc<T>], at: Option<usize>, f: impl FnOnce(&mut T)) -> bool {
    match at.and_then(|at| list.get_mut(at)) {
        Some(record) => {
            f(Arc::make_mut(record));
            true
        }
        None => false,
    }
}

fn shifted(at: [f64; 2], by: Vec2) -> [f64; 2] {
    [at[0] + by.x, at[1] + by.y]
}

/// `by_mm` as a way a move takes, for `cmd`: finite, and at most [`FURTHEST_MM`] either way.
/// `drawing.dimension.snaps` asks it too, so it never answers for a move this refuses.
pub(crate) fn check_way(cmd: &str, by_mm: [f64; 2]) -> Result<()> {
    if !by_mm.iter().all(|v| v.is_finite() && v.abs() <= FURTHEST_MM) {
        return Err(bad(cmd, format!("`by_mm` is a finite way on paper, at most {FURTHEST_MM} mm either way")));
    }
    Ok(())
}

fn move_objects(s: &mut Session, p: &Value) -> Result<Value> {
    let request: MoveParams = crate::schema::read(MOVE, p)?;
    check_way(MOVE, request.by_mm)?;
    let by = Vec2::new(request.by_mm[0], request.by_mm[1]);
    if request.objects.len() + request.labels.len() > MOST_OBJECTS {
        return Err(bad(MOVE, format!("at most {MOST_OBJECTS} things a call")));
    }
    let decode = |list: &[String]| -> Result<Vec<u64>> {
        list.iter().map(|id| ids::decode(id).ok_or_else(|| bad(MOVE, format!("`{id}` isn't an id")))).collect()
    };
    let (objects, labels) = (decode(&request.objects)?, decode(&request.labels)?);
    let original = (**s.drawing(MOVE)?).clone();
    let mut d = original.clone();
    let mut moved: Vec<u64> = Vec::new();
    let mut not_moved = Vec::new();
    let mut stays = |object: u64, why: &str| not_moved.push(NotMoved { object: ids::encode(object), why: why.to_owned() });

    // Views first: what sits on a view asked for goes with it, and the views lined up with one follow it.
    // A section revolved into its parent goes with it, and nowhere by itself.
    let mut listed: BTreeSet<u64> = objects.iter().copied().filter(|id| original.view(*id).is_some()).collect();
    let mut views: BTreeSet<u64> = BTreeSet::new();
    for &id in listed.iter().filter(|id| !original.is_revolved(**id)) {
        if views.contains(&id) {
            continue;
        }
        let centre = d.view_centre(id).map_err(|e| bad(MOVE, e.to_string()))?;
        let went = d.move_view(id, centre + by, false).map_err(|e| bad(MOVE, e.to_string()))?;
        views.extend(went.iter().copied());
        moved.extend(went);
    }
    listed.retain(|&id| {
        let went = views.contains(&id) || !original.is_revolved(id);
        if !went {
            stays(id, "a revolved section stays at its cutting line: move its parent view, or the line itself");
        }
        went
    });
    // How far each view went: one that only followed a view asked for still went some way, which what
    // sits on it and is asked for itself makes up, so it ends `by` from where it was on paper.
    let mut view_moves: BTreeMap<u64, Vec2> = BTreeMap::new();
    for &view in &views {
        if let (Ok(after), Ok(before)) = (d.view_centre(view), original.view_centre(view)) {
            view_moves.insert(view, after - before);
        }
    }
    // The way a thing on `view` (none: on the sheet) moves from its view: none when it goes with a view asked for.
    let way = |view: Option<u64>| match view {
        Some(view) if listed.contains(&view) => None,
        Some(view) => Some(by - view_moves.get(&view).copied().unwrap_or(Vec2::ZERO)),
        None => Some(by),
    };
    let staged = d.clone();

    let mut texts = Vec::new();
    for &id in &objects {
        if moved.contains(&id) {
            continue;
        }
        // Each kind's record is in its own list, where `record_kind` found it.
        let went = match original.record_kind(id) {
            // Moved above, with what sits on it.
            Some(RecordKind::View) => continue,
            Some(RecordKind::Dimension) => {
                let Some(dimension) = original.dimension(id) else { continue };
                match way(Some(dimension.view)) {
                    None => true,
                    Some(way) => match super::drawing_dimension::DimensionDrag::of(s, &staged, id, MOVE).and_then(|drag| drag.place(way)) {
                        Ok(placed) => {
                            texts.push((id, placed));
                            true
                        }
                        Err(EngineError::BadParams { msg, .. }) => {
                            stays(id, &msg);
                            continue;
                        }
                        Err(other) => return Err(other),
                    },
                }
            }
            Some(RecordKind::Note) => {
                let Some(note) = original.notes.by_id(id) else { continue };
                // Part of its sheet's format, as drawing.note.edit refuses to move it (#34775).
                if note.format {
                    stays(id, "it is part of its sheet's format: apply another template to change it");
                    continue;
                }
                way(note.anchor.view()).is_none_or(|way| nudge(&mut d.notes, original.notes.index_of(id), |n| n.at = shifted(n.at, way)))
            }
            Some(RecordKind::Balloon) => original.balloons.by_id(id).is_some_and(|balloon| {
                way(Some(balloon.view)).is_none_or(|way| nudge(&mut d.balloons, original.balloons.index_of(id), |b| b.at = shifted(b.at, way)))
            }),
            Some(RecordKind::FeatureFrame) => original.feature_frame(id).is_some_and(|frame| {
                way(Some(frame.view))
                    .is_none_or(|way| nudge(&mut d.feature_frames, original.feature_frames.index_of(id), |f| f.at = shifted(f.at, way)))
            }),
            Some(RecordKind::DatumFeature) => original.datum_feature(id).is_some_and(|datum| {
                way(Some(datum.view))
                    .is_none_or(|way| nudge(&mut d.datum_features, original.datum_features.index_of(id), |x| x.at = shifted(x.at, way)))
            }),
            Some(RecordKind::WeldAnnotation) => original.weld_annotation(id).is_some_and(|weld| {
                way(Some(weld.view))
                    .is_none_or(|way| nudge(&mut d.weld_annotations, original.weld_annotations.index_of(id), |w| w.at = shifted(w.at, way)))
            }),
            Some(RecordKind::EdgeIndication) => original.edge_indication(id).is_some_and(|edge| {
                way(Some(edge.view))
                    .is_none_or(|way| nudge(&mut d.edge_indications, original.edge_indications.index_of(id), |e| e.at = shifted(e.at, way)))
            }),
            Some(RecordKind::PlacedSymbol) => original.placed_symbols.by_id(id).is_some_and(|placed| {
                way(placed.anchor.view())
                    .is_none_or(|way| nudge(&mut d.placed_symbols, original.placed_symbols.index_of(id), |p| p.at = shifted(p.at, way)))
            }),
            Some(RecordKind::Table) => nudge(&mut d.tables, original.tables.index_of(id), |table| {
                table.place = match table.place {
                    Place::At(at) => Place::At(shifted(at, by)),
                    Place::Anchor { corner, offset_mm } => Place::Anchor { corner, offset_mm: shifted(offset_mm, by) },
                }
            }),
            Some(RecordKind::SheetImage) => nudge(&mut d.sheet_images, original.sheet_images.index_of(id), |image| {
                let [x0, y0, x1, y1] = image.rect_mm;
                image.rect_mm = [x0 + by.x, y0 + by.y, x1 + by.x, y1 + by.y];
            }),
            Some(RecordKind::RevisionTag) => {
                Arc::make_mut(&mut d.revisions).edit_tag(id, |tag| tag.at = shifted(tag.at, by)).map_err(|e| bad(MOVE, e.to_string()))?;
                true
            }
            Some(RecordKind::CentreMark | RecordKind::CentreLine | RecordKind::CentreCircle) => {
                stays(id, "it sits on what it marks: it moves with its view");
                continue;
            }
            Some(RecordKind::Sketch | RecordKind::Fill) => {
                stays(id, "a sheet sketch or fill moves by editing its sketch");
                continue;
            }
            None => return Err(bad(MOVE, format!("the drawing open has nothing {} on its sheets to move", ids::encode(id)))),
        };
        if went {
            moved.push(id);
        }
    }
    for (id, placed) in texts {
        super::drawing_dimension::place_text(&mut d, id, placed);
    }

    // A label's middle is kept from its view's centre; one never moved sits above its view.
    for &view in &labels {
        let Some(label) = original.view(view).and_then(|record| record.label.as_ref()) else {
            return Err(bad(MOVE, format!("the drawing open has no view {} with a label", ids::encode(view))));
        };
        if listed.contains(&view) {
            continue;
        }
        let from = match label.offset {
            Some([x, y]) => Vec2::new(x, y),
            None => {
                let mut sessions = crate::drawing_view::ViewSessions::new(s);
                let placed = crate::drawing_view::on_sheet_from(&mut sessions, &original, view, MOVE)?;
                let centre = original.view_centre(view).map_err(|e| bad(MOVE, e.to_string()))?;
                match crate::drawing_scene::label_box(s, &mut sessions, &original, view, &placed) {
                    Some(drawn) => (drawn.min + drawn.max) * 0.5 - centre,
                    None => {
                        stays(view, "its label isn't on the sheet");
                        continue;
                    }
                }
            }
        };
        let to = from + by - view_moves.get(&view).copied().unwrap_or(Vec2::ZERO);
        nudge(&mut d.views, original.view_index(view), |record| {
            if let Some(label) = record.label.as_mut() {
                label.offset = Some([to.x, to.y]);
            }
        });
        moved.push(view);
    }

    if !moved.is_empty() {
        s.edit_drawing(MOVE, |slot| {
            *slot = d;
            Ok(())
        })?;
    }
    let reply = MoveResult { moved: moved.into_iter().map(ids::encode).collect(), not_moved, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}
