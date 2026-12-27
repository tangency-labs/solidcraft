//! Evaluation of the control-net features: Rebuild Surface (`FeatureKind::SurfaceRebuild`), Insert
//! Knot (`FeatureKind::SurfaceInsertKnot`) and Remove Knots (`FeatureKind::SurfaceRemoveKnots`),
//! each one `kernel::nets::edit_nets`, whose body keeps its name, its faces, edges and their names
//! (only the surfaces of the picked faces, and the trims of the faces beside them, are made
//! again); and Surface from Net (`FeatureKind::SurfaceFromNet`, `kernel::nets::sheet_from_net`), a
//! new sheet of one face on a given net.

use super::*;
use crate::{BodyName, FacePick, KnotDirection, NetContinuity, NetCounts, NetData, NetDirections, NetKnot, NetKnots, NetMadeOn, OwnDirections};
use kernel::nets::{
    Continuity, ConvertRefused, EditLimits, FaceEdit, FaceEdited, FaceNet, KnotTimes, NetDirection, NetEdit, NetEditRefused, NetEdited, NetInput,
    NetSheetRefused,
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

impl NetMadeOn {
    /// What `net`, the net of face `face` of `mb` (a body of `st`, the model of `doc` so far), says
    /// of it, with the way its u and v run at the point `at` it is picked at, which may lie as far off
    /// the face as a pick may.
    pub fn of(doc: &Document, st: &ModelState, mb: &ModelBody, face: usize, at: Vec3, net: &FaceNet) -> NetMadeOn {
        let counts = |c: [usize; 2]| NetCounts { u: u32::try_from(c[0]).unwrap_or(u32::MAX), v: u32::try_from(c[1]).unwrap_or(u32::MAX) };
        let [u, v] = net.knots.clone();
        let runs = directions_at(mb, face, at);
        let own = runs.zip(crate::mat_inverse(&mb.support_frame())).map(|(runs, back)| OwnDirections {
            at: crate::apply_point(&back, at),
            u: crate::apply_vector(&back, runs.u),
            v: crate::apply_vector(&back, runs.v),
        });
        NetMadeOn {
            degree: counts(net.degree),
            count: counts(net.count),
            same_sense: net.same_sense,
            knots: NetKnots { u, v },
            runs,
            own,
            turned_over: turned_over(doc, st, mb, face),
        }
    }
}

/// How the surface of face `face` of `mb` moves with u and with v at its point nearest `at`; `None`
/// where that lies farther off than a pick may.
fn directions_at(mb: &ModelBody, face: usize, at: Vec3) -> Option<NetDirections> {
    let surface = kernel::probe::surface_eval(&mb.body.record().faces.get(face)?.surface)?;
    let reach = crate::appearance::pick_tolerance(mb);
    let [u, v] = kernel::probe::surface_project(&surface, [at.x, at.y, at.z], reach)?;
    let (_, u, v) = kernel::probe::surface_derivs(&surface, u, v)?;
    let along = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
    Some(NetDirections { u: along(u), v: along(v) })
}

/// Whether the Reverse Normals that ran before `st` turned face `face` of `mb` over: an odd number
/// of them. Read back along the timeline from what each feature did to the body, and through a copy
/// to the body it copies. `None` where a feature made the body with another one (a Stitch, a
/// Combine), whose faces may have been turned over before it, or where a Reverse Normal of picked
/// faces doesn't say whether this is one. Only features of the body's own history are read: the
/// answer is the same from a saved model.
fn turned_over(doc: &Document, st: &ModelState, mb: &ModelBody, face: usize) -> Option<bool> {
    let mut body = mb.name.clone();
    let mut turned = false;
    for f in doc.features.iter().rev() {
        if !st.feature_bodies.get(&f.id).is_some_and(|touched| touched.contains(&body)) {
            continue;
        }
        match &f.kind {
            FeatureKind::ReverseNormal { faces, .. } => {
                if faces.is_empty() || picks_face(&f.face_names, faces.len(), mb, face)? {
                    turned = !turned;
                }
            }
            // moved or scaled where it is, whatever names it
            FeatureKind::Move { copy: false, .. } | FeatureKind::Align { .. } | FeatureKind::Scale { .. } => {}
            kind => {
                let mut others = kind.input_bodies();
                others.retain(|b| *b != body);
                others.dedup();
                let sketches = kind.input_sketches();
                let of_features = kind.has_feature_body_inputs() || kind.referenced_features().iter().any(|id| !sketches.contains(id));
                let copies = matches!(kind, FeatureKind::Move { copy: true, .. } | FeatureKind::Mirror { combine: false, .. });
                match others.as_slice() {
                    _ if of_features => return None,
                    [] => {}
                    [source] if copies => body = source.clone(),
                    _ => return None,
                }
            }
        }
    }
    Some(turned)
}

/// Whether a feature whose `picks` faces are named `names` picked face `face` of `mb`, or the face
/// it is a copy of; `None` where the names don't say (one is missing, or is a piece of the same face).
fn picks_face(names: &[String], picks: usize, mb: &ModelBody, face: usize) -> Option<bool> {
    let all = crate::naming::face_names(mb);
    let name = all.get(face).filter(|n| !n.is_empty())?;
    let (source, _) = crate::history_names::instance_suffix(name);
    if names.iter().any(|n| n == name || n == source) {
        return Some(true);
    }
    let stem = crate::naming::strip_piece(source);
    let told = names.len() == picks && names.iter().all(|n| !n.is_empty() && crate::naming::strip_piece(n) != stem);
    told.then_some(false)
}

/// How a face's u and v lie now against the net an edit was made on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NetRuns {
    /// As they were.
    AsMade,
    /// The two swapped: the u of the net the edit was made on is the face's v now.
    Transposed,
}

