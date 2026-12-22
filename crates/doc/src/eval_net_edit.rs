//! Evaluation of the control-net features: Rebuild Surface (`FeatureKind::SurfaceRebuild`), Insert
//! Knot (`FeatureKind::SurfaceInsertKnot`) and Remove Knots (`FeatureKind::SurfaceRemoveKnots`),
//! each one `kernel::nets::edit_nets`, whose body keeps its name, its faces, edges and their names
//! (only the surfaces of the picked faces, and the trims of the faces beside them, are made
//! again); and Surface from Net (`FeatureKind::SurfaceFromNet`, `kernel::nets::sheet_from_net`), a
//! new sheet of one face on a given net.

use super::*;
use crate::{KnotDirection, NetContinuity, NetCounts, NetData, NetKnot};
use kernel::nets::{
    Continuity, EditLimits, FaceEdit, FaceEdited, KnotTimes, NetDirection, NetEdit, NetEditRefused, NetEdited, NetInput, NetSheetRefused,
};

/// The largest tolerance a rebuild takes, in mm: a refit that may move a face farther is not a
/// rebuild of it.
pub(crate) const MAX_REBUILD_TOLERANCE_MM: f64 = 100.0;

/// The highest degree a rebuild asks for along u or v.
pub(crate) const MAX_REBUILD_DEGREE: u32 = 16;

/// The most control points along u or v a rebuild asks for (spans plus degree).
pub(crate) const MAX_REBUILD_POINTS: u32 = 4096;

/// Why `degree` and `spans` cannot make a net, or `None` when they can: each degree 1 to
/// [`MAX_REBUILD_DEGREE`], each span count at least 1, and spans plus degree at most
/// [`MAX_REBUILD_POINTS`] each way.
pub(crate) fn net_counts_problem(degree: NetCounts, spans: NetCounts) -> Option<&'static str> {
    let ok_degree = |d: u32| (1..=MAX_REBUILD_DEGREE).contains(&d);
    if !ok_degree(degree.u) || !ok_degree(degree.v) {
        return Some("each degree must be 1 to 16");
    }
    if spans.u < 1 || spans.v < 1 {
        return Some("each span count must be at least 1");
    }
    let fits = |s: u32, d: u32| s.checked_add(d).is_some_and(|n| n <= MAX_REBUILD_POINTS);
    if !fits(spans.u, degree.u) || !fits(spans.v, degree.v) {
        return Some("spans plus degree must be at most 4096 each way");
    }
    None
}

/// The kernel's continuity for the design's.
pub(crate) fn kernel_continuity(c: NetContinuity) -> Continuity {
    match c {
        NetContinuity::Keep => Continuity::Keep,
        NetContinuity::G0 => Continuity::G0,
    }
}

/// The edits a rebuild asks of the kernel: one per face, each to `degree` and `spans`.
pub(crate) fn rebuild_edits(faces: &[usize], degree: NetCounts, spans: NetCounts) -> Vec<FaceEdit> {
    faces
        .iter()
        .map(|&face| FaceEdit {
            face,
            edit: NetEdit::Rebuild { degree: [degree.u as usize, degree.v as usize], spans: [spans.u as usize, spans.v as usize] },
        })
        .collect()
}

/// The kernel's refusal of a rebuild as the design's error: work that was stopped (cancelled, out
/// of fuel) is the kernel's stopped work, [`DocError::Kernel`], passed on as other features pass
/// it on, never as an answer; a refusal is [`DocError::Invalid`], with its code.
pub(crate) fn refused(why: NetEditRefused) -> DocError {
    match why {
        NetEditRefused::Stopped(words) => DocError::Kernel(kernel::KernelError::Stopped(format!("Rebuild Surface: {words}"))),
        why => DocError::Invalid(format!("Rebuild Surface: {why} ({})", why.code())),
    }
}

