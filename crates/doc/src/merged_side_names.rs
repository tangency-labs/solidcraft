//! References of older designs to an extrusion's side by another of the lines at it (#35622).
//!
//! A side made from sketch lines that meet a hair off straight has the name of a line at its
//! middle, guessed, in a design with [`crate::Feature::guessed_side_names`], so a change of size
//! can give it another line's name. A feature that lost a reference that way is evaluated again
//! with the name the side has now. Extrusions only, thin ones not: a revolve's, sweep's or loft's
//! side is not flat in general, and its sketch line alone does not say where it lies.
//!
//! The same is done for a piece picked where a mirrored or patterned copy of its extrusion lay on
//! it, once the piece is gone from there and the copy is not ([`copy_under`]).

use std::sync::Arc;

use cad_values::{Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::history::FaceOrigin;

use crate::config::{ConfigFaceTarget, FaceCertificate};
use crate::lineage::{DrawnLines, Lineage, Operand};
use crate::name_lookup::{on_tolerance, split_top_level_bars};
use crate::naming::{LinesUnder, NamingOrigin};
use crate::persistent_name::{Base, EdgeName, FaceName, Qualifier, Role, Rounds, Suffix};
use crate::{DocError, Document, Feature, FeatureKind, Mat, ModelBody, ModelState, Result};

/// What `run` gives for `f`; where that is a lost reference to a side that is named after another
/// of its lines in `st`, what it gives with the side's name in its place. A name once replaced is
/// one a side has, so it is not again. `notes` gets what to check: each reference that is a copy's
/// now, where `run` gives a result with it.
pub(crate) fn retried<T>(
    doc: &Document,
    st: &ModelState,
    f: &Feature,
    notes: &mut Vec<String>,
    mut run: impl FnMut(&Feature) -> Result<T>,
) -> Result<T> {
    let mut done = run(f);
    let mut renamed_to = None;
    let mut on_copies = Vec::new();
    while let Err(DocError::Reselect { reference, .. }) = &done {
        let Some((next, copied)) = renamed(doc, st, renamed_to.as_ref().unwrap_or(f), reference) else { break };
        if copied {
            on_copies.push(crate::name_lookup::found_by_geometry(reference));
        }
        done = run(&next);
        renamed_to = Some(next);
    }
    if done.is_ok() {
        notes.append(&mut on_copies);
    }
    done
}

/// `f` with its reference `lost` under the names its merged sides have now, each time it is there
/// after the point picked with it, and whether one is a copy's. `None` where one of them has no such
/// point or no such side.
fn renamed(doc: &Document, st: &ModelState, f: &Feature, lost: &str) -> Option<(Feature, bool)> {
    let (mut v, mut found, mut copied) = (serde_json::to_value(f).ok()?, Vec::new(), false);
    // The faces kept around a pick have no point of their own: they stay with their pick below.
    if let Some(fields) = v.as_object_mut() {
        fields.remove("piece_bounds");
    }
    crate::old_cap_names::each_picked_name(&mut v, f.kind.face_points(), &mut |name, at| {
        if name == lost {
            let now = at.and_then(|at| {
                name_now(doc, st, lost, at).or_else(|| {
                    let now = on_a_copy(doc, st, lost, at);
                    copied |= now.is_some();
                    now
                })
            });
            found.push(now.is_some());
            *name = now.unwrap_or_default();
        }
    });
    if !found.contains(&true) || found.contains(&false) {
        return None;
    }
    let mut now: Feature = serde_json::from_value(v).ok()?;
    now.piece_bounds = f.piece_bounds.clone();
    for kept in &mut now.piece_bounds {
        let pick = f.face_names.iter().position(|name| *name == kept.face);
        if let Some(name) = pick.and_then(|k| now.face_names.get(k)) {
            kept.face.clone_from(name);
        }
    }
    Some((now, copied))
}

/// The name now of the face or edge `lost`, picked at `at`, with each of its sides that is gone named
/// as the side a copy of its extrusion has there ([`copy_under`]). `None` when no copy has one.
fn on_a_copy(doc: &Document, st: &ModelState, lost: &str, at: Vec3) -> Option<String> {
    let mut changed = false;
    let mut now: Vec<String> = Vec::new();
    for part in split_top_level_bars(lost) {
        let copy = copy_under(doc, st, part, at);
        changed |= copy.is_some();
        now.push(copy.unwrap_or_else(|| part.into()));
    }
    now.sort_unstable();
    changed.then(|| now.join("|"))
}

/// The name of the flat side under `at` that a copy of extrusion side `lost` is part of. A piece of
/// a side can be picked where a mirrored or patterned copy lies on it: the pick is on both, and stays
/// on the copy when a change to the sketch takes the piece away. `None` when a body still has `lost`,
/// when no such side is at `at` or several are, when anything but sides of that extrusion is part of
/// it, and when a side copied no other way than `lost` can be what lies at `at`: that is another piece.
fn copy_under(doc: &Document, st: &ModelState, lost: &str, at: Vec3) -> Option<String> {
    let (feature, _, copies) = side_of(lost)?;
    let FeatureKind::Extrude { sketch, thin: None, .. } = &doc.feature(feature)?.kind else { return None };
    let ss = st.sketch(sketch.0)?;
    let on_sketch = ss.plane.to_local(at);
    let mut found = None;
    for body in st.bodies.iter().filter(|b| !b.body.is_mesh()) {
        let (names, tol) = (crate::naming::names(body), on_tolerance(body));
        for (face, name) in names.faces.iter().enumerate() {
            let more = names.info.get(face).into_iter().flat_map(|i| i.synonyms.iter().chain(&i.aliases));
            let all: Vec<&String> = std::iter::once(name).chain(more).collect();
            if all.iter().any(|name| *name == lost) {
                return None;
            }
            // Asking whether `at` is on a face copies the whole body, so only the faces it can be on are asked.
            if body.body.planar_face(face).is_none_or(|plane| plane.height(at).abs() > tol) {
                continue;
            }
            let Some(sides) = all.iter().map(|name| side_of(name)).collect::<Option<Vec<_>>>() else { continue };
            if sides.iter().any(|(made, ..)| *made != feature) || sides.iter().all(|(.., its)| *its == copies) {
                continue;
            }
            if !matches!(body.body.point_lies_on_face(face, at, tol), Ok(Some(_))) {
                continue;
            }
            let there = |curve: &str| {
                let k = ss.sketch.curves.iter().position(|c| c.id == curve)?;
                match ss.sketch.segs(k).as_slice() {
                    [Seg2::Line { a, b }] => Some(past_its_ends([*a, *b], on_sketch) <= tol),
                    _ => None,
                }
            };
            // Where a copy was put is not known here, so nor is which part of it lies at `at`.
            let gone = |(_, curve, its): &(u64, String, Vec<Suffix>)| *its != copies || copies.is_empty() && there(curve) == Some(false);
            if !sides.iter().all(gone) || found.is_some() {
                return None;
            }
            found = Some(name.clone());
        }
    }
    found
}

/// The feature and the curve of extrusion side `name`, and the copies it is of. `None` for another face.
fn side_of(name: &str) -> Option<(u64, String, Vec<Suffix>)> {
    let FaceName { base: Base::Made { feature, role: Role::Side { profile: None, curve } }, mut suffixes } = FaceName::parse(name).ok()? else {
        return None;
    };
    suffixes.retain(|s| matches!(s, Suffix::Copy { .. }));
    Some((feature.0, curve, suffixes))
}

/// How far along `line` `at` is past its ends, 0 between them.
fn past_its_ends([a, b]: [Vec2; 2], at: Vec2) -> f64 {
    let before = |a: Vec2, b: Vec2| -cad_geom::circle_points::along(a, b, at - a).unwrap_or(0.);
    before(a, b).max(before(b, a)).max(0.)
}

/// The name now of the face or edge `lost`, picked at `at`. `None` when none of its sides has another.
fn name_now(doc: &Document, st: &ModelState, lost: &str, at: Vec3) -> Option<String> {
    let mut changed = false;
    let mut side = |feature: u64, line: &SideLine| {
        let now = side_now(doc, st, feature, line, at);
        changed |= now.is_some();
        now
    };
    let now = if split_top_level_bars(lost).len() > 1 {
        let mut edge = EdgeName::parse(lost).ok()?;
        rename_edge(&mut edge, &mut side);
        edge.to_string()
    } else {
        let mut face = FaceName::parse(lost).ok()?;
        rename_face(&mut face, &mut side);
        face.to_string()
    };
    changed.then_some(now)
}

/// The curve a side is named after, and the side's number where several are named after it.
type SideLine = (String, Option<u32>);

fn rename_edge(edge: &mut EdgeName, side: &mut dyn FnMut(u64, &SideLine) -> Option<SideLine>) {
    edge.faces.iter_mut().for_each(|face| rename_face(face, side));
    edge.faces.sort_by_cached_key(ToString::to_string);
}

fn rename_face(face: &mut FaceName, side: &mut dyn FnMut(u64, &SideLine) -> Option<SideLine>) {
    match &mut face.base {
        Base::Made { feature, role: Role::Side { profile: None, curve } } => {
            let number = number(&face.suffixes);
            if let Some((now, its)) = side(feature.0, &(curve.clone(), number)) {
                *curve = now;
                face.suffixes.splice(..usize::from(number.is_some()), its.map(Suffix::Numbered));
            }
        }
        Base::Blend { rounds: Rounds::Edge(edge), .. } => rename_edge(edge, side),
        Base::Inner { offsets, .. } => rename_face(offsets, side),
        _ => {}
    }
    for suffix in &mut face.suffixes {
        if let Suffix::Piece(piece) = suffix {
            let mut around = piece.around().to_vec();
            around.iter_mut().for_each(|face| rename_face(face, side));
            around.sort_by_cached_key(ToString::to_string);
            if let Some(now) = Qualifier::new(around, piece.tie) {
                *piece = now;
            }
        }
    }
}

fn number(suffixes: &[Suffix]) -> Option<u32> {
    if let Some(Suffix::Numbered(k)) = suffixes.first() { Some(*k) } else { None }
}

/// The name now of the one side of extrusion `feature` that the sketch's line of `was` is merged
/// into, or ends at a joint of (the line two profiles share, whose middle is nearest to the side
/// of both). Such a line can end at a side of its own at both ends: it is the one nearest to `at`,
/// where the reference was picked. `None` when that side still has the name `was`, when no flat
/// side is there in `st`, or several are, and when another side of the extrusion is nearer to
/// `at`: the line can have gone to another side than the one picked. `None` as well when the line
/// itself is nearer: the side picked was made from it and is gone.
fn side_now(doc: &Document, st: &ModelState, feature: u64, was: &SideLine, at: Vec3) -> Option<SideLine> {
    let FeatureKind::Extrude { sketch, profiles, thin: None, .. } = &doc.feature(feature)?.kind else { return None };
    let ss = st.sketch(sketch.0).filter(|ss| ss.guessed_side_names)?;
    let line = |k: usize| match ss.sketch.segs(k).as_slice() {
        [Seg2::Line { a, b }] => Some((*a, *b)),
        _ => None,
    };
    let stored = ss.sketch.curves.iter().position(|c| c.id == was.0)?;
    let (a, b) = line(stored)?;
    let regions = solidcraft_sketch::merge_regions(&crate::eval::select_profiles(ss, profiles).ok()?);
    let outline: Vec<&Seg2> = regions.iter().flat_map(|r| std::iter::once(&r.outer).chain(&r.holes)).flat_map(|l| &l.segs).collect();
    let chords: Vec<(Vec2, Vec2)> = outline.iter().filter_map(|s| if let Seg2::Line { a, b } = s { Some((*a, *b)) } else { None }).collect();
    let at = ss.plane.to_local(at);
    let far = |seg: &Seg2| seg.distance_to(at);
    let drawn: Vec<(Vec2, Vec2)> =
        ss.sketch.curves.iter().enumerate().filter(|(k, c)| *k != stored && !c.construction).filter_map(|(k, _)| line(k)).collect();
    let merged = |(a, b): (Vec2, Vec2), (c, d): (Vec2, Vec2)| cad_geom::numbered::merged_into_chord(a, b, c, d, 1e-6);
    let ends_at_joint = |chord| {
        [a, b].iter().any(|end| {
            let meets = |(p, q): &(Vec2, Vec2)| (*p - *end).len().min((*q - *end).len()) <= 1e-7;
            drawn.iter().filter(|l| meets(l) && merged(**l, chord)).count() == 2
        })
    };
    let sides: Vec<(Vec2, Vec2)> = chords.iter().copied().filter(|chord| merged((a, b), *chord) || ends_at_joint(*chord)).collect();
    let mut now: Option<((Vec2, Vec2), SideLine)> = None;
    for body in st.bodies.iter().filter(|b| !b.body.is_mesh()) {
        let names = crate::naming::names(body);
        for (face, name) in names.faces.iter().enumerate() {
            let Ok(FaceName { base: Base::Made { feature: made, role: Role::Side { profile: None, curve: own } }, suffixes }) = FaceName::parse(name)
            else {
                continue;
            };
            if made.0 != feature {
                continue;
            }
            let Some(plane) = body.body.planar_face(face) else { continue };
            let on = |(c, d): (Vec2, Vec2)| [c, d].iter().all(|p| plane.height(ss.plane.to_world(*p)).abs() <= on_tolerance(body));
            let Some(&side) = sides.iter().find(|side| on(**side)) else { continue };
            let picked = far(&Seg2::Line { a: side.0, b: side.1 }) - crate::name_lookup::pick_reach(body);
            if outline.iter().copied().chain([&Seg2::Line { a, b }]).any(|seg| far(seg) < picked) {
                continue;
            }
            let found = (side, (own, number(&suffixes)));
            // Two sides in one plane are not told apart, nor are two sides as near.
            if found.1 == *was || chords.iter().filter(|c| on(**c)).count() > 1 || now.as_ref().is_some_and(|known| *known != found) {
                return None;
            }
            now = Some(found);
        }
    }
    now.map(|(_, name)| name)
}

/// [`Document::flat_face_target`] of flat face `index` of `b`, a body of `st`, refused on a side of an
/// extrusion with no sketch line that runs exactly along it (and on a face made from such a side): it
/// has the name of the line at its middle, and a change to the sketch can part it.
pub(crate) fn target_on_a_line(doc: &Document, st: &ModelState, b: &ModelBody, index: usize) -> Result<ConfigFaceTarget> {
    let target = doc.flat_face_target(b, index)?;
    if target.certificate == Some(FaceCertificate::Lineage) && lies_off_its_lines(doc, st, b, index) {
        return Err(DocError::Invalid("this face has no supported construction certificate; choose a fixed plane instead".into()));
    }
    Ok(target)
}

/// Whether face `index` of `b`, a body of `st`, is, or is made from, a side of an extrusion made from
/// several sketch lines none of which runs exactly along it.
pub(crate) fn lies_off_its_lines(doc: &Document, st: &ModelState, b: &ModelBody, index: usize) -> bool {
    let names = crate::naming::names(b);
    let (Some(name), Some(info)) = (names.faces.get(index), names.info.get(index)) else { return false };
    // The other lines of such a side are among its other names.
    (!info.synonyms.is_empty() || !info.aliases.is_empty())
        && (any_guessed(doc, st, std::iter::once(name).chain(&info.synonyms)) || any_guessed(doc, st, info.aliases.iter()))
}

/// [`target_on_a_line`] of the face picked at `p` (in the body's own coordinates): on a side made
/// from several sketch lines by the name [`named_by_line_at`] gives it, held as exact history.
pub(crate) fn target_by_line_at(doc: &Document, st: &ModelState, b: &ModelBody, index: usize, p: Vec3) -> Result<ConfigFaceTarget> {
    let target = target_on_a_line(doc, st, b, index)?;
    let names = crate::naming::names(b);
    let Some(name) = names.faces.get(index).filter(|name| name.contains(":side:")) else { return Ok(target) };
    let Some(now) = line_at(b, name, p).filter(|now| now != name) else { return Ok(target) };
    let origin_feature = crate::persistent_name::made_by(&now).unwrap_or(target.origin_feature);
    let by = |name: &str| ConfigFaceTarget { name: name.into(), origin_feature, certificate: Some(FaceCertificate::Lineage), ..target.clone() };
    // The whole side by the line, else the piece of it picked.
    let held = [by(crate::naming::strip_piece(&now)), by(&now)]
        .into_iter()
        .find(|held| doc.configuration_face_indices(b, held).is_ok_and(|found| found.contains(&index)));
    Ok(held.unwrap_or(target))
}

/// Whether a face called one of `names` is, or is made from, a side of an extrusion that no line of
/// its sketch runs exactly along.
fn any_guessed<'a>(doc: &Document, st: &ModelState, names: impl Iterator<Item = &'a String>) -> bool {
    let mut lines: std::collections::BTreeMap<u64, std::collections::HashSet<String>> = std::collections::BTreeMap::new();
    for mut face in names.filter_map(|name| FaceName::parse(name).ok()) {
        // The faces that tell a piece apart do not give the face its name.
        face.suffixes.clear();
        rename_face(&mut face, &mut |feature, (curve, _)| {
            lines.entry(feature).or_default().insert(curve.clone());
            None
        });
    }
    lines.iter().any(|(feature, curves)| meet_off_straight(doc, st, *feature, curves) == Some(true))
}