/// How `now` runs against `made_on`, or `None` where that can't be told.
///
/// An edit upstream can hand a face on with its u and v swapped (solidcraft#36719: a loft's face
/// after another edit of its net, an Extend or a Trim), so what was read as u then is v now. Two
/// things say so, neither from the net, which a Rebuild can make read as the swapped one.
///
/// The directions at the pick, read as the body was before its Moves ([`NetMadeOn::own`]): there a
/// body that was only moved has the ones it had, to rounding, however it lies. A swap runs along the
/// same two lines, the one's and the other's ([`same_directions`]), and turns the normal u x v over
/// ([`same_way_round`]).
///
/// The sides: a face's side is its normal u x v, or the other one where its sense is reversed. A
/// swap turns u x v over and keeps the side, so it turns the sense; a Reverse Normal turns the side,
/// so it turns the sense too. So u and v were swapped just where one of the sense and the side
/// ([`NetMadeOn::turned_over`]) changed without the other. This holds wherever the body lies and whatever its shape.
///
/// Directions that read as they were are believed: a swap would have moved them. Those of a swap are
/// believed unless the sides say there was none, as when the sheet was drawn again turned over about
/// the line midway between u and v. Where they read as neither (the sheet was drawn again turned),
/// the sides decide, a swap only with the net of one.
///
/// A design saved before these two were kept is read as it was then ([`net_runs_unmoved`]).
pub(crate) fn net_runs(made_on: &NetMadeOn, now: &NetMadeOn) -> Option<NetRuns> {
    if made_on.own.is_none() && made_on.turned_over.is_none() {
        return net_runs_unmoved(made_on, now);
    }
    let own = |on: &NetMadeOn| on.own.map(|own| NetDirections { u: own.u, v: own.v });
    let directions = own(made_on).zip(own(now)).and_then(|(then, now)| directions_say(then, now));
    let changed = |then: Option<bool>, now: Option<bool>| then.zip(now).map(|(then, now)| then != now);
    let sides = changed(made_on.same_sense, now.same_sense)
        .zip(changed(made_on.turned_over, now.turned_over))
        .map(|(sense, side)| if sense == side { NetRuns::AsMade } else { NetRuns::Transposed });
    match (directions, sides) {
        (Some(NetRuns::AsMade), _) | (None, Some(NetRuns::AsMade)) => Some(NetRuns::AsMade),
        (Some(NetRuns::Transposed), Some(NetRuns::AsMade)) | (None, None) => None,
        (Some(NetRuns::Transposed), _) => Some(NetRuns::Transposed),
        (None, Some(NetRuns::Transposed)) => net_swapped(made_on, now).then_some(NetRuns::Transposed),
    }
}

/// What the directions `now` say against those of `then`: as they were, a swap's, or neither.
fn directions_say(then: NetDirections, now: NetDirections) -> Option<NetRuns> {
    if same_way_round(then, now) {
        same_directions(then, now).then_some(NetRuns::AsMade)
    } else {
        same_directions(then, NetDirections { u: now.v, v: now.u }).then_some(NetRuns::Transposed)
    }
}