/// `SurfaceRebuild`: the faces of `body` at the feature's picks rebuilt in place.
pub(super) fn eval(vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let FeatureKind::SurfaceRebuild { body, faces, degree, spans, tolerance, continuity } = &f.kind else {
        return Err(DocError::Invalid("Rebuild Surface: not a rebuild".into()));
    };
    let tol = val(vals, tolerance, Kind::Length)?;
    if !(tol.is_finite() && tol > 0.0 && tol <= MAX_REBUILD_TOLERANCE_MM) {
        return Err(DocError::Invalid(format!("Rebuild Surface: the tolerance must be greater than 0 and at most 100 mm, not {tol}")));
    }
    if let Some(why) = net_counts_problem(*degree, *spans) {
        return Err(DocError::Invalid(format!("Rebuild Surface: {why}")));
    }
    let i = st.bodies.iter().position(|b| &b.name == body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
    let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
    // The faces at the picks (each moved onto its named face before the feature is evaluated),
    // each once, in the order they were picked: a pick names one face exactly, never by the
    // display mesh's order.
    let mut picked: Vec<usize> = Vec::new();
    for p in faces {
        let fi = crate::appearance::one_face_at(&mb, p.0)
            .map_err(|held| DocError::Invalid(format!("Rebuild Surface: {}", crate::appearance::one_face_problem(body, p.0, &held))))?;
        if !picked.contains(&fi) {
            picked.push(fi);
        }
    }
    if picked.is_empty() {
        return Err(DocError::Invalid("Rebuild Surface: pick the faces to rebuild".into()));
    }
    let edits = rebuild_edits(&picked, *degree, *spans);
    let limits = EditLimits { tolerance: tol, continuity: kernel_continuity(*continuity) };
    let (rebuilt, report) = kernel::nets::edit_nets(&mb.body, &edits, &limits).map_err(refused)?;
    let points = |n: [usize; 2]| n[0].saturating_mul(n[1]);
    let larger = report.faces.iter().filter(|e| points(e.after.count) > points(e.before.count)).count();
    if larger > 0 {
        let note = format!("the rebuilt net is larger than its input on {larger} of {} face(s)", report.faces.len());
        // after any note the picks left (a face found by its geometry), as other features join theirs
        *warning = Some(match warning.take() {
            Some(prior) => format!("{prior}; {note}"),
            None => note,
        });
    }
    // The kernel's history maps every face and edge to the one it was, so the body keeps its
    // names.
    let remade = mb.remade(mb.traced().then(rebuilt));
    if let Some(slot) = st.bodies.get_mut(i) {
        *slot = remade;
    }
    st.net_edits.insert(f.id, report);
    Ok(())
}

/// The kernel's knot for the design's.
fn knot(direction: KnotDirection, value: f64, times: u32) -> KnotTimes {
    let along = match direction {
        KnotDirection::U => NetDirection::U,
        KnotDirection::V => NetDirection::V,
    };
    KnotTimes { along, value, times: times as usize }
}

/// A knot edit's refusal as the design's error, named by `what` (`Insert Knot`, `Remove Knots`):
/// as [`refused`], with a bound past the tolerance said in millimetres beside the tolerance, and a
/// rational face sent to Rebuild Surface, which takes it.
fn knots_refused(what: &str, tol: f64) -> impl Fn(NetEditRefused) -> DocError + '_ {
    move |why| match why {
        NetEditRefused::Stopped(words) => DocError::Kernel(kernel::KernelError::Stopped(format!("{what}: {words}"))),
        NetEditRefused::PastTolerance { face, bound } => DocError::Invalid(format!(
            "{what}: the kernel can only certify face {face} within {bound:.3e} mm of where it was, past the tolerance of {tol} mm (past_tolerance)"
        )),
        NetEditRefused::Rational { face } => DocError::Invalid(format!(
            "{what}: face {face} is on a rational surface, which a knot edit does not take; Rebuild Surface refits it to a non-rational net first (rational)"
        )),
        why => DocError::Invalid(format!("{what}: {why} ({})", why.code())),
    }
}