/// Whether a side of extrusion `feature` that one of its sketch's lines `curves` is merged into has
/// no line that runs exactly along it: its lines meet a hair off straight.
fn meet_off_straight(doc: &Document, st: &ModelState, feature: u64, curves: &std::collections::HashSet<String>) -> Option<bool> {
    let FeatureKind::Extrude { sketch, profiles, thin: None, .. } = &doc.feature(feature)?.kind else { return None };
    let ss = st.sketch(sketch.0)?;
    let line = |k: usize| if let [Seg2::Line { a, b }] = ss.sketch.segs(k).as_slice() { Some((*a, *b)) } else { None };
    let lines: Vec<(Vec2, Vec2)> = ss.sketch.curves.iter().enumerate().filter(|(_, c)| curves.contains(&c.id)).filter_map(|(k, _)| line(k)).collect();
    let farthest = |from: Vec2| lines.iter().flat_map(|(a, b)| [*a, *b]).max_by(|p, q| from.dist(*p).total_cmp(&from.dist(*q)));
    let end = farthest(lines.first()?.0)?;
    let start = farthest(end)?;
    // They leave no gap, so they are one side, and one of them lies exactly on the straight line between
    // its ends: the outline is not needed.
    let gapless = lines.iter().map(|(a, b)| a.dist(*b)).sum::<f64>() >= start.dist(end) * (1. - 1e-9);
    if gapless && lines.iter().any(|(a, b)| cad_geom::numbered::merged_into_chord(*a, *b, start, end, 0.)) {
        return Some(false);
    }
    let regions = solidcraft_sketch::merge_regions(&crate::eval::select_profiles(ss, profiles).ok()?);
    let exact = crate::config::ExactSketchCurves::new(ss);
    let side = |seg: &&Seg2| match seg {
        Seg2::Line { a: c, b: d } => lines.iter().any(|(a, b)| {
            cad_geom::numbered::merged_into_chord(*a, *b, *c, *d, 1e-6) && seg.distance_to((*a + *b) * 0.5) <= 1e-6 * c.dist(*d).max(1.)
        }),
        _ => false,
    };
    let mut sides = regions.iter().flat_map(|r| std::iter::once(&r.outer).chain(&r.holes)).flat_map(|l| &l.segs).filter(side);
    Some(sides.any(|side| exact.find_all_along(side).is_empty()))
}

