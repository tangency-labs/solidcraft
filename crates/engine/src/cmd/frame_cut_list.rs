//! Frame cut list (#3820, #4003): the pieces a saw cuts for the Frame Members, one row per set cut alike, read
//! from the members' end records (`member_ends`). Read only.
use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_doc::frame::{self, MemberProfile};
use solidcraft_doc::frame_corners::{EndCut, MemberEnds};
use solidcraft_doc::{FeatureKind, ModelState};
use solidcraft_kernel::affine;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::frame_cut_list::{CutEnd, CutListParams, CutListResult, CutRow, LeftOutPiece};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const ID: &str = "frame.cut_list";
const CONTRACT: TypedContract<CutListParams> = TypedContract::new();
/// Cuts this close in degrees are cut alike; a cut this close to square is square.
const ANGLE_STEP: f64 = 0.01;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(ID, "Frame Cut List", crate::checked!("frame.cut_list", cut_list))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<CutListResult>)
    .params("feature?: id|name of one Frame Member (default: every Frame Member). Returns rows: [{item, profile, length, ends: [{cut: square|angle|coped|fitted, angle?}, …], twist?, hand?: L|R, count, bodies}], longest first; left_out: [{body, reason}]; total_pieces. A row is the pieces cut alike: same profile, length, end cuts and twist. length: mm to six decimal places, from the farthest point of one end to the farthest point of the other along the piece. ends: the lesser cut first; angle: degrees from square. twist: degrees about the piece's axis from one angled cut to the other (0 both lean the same way, 180 opposite ways); hand L or R when it is neither, so a piece and its mirror image are two rows. A body a later feature changed is left out.")];

fn cut_list(s: &mut Session, p: &Value) -> Result<Value> {
    serde_json::from_value::<CutListParams>(p.clone()).map_err(|e| bad(ID, e.to_string()))?;
    let only = match p.get("feature") {
        Some(v) if !v.is_null() => {
            let id = super::edit::feature_id(s, Some(v), ID)?;
            let f = s.doc.feature(id).ok_or_else(|| bad(ID, "no such feature"))?;
            if !matches!(f.kind, FeatureKind::FrameMember { .. }) {
                return Err(bad(ID, format!("{} is not a Frame Member", f.name)));
            }
            Some(id)
        }
        _ => None,
    };
    let state = s.model.state();
    let mut out = CutListResult::default();
    let mut grouped: BTreeMap<String, CutRow> = BTreeMap::new();
    for f in s.doc.features.iter().filter(|f| only.is_none_or(|id| id == f.id)) {
        let FeatureKind::FrameMember { profile, .. } = &f.kind else { continue };
        let ends = state.member_ends(f.id);
        if ends.is_empty() {
            continue;
        }
        let segments = frame::member_segments(&s.doc, &s.model.state_before(f.id), f);
        let profile = profile_name(s, &state, profile).unwrap_or_else(|| f.name.clone());
        for e in ends {
            let piece = match &segments {
                Ok(segments) => piece(&state, segments, e, &profile),
                Err(err) => Err(format!("its member's line could not be found: {err}")),
            };
            match piece {
                Ok((key, row)) => {
                    let entry = grouped.entry(key).or_insert_with(|| CutRow { count: 0, bodies: Vec::new(), ..row });
                    entry.count += 1;
                    entry.bodies.push(e.body.clone());
                }
                Err(reason) => out.left_out.push(LeftOutPiece { body: e.body.clone(), reason }),
            }
        }
    }
    let mut rows: Vec<CutRow> = grouped.into_values().collect();
    rows.sort_by(|a, b| b.length.total_cmp(&a.length).then_with(|| a.profile.cmp(&b.profile)));
    for (i, row) in rows.iter_mut().enumerate() {
        row.item = i + 1;
    }
    out.total_pieces = rows.iter().map(|r| r.count).sum();
    out.rows = rows;
    serde_json::to_value(out).map_err(|e| bad(ID, e.to_string()))
}

/// A member profile's standard size or description, or its sketch's name: as members are named.
fn profile_name(s: &Session, state: &ModelState, profile: &MemberProfile) -> Option<String> {
    match profile {
        MemberProfile::Library { profile } => {
            profile.size.clone().or_else(|| profile.resolve(|_, e, kind| s.doc.eval(e.as_str(), kind)).ok().map(|p| p.description()))
        }
        MemberProfile::Sketch { sketch, .. } => state.sketch(sketch.0).map(|ss| ss.name.clone()),
    }
}