/// Whether the knots `a` and `b` are the same, within rounding of each other on the larger span.
fn near(a: &[f64], b: &[f64]) -> bool {
    let span = |k: &[f64]| k.first().zip(k.last()).map_or(0.0, |(a, b)| b - a);
    let slack = 1e-9 * span(a).max(span(b));
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= slack)
}

/// Whether the net `now` is that of `then` with u and v swapped: its degrees, counts and knots.
fn net_swapped(then: &NetMadeOn, now: &NetMadeOn) -> bool {
    let swapped = |c: NetCounts| NetCounts { u: c.v, v: c.u };
    now.degree == swapped(then.degree) && now.count == swapped(then.count) && near(&then.knots.u, &now.knots.v) && near(&then.knots.v, &now.knots.u)
}

/// [`net_runs`] for a design that kept neither the Reverse Normals nor the directions from before the
/// body's Moves: from the net, the sense and the directions where the body lies. Swapped is all
/// three, the other way round. As it was is at most one of them changed, and u turning to v the
/// same way round where the directions were read: the other way round, the face was swapped and
/// reversed, or its body turned over, and nothing kept tells which.
fn net_runs_unmoved(made_on: &NetMadeOn, now: &NetMadeOn) -> Option<NetRuns> {
    let net_kept =
        now.degree == made_on.degree && now.count == made_on.count && near(&made_on.knots.u, &now.knots.u) && near(&made_on.knots.v, &now.knots.v);
    let sense_kept = now.same_sense == made_on.same_sense;
    let read = made_on.runs.zip(now.runs);
    let directions = read.and_then(|(then, now)| directions_say(then, now));
    if directions == Some(NetRuns::Transposed) {
        return (net_swapped(made_on, now) && !sense_kept).then_some(NetRuns::Transposed);
    }
    let turned = read.is_some_and(|(then, now)| !same_way_round(then, now));
    let changed = [net_kept, sense_kept, directions.is_some()].iter().filter(|kept| !**kept).count();
    (changed <= 1 && !turned).then_some(NetRuns::AsMade)
}

/// Whether u and v run along `now` as they did along `then`, whichever way along: each less than
/// half the angle between the two of `then` from its own. No directions run so both as they are and
/// with u and v swapped: one within half that angle of each of two lines would have them closer
/// than they are.
fn same_directions(then: NetDirections, now: NetDirections) -> bool {
    let between = |a: Vec3, b: Vec3| {
        let turn = kernel::angle_between_deg([a.x, a.y, a.z], [b.x, b.y, b.z]);
        turn.min(180.0 - turn)
    };
    let half = between(then.u, then.v) / 2.0;
    between(then.u, now.u) < half && between(then.v, now.v) < half
}

/// Whether u turns to v the same way round now as then: the surface's normals, u x v, less than a
/// right angle apart.
fn same_way_round(then: NetDirections, now: NetDirections) -> bool {
    let normal = |d: NetDirections| Plane::new(Vec3::ZERO, d.u, d.v).map(|plane| plane.normal());
    normal(then).zip(normal(now)).is_some_and(|(a, b)| kernel::angle_between_deg([a.x, a.y, a.z], [b.x, b.y, b.z]) < 90.0)
}

