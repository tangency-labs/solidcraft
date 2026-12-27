//! A solid Loft one of whose sections is a loop of 3D sketch curves that is not flat (#32026):
//! which sections it goes through, and what it does not take yet. A loft whose loops are all flat
//! never comes here ([`super::loft_loop_3d`] builds it, in the loops' own planes).

use cad_values::{Loop2, Vec3};
use solidcraft_kernel as kernel;

use super::{
    ModelState, SolvedSketch, Traced, curves_in, loft_loop_3d, path_in_frame, path_points_picked, require_sketch, select_profiles,
    sketch_in_feature_frame,
};
use crate::lineage::{SectionCurves, SectionRoles};
use crate::{DocError, Document, Feature, LoftSection, ProfileSel, Result};

/// Whether any of a loft's `sections` is a 3D sketch loop that is not flat: no planar 3D loop of
/// its sketch is bounded by its curves.
pub(super) fn any_bent(doc: &Document, st: &ModelState, sections: &[LoftSection]) -> Result<bool> {
    for sec in sections.iter().filter(|s| !s.loop_3d.is_empty()) {
        if bent(require_sketch(doc, st, sec.sketch.0, "sketch")?, sec) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn bent(ss: &SolvedSketch, sec: &LoftSection) -> bool {
    !sec.loop_3d.is_empty() && !ss.profiles_3d.iter().any(|p| p.outline_ids() == sec.loop_3d)
}

/// Refuses a section that names both a profile and a 3D loop: one edited to a profile too
/// (`timeline.edit` sets one field) says which it is not.
pub(super) fn one_kind(sec: &LoftSection) -> Result<()> {
    if sec.loop_3d.is_empty() || matches!(&sec.profiles, ProfileSel::Indices { indices } if indices.is_empty()) {
        return Ok(());
    }
    Err(DocError::Invalid("a loft section takes a profile or a 3D loop, not both: set its `profiles` to [] or its `loop_3d` to []".into()))
}

/// Refuses a loop through a linked curve known only as its points (projected onto a face, an iso
/// curve): it would be the chords between them, not its curve, unless they lie on one line.
pub(super) fn exact_curves<'a>(ss: &SolvedSketch, ids: impl IntoIterator<Item = &'a String>) -> Result<()> {
    for id in ids {
        let Some(w) = ss.sketch.wire_index(id).and_then(|wi| ss.sketch.wires.get(wi)) else { continue };
        let points_only = w.arc.is_none() && w.control.is_none() && w.fit.len() < 3 && w.exact.is_empty();
        if points_only && !cad_geom::space_section::points_on_one_line(&w.pts) {
            return Err(DocError::Invalid(format!(
                "not supported yet: a loft section through `{id}` of {}, a curve known only as points (its exact curve is not kept)",
                ss.name
            )));
        }
    }
    Ok(())
}

/// What names a section's walls.
enum Named {
    /// Its sketch, in the loft's frame, and its outline there.
    Outline(Box<SolvedSketch>, Loop2),
    /// A flat 3D loop's curve for each segment.
    Segments(Vec<String>),
    /// A 3D loop's curves in its path's order: the kernel says which of them each segment is.
    Path(Vec<String>),
}

/// The solid lofted through `sections`, one of them at least a 3D sketch loop that is not flat,
/// each other a profile of its sketch or a flat 3D loop. The kernel makes the walls Surface Loft
/// makes through the same loops and closes both ends (`loft_space_solid`); the faces are named as
/// every solid loft's are: `start`, `end`, and each side by the curves it runs between. An end that
/// lies off its loop by more than curves may and still meet ([`kernel::PATH_JOIN`]) because it could not
/// be fitted closer is named in `warning`.
///
/// # Errors
/// A section that is not one closed loop, has a hole or, where it is not flat, closed curves inside
/// it; a loop that has lost a curve or no longer closes; whatever the kernel refuses.
pub(super) fn through_loops(
    doc: &Document,
    st: &ModelState,
    f: &Feature,
    sections: &[LoftSection],
    homogeneous_spacing: bool,
    warning: &mut Option<String>,
) -> Result<Traced> {
    let mut given: Vec<kernel::SpaceLoftSection> = Vec::with_capacity(sections.len());
    let mut joins: Vec<Vec<bool>> = Vec::with_capacity(sections.len());
    let mut named: Vec<Named> = Vec::with_capacity(sections.len());
    for (i, sec) in sections.iter().enumerate() {
        one_kind(sec)?;
        let raw = require_sketch(doc, st, sec.sketch.0, "sketch")?;
        let holed = || {
            DocError::Invalid(format!(
                "not supported yet: loft section {} has a hole, and another section is a 3D loop that is not flat: pick a profile without a hole, or make every loop flat",
                i + 1
            ))
        };
        if sec.loop_3d.is_empty() {
            let ss = sketch_in_feature_frame(doc, raw, f.component)?;
            let regions = solidcraft_sketch::merge_regions(&select_profiles(&ss, &sec.profiles)?);
            let [region] = regions.as_slice() else { return Err(DocError::Invalid("each loft section must be one profile".into())) };
            if !region.holes.is_empty() {
                return Err(holed());
            }
            let outline = region.outer.clone();
            joins.push(super::surface::section_joins(&ss, &outline.segs));
            given.push(kernel::SpaceLoftSection::Planar { plane: ss.plane, segs: outline.segs.clone() });
            named.push(Named::Outline(Box::new(ss), outline));
        } else if bent(raw, sec) {
            let ss = path_in_frame(doc, raw, f.component)?;
            let (path, ids) = loop_path(&ss, sec)?;
            // A flat loop has its holes, so an edit that bends its outline would lose them. The
            // section keeps only the outline's curves, so any loop within it may have been one.
            let holes = holes_within(&ss, &path, sec, sections)?;
            if !holes.is_empty() {
                return Err(DocError::Invalid(format!(
                    "not supported yet: loft section {} is a loop of `{}` that is not flat with closed curves inside it ({}), over, under or level with it, which would be its hole: make the loop flat, with them in its plane, or move those curves to a sketch of their own and cut the hole with a loft through them",
                    i + 1,
                    ss.name,
                    holes.join(", ")
                )));
            }
            given.push(kernel::SpaceLoftSection::Space(path));
            joins.push(Vec::new());
            named.push(Named::Path(ids));
        } else {
            let (plane, region, runs, ids) = loft_loop_3d(&*path_in_frame(doc, raw, f.component)?, sec)?;
            if !region.holes.is_empty() {
                return Err(holed());
            }
            given.push(kernel::SpaceLoftSection::Planar { plane, segs: region.outer.segs });
            joins.push(runs);
            named.push(Named::Segments(ids));
        }
    }
    let (body, numbers, loose) = kernel::loft_space_solid(&given, &joins, homogeneous_spacing)?;
    for (k, off) in loose.into_iter().filter(|(_, off)| *off > kernel::PATH_JOIN) {
        super::append_warning(
            warning,
            format!(
                "the loft's end over section {} lies about {off:.4} mm off its loop, which turns too sharply for one smooth face to follow it closer: make the loop flatter, or flat, for a closer end",
                k + 1
            ),
        );
    }
    let lost = || DocError::Invalid("the loft's walls name a curve its sections do not have".into());
    let mut roles = Vec::with_capacity(named.len());
    for (k, n) in named.iter().enumerate() {
        roles.push(match n {
            Named::Outline(ss, outline) => (SectionCurves::Sketch(ss), vec![outline]),
            Named::Segments(ids) => (SectionCurves::Ids(ids.clone()), Vec::new()),
            Named::Path(ids) => {
                let of = numbers.get(k).ok_or_else(lost)?;
                let ids = of.iter().map(|p| ids.get(*p).cloned()).collect::<Option<Vec<_>>>().ok_or_else(lost)?;
                (SectionCurves::Ids(ids), Vec::new())
            }
        });
    }
    Ok(SectionRoles { sections: roles }.tool(body))
}

/// How far (mm) a curve may lie from the chords it is looked at by for loops inside another: well
/// within [`kernel::PATH_JOIN`], by which one may be off the outline and still count as on it.
const CHORD: f64 = 0.25 * kernel::PATH_JOIN;

/// Points along `spans`, end to end, and how far their chords lie off them: within [`CHORD`], but for a
/// span so large that the most points it is given are too few.
fn points_along(spans: &[kernel::PathSeg]) -> (Vec<Vec3>, f64) {
    let mut points: Vec<Vec3> = spans.first().map(kernel::PathSeg::start).into_iter().collect();
    let mut off = 0.0_f64;
    for span in spans {
        let (after, gap) = span.points_within(CHORD);
        points.extend(after);
        off = off.max(gap);
    }
    (points, off)
}

/// The curves of `ss` that close round something inside `outline`, the path of the loft section `sec`
/// whose loop is not flat: a flat loop has them as its holes. However far over or under it they
/// are: nothing saved says that a loop had holes, and an edit can move it off them as it bends it.
/// The curves of the loft's own `sections` are none of them: the loops', and the profiles' it takes
/// from the same sketch.
///
/// # Errors
/// A profile the sketch no longer has; an outline that does not evaluate; the work stopped.
fn holes_within(ss: &SolvedSketch, outline: &kernel::PointPath, sec: &LoftSection, sections: &[LoftSection]) -> Result<Vec<String>> {
    let mut used = std::collections::BTreeSet::new();
    for s in sections.iter().filter(|s| s.sketch == sec.sketch) {
        if s.loop_3d.is_empty() {
            for i in crate::profile_selection_indices_lenient(ss, &s.profiles)?.0 {
                used.extend(ss.profiles.get(i).map(solidcraft_sketch::Profile::curve_ids).unwrap_or_default());
            }
        } else {
            used.extend(s.loop_3d.iter().cloned());
        }
    }
    let wires = ss.sketch.wires.iter().filter(|w| w.pts.len() >= 2 && !used.contains(&w.id));
    let drawn = wires.filter_map(|w| Some((w.id.as_str(), super::wire_piece(w).ok()?)));
    let planar = ss.sketch.curves.iter().enumerate().filter(|(_, c)| !(c.construction || c.centerline || c.infinite || used.contains(&c.id)));
    let planar = planar.map(|(k, c)| {
        // A free curve's own pieces: its polyline is as coarse as it is drawn.
        let segs = ss.sketch.exact_segs(k).unwrap_or_else(|| ss.sketch.segs(k));
        let spans = segs.iter().map(|s| kernel::PathSeg::of_sketch(&ss.plane, s)).collect();
        (c.id.as_str(), kernel::PointPiece::Spans(spans))
    });
    let points = |piece: &kernel::PointPiece| match kernel::piece_spans(piece) {
        Ok(Some(spans)) => points_along(&spans),
        _ => (kernel::piece_points(piece), 0.0),
    };
    let (outline, mut off) = points_along(&kernel::path_segs(outline)?);
    let (mut ids, mut curves): (Vec<&str>, Vec<Vec<Vec3>>) = (Vec::new(), Vec::new());
    for (id, piece) in drawn.chain(planar) {
        let (points, gap) = points(&piece);
        off = off.max(gap);
        ids.push(id);
        curves.push(points);
    }
    let cancelled = || kernel::stop_token().is_some_and(|t| t.is_cancelled()) || kernel::watch::cancelled() || crate::progress::cancelled();
    // Chords farther off than CHORD are looked at as much more coarsely.
    let near = kernel::PATH_JOIN * f64::max(1.0, off / CHORD);
    let inside = cad_geom::space_section::loops_inside(&outline, &curves, kernel::PATH_JOIN, near, &cancelled)
        .map_err(|_| kernel::KernelError::Stopped("loft: cancelled".into()))?;
    Ok(inside.iter().filter_map(|k| ids.get(*k)).map(|id| format!("`{id}`")).collect())
}

/// The closed path along the curves `sec.loop_3d` of the 3D sketch `ss` (already in the loft's
/// frame), and the curve each of its pieces is.
fn loop_path(ss: &SolvedSketch, sec: &LoftSection) -> Result<(kernel::PointPath, Vec<String>)> {
    let ids = &sec.loop_3d;
    let broken = |what: &str| {
        DocError::Invalid(format!(
            "{} has no closed 3D loop through the curves {} any more ({what}): pick the section's loop again with `profiles_3d` or `curves`",
            ss.name,
            ids.join(", ")
        ))
    };
    if let Some(gone) = ids.iter().find(|id| ss.sketch.wire_index(id).is_none() && ss.sketch.curve_index(id).is_none()) {
        return Err(broken(&format!("`{gone}` is not there")));
    }
    exact_curves(ss, ids)?;
    let nowhere = Vec3::new(f64::NAN, f64::NAN, f64::NAN);
    let (path, order) = path_points_picked(&curves_in(ss, ids), nowhere)
        .map_err(|e| match e {
            DocError::Invalid(why) => broken(&why),
            e => e,
        })?
        .ok_or_else(|| broken("it has no curves"))?;
    if !kernel::space_loft_section_closed(&kernel::SpaceLoftSection::Space(path.clone())) {
        return Err(broken("its two ends do not meet"));
    }
    let named = order.iter().map(|(k, _)| ids.get(*k).cloned()).collect::<Option<Vec<_>>>();
    Ok((path, named.ok_or_else(|| broken("it lost a curve"))?))
}

/// The closed 3D loop the curves `ids` of the solved sketch `ss` make, as a solid loft's section
/// keeps it (`LoftSection::loop_3d`): the ids, each once, sorted. At least one of them is a 3D
/// curve; a loop of curves all drawn in the sketch's plane is a profile.
///
/// # Errors
/// An id the sketch does not have, a loop that is all in the sketch's plane, and curves that do
/// not run end to end once round.
pub fn space_loop(ss: &SolvedSketch, ids: &[String]) -> Result<Vec<String>> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let s = &ss.sketch;
    if let Some(gone) = ids.iter().find(|id| s.wire_index(id).is_none() && s.curve_index(id).is_none()) {
        return Err(DocError::Invalid(format!("no curve `{gone}` in {}", ss.name)));
    }
    if !ids.iter().any(|id| s.wire_index(id).is_some()) {
        return Err(DocError::Invalid(format!("the curves picked are all in the plane of {}: pick the profile they bound with `profiles`", ss.name)));
    }
    if !closes(ss, &ids)? {
        return Err(DocError::Invalid(format!("the curves {} of {} do not make one closed loop, end to end", ids.join(", "), ss.name)));
    }
    Ok(ids)
}