/// One frame member body's row, unnumbered and with no count yet, and the key pieces cut alike share; or why it is
/// left out. `segments`: its Frame Member's lines, as [`frame::member_segments`] finds them.
fn piece(
    state: &ModelState,
    segments: &[(String, solidcraft_kernel::api::Vec3, solidcraft_kernel::api::Vec3)],
    e: &MemberEnds,
    profile: &str,
) -> std::result::Result<(String, CutRow), String> {
    let body = state.body(&e.body).ok_or("its body is gone")?;
    let unchanged = state.frame_member(&e.body).is_some_and(|r| r.is_unchanged(&body.body));
    if !unchanged {
        return Err("a later feature changed its body".into());
    }
    // A piece of a split line (`L>X`) lies on its line `L`.
    let line = e.member.split('>').next().unwrap_or(&e.member);
    let (_, a, b) = segments.iter().find(|(id, ..)| *id == e.member || id == line).ok_or("its member's line could not be found")?;
    // The line from start to end: where the move from `a` to `b` takes the origin.
    let along = affine::translation_between((*a).into(), (*b).into()).map(|m| affine::apply_point(&m, [0.0; 3])).ok();
    let axis = along.and_then(affine::directed_unit).ok_or("its member's line has no length")?;
    let length = round(length_along(&body.body, axis)?);
    let (ends, twist, hand, cuts) = cuts(&e.ends, axis);
    let key = format!("{profile}|{length:.3}|{cuts}");
    Ok((key, CutRow { item: 0, profile: profile.to_string(), length, ends, twist, hand, count: 0, bodies: Vec::new() }))
}

/// How far `body` reaches along the unit vector `axis`: the height of the exact box of the body turned so that
/// `axis` runs along Z.
fn length_along(body: &solidcraft_kernel::Body, axis: [f64; 3]) -> std::result::Result<f64, String> {
    let unmeasured = |e: String| format!("its length could not be measured: {e}");
    let [x, y] = affine::frame_axes(axis, [1.0, 0.0, 0.0]).or_else(|_| affine::frame_axes(axis, [0.0, 1.0, 0.0])).map_err(|e| unmeasured(e.0))?;
    // Rows: two directions square to the axis and the axis, so the turn takes the axis to Z.
    let rows = [x, y, axis];
    let column = |c: usize| [rows[0][c], rows[1][c], rows[2][c], 0.0];
    let turn = [column(0), column(1), column(2), [0.0, 0.0, 0.0, 1.0]];
    let turned = solidcraft_kernel::transform_matrix(body, turn).map_err(|e| unmeasured(e.to_string()))?;
    let bounds = turned.exact_bounds().map_err(|e| unmeasured(e.to_string()))?;
    let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let length = affine::extent_along(bounds.min.into(), bounds.max.into(), &identity, [0.0, 0.0, 1.0]).map_err(|e| unmeasured(format!("{e:?}")))?;
    if length.is_finite() { Ok(length) } else { Err(unmeasured("the body's box is not finite".into())) }
}

/// A piece's two ends `ends` ([start, end] along its line, unit `axis` from start to end), the lesser cut first;
/// the twist between two angled cuts and its hand; and the key of its cuts.
fn cuts(ends: &[EndCut; 2], axis: [f64; 3]) -> ([CutEnd; 2], Option<f64>, Option<String>, String) {
    let square = || CutEnd { cut: "square".into(), angle: Some(0.0) };
    // Each end's cut, and for an angled cut the unit direction its plane leans across the piece: its normal's part
    // square to the axis (the kernel refuses one with none, a square cut).
    let cut = |e: &EndCut| match *e {
        EndCut::Plane { normal, .. } => {
            let n: [f64; 3] = normal.into();
            let Ok([across, lean]) = affine::frame_axes(axis, n) else { return (square(), None) };
            // The turn about `across` from the axis to the normal: near 0 at the start, whose normal points along
            // the axis, near a half turn at the end, whose normal points back.
            let turn = affine::signed_unit_angle(across, axis, n).map(f64::to_degrees).unwrap_or(0.0).abs();
            let angle = turn.min(180.0 - turn);
            if angle < ANGLE_STEP { (square(), None) } else { (CutEnd { cut: "angle".into(), angle: Some(round(angle)) }, Some(lean)) }
        }
        EndCut::Square => (square(), None),
        EndCut::Coped => (CutEnd { cut: "coped".into(), angle: None }, None),
        EndCut::Fitted => (CutEnd { cut: "fitted".into(), angle: None }, None),
    };
    let ((a, la), (b, lb)) = (cut(&ends[0]), cut(&ends[1]));
    // The turn about the axis, start to end, from the start cut's lean to the end cut's.
    let twist = la.zip(lb).and_then(|(l0, l1)| affine::signed_unit_angle(axis, l0, l1).ok()).map(|t| {
        let t = t.to_degrees();
        if t.abs() < ANGLE_STEP {
            0.0
        } else if t.abs() > 180.0 - ANGLE_STEP {
            180.0
        } else {
            round(t)
        }
    });
    let hand = twist.filter(|t| t.abs() >= ANGLE_STEP && t.abs() <= 180.0 - ANGLE_STEP).map(|t| if t > 0.0 { "R" } else { "L" }.to_string());
    let mut ends = [a, b];
    ends.sort_by(|x, y| x.angle.unwrap_or(f64::INFINITY).total_cmp(&y.angle.unwrap_or(f64::INFINITY)).then_with(|| x.cut.cmp(&y.cut)));
    let end_key = |e: &CutEnd| format!("{}:{:.2}", e.cut, e.angle.unwrap_or_default());
    let key = format!("{}|{}|{:.2}", end_key(&ends[0]), end_key(&ends[1]), twist.unwrap_or_default());
    (ends, twist, hand, key)
}

/// To six decimal places, as lengths and angles are given.
fn round(x: f64) -> f64 {
    (x * 1e6).round() / 1e6
}

#[cfg(test)]
#[path = "frame_cut_list_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