/// `knots`, named by the u and v of the net `made_on`, for face `face` of `mb`, picked at `at`, as it
/// is now: as it is, or each knot along the other direction where the face's u and v are swapped
/// ([`net_runs`]); refused, naming the change, where that can't be told. A face whose net the edit
/// would not take is refused in the kernel's words.
fn on_the_net_now(
    what: &str,
    (doc, st): (&Document, &ModelState),
    (mb, face, at): (&ModelBody, usize, Vec3),
    made_on: &NetMadeOn,
    knots: Vec<KnotTimes>,
) -> Result<Vec<KnotTimes>> {
    // (the tolerance is not in a net's refusal)
    let no_net = |why| knots_refused(what, 0.0)(NetEditRefused::Net { face, why });
    let net = kernel::nets::face_net(&mb.body, face, usize::MAX).map_err(no_net)?;
    net.editable.clone().map_err(no_net)?;
    let now = NetMadeOn::of(doc, st, mb, face, at, &net);
    match net_runs(made_on, &now) {
        Some(NetRuns::AsMade) => Ok(knots),
        Some(NetRuns::Transposed) => Ok(knots
            .into_iter()
            .map(|k| KnotTimes {
                along: match k.along {
                    NetDirection::U => NetDirection::V,
                    NetDirection::V => NetDirection::U,
                },
                ..k
            })
            .collect()),
        None => {
            let says = |n: &NetMadeOn| format!("{} x {} points of degree {} x {}", n.count.u, n.count.v, n.degree.u, n.degree.v);
            Err(DocError::Invalid(format!(
                "{what}: can't tell the face's u from its v: its net was {} when the edit was made and is {} now, and the face was turned \
                 over since or its net changed; make the edit again on the face as it is (net_turned)",
                says(made_on),
                says(&now)
            )))
        }
    }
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
            "{what}: the kernel can only certify {} within {bound:.3e} mm of where it was, past the tolerance of {tol} mm (past_tolerance)",
            crate::face_numbers::face(face)
        )),
        NetEditRefused::Rational { face } => DocError::Invalid(format!(
            "{what}: {} is on a rational surface, which a knot edit does not take; Rebuild Surface refits it to a non-rational net first (rational)",
            crate::face_numbers::face(face)
        )),
        why => DocError::Invalid(format!("{what}: {why} ({})", why.code())),
    }
}