impl ModelBody {
    /// The name of face `index` picked at `p`, in the body's own coordinates: on a side made from
    /// several sketch lines, by the one under `p` ([`named_by_line_at`]). `None` when it has none.
    pub fn picked_face_name(&self, index: usize, p: Vec3) -> Option<String> {
        crate::naming::names(self).faces.get(index).filter(|name| !name.is_empty()).map(|name| named_by_line_at(self, name, p))
    }

    /// The name of edge `index` picked at `p`, as [`picked_face_name`](Self::picked_face_name) names a face.
    pub fn picked_edge_name(&self, index: usize, p: Vec3) -> Option<String> {
        crate::naming::edge_name_index(self).names.get(index).filter(|name| !name.is_empty()).map(|name| named_by_line_at(self, name, p))
    }

    /// The name a pick at `p` of edge `index` keeps: by the edge's place around the rim of a sheet
    /// (#40131), else [`picked_edge_name`](Self::picked_edge_name).
    pub(crate) fn edge_pick_name(&self, index: usize, p: Vec3) -> Option<String> {
        crate::naming::edge_name_index(self).rim_name(index).cloned().or_else(|| self.picked_edge_name(index, p))
    }
}

/// `name`, a face or an edge of `b`, picked at `p`, with a side made from several sketch lines named
/// by the one of them `p` lies on. Where a change to the sketch later parts the side, the name is
/// that of the piece picked: of the line nearest to `p`. On the joint of two lines it is the one
/// nearer to the line that gives the side its name.
pub(crate) fn named_by_line_at(b: &ModelBody, name: &str, p: Vec3) -> String {
    if !name.contains(":side:") || name.contains('~') {
        return name.into();
    }
    let parts = split_top_level_bars(name);
    let under: Vec<Option<String>> = parts.iter().map(|part| line_at(b, part, p)).collect();
    if under.iter().all(Option::is_none) {
        return name.into();
    }
    let mut now: Vec<String> = under.into_iter().zip(parts).map(|(line, part)| line.unwrap_or_else(|| part.into())).collect();
    now.sort_unstable();
    now.join("|")
}

