//! Frame cut list (#3820, #4003): the pieces a saw cuts for the Frame Members, one row per set cut alike, read
//! from the members' end records (`member_ends`) and the planes a Frame Trim moved their ends to. Read only.
use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_doc::frame::{self, MemberProfile, Profile};
use solidcraft_doc::frame_corners::{EndCut, MemberEnds};
use solidcraft_doc::{FeatureKind, ModelState, end_cap};
use solidcraft_geom::PlaneGeom as _;
use solidcraft_kernel::affine;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::frame_cut_list::{CutEnd, CutListParams, CutListResult, CutRow, LeftOutPiece};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const ID: &str = "frame.cut_list";
const CONTRACT: TypedContract<CutListParams> = TypedContract::new();
/// Angles are given in degrees to this many decimal places, and cuts given alike are cut alike (one given as 0 is
/// square).
const ANGLE_PLACES: i32 = 2;
/// Lengths are given in mm to this many decimal places, and pieces of the same given length are cut alike.
const LENGTH_PLACES: i32 = 3;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(ID, "Frame Cut List", crate::checked!("frame.cut_list", cut_list))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<CutListResult>)
    .params("feature?: id|name of one Frame Member (default: every Frame Member). Returns rows: [{item, profile, length, ends: [{cut: square|angle|coped|fitted, angle?, lean?}, …], twist?, hand?: L|R, count, bodies}], longest first; left_out: [{body, reason}]; total_pieces. A row is the pieces cut alike: same profile, length, end cuts and twist; a coped or fitted piece is a row of its own. length: mm to three decimal places, from the farthest point of one end to the farthest point of the other along the piece. ends: the lesser cut first; angle: degrees from square, to two places; lean: degrees about the piece's axis from the profile's x to the side an angled cut leaves longest (the least of the turns that bring the profile onto itself; none on a round profile). twist: degrees about the piece's axis from one angled cut to the other (0 both lean the same way, 180 opposite ways); hand L or R when it is neither, so a piece and its mirror image are two rows. Left out: a body a later feature changed, a member with no end records (continuous or curved), an angled cut on a profile whose turn about its axis is not known (an angle, a channel, a sketch profile).")];

/// How an angled cut's lean across a profile is told: any lean cuts alike (a round profile), the lean up to the
/// turn in degrees that brings the profile onto itself, or not at all (the piece is left out).
#[derive(Clone, Copy)]
enum Lean {
    Any,
    Every(f64),
    Unknown,
}