/// `SurfaceInsertKnot` and `SurfaceRemoveKnots`: the face of `body` at the feature's pick with
/// its knots inserted or removed in place. An insertion moves the face by rounding only, so it is
/// held to the body's own tolerance; a removal to the feature's. A removal of every removable knot
/// that finds none leaves the body as it is, with a warning: an edit upstream can take away the
/// knots it took, and what it asks for (no knot left to remove) then already holds.
pub(super) fn eval_knots(vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let (what, body, face, edit, tolerance, continuity) = match &f.kind {
        FeatureKind::SurfaceInsertKnot { body, face, direction, value, times } => {
            ("Insert Knot", body, face, NetEdit::InsertKnots { knots: vec![knot(*direction, *value, *times)] }, None, NetContinuity::Keep)
        }
        FeatureKind::SurfaceRemoveKnots { body, face, knots, tolerance, continuity } => {
            let knots: Option<Vec<KnotTimes>> =
                (!knots.is_empty()).then(|| knots.iter().map(|k: &NetKnot| knot(k.direction, k.value, k.times)).collect());
            ("Remove Knots", body, face, NetEdit::RemoveKnots { knots }, Some(tolerance), *continuity)
        }
        _ => return Err(DocError::Invalid("not a knot edit".into())),
    };
    let i = st.bodies.iter().position(|b| &b.name == body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
    let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
    let tol = match tolerance {
        Some(t) => {
            let tol = val(vals, t, Kind::Length)?;
            if !(tol.is_finite() && tol > 0.0 && tol <= MAX_REBUILD_TOLERANCE_MM) {
                return Err(DocError::Invalid(format!("{what}: the tolerance must be greater than 0 and at most 100 mm, not {tol}")));
            }
            tol
        }
        None => mb.body.tolerance(),
    };
    let fi = crate::appearance::one_face_at(&mb, face.0)
        .map_err(|held| DocError::Invalid(format!("{what}: {}", crate::appearance::one_face_problem(body, face.0, &held))))?;
    let limits = EditLimits { tolerance: tol, continuity: kernel_continuity(continuity) };
    let (edited, report) = match kernel::nets::edit_nets(&mb.body, &[FaceEdit { face: fi, edit }], &limits) {
        Ok(made) => made,
        Err(NetEditRefused::NoneRemovable { face, net }) => {
            let note = format!("no knot of the face can be removed within {tol} mm, so it is left as it is");
            // after any note the pick left (a face found by its geometry), as other features join theirs
            *warning = Some(match warning.take() {
                Some(prior) => format!("{prior}; {note}"),
                None => note,
            });
            let unmoved = FaceEdited { face, before: net, after: net, bound: 0.0 };
            st.net_edits.insert(f.id, NetEdited { faces: vec![unmoved], edges: Vec::new() });
            return Ok(());
        }
        Err(why) => return Err(knots_refused(what, tol)(why)),
    };
    // The kernel's history maps every face and edge to the one it was, so the body keeps its
    // names.
    let remade = mb.remade(mb.traced().then(edited));
    if let Some(slot) = st.bodies.get_mut(i) {
        *slot = remade;
    }
    st.net_edits.insert(f.id, report);
    Ok(())
}

/// A saved net as the kernel takes it: the points' coordinates and everything else as saved.
pub(crate) fn net_input(net: &NetData) -> NetInput {
    NetInput {
        degree: [net.degree.u as usize, net.degree.v as usize],
        knots: net.knots.as_ref().map(|k| [k.u.clone(), k.v.clone()]),
        points: net.control_points.iter().map(|row| row.iter().map(|p| [p.x, p.y, p.z]).collect()).collect(),
        weights: net.weights.clone(),
    }
}

/// A refused sheet as the feature's error: the design's invalid input, with the kernel's stable
/// code, or the kernel's stopped work passed on as a stop (as [`refused`] passes on a rebuild's),
/// so a cancelled job is not read as a net the kernel refused.
pub(crate) fn sheet_refused(why: NetSheetRefused) -> DocError {
    match why {
        NetSheetRefused::Stopped(words) => DocError::Kernel(kernel::KernelError::Stopped(format!("Surface from Net: {words}"))),
        why => DocError::Invalid(format!("Surface from Net: {why} ({})", why.code())),
    }
}

/// `SurfaceFromNet`: a new sheet body of one face on the saved net's surface, its face named by
/// its place (`face:0`) so its name holds when the net is edited. A refusal is the feature's
/// error, with the kernel's stable code.
pub(super) fn eval_from_net(f: &Feature, st: &mut ModelState) -> Result<()> {
    let FeatureKind::SurfaceFromNet { net } = &f.kind else {
        return Err(DocError::Invalid("Surface from Net: not a net".into()));
    };
    // A saved net past the kernel's sizes is refused before it is copied for the kernel (a
    // design file is input like any other); the kernel checks the same sizes again.
    let total = net.control_points.iter().fold(0usize, |n, row| n.saturating_add(row.len()));
    let longest = net.control_points.iter().map(Vec::len).max().unwrap_or(0);
    if total > kernel::nets::MAX_NET_POINTS
        || net.control_points.len() > kernel::nets::MAX_NET_LINE_POINTS
        || longest > kernel::nets::MAX_NET_LINE_POINTS
    {
        return Err(DocError::Invalid(format!(
            "Surface from Net: a net of {total} control points, more than {} in all or {} along u or v (too_many_points)",
            kernel::nets::MAX_NET_POINTS,
            kernel::nets::MAX_NET_LINE_POINTS
        )));
    }
    let (body, sheet) = kernel::nets::sheet_from_net(&net_input(net)).map_err(sheet_refused)?;
    let traced = crate::lineage::Traced::made(body, Some(vec![vec!["face:0".to_owned()]]));
    let name = new_name(st, f, 0);
    st.bodies.push(ModelBody::traced_new(name, traced, f.id));
    st.net_sheets.insert(f.id, sheet);
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{DocError, FeatureKind};
    use solidcraft_kernel::KernelError;
    use solidcraft_kernel::nets::{NetEditRefused, NetSheetRefused};

    /// solidcraft#32569's review: a stopped rebuild is passed on as the kernel's stopped work, as
    /// midsurface passes it on; a refusal stays the design's invalid input, with its code.
    #[test]
    fn a_stopped_rebuild_is_the_kernel_s_stop() {
        assert_eq!(
            super::refused(NetEditRefused::Stopped("cancelled".into())),
            DocError::Kernel(KernelError::Stopped("Rebuild Surface: cancelled".into()))
        );
        let refusal = super::refused(NetEditRefused::Argument("no face"));
        assert!(matches!(&refusal, DocError::Invalid(w) if w.contains("(argument)")), "{refusal:?}");
    }

    /// solidcraft#32946's review: a stopped sheet is passed on as the kernel's stopped work, as a
    /// stopped rebuild is; a refusal or a failure stays the design's invalid input, with its code.
    #[test]
    fn a_stopped_sheet_is_the_kernel_s_stop() {
        assert_eq!(
            super::sheet_refused(NetSheetRefused::Stopped("cancelled".into())),
            DocError::Kernel(KernelError::Stopped("Surface from Net: cancelled".into()))
        );
        let refusal = super::sheet_refused(NetSheetRefused::Degenerate("flat".into()));
        assert!(matches!(&refusal, DocError::Invalid(w) if w.contains("(degenerate)")), "{refusal:?}");
        let failure = super::sheet_refused(NetSheetRefused::Failed("why".into()));
        assert!(matches!(&failure, DocError::Invalid(w) if w.contains("(failed)")), "{failure:?}");
    }

    /// solidcraft#32569's review: a rebuild's picks are named, and moved back on replay, on its
    /// own body only, so a face of another body touching the pick never takes its name.
    #[test]
    fn a_rebuild_s_picks_are_scoped_to_its_body() {
        let kind: FeatureKind = serde_json::from_value(serde_json::json!({"type": "surface_rebuild", "body": "Panel", "faces": [[1.0, 2.0, 3.0]], "degree": {"u": 3, "v": 3}, "spans": {"u": 4, "v": 4}, "tolerance": "0.01"}))
            .expect("a rebuild");
        assert_eq!(kind.face_body(), Some("Panel"));
    }
}