/// Whether a feature of `kind` leaves a side of the body it changes where it was, apart from what
/// it cuts from it, joins to it, rounds, drafts or moves out of its plane, or keeps the motion of
/// what it moved ([`crate::lineage::Placed`]). Every other kind counts as one that moves or resizes the whole body.
fn leaves_sides_in_place(kind: &FeatureKind) -> bool {
    matches!(
        kind,
        FeatureKind::Extrude { .. }
            | FeatureKind::Combine { .. }
            | FeatureKind::Revolve { .. }
            | FeatureKind::Sweep { .. }
            | FeatureKind::Loft { .. }
            | FeatureKind::Pipe { .. }
            | FeatureKind::SolidSweep { .. }
            | FeatureKind::Coil { .. }
            | FeatureKind::Box { .. }
            | FeatureKind::Cylinder { .. }
            | FeatureKind::Sphere { .. }
            | FeatureKind::Torus { .. }
            | FeatureKind::Cone { .. }
            | FeatureKind::Wedge { .. }
            | FeatureKind::Hole { .. }
            | FeatureKind::Thread { .. }
            | FeatureKind::Split { .. }
            | FeatureKind::SplitFace { .. }
            | FeatureKind::Fillet { .. }
            | FeatureKind::Chamfer { .. }
            | FeatureKind::VertexChamfer { .. }
            | FeatureKind::Shell { .. }
            | FeatureKind::Draft { .. }
            | FeatureKind::OffsetFace { .. }
            | FeatureKind::DeleteFace { .. }
            | FeatureKind::Emboss { .. }
            | FeatureKind::Rib { .. }
            | FeatureKind::Boss { .. }
            | FeatureKind::Pattern { .. }
            | FeatureKind::Mirror { .. }
    )
}