/// A member feature's stock: the name rows give, the key that tells two stocks apart, and how a lean is told.
struct Stock {
    name: String,
    key: String,
    lean: Lean,
}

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
        // A body the feature made with no end records (a continuous or curved member) is named, not dropped.
        for b in state.bodies.iter().filter(|b| b.feature == f.id) {
            if !ends.iter().any(|e| e.body == b.name) {
                let reason = "its ends are not recorded: a continuous or curved member is not listed yet".to_string();
                out.left_out.push(LeftOutPiece { body: b.name.clone(), reason });
            }
        }
        if ends.is_empty() {
            continue;
        }
        let before = s.model.state_before(f.id);
        let segments = frame::member_segments(&s.doc, &before, f);
        let lines: Vec<&str> = ends.iter().map(|e| segments.as_ref().ok().and_then(|sg| member_line(&e.member, sg)).unwrap_or(&e.member)).collect();
        let sections = end_cap::member_sections(&s.doc, &before, f, &lines);
        let stock =
            stock(s, &state, profile).unwrap_or_else(|| Stock { name: f.name.clone(), key: format!("feature {}", f.id), lean: Lean::Unknown });
        for (i, e) in ends.iter().enumerate() {
            let piece = match &segments {
                Ok(segments) => {
                    let section = sections.get(i).map(|r| r.as_ref().map(|p| <[f64; 3]>::from(p.x)).map_err(ToString::to_string));
                    let line = lines.get(i).copied().unwrap_or(&e.member);
                    piece(&state, segments, line, section.unwrap_or_else(|| Err("no answer".into())), e, &stock)
                }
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

/// A member profile's stock: named by its standard size or description, or its sketch's name, as members are
/// named; told apart by all its resolved sizes (a description leaves some out), or by its sketch.
fn stock(s: &Session, state: &ModelState, profile: &MemberProfile) -> Option<Stock> {
    match profile {
        MemberProfile::Library { profile } => {
            let resolved = end_cap::member_profile(&s.doc, profile).ok()?;
            let name = profile.size.clone().unwrap_or_else(|| resolved.description());
            let key = serde_json::to_string(&resolved).ok()?;
            let lean = match resolved {
                Profile::RoundBar { .. } | Profile::RoundTube { .. } => Lean::Any,
                Profile::Bar { width, height, .. } | Profile::RectTube { width, height, .. } => {
                    Lean::Every(if width == height { 90.0 } else { 180.0 })
                }
                Profile::IBeam { .. } => Lean::Every(180.0),
                Profile::Angle { .. } | Profile::Channel { .. } => Lean::Unknown,
            };
            Some(Stock { name, key, lean })
        }
        MemberProfile::Sketch { sketch, profiles } => {
            let name = state.sketch(sketch.0).map(|ss| ss.name.clone())?;
            Some(Stock { name, key: format!("sketch {} {profiles:?}", sketch.0), lean: Lean::Unknown })
        }
    }
}

/// One frame member body's row, unnumbered and with no count yet, and the key pieces cut alike share; or why it is
/// left out. `segments`: its Frame Member's lines, as [`frame::member_segments`] finds them; `line`: its own among
/// them ([`member_line`]); `profile_x`: its profile's x as laid on its line.
fn piece(
    state: &ModelState,
    segments: &[(String, solidcraft_kernel::api::Vec3, solidcraft_kernel::api::Vec3)],
    line: &str,
    profile_x: std::result::Result<[f64; 3], String>,
    e: &MemberEnds,
    stock: &Stock,
) -> std::result::Result<(String, CutRow), String> {
    let body = state.body(&e.body).ok_or("its body is gone")?;
    let record = state.frame_member(&e.body).filter(|r| r.is_unchanged(&body.body)).ok_or("a later feature changed its body")?;
    // An end a Frame Trim moved is cut in the plane it moved to (its normal out of the member), not as the
    // member's corner left it; the trim's planes at the ends it did not move are no cuts.
    let mut ends = e.ends;
    for ((end, plane), trimmed) in ends.iter_mut().zip(record.ends).zip(record.trimmed) {
        if let (Some(plane), true) = (plane, trimmed) {
            *end = EndCut::Plane { origin: plane.origin, normal: -plane.normal() };
        }
    }
    let (_, a, b) = segments.iter().find(|(id, ..)| id == line).ok_or("its member's line could not be found")?;
    // The line from start to end: where the move from `a` to `b` takes the origin.
    let along = affine::translation_between((*a).into(), (*b).into()).map(|m| affine::apply_point(&m, [0.0; 3])).ok();
    let axis = along.and_then(affine::directed_unit).ok_or("its member's line has no length")?;
    let length = given(length_along(&body.body, axis)?, LENGTH_PLACES);
    let (ends, twist, hand, cuts) = cuts(&ends, axis, profile_x, stock.lean)?;
    let mut key = format!("{}|{length}|{cuts}", stock.key);
    // A cope or a fit takes its shape from the members it meets, which the end records do not hold: such a piece
    // is cut alike with no other.
    if ends.iter().any(|c| c.cut == "coped" || c.cut == "fitted") {
        key = format!("{key}|{}", e.body);
    }
    Ok((key, CutRow { item: 0, profile: stock.name.clone(), length, ends, twist, hand, count: 0, bodies: Vec::new() }))
}

/// The id among `segments` of member `member`: its own, else the line it is a piece of (`L>X` lies on `L`), the
/// longest such, since a line's own id may hold `>`.
fn member_line<'a>(member: &'a str, segments: &[(String, solidcraft_kernel::api::Vec3, solidcraft_kernel::api::Vec3)]) -> Option<&'a str> {
    let known = |id: &str| segments.iter().any(|(s, ..)| s == id);
    std::iter::once(member).chain(member.rmatch_indices('>').map(|(i, _)| &member[..i])).find(|id| known(id))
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

/// The cuts of a piece's two ends `ends` ([start, end] along its line, unit `axis` from start to end), the lesser
/// cut first; the twist between two angled cuts and its hand; and the key of its cuts. `profile_x` and `lean` give
/// each angled cut's lean across the profile; refused when the profile's turn is not known.
#[allow(clippy::type_complexity)]
fn cuts(
    ends: &[EndCut; 2],
    axis: [f64; 3],
    profile_x: std::result::Result<[f64; 3], String>,
    lean: Lean,
) -> std::result::Result<([CutEnd; 2], Option<f64>, Option<String>, String), String> {
    let square = || CutEnd { cut: "square".into(), angle: Some(0.0), lean: None };
    // Each end's cut, and for an angled cut the unit direction its plane leans across the piece: its normal's part
    // square to the axis (the kernel refuses one with none, a square cut), towards the side the cut leaves longest.
    let cut = |e: &EndCut| -> std::result::Result<(CutEnd, Option<[f64; 3]>), String> {
        Ok(match *e {
            EndCut::Plane { normal, .. } => {
                let n: [f64; 3] = normal.into();
                let Ok([across, toward]) = affine::frame_axes(axis, n) else { return Ok((square(), None)) };
                // The turn about `across` from the axis to the normal: near 0 at the start, whose normal points
                // along the axis, near a half turn at the end, whose normal points back.
                let turn = affine::signed_unit_angle(across, axis, n).map(f64::to_degrees).unwrap_or(0.0).abs();
                let angle = given(turn.min(180.0 - turn), ANGLE_PLACES);
                if angle == 0.0 {
                    (square(), None)
                } else {
                    let lean = match lean {
                        Lean::Any => None,
                        Lean::Every(period) => {
                            let x = profile_x.clone().map_err(|e| format!("its profile's section could not be found: {e}"))?;
                            let from_x = affine::signed_unit_angle(axis, x, toward).map_err(|e| e.0)?.to_degrees();
                            let l = given(from_x.rem_euclid(period), ANGLE_PLACES);
                            Some(if l >= period { 0.0 } else { l })
                        }
                        Lean::Unknown => return Err("an angled cut on a profile whose turn about its axis is not known (an angle, a channel, a sketch profile) is not listed yet".into()),
                    };
                    (CutEnd { cut: "angle".into(), angle: Some(angle), lean }, Some(toward))
                }
            }
            EndCut::Square => (square(), None),
            EndCut::Coped => (CutEnd { cut: "coped".into(), angle: None, lean: None }, None),
            EndCut::Fitted => (CutEnd { cut: "fitted".into(), angle: None, lean: None }, None),
        })
    };
    let ((a, la), (b, lb)) = (cut(&ends[0])?, cut(&ends[1])?);
    // The turn about the axis, start to end, from the start cut's lean to the end cut's.
    let twist = la.zip(lb).and_then(|(l0, l1)| affine::signed_unit_angle(axis, l0, l1).ok()).map(|t| {
        let t = given(t.to_degrees(), ANGLE_PLACES);
        if t.abs() >= 180.0 { 180.0 } else { t }
    });
    let hand = twist.filter(|t| *t != 0.0 && *t != 180.0).map(|t| if t > 0.0 { "R" } else { "L" }.to_string());
    let mut ends = [a, b];
    ends.sort_by(|x, y| x.angle.unwrap_or(f64::INFINITY).total_cmp(&y.angle.unwrap_or(f64::INFINITY)).then_with(|| x.cut.cmp(&y.cut)));
    let end_key = |e: &CutEnd| format!("{}:{}:{}", e.cut, e.angle.unwrap_or_default(), e.lean.unwrap_or_default());
    let key = format!("{}|{}|{}", end_key(&ends[0]), end_key(&ends[1]), twist.unwrap_or_default());
    Ok((ends, twist, hand, key))
}

/// `x` to `places` decimal places, as lengths and angles are given and keyed (never `-0`).
fn given(x: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places);
    (x * scale).round() / scale + 0.0
}

#[cfg(test)]
#[path = "frame_cut_list_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
