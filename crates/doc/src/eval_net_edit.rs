//! Evaluation of the control-net features: Rebuild Surface (`FeatureKind::SurfaceRebuild`,
//! `kernel::nets::edit_nets`), whose body keeps its name, its faces, edges and their names (only
//! the surfaces of the picked faces, and the trims of the faces beside them, are made again); and
//! Surface from Net (`FeatureKind::SurfaceFromNet`, `kernel::nets::sheet_from_net`), a new sheet
//! of one face on a given net.

use super::*;
use crate::{BodyName, FacePick, NetContinuity, NetCounts, NetData};
use kernel::nets::{Continuity, ConvertRefused, EditLimits, FaceEdit, NetEdit, NetEditRefused, NetInput, NetSheetRefused};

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

/// The body named `body` (its index in the state and a copy of it) and the faces at `faces` on
/// it, each once, in the order they were picked (each pick moved onto its named face before the
/// feature is evaluated): a pick names one face exactly, never by the display mesh's order.
/// `label` and `verb` name the feature in its refusals.
fn picked_faces(st: &ModelState, body: &BodyName, faces: &[FacePick], label: &str, verb: &str) -> Result<(usize, ModelBody, Vec<usize>)> {
    let i = st.bodies.iter().position(|b| &b.name == body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
    let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
    let mut picked: Vec<usize> = Vec::new();
    for p in faces {
        let fi = crate::appearance::one_face_at(&mb, p.0)
            .map_err(|held| DocError::Invalid(format!("{label}: {}", crate::appearance::one_face_problem(body, p.0, &held))))?;
        if !picked.contains(&fi) {
            picked.push(fi);
        }
    }
    if picked.is_empty() {
        return Err(DocError::Invalid(format!("{label}: pick the faces to {verb}")));
    }
    Ok((i, mb, picked))
}

/// The kernel's refusal of a conversion as the design's error, as [`refused`] gives a rebuild's.
pub(crate) fn convert_refused(why: ConvertRefused) -> DocError {
    match why {
        ConvertRefused::Stopped(words) => DocError::Kernel(kernel::KernelError::Stopped(format!("Convert to NURBS: {words}"))),
        why => DocError::Invalid(format!("Convert to NURBS: {why} ({})", why.code())),
    }
}

/// `SurfaceConvertToNurbs`: the faces of `body` at the feature's picks put on their exact NURBS
/// forms in place. The body keeps its name, faces, edges and their names (the kernel's history
/// is the identity). A picked face already on a B-spline surface is left as it is, and said so in
/// the feature's warning.
pub(super) fn convert(f: &Feature, st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let FeatureKind::SurfaceConvertToNurbs { body, faces } = &f.kind else {
        return Err(DocError::Invalid("Convert to NURBS: not a conversion".into()));
    };
    let (i, mb, picked) = picked_faces(st, body, faces, "Convert to NURBS", "convert")?;
    let (converted, report) = kernel::nets::convert_to_nurbs(&mb.body, &picked).map_err(convert_refused)?;
    let already = report.iter().filter(|r| r.already()).count();
    if already > 0 {
        let note = format!("{already} of {} picked face(s) already on a B-spline surface, left as they are", report.len());
        // after any note the picks left (a face found by its geometry), as other features join theirs
        *warning = Some(match warning.take() {
            Some(prior) => format!("{prior}; {note}"),
            None => note,
        });
    }
    let mut remade = mb.remade(mb.traced().then(converted));
    // An exact conversion moves no point of the body, so a certified round-tube member stays one:
    // its member data is kept, its certificate bound to the converted body (a later cope takes
    // it), never the old body's shape carried over.
    if let Ok(data) = mb.round_member() {
        remade.certify_round_member(data.clone());
    }
    if let Some(slot) = st.bodies.get_mut(i) {
        *slot = remade;
    }
    Ok(())
}

/// `SurfaceRebuild`: the faces of `body` at the feature's picks rebuilt in place.
pub(super) fn eval(vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let FeatureKind::SurfaceRebuild { body, faces, degree, spans, tolerance, continuity, keeps_directions } = &f.kind else {
        return Err(DocError::Invalid("Rebuild Surface: not a rebuild".into()));
    };
    let tol = val(vals, tolerance, Kind::Length)?;
    if !(tol.is_finite() && tol > 0.0 && tol <= MAX_REBUILD_TOLERANCE_MM) {
        return Err(DocError::Invalid(format!("Rebuild Surface: the tolerance must be greater than 0 and at most 100 mm, not {tol}")));
    }
    if let Some(why) = net_counts_problem(*degree, *spans) {
        return Err(DocError::Invalid(format!("Rebuild Surface: {why}")));
    }
    let (i, mb, picked) = picked_faces(st, body, faces, "Rebuild Surface", "rebuild")?;
    let edits = rebuild_edits(&picked, *degree, *spans);
    let limits = EditLimits { tolerance: tol, continuity: kernel_continuity(*continuity), keep_directions: *keeps_directions };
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

/// Recompile and check the current fit even on file load. The report is in the
/// original coordinates before placing the sheet and building its topology.
fn law_net(spec: &crate::LawPatchSpec, frame: &crate::Mat) -> Result<(NetData, Option<crate::LawFitReport>)> {
    use cad_geom::law::runtime::{Error, FitError, Law, Parameter, Reason, ValidationError};
    use crate::LawPatchSpec;

    let (domain, parameters, source, tolerance) = match spec {
        LawPatchSpec::GraphV1 { u, v, height, parameters } => ([*u, *v], parameters, ["u", "v", height.as_str()], None),
        LawPatchSpec::XyzV1 { u, v, coordinates, tolerance_mm, parameters } => {
            ([*u, *v], parameters, coordinates.each_ref().map(String::as_str), Some(*tolerance_mm))
        }
    };
    if !crate::is_placement(frame) {
        return Err(DocError::Invalid("Law Patch requires a rigid placement".into()));
    }
    if parameters.len() > 16 {
        return Err(DocError::Invalid("Law Patch accepts at most 16 coefficients".into()));
    }
    let bindings: Vec<_> = parameters.iter().map(|p| Parameter { name: &p.name, value: p.value, bounds: p.bounds }).collect();
    let law = Law::parse(source, domain, &bindings).map_err(|e| {
        DocError::Invalid(match e {
            Error::Domain(i) => format!("Law Patch requires increasing finite {} limits", if i == 0 { "u" } else { "v" }),
            Error::Parameter(i) => format!("Check the name, value and bounds of Law Patch coefficient {}", i + 1),
            Error::Expression { component, offset, reason } => {
                let axis = match component { 0 => "x", 1 => "y", _ => "z" };
                format!("Law Patch {axis} at byte {offset} ({reason:?})")
            }
            _ => format!("Invalid Law Patch ({e:?})"),
        })
    })?;
    if tolerance.is_none() && !law.is_bicubic() {
        return Err(DocError::Invalid("Law Patch requires a polynomial of degree at most three in each of u and v".into()));
    }
    let chart = law.surface().map_err(|e| {
        if let ValidationError::Invalid(Error::Expression { component, offset, reason: Reason::SqrtDomain }, _) = &e {
            let axis = match component { 0 => "x", 1 => "y", _ => "z" };
            return DocError::Invalid(format!(
                "Law Patch {axis} at byte {offset}: sqrt needs a positive argument throughout the patch and all coefficient ranges. Its derivative is undefined at zero."
            ));
        }
        DocError::Invalid(format!("Law Patch failed its range check ({e:?})"))
    })?;
    let place = |[x, y, z]: [f64; 3]| crate::apply_point(frame, Vec3::new(x, y, z));
    let (control_points, knots, report) = if let Some(tolerance) = tolerance {
        let fit = chart.fit(tolerance).map_err(|e| DocError::Invalid(match e {
            FitError::Tolerance => "Law Patch requires a positive finite tolerance in mm".into(),
            FitError::Projection => "Law Patch could not verify a regular one-to-one surface. Try a smaller domain.".into(),
            FitError::Numeric => "Law Patch could not bound the fit on this domain".into(),
            FitError::Accuracy(bound) => format!("Law Patch could only bound a span to {bound} mm at 32 spans per axis"),
        }))?;
        let knots = crate::NetKnots { u: fit.face.u_knots, v: fit.face.v_knots };
        let points = fit.face.points.into_iter().map(|row| row.into_iter().map(place).collect()).collect();
        (points, Some(knots), Some(crate::LawFitReport { spans: fit.spans, position_bound_mm: fit.position_bound }))
    } else {
        let net = cad_geom::law::hermite(&chart, domain).map_err(|e| DocError::Invalid(format!("Law Patch construction failed ({e:?})")))?;
        (net.into_iter().map(|row| row.into_iter().map(place).collect()).collect(), None, None)
    };
    Ok((NetData { degree: NetCounts { u: 3, v: 3 }, knots, control_points, weights: None }, report))
}

/// `SurfaceFromNet`: a new sheet body of one face on the saved net's surface, its face named by
/// its place (`face:0`) so its name holds when the net is edited. A refusal is the feature's
/// error, with the kernel's stable code.
pub(super) fn eval_from_net(f: &Feature, st: &mut ModelState) -> Result<()> {
    let generated;
    let (net, fit) = match &f.kind {
        FeatureKind::SurfaceFromNet { net } => (net.as_ref(), None),
        FeatureKind::LawPatch { law, frame } => {
            generated = law_net(law, frame)?;
            (&generated.0, generated.1)
        }
        _ => return Err(DocError::Invalid("Surface from Net: not a net".into())),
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
    st.net_sheets.insert(f.id, (sheet, fit));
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

    /// A stopped conversion is passed on as the kernel's stopped work, as a rebuild's is; a refusal
    /// stays the design's invalid input, with its code.
    #[test]
    fn a_stopped_conversion_is_the_kernel_s_stop() {
        use solidcraft_kernel::nets::ConvertRefused;
        assert_eq!(
            super::convert_refused(ConvertRefused::Stopped("cancelled".into())),
            DocError::Kernel(KernelError::Stopped("Convert to NURBS: cancelled".into()))
        );
        let refusal = super::convert_refused(ConvertRefused::Definition { face: 3, kind: "blend" });
        let named = format!("{} is a blend", crate::face_numbers::face(3));
        assert!(matches!(&refusal, DocError::Invalid(w) if w.contains("(definition)") && w.contains(&named)), "{refusal:?}");
    }

    /// CodeRabbit on #34892: converting the end face of a certified round tube (a straight Frame
    /// Member, D 30 wall 3, 200 mm along x) keeps the member certified, with the same member data,
    /// bound to the converted body: the body changed (its shape is not the member's before), and
    /// a later cope still finds the member.
    #[test]
    fn a_converted_round_member_keeps_its_certificate() {
        use crate::{Document, Model, PlaneRef};
        use cad_values::Vec2;
        use serde_json::json;
        use solidcraft_sketch::Sketch;
        let mut doc = Document::new("convert stock");
        let mut sk = Sketch::new();
        let a = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let b = sk.add_point(Vec2::new(200.0, 0.0), None).unwrap();
        sk.add_line_pts(a, b, Some("l1")).unwrap();
        let path = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        let tube = json!({"type": "frame_member", "path_sketch": path, "profile": {"source": "library", "profile": {"kind": "round_tube", "diameter": "30", "wall": "3"}}});
        let member = doc.add_feature(serde_json::from_value(tube).unwrap(), None).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let before = model.state().bodies.iter().find(|b| b.feature == member).expect("the member's body").clone();
        let data = before.round_member().expect("a certified round member").clone();
        let start = data.start.clone().expect("a straight member's start");
        // the middle of the start face's annulus, between the bore and the outside
        let p = start.origin + start.x * (data.radius - data.wall / 2.0);
        let convert = json!({"type": "surface_convert_to_nurbs", "body": before.name, "faces": [[p.x, p.y, p.z]]});
        doc.add_feature(serde_json::from_value(convert).unwrap(), None).unwrap();
        model.evaluate(&doc);
        let after = model.state().body(&before.name).expect("the member after").clone();
        assert!(!after.body.same_shape(&before.body), "the end face was converted");
        let kept = after.round_member().expect("still a certified round member");
        assert_eq!(format!("{kept:?}"), format!("{data:?}"));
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