/// The sketch lines the side of an extrusion that face `face` of `b` is, or is a piece or copy of, was
/// made from, with the motion from where they are drawn. `None` for any other face, where a body on
/// the way was resized, and where the face was made from sides that lie apart.
fn lines_under(b: &ModelBody, face: usize) -> Option<(Arc<DrawnLines>, Mat)> {
    enum At<'a> {
        Body(&'a ModelBody),
        Stage(&'a Lineage, &'a NamingOrigin),
    }
    let mut found: Option<(Arc<DrawnLines>, Mat)> = None;
    let (mut open, mut seen) = (vec![(At::Body(b), face, crate::IDENTITY)], std::collections::HashSet::new());
    while let Some((at, face, m)) = open.pop() {
        let mut lines = Vec::new();
        let (lineage, origin): (&Lineage, &NamingOrigin) = match at {
            At::Stage(lineage, origin) => (lineage, origin),
            At::Body(body) => {
                if !seen.insert((std::ptr::from_ref(body), face, m.map(|column| column.map(f64::to_bits)))) {
                    continue;
                }
                if let Some((source, moved)) = body.names.moved_source() {
                    open.push((At::Body(source), face, crate::mat_mul(&m, moved)));
                    continue;
                }
                if let Some((_, moved, drawn)) = body.names.lines_under().iter().find(|(faces, ..)| faces.contains(&face)) {
                    found = one_of(found, (drawn.clone(), crate::mat_mul(&m, moved)))?;
                    continue;
                }
                (&**body.names.lineage()?, &**body.names.origin.as_ref().filter(|_| body.names.copy_source().is_none())?)
            }
        };
        let kind = &origin.feature.kind;
        let moves = matches!(kind, FeatureKind::Move { .. } | FeatureKind::Align { .. });
        if !moves && !leaves_sides_in_place(kind) {
            return None;
        }
        for from in &lineage.history.faces.get(face)?.origins {
            let FaceOrigin::Face { operand: k, face } = *from else { return None };
            let (operand, placed) = (&**lineage.operands.get(k)?, lineage.placed.get(k));
            let m = match placed.and_then(|placed| placed.moved.as_ref()) {
                Some(moved) => crate::mat_mul(&m, moved),
                // It lies where it was, unless the feature is known to have moved it.
                None if !moves && !matches!(operand, Operand::Copy { .. } | Operand::CopiedTool { .. }) => m,
                None => return None,
            };
            match operand {
                Operand::Body(name) | Operand::Copy { body: name, .. } => open.push((At::Body(origin.before.body(name)?), face, m)),
                Operand::Stage(stage) => open.push((At::Stage(&stage.lineage, origin), face, m)),
                Operand::Made(_) | Operand::CopiedTool { .. } => lines.push((placed?.drawn.clone()?, m)),
                _ => return None,
            }
        }
        for lines in lines {
            found = one_of(found, lines)?;
        }
    }
    found
}