/// `SurfaceInsertKnot` and `SurfaceRemoveKnots`: the face of `body` at the feature's pick with
/// its knots inserted or removed in place. An insertion moves the face by rounding only, so it is
/// held to the body's own tolerance; a removal to the feature's. A removal of every removable knot
/// that finds none leaves the body as it is, with a warning: an edit upstream can take away the
/// knots it took, and what it asks for (no knot left to remove) then already holds.
pub(super) fn eval_knots(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &mut ModelState,
    warning: &mut Option<String>,
) -> Result<()> {
    // The knots named, with the net they were read on; none for a removal of every removable knot.
    let (what, body, face, named, tolerance, continuity) = match &f.kind {
        FeatureKind::SurfaceInsertKnot { body, face, direction, value, times, made_on } => {
            ("Insert Knot", body, face, Some((vec![knot(*direction, *value, *times)], made_on)), None, NetContinuity::Keep)
        }
        FeatureKind::SurfaceRemoveKnots { body, face, knots, made_on, tolerance, continuity } => {
            let named = if knots.is_empty() {
                None
            } else {
                let on = made_on.as_ref().ok_or_else(|| {
                    DocError::Invalid("Remove Knots: the net its knots were read on is not saved with it; make the edit again".into())
                })?;
                Some((knots.iter().map(|k: &NetKnot| knot(k.direction, k.value, k.times)).collect(), on))
            };
            ("Remove Knots", body, face, named, Some(tolerance), *continuity)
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
    let named = match named {
        Some((knots, made_on)) => {
            // The directions are compared at the point they were read at, carried by the body's Moves:
            // the pick itself may have been moved clear of the face's edges, where they run
            // otherwise. A design that didn't keep the point has the pick as it was saved. A point the
            // face has left since leaves the pick.
            let saved = || doc.feature(f.id).and_then(|saved| saved.kind.face_points().first().copied());
            let read = made_on.own.map(|own| crate::apply_point(&mb.support_frame(), own.at)).or_else(saved);
            let at = read.filter(|at| directions_at(&mb, fi, *at).is_some()).unwrap_or(face.0);
            Some(on_the_net_now(what, (doc, st), (&mb, fi, at), made_on, knots)?)
        }
        None => None,
    };
    let edit = match (named, tolerance) {
        (Some(knots), None) => NetEdit::InsertKnots { knots },
        (knots, _) => NetEdit::RemoveKnots { knots },
    };
    let limits = EditLimits { tolerance: tol, continuity: kernel_continuity(continuity), keep_directions: true };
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

    /// The nets of one face, as an edit upstream can hand it on, read as a design saved before the
    /// directions from before the body's Moves and the Reverse Normals were kept: swapped is said only where the
    /// net, the sense and the directions all are, and as it was only where at most one of them
    /// changed, and not the directions to a swap's or turned over. First by name, then every net, sense and
    /// directions together. The directions cross at a right angle (x and y) but where they are said to.
    #[test]
    fn a_net_s_u_and_v_are_told_apart_or_not_at_all() {
        use super::{NetRuns, net_runs};
        use crate::{NetCounts, NetDirections, NetKnots, NetMadeOn};
        use cad_geom::det::DetMath;
        use solidcraft_kernel::api::record::Vec3;
        // clamped on [0, 1], with `inner` knots
        let knots = |d: u32, inner: &[f64]| -> Vec<f64> {
            let ends = |x: f64| std::iter::repeat_n(x, d as usize + 1);
            ends(0.0).chain(inner.iter().copied()).chain(ends(1.0)).collect()
        };
        let along = |u: [f64; 2], v: [f64; 2]| Some(NetDirections { u: Vec3::new(u[0], u[1], 0.0), v: Vec3::new(v[0], v[1], 0.0) });
        let (x, y) = ([1.0, 0.0], [0.0, 1.0]);
        let net = |(p, u): (u32, &[f64]), (q, v): (u32, &[f64]), sense: bool, runs: Option<NetDirections>| NetMadeOn {
            degree: NetCounts { u: p, v: q },
            count: NetCounts { u: p + 1 + u.len() as u32, v: q + 1 + v.len() as u32 },
            same_sense: Some(sense),
            knots: NetKnots { u: knots(p, u), v: knots(q, v) },
            runs,
            own: None,
            turned_over: None,
        };
        let none: &[f64] = &[];
        let (one, three) = ((1, none), (3, none));
        let (half, quarter) = ((3, &[0.5][..]), (3, &[0.25][..]));
        let (as_made, swapped) = (Some(NetRuns::AsMade), Some(NetRuns::Transposed));
        let loft = net(one, three, false, along(x, y));
        let square = net(three, three, true, along(x, y));
        let uneven = net(half, quarter, true, along(x, y));
        // u and v 10 degrees apart: half of that is 5
        let at = |degrees: f64| [degrees.to_radians().det_cos(), degrees.to_radians().det_sin()];
        let skew = net(three, three, true, along(x, at(10.0)));
        for (what, then, now, want) in [
            ("the loft as it was", &loft, loft.clone(), as_made),
            ("the loft swapped", &loft, net(three, one, true, along(y, x)), swapped),
            ("swapped, and its body turned over about u", &loft, net(three, one, true, along([0.0, -1.0], x)), None),
            ("the loft reversed", &loft, net(one, three, true, along(x, y)), as_made),
            ("the loft swapped and reversed", &loft, net(three, one, false, along(y, x)), None),
            // a Rebuild that trades the degrees, or the spans, and swaps nothing
            ("the loft rebuilt with its degrees traded", &loft, net(three, one, false, along(x, y)), as_made),
            ("rebuilt with its spans traded", &uneven, net(quarter, half, true, along(x, y)), as_made),
            ("rebuilt so and reversed", &uneven, net(quarter, half, false, along(x, y)), None),
            ("knots within rounding", &uneven, net((3, &[0.5 + 1e-12]), quarter, false, along(x, y)), as_made),
            ("swapped, told by its knots", &uneven, net(quarter, half, false, along(y, x)), swapped),
            ("a square net as it was", &square, square.clone(), as_made),
            ("a square net swapped", &square, net(three, three, false, along(y, x)), swapped),
            ("a square net swapped and reversed", &square, net(three, three, true, along(y, x)), None),
            ("a square net reversed", &square, net(three, three, false, along(x, y)), as_made),
            ("its body turned a quarter", &square, net(three, three, true, along(y, [-1.0, 0.0])), as_made),
            ("its body turned a quarter and extended", &square, net(half, three, true, along(y, [-1.0, 0.0])), None),
            ("a refined loft", &loft, net(one, half, false, along(x, y)), as_made),
            ("a refined loft reversed", &loft, net(one, half, true, along(x, y)), None),
            ("a refined loft swapped", &loft, net(half, one, true, along(y, x)), None),
            ("directions 4 degrees off", &skew, net(three, three, false, along(at(4.0), at(14.0))), as_made),
            ("6 degrees off, near neither", &skew, net(three, three, false, along(at(6.0), at(16.0))), None),
            ("swapped and 4 degrees off", &skew, net(three, three, false, along(at(14.0), at(4.0))), swapped),
            ("the loft with no directions", &loft, net(one, three, false, None), as_made),
            ("the loft swapped with none", &loft, net(three, one, true, None), None),
        ] {
            assert_eq!(net_runs(then, &now), want, "{what}");
        }
        // One letter for each net and sense: m as made, s swapped, - not told.
        let nets =
            [("kept", &loft, one, three), ("swapped", &loft, three, one), ("same both ways", &square, three, three), ("changed", &loft, one, half)];
        for (directions, runs, want) in [
            ("as they were", along(x, y), "mm m- mm m-"),
            ("as they were, turned over", along(x, [0.0, -1.0]), "-- -- -- --"),
            ("a quarter round", along(y, [-1.0, 0.0]), "m- -- m- --"),
            ("a swap's", along(y, x), "-- -s -s --"),
            ("neither", along(at(60.0), at(100.0)), "m- -- m- --"),
            ("not read", None, "m- -- m- --"),
        ] {
            let told = nets.map(|(_, then, u, v)| {
                [true, false].map(|kept| match net_runs(then, &net(u, v, then.same_sense == Some(kept), runs)) {
                    Some(NetRuns::AsMade) => 'm',
                    Some(NetRuns::Transposed) => 's',
                    None => '-',
                })
            });
            let told = told.map(|pair| pair.iter().collect::<String>()).join(" ");
            assert_eq!(told, want, "{directions}, for the nets {:?}, each with its sense and turned", nets.map(|(name, ..)| name));
        }
    }

    /// solidcraft#42447: with the directions from before the body's Moves and the Reverse Normals kept,
    /// the net decides only where the directions read as neither. One letter for each pair of the
    /// sense and the side (whether the Reverse Normals turned it over): both kept, the sense alone
    /// changed, the side alone, both; then the side not told. m as made, s swapped, - not told. By the
    /// sides u and v were swapped where just one of the two changed.
    #[test]
    fn a_net_s_u_and_v_are_told_from_its_own_directions_and_its_side() {
        use super::{NetRuns, net_runs};
        use crate::{NetCounts, NetDirections, NetKnots, NetMadeOn, OwnDirections};
        use solidcraft_kernel::api::record::Vec3;
        let v = |[x, y]: [f64; 2]| Vec3::new(x, y, 0.0);
        let net = |[p, q]: [u32; 2], sense: bool, own: Option<[[f64; 2]; 2]>, turned_over: Option<bool>| NetMadeOn {
            degree: NetCounts { u: p, v: q },
            count: NetCounts { u: p + 1, v: q + 1 },
            same_sense: Some(sense),
            knots: NetKnots { u: Vec::new(), v: Vec::new() },
            // where the body lies says nothing here: u and v turned over about the line midway
            runs: Some(NetDirections { u: v([0.0, 1.0]), v: v([1.0, 0.0]) }),
            own: own.map(|[a, b]| OwnDirections { at: Vec3::ZERO, u: v(a), v: v(b) }),
            turned_over,
        };
        // u and v about 11 degrees apart: (5, 0) and (5, 1)
        let (a, b) = ([5.0, 0.0], [5.0, 1.0]);
        let then = net([3, 3], true, Some([a, b]), Some(false));
        let uneven = net([3, 1], true, Some([a, b]), Some(false));
        for (what, then, degrees, own, want) in [
            ("as they were", &then, [3, 3], Some([a, b]), "mmmmmm"),
            ("a swap's", &then, [3, 3], Some([b, a]), "-ss-ss"),
            ("turned over about u", &then, [3, 3], Some([a, [5.0, -1.0]]), "mssm--"),
            ("a quarter round", &then, [3, 3], Some([[0.0, 5.0], [-1.0, 5.0]]), "mssm--"),
            ("not read", &then, [3, 3], None, "mssm--"),
            ("not read, on a net that isn't the swapped one", &uneven, [3, 1], None, "m--m--"),
            ("not read, on the swapped net", &uneven, [1, 3], None, "mssm--"),
            ("a swap's, on a net changed as well", &uneven, [2, 3], Some([b, a]), "-ss-ss"),
        ] {
            let told: String = [(true, Some(false)), (false, Some(false)), (true, Some(true)), (false, Some(true)), (true, None), (false, None)]
                .map(|(sense, side)| match net_runs(then, &net(degrees, sense, own, side)) {
                    Some(NetRuns::AsMade) => 'm',
                    Some(NetRuns::Transposed) => 's',
                    None => '-',
                })
                .iter()
                .collect();
            assert_eq!(told, want, "{what}");
        }
    }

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