/// The 3D loop a loft section on `ss` takes when it names nothing: every curve of the sketch that
/// is not construction, where they make one closed loop and one of them at least is a 3D curve.
/// `None` where they do not.
pub fn lone_space_loop(ss: &SolvedSketch) -> Option<Vec<String>> {
    let s = &ss.sketch;
    let wires = s.wires.iter().filter(|w| w.space == solidcraft_sketch::WireSpace::Component && w.pts.len() >= 2);
    let mut ids: Vec<String> = wires.map(|w| w.id.clone()).collect();
    if ids.is_empty() {
        return None;
    }
    ids.extend(s.curves.iter().filter(|c| !(c.construction || c.centerline || c.infinite)).map(|c| c.id.clone()));
    ids.sort_unstable();
    closes(ss, &ids).is_ok_and(|closed| closed).then_some(ids)
}

/// Whether the curves `ids` of `ss` run end to end once round.
fn closes(ss: &SolvedSketch, ids: &[String]) -> Result<bool> {
    let nowhere = Vec3::new(f64::NAN, f64::NAN, f64::NAN);
    let path = path_points_picked(&curves_in(ss, ids), nowhere)?;
    Ok(path.is_some_and(|(path, _)| kernel::space_loft_section_closed(&kernel::SpaceLoftSection::Space(path))))
}