/// `found`, or `next` where nothing was found yet: `None` when they are not the same.
#[allow(clippy::option_option)]
fn one_of<T: PartialEq>(found: Option<T>, next: T) -> Option<Option<T>> {
    found.as_ref().is_none_or(|found| *found == next).then_some(Some(next))
}

/// The sketch lines of the sides of `b` made from several ([`lines_under`]): what names kept without
/// the body's history (in the evaluation cache, in a saved design) need for [`named_by_line_at`].
pub(crate) fn all_lines_under(b: &ModelBody) -> Vec<LinesUnder> {
    let names = crate::naming::names(b);
    let mut all: Vec<LinesUnder> = Vec::new();
    for &face in names.merged_sides() {
        let Some((drawn, moved)) = lines_under(b, face) else { continue };
        match all.iter_mut().find(|(_, m, lines)| *m == moved && *lines == drawn) {
            Some((faces, ..)) => faces.push(face),
            None => all.push((vec![face], moved, drawn)),
        }
    }
    all
}

/// The name of side `name` of `b` after its line under `p`. `None` when its lines are not known
/// ([`lines_under`]).
fn line_at(b: &ModelBody, name: &str, p: Vec3) -> Option<String> {
    let FaceName { base: Base::Made { feature, role: Role::Side { profile: None, curve } }, suffixes } = FaceName::parse(name).ok()? else {
        return None;
    };
    // A piece of a side split since keeps the faces that tell it apart. One told apart by a number has no other name.
    if !suffixes.iter().all(|s| matches!(s, Suffix::Copy { .. } | Suffix::Piece(Qualifier { tie: None, .. }))) {
        return None;
    }
    let called = |curve: &str, suffixes: Vec<Suffix>| {
        FaceName { base: Base::Made { feature, role: Role::Side { profile: None, curve: curve.into() } }, suffixes }.to_string()
    };
    let whole = |curve: &str| called(curve, suffixes.iter().filter(|s| matches!(s, Suffix::Copy { .. })).cloned().collect());
    let names = crate::naming::names(b);
    let face = names.faces.iter().position(|n| n == name).filter(|f| names.verified(*f))?;
    // A side made one with another feature's or a copy's can be theirs under `p`, with nothing to tell.
    let synonyms = names.info.get(face).filter(|i| i.aliases.is_empty()).map(|i| &i.synonyms).filter(|s| !s.is_empty())?;
    let (drawn, moved) = lines_under(b, face)?;
    let at = drawn.plane.to_local(crate::apply_point(&crate::mat_inverse(&moved)?, p));
    // How far along the side `at` is past the line's ends: a side drafted or moved out of its plane since is off its lines.
    let own = drawn.lines.iter().find(|(id, _)| *id == curve).map(|(_, line)| *line);
    let apart = |[a, b]: [Vec2; 2]| own.map_or(0., |[c, d]| Seg2::Line { a: c, b: d }.distance_to((a + b) * 0.5));
    let of_side = drawn.lines.iter().filter(|(id, _)| *id == curve || synonyms.contains(&whole(id)));
    let lines: Vec<(f64, f64, &str)> = of_side.map(|(id, line)| (past_its_ends(*line, at), apart(*line), id.as_str())).collect();
    let near = lines.iter().map(|(off, ..)| *off).fold(f64::INFINITY, f64::min) + on_tolerance(b);
    let (_, _, line) = lines.into_iter().filter(|(off, ..)| *off <= near).min_by(|(_, a, _), (_, b, _)| a.total_cmp(b))?;
    if line == curve {
        return Some(name.into());
    }
    let now = called(line, suffixes.clone());
    synonyms.contains(&now).then_some(now)
}
