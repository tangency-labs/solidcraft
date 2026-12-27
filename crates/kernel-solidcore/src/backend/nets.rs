//! solidcore's control nets ([`ControlNets`]): `solidcore_ops::surface_cvs::face_surface_net` on
//! the body's record, its answer copied into the interface's types; and the net edits
//! (`surface_cvs::edit_faces`), the record they make taken back as a body whose faces and edges
//! are the input's, each in its place ([`taken_back`]).

use solidcore_ops::continuity::ContinuityTolerances as OpsTolerances;
use solidcore_ops::net_sheet::{NetSheet as OpsNetSheet, NetSheetRefusal as OpsSheetRefusal, Side as OpsSide};
use solidcore_ops::surface_cvs::{
    ConvertRefusal, CreaseRun as OpsRun, Direction, EdgeKind, EditLimits as OpsLimits, EditRefusal, EditReport, FaceNet as OpsNet, FaceRebuild,
    Falloff as OpsFalloff, FieldLock as OpsLock, FieldLocks as OpsLocks, GapTrend as OpsTrend, KnotCheck as OpsKnots, KnotSkip as OpsSkip,
    LineRefusal, NetCheck as OpsCheck, NetRefusal, NetShape as OpsShape, OffsetField, RemovedKnot as OpsRemoved, Shape as OpsFalloffShape,
    convert_faces_unchecked, edit_faces, face_edit_net, face_net_check, face_surface_net, field_face as ops_field_face, field_of_moves,
    field_plus as ops_field_plus, offset_field, own_surfaces as ops_own_surfaces, parameter_line, past_parameter_line, soft_points,
};
use solidcraft_kernel_api::nets::{
    BoxSide, Continuity, ConvertRefused, CreaseRun, EdgeEdit, EdgeEdited, EditLimits, FaceConverted, FaceEdit, FaceEdited, FaceField, Falloff,
    FalloffShape, FieldLock, FieldLocks, GapLaw, GapOutlier, GapTrend, KnotCheck, KnotSkip, NearPair, NetCheck, NetCrease, NetDirection, NetEdit,
    NetEditRefused, NetEdited, NetInput, NetShape, NetSheet, NetSheetRefused, OwnSurfaces, ParameterSplit, ParameterSplitRefused, PointMove,
    RemovedKnot, RunGap, WeightedMove,
};
use solidcraft_kernel_api::{ControlNets, FaceNet, NetRefused};

use super::Solidcore;
use crate::body::Body;

/// The interface's words for solidcore's refusal.
fn refused(r: NetRefusal) -> NetRefused {
    match r {
        NetRefusal::NoFace { face, faces } => NetRefused::NoFace { face, faces },
        NetRefusal::NotSpline { kind } => NetRefused::NotSpline { kind },
        NetRefusal::TooLarge { count, max } => NetRefused::TooLarge { count, max },
        NetRefusal::Trimmed => NetRefused::Trimmed,
        NetRefusal::Periodic => NetRefused::Periodic,
        NetRefusal::Unclamped => NetRefused::Unclamped,
        NetRefusal::Unreadable => NetRefused::Unreadable,
    }
}

/// solidcore's net as the interface's.
fn face_net(read: OpsNet) -> FaceNet {
    let editable = read.edit_refusal().map_or(Ok(()), |r| Err(refused(r)));
    let net = read.net;
    FaceNet {
        rational: read.rational,
        trimmed: read.trimmed,
        same_sense: read.same_sense,
        degree: net.degree,
        count: [net.rows, net.cols],
        knots: net.knots,
        clamped: net.clamped,
        periodic: net.periodic,
        domain: net.domain,
        points: net.points,
        weights: read.rational.then_some(net.weights),
        ties: net.ties.into_iter().map(|g| g.into_iter().map(|(i, j)| [i, j]).collect()).collect(),
        editable,
    }
}

/// solidcore's crease run as the interface's.
fn crease(r: OpsRun) -> CreaseRun {
    CreaseRun {
        direction: if r.direction == Direction::V { NetDirection::V } else { NetDirection::U },
        lines: r.lines,
        run: r.run,
        gaps: r.gaps.into_iter().map(|g| RunGap { index: g.index, position: g.position, gap: g.gap }).collect(),
        law: GapLaw {
            trend: match r.law.trend {
                OpsTrend::Steady => GapTrend::Steady,
                OpsTrend::Rising => GapTrend::Rising,
                OpsTrend::Falling => GapTrend::Falling,
                OpsTrend::Turning => GapTrend::Turning,
            },
            start: r.law.start,
            end: r.law.end,
            hard: r.law.hard,
        },
        outliers: r
            .outliers
            .into_iter()
            .map(|o| GapOutlier {
                index: o.index,
                point: [o.point.0, o.point.1],
                gap: o.gap,
                law_gap: o.law_gap,
                off: o.off,
                along: o.along,
                across: o.across,
                along_run: o.along_run,
            })
            .collect(),
        turns: r.turns,
        parameter: r.parameter,
        multiplicity: r.multiplicity,
        midpoint: [r.midpoint.x, r.midpoint.y, r.midpoint.z],
    }
}

/// solidcore's knot check as the interface's.
fn knots(k: OpsKnots) -> KnotCheck {
    let removed = |v: Vec<OpsRemoved>| -> Vec<RemovedKnot> { v.into_iter().map(|r| RemovedKnot { value: r.value, times: r.times }).collect() };
    match k {
        OpsKnots::Removable { removed: [u, v], count, bound } => KnotCheck::Removable { removed: [removed(u), removed(v)], count, bound },
        OpsKnots::NoneRemovable => KnotCheck::NoneRemovable,
        OpsKnots::Skipped(why) => KnotCheck::Skipped(match why {
            OpsSkip::Rational => KnotSkip::Rational,
            OpsSkip::Unclamped => KnotSkip::Unclamped,
            OpsSkip::Tolerance => KnotSkip::Tolerance,
            OpsSkip::PastTolerance => KnotSkip::PastTolerance,
            OpsSkip::Failed => KnotSkip::Failed,
        }),
    }
}

/// solidcore's net check as the interface's.
fn net_check(c: OpsCheck) -> NetCheck {
    let f = c.findings;
    NetCheck {
        net: face_net(c.net),
        spacing: f.spacing,
        near_limit: f.near_limit,
        crease_limit: f.crease_limit,
        near: f
            .near
            .into_iter()
            .map(|p| NearPair {
                a: [p.a.0, p.a.1],
                b: [p.b.0, p.b.1],
                distance: p.distance,
                midpoint: [p.midpoint.x, p.midpoint.y, p.midpoint.z],
                join_bound: p.join_bound,
            })
            .collect(),
        near_truncated: f.near_truncated,
        creases: f.creases.into_iter().map(crease).collect(),
        knots: knots(c.knots),
    }
}

/// solidcore's refusal of a net edit as the interface's.
fn edit_refused(r: EditRefusal) -> NetEditRefused {
    let order = |o: usize| u8::try_from(o).unwrap_or(u8::MAX);
    match r {
        EditRefusal::Net { face, why } => NetEditRefused::Net { face, why: refused(why) },
        EditRefusal::PastTolerance { face, bound } => NetEditRefused::PastTolerance { face, bound },
        EditRefusal::SpansDiffer { edge, faces } => NetEditRefused::SpansDiffer { edge, faces },
        EditRefusal::HeldEdge { edge, neighbour } => NetEditRefused::HeldEdge { edge, neighbour },
        EditRefusal::CornerHeld { edge, faces } => NetEditRefused::CornerHeld { edge, faces },
        EditRefusal::SideSplit { face, edge } => NetEditRefused::SideSplit { face, edge },
        // `None` after: not even G0 at a station, said so rather than read as G0
        EditRefusal::ContinuityLost { edge, before, after, angle_before_deg, angle_after_deg } => {
            NetEditRefused::ContinuityLost { edge, before: order(before), after: after.map(order), angle_before_deg, angle_after_deg }
        }
        EditRefusal::TooManySamples { samples, max } => NetEditRefused::TooManySamples { samples, max },
        EditRefusal::Argument(why) => NetEditRefused::Argument(why),
        // stopped work (cancelled, out of fuel) is passed on as stopped, not as a failure
        EditRefusal::Failed(e) if crate::body::ops_stopped(&e) => NetEditRefused::Stopped(e.to_string()),
        EditRefusal::Failed(e) => NetEditRefused::Failed(e.to_string()),
    }
}

/// solidcore's net shape as the interface's.
fn shape(s: OpsShape) -> NetShape {
    NetShape { degree: s.degree, count: s.count }
}

/// solidcore's report of a net edit as the interface's.
fn edited(r: EditReport) -> NetEdited {
    NetEdited {
        faces: r.faces.into_iter().map(|f| FaceEdited { face: f.face, before: shape(f.before), after: shape(f.after), bound: f.bound }).collect(),
        edges: r
            .edges
            .into_iter()
            .map(|e| EdgeEdited {
                edge: e.edge,
                kind: match e.kind {
                    EdgeKind::Free => EdgeEdit::Free,
                    EdgeKind::Seam => EdgeEdit::Seam,
                    EdgeKind::Inner => EdgeEdit::Inner,
                    EdgeKind::Followed => EdgeEdit::Followed,
                    EdgeKind::Held => EdgeEdit::Held,
                },
                moved_at_most: e.moved_at_most,
                angle_after_deg: e.angle_after_deg,
            })
            .collect(),
    }
}

/// The interface's limits as solidcore's: [`Continuity::Keep`] judged by the interface's default
/// continuity tolerances, as the seam check judges them.
fn limits(l: &EditLimits) -> OpsLimits {
    let keep = (l.continuity == Continuity::Keep).then(|| {
        let defaults = crate::ContinuityTolerances::default();
        OpsTolerances {
            gap_mm: defaults.gap_mm,
            angle_rad: defaults.angle_deg.to_radians(),
            curvature_per_mm: defaults.curvature_per_mm,
            curvature_change_per_mm2: defaults.curvature_change_per_mm2,
            curvature_change_rate_per_mm3: defaults.curvature_change_rate_per_mm3,
        }
    });
    OpsLimits { tolerance: l.tolerance, keep }
}

/// The record a net edit of `body` made, as a body with the input's faces and edges, each in its
/// place. SMLib uses every face of an open shell forward, so a record that uses a sheet's face
/// backward comes back from it with that face turned over: its u and v swapped and its sense
/// turned. With `keep_directions` such a record is the body as it is. Every other record, and
/// every edit saved without it, goes through SMLib (`what` names the step in its errors).
fn taken_back(body: &Body, record: &solidcore_record::brep::Brep, keep_directions: bool, what: &'static str) -> Result<Body, NetEditRefused> {
    let failed = |e: crate::KernelError| match e {
        crate::KernelError::Stopped(words) => NetEditRefused::Stopped(words),
        e => NetEditRefused::Failed(e.to_string()),
    };
    let (result, kept) = if keep_directions && !solidcore_ops::backward_sheet_faces(record).is_empty() {
        (Body::from_record(record.clone()).map_err(failed)?, true)
    } else {
        let smlib = solidcraft_smlib::Brep::from_record(record, true).map_err(|e| failed(crate::smlib_error(what, e)))?;
        let (result, order) = crate::native::body_from_smlib_ordered(&smlib).map_err(failed)?;
        let kept = order.is_some_and(|o| o.faces.iter().enumerate().all(|(i, f)| i == *f) && o.edges.iter().enumerate().all(|(i, e)| i == *e));
        (result, kept)
    };
    // The topology is the body's own, so the order is the body's: anything else is a failure,
    // not a result with no history.
    if !kept || result.face_count() != body.face_count() || result.edge_count() != body.edge_count() {
        return Err(NetEditRefused::Failed("the edited body's faces or edges are not the input's".into()));
    }
    Ok(result)
}

/// `body` with its faces `edits` edited: the record solidcore makes taken back as a body, its
/// history the identity with each edited face, and each face its edges' pcurves were made again
/// on, modified (the record's faces and edges keep their places).
fn edit_body(body: &Body, edits: &[FaceEdit], l: &EditLimits) -> Result<(Body, NetEdited), NetEditRefused> {
    if body.is_mesh() {
        return Err(NetEditRefused::Net { face: edits.first().map_or(0, |e| e.face), why: NetRefused::NoRecord });
    }
    let mut asked = Vec::with_capacity(edits.len());
    for e in edits {
        match e.edit {
            NetEdit::Rebuild { degree, spans } => asked.push(FaceRebuild { face: e.face, degree, spans }),
            _ => return Err(NetEditRefused::Unsupported),
        }
    }
    let ops_limits = limits(l);
    // under the job's stop token, so a cancelled build stops the edit at the kernel's next check
    let made = crate::guard("net edit", || Ok(crate::watch::under_stop(|| edit_faces(body.record(), &asked, &ops_limits))))
        .map_err(|e| NetEditRefused::Failed(e.to_string()))?;
    let (record, report) = made.map_err(edit_refused)?;
    let failed = |e: crate::KernelError| match e {
        crate::KernelError::Stopped(words) => NetEditRefused::Stopped(words),
        e => NetEditRefused::Failed(e.to_string()),
    };
    let result = taken_back(body, &record, l.keep_directions, "net edit: SMLib")?;
    let mut history = <crate::history::History as crate::history::BodyHistory>::identity(body);
    // the edited faces, and every face whose pcurves the edit made again: each face using an
    // edge that moved
    let mut changed: Vec<usize> = report.faces.iter().map(|f| f.face).collect();
    for e in report.edges.iter().filter(|e| e.kind != EdgeKind::Held) {
        for u in body.record().edges.get(e.edge).map(|x| x.uses.as_slice()).unwrap_or_default() {
            if let Ok(f) = usize::try_from(u.face) {
                changed.push(f);
            }
        }
    }
    for &i in &changed {
        if let Some(f) = history.faces.get_mut(i) {
            f.change = crate::history::Change::Modified;
        }
    }
    let result = result.with_history(history, &[body]).map_err(failed)?;
    Ok((result, edited(report)))
}

/// `body` with its cut faces on surfaces of their own ([`ControlNets::own_surfaces`]): the record
/// solidcore makes taken back as a body, its history the identity with those faces modified. The
/// faces keep their places and their u, v, and sense ([`taken_back`]), so the body's colour and
/// paint, its unchecked faces and the lines it was split along stay; a face on a new surface no
/// longer has the source its old one was made from.
fn own_surfaces(body: &Body, cut: &[usize]) -> Result<(Option<Body>, OwnSurfaces), NetEditRefused> {
    if body.is_mesh() {
        return Ok((None, OwnSurfaces::default()));
    }
    let failed = |e: crate::KernelError| match e {
        crate::KernelError::Stopped(words) => NetEditRefused::Stopped(words),
        e => NetEditRefused::Failed(e.to_string()),
    };
    let made = crate::guard("own surfaces", || Ok(crate::watch::under_stop(|| ops_own_surfaces(body.record(), cut)))).map_err(failed)?;
    let (record, done) =
        made.map_err(|e| if crate::body::ops_stopped(&e) { NetEditRefused::Stopped(e.to_string()) } else { NetEditRefused::Failed(e.to_string()) })?;
    let done = OwnSurfaces { made: done.made, left: done.left };
    if done.made.is_empty() {
        return Ok((None, done));
    }
    let result = taken_back(body, &record, true, "own surfaces: SMLib")?;
    let mut history = <crate::history::History as crate::history::BodyHistory>::identity(body);
    for &i in &done.made {
        if let Some(f) = history.faces.get_mut(i) {
            f.change = crate::history::Change::Modified;
        }
    }
    let result = result.with_history(history, &[body]).map_err(failed)?;
    let sources = body.face_sources().map(|sources| {
        let kept = sources.iter().enumerate().map(|(i, s)| if done.made.contains(&i) { None } else { s.clone() });
        std::sync::Arc::new(kept.collect())
    });
    let result = result
        .with_unchecked_faces(body.unchecked_faces())
        .with_color(body.color())
        .with_paint(body.paint().cloned())
        .with_face_sources(sources)
        .inherit_regularization_protection(body)
        .inherit_split_lines(&[body]);
    Ok((Some(result), done))
}

/// How close (mm) the line a face is split along must lie to it: it is on the face by rounding, and
/// the split works at the body's tolerance where that is larger.
const LINE_TOLERANCE: f64 = 1e-6;

/// `body` with face `face` split along its surface's own line at `value`
/// ([`ControlNets::split_at_parameter`]): the line as a row of the net of the body's record, the
/// split and its history as Split Face's.
fn split_at_parameter(body: &Body, face: usize, along: NetDirection, value: f64) -> Result<ParameterSplit<Body>, ParameterSplitRefused> {
    const NAME: &str = "split at a knot";
    let failed = |e: crate::KernelError| match e {
        crate::KernelError::Stopped(words) => ParameterSplitRefused::Stopped(words),
        e => ParameterSplitRefused::Failed(e.to_string()),
    };
    let ops_failed = |e: solidcore_ops::Error| failed(crate::body::ops_failure(NAME, e));
    // a face with no net of its own is refused in the words its net is
    crate::backend::Solidcore.face_net(body, face, usize::MAX).map_err(ParameterSplitRefused::Net)?;
    let along = match along {
        NetDirection::U => Direction::U,
        NetDirection::V => Direction::V,
    };
    let line = crate::guard(NAME, || Ok(crate::watch::under_stop(|| parameter_line(body.record(), face, along, value))))
        .map_err(failed)?
        .map_err(ops_failed)?
        .map_err(|why| match why {
            LineRefusal::NotSpline => ParameterSplitRefused::Net(NetRefused::Unreadable),
            LineRefusal::Outside(ends) => ParameterSplitRefused::Outside { ends },
        })?;
    let made = crate::guard(NAME, || crate::splitface::split_face_along(NAME, body, face, &line, LINE_TOLERANCE)).map_err(failed)?;
    let Some((split, from)) = made else { return Err(ParameterSplitRefused::NoCut) };
    let pieces: Vec<usize> = from.iter().enumerate().filter(|(_, f)| **f == face).map(|(i, _)| i).collect();
    let sides = past_parameter_line(split.record(), &pieces, &line).map_err(ops_failed)?;
    let mut past = vec![None; from.len()];
    for (piece, side) in pieces.into_iter().zip(sides) {
        if let Some(slot) = past.get_mut(piece) {
            *slot = side;
        }
    }
    Ok(ParameterSplit { body: split, from, past })
}

/// solidcore's refusal of a conversion as the interface's.
fn convert_refused(r: ConvertRefusal) -> ConvertRefused {
    match r {
        ConvertRefusal::NoFaces => ConvertRefused::NoFaces,
        ConvertRefusal::NoFace { face, faces } => ConvertRefused::NoFace { face, faces },
        ConvertRefusal::Definition { face, kind } => ConvertRefused::Definition { face, kind },
        ConvertRefusal::NoForm { face, kind } => ConvertRefused::NoForm { face, kind },
        ConvertRefusal::Check { tests } => ConvertRefused::Check(tests.join("; ")),
        // stopped work (cancelled, out of fuel) is passed on as stopped, not as a failure
        ConvertRefusal::Failed(e) if crate::body::ops_stopped(&e) => ConvertRefused::Stopped(e.to_string()),
        ConvertRefusal::Failed(e) => ConvertRefused::Failed(e.to_string()),
    }
}

/// The faces `faces` of `body` on their exact NURBS forms (`surface_cvs::convert_faces`), the
/// record it makes taken as the body as it is: not read back through the kernel, whose reading
/// would give a rational extruded circle its cylinder's label again. The faces, edges and
/// vertices are the input's, each in its place, so the history is the identity, the converted
/// faces Modified. The body's own state carries over as the faces do (the numbering is the
/// identity): its colour, paint, face sources, split lines and regularization protection, and its
/// unchecked blend faces (the conversion reads them as built, and refuses a blend face itself).
fn convert_body(body: &Body, faces: &[usize]) -> Result<(Body, Vec<FaceConverted>), ConvertRefused> {
    if body.is_mesh() {
        return Err(ConvertRefused::NoRecord);
    }
    let unchecked = body.unchecked_faces();
    let made = crate::guard("convert to NURBS", || Ok(crate::watch::under_stop(|| convert_faces_unchecked(body.record(), faces, &unchecked))))
        .map_err(|e| ConvertRefused::Failed(e.to_string()))?;
    let (record, report) = made.map_err(convert_refused)?;
    let failed = |e: crate::KernelError| match e {
        crate::KernelError::Stopped(words) => ConvertRefused::Stopped(words),
        e => ConvertRefused::Failed(e.to_string()),
    };
    let result = Body::from_record(record).map_err(failed)?;
    if result.face_count() != body.face_count() || result.edge_count() != body.edge_count() {
        return Err(ConvertRefused::Failed("the converted body's faces or edges are not the input's".into()));
    }
    let mut history = <crate::history::History as crate::history::BodyHistory>::identity(body);
    for r in report.iter().filter(|r| r.was != r.now) {
        if let Some(f) = history.faces.get_mut(r.face) {
            f.change = crate::history::Change::Modified;
        }
    }
    let result = result
        .with_history(history, &[body])
        .map_err(failed)?
        .with_unchecked_faces(unchecked)
        .with_color(body.color())
        .with_paint(body.paint().cloned())
        .with_face_sources(body.face_sources().map(|s| std::sync::Arc::new(s.to_vec())))
        .inherit_split_lines(&[body])
        .inherit_regularization_protection(body);
    let report = report.into_iter().map(|r| FaceConverted { face: r.face, was: r.was, now: r.now }).collect();
    Ok((result, report))
}

/// solidcore's refusal of a net's sheet as the interface's: each by its own code and sentence.
fn sheet_refused(r: OpsSheetRefusal) -> NetSheetRefused {
    let why = r.to_string();
    match r {
        OpsSheetRefusal::Degenerate => NetSheetRefused::Degenerate(why),
        OpsSheetRefusal::InternalPole => NetSheetRefused::InternalPole(why),
        OpsSheetRefusal::Invalid(_) => NetSheetRefused::Invalid(why),
        // stopped work (cancelled, out of fuel) is passed on as stopped, not as a failure
        OpsSheetRefusal::Failed(e) if crate::body::ops_stopped(&e) => NetSheetRefused::Stopped(why),
        OpsSheetRefusal::Failed(_) | OpsSheetRefusal::NotSpline => NetSheetRefused::Failed(why),
        r => NetSheetRefused::Net { code: r.code(), why },
    }
}

/// solidcore's account of a net's sheet as the interface's.
fn net_sheet(s: OpsNetSheet) -> NetSheet {
    let side = |p: OpsSide| match p {
        OpsSide::UMin => BoxSide::UMin,
        OpsSide::UMax => BoxSide::UMax,
        OpsSide::VMin => BoxSide::VMin,
        OpsSide::VMax => BoxSide::VMax,
    };
    NetSheet {
        rational: s.rational,
        degree: s.degree,
        count: s.count,
        knots: s.knots,
        clamped_input: s.clamped_input,
        closed: s.facts.closed,
        poles: s.facts.poles.into_iter().map(side).collect(),
        creases: s.facts.creases.into_iter().map(|c| NetCrease { direction: c.direction, value: c.value, multiplicity: c.multiplicity }).collect(),
        kink_findings: s.facts.kink_findings,
        edges: s.facts.edges,
        vertices: s.facts.vertices,
    }
}

/// The sheet on `net`: SMLib's traced call (so the kernel rig replays it), its body taken as the
/// application's. A made body: no operands, its one face new. Stopped work is
/// [`NetSheetRefused::Stopped`], whichever channel it comes back in.
fn sheet_body(net: &NetInput) -> Result<(Body, NetSheet), NetSheetRefused> {
    let failed = |e: crate::KernelError| match e {
        crate::KernelError::Stopped(words) => NetSheetRefused::Stopped(words),
        e => NetSheetRefused::Failed(e.to_string()),
    };
    let made = crate::guard("sheet from net", || {
        solidcraft_smlib::Brep::sheet_from_net(net.degree, net.knots.clone(), &net.points, net.weights.as_deref())
            .map_err(|e| crate::smlib_error("sheet from net: SMLib", e))
    })
    .map_err(failed)?;
    let (sheet, account) = made.map_err(sheet_refused)?;
    let body = crate::native::body_from_smlib(&sheet).map_err(failed)?;
    Ok((body, net_sheet(account)))
}

/// `body` with face `face` displaced by `field` (Edit Face): the record solidcore makes taken back
/// as a body, its history the identity with the face, and every face across a side the field
/// moves, modified.
fn field_body(body: &Body, face: usize, field: &FaceField, keep_directions: bool) -> Result<Body, NetEditRefused> {
    if body.is_mesh() {
        return Err(NetEditRefused::Net { face, why: NetRefused::NoRecord });
    }
    let kept = offset_field(field.degree, field.knots.clone(), field.count, &field.vectors)
        .map_err(|_| NetEditRefused::Argument("the field's displacements are not its net"))?;
    let failed = |e: crate::KernelError| match e {
        crate::KernelError::Stopped(words) => NetEditRefused::Stopped(words),
        e => NetEditRefused::Failed(e.to_string()),
    };
    let made = crate::guard("edit face", || Ok(crate::watch::under_stop(|| ops_field_face(body.record(), face, &kept))))
        .map_err(|e| NetEditRefused::Failed(e.to_string()))?;
    let record = made.map_err(field_refused(body, face))?;
    let result = taken_back(body, &record, keep_directions, "edit face: SMLib")?;
    let mut history = <crate::history::History as crate::history::BodyHistory>::identity(body);
    // the face itself, and each face whose surface or trims the edit made again: the record's
    // own faces compared, so a held neighbour stays unmodified
    for (i, f) in history.faces.iter_mut().enumerate() {
        let moved = i == face || record.faces.get(i) != body.record().faces.get(i);
        if moved {
            f.change = crate::history::Change::Modified;
        }
    }
    result.with_history(history, &[body]).map_err(failed)
}

/// solidcore's refusal of a field edit as the interface's: the face's own kind for a face with no
/// net to edit, a trimmed face by name, a field carried onto another net as a changed net.
fn field_refused(body: &Body, face: usize) -> impl Fn(solidcore_ops::Error) -> NetEditRefused + '_ {
    move |e| match e {
        // a rational net (an analytic face's exact form) takes a field only on its own net
        e if e.to_string().contains("net it was made on") => NetEditRefused::NetChanged { face },
        solidcore_ops::Error::Argument => match face_edit_net(body.record(), face, usize::MAX) {
            Err(why) => NetEditRefused::Net { face, why: refused(why) },
            Ok(_) => NetEditRefused::Argument("the field does not fit the face's net"),
        },
        solidcore_ops::Error::Unsupported(why) if why.contains("rational") => NetEditRefused::Rational { face },
        solidcore_ops::Error::Unsupported(why) if why.contains("net changed") => NetEditRefused::NetChanged { face },
        solidcore_ops::Error::Unsupported(why) if why.contains("trimmed") => NetEditRefused::Net { face, why: NetRefused::Trimmed },
        e if crate::body::ops_stopped(&e) => NetEditRefused::Stopped(e.to_string()),
        e => NetEditRefused::Failed(e.to_string()),
    }
}

/// The interface's lock as solidcore's.
fn ops_lock(l: FieldLock) -> OpsLock {
    match l {
        FieldLock::Free => OpsLock::Free,
        FieldLock::G0 => OpsLock::G0,
        FieldLock::G1 => OpsLock::G1,
        FieldLock::G2 => OpsLock::G2,
    }
}

/// The interface's locks as solidcore's.
fn ops_locks(locks: FieldLocks) -> OpsLocks {
    OpsLocks { u_min: ops_lock(locks.u_min), u_max: ops_lock(locks.u_max), v_min: ops_lock(locks.v_min), v_max: ops_lock(locks.v_max) }
}

/// The field of face `face` of `body` with `moves` made (Edit Face), in the interface's words.
fn moves_field(body: &Body, face: usize, moves: &[PointMove], locks: FieldLocks) -> Result<FaceField, NetEditRefused> {
    if body.is_mesh() {
        return Err(NetEditRefused::Net { face, why: NetRefused::NoRecord });
    }
    let locks = ops_locks(locks);
    let asked: Vec<((usize, usize), [f64; 3])> = moves.iter().map(|m| ((m.at[0], m.at[1]), m.by)).collect();
    let made = crate::guard("edit face field", || Ok(field_of_moves(body.record(), face, &asked, locks)))
        .map_err(|e| NetEditRefused::Failed(e.to_string()))?;
    // the kernel's own refusal of a move (outside the net, not finite, held by a lock) is passed
    // on in its words
    made.map(face_field_of).map_err(field_refused(body, face))
}

/// solidcore's field as the interface's.
fn face_field_of(field: OffsetField) -> FaceField {
    let count = [field.vectors.len(), field.vectors.first().map_or(0, Vec::len)];
    FaceField {
        degree: [field.degrees.0, field.degrees.1],
        count,
        knots: [field.u_knots, field.v_knots],
        vectors: field.vectors.into_iter().flatten().map(|v| [v.x, v.y, v.z]).collect(),
    }
}

/// `field` with each of `moves` added, in the interface's words.
fn moves_added(field: &FaceField, moves: &[WeightedMove]) -> Result<FaceField, NetEditRefused> {
    if moves.is_empty() {
        return Ok(field.clone());
    }
    let mut sum = offset_field(field.degree, field.knots.clone(), field.count, &field.vectors)
        .map_err(|_| NetEditRefused::Argument("the field's displacements are not its net"))?;
    for m in moves {
        let points: Vec<((usize, usize), f64)> = m.points.iter().map(|&([i, j], weight)| ((i, j), weight)).collect();
        // the kernel's own refusal (outside the net, not finite) is passed on in its words
        sum = ops_field_plus(&sum, &points, m.by).map_err(|e| NetEditRefused::Failed(e.to_string()))?;
    }
    Ok(face_field_of(sum))
}

impl ControlNets for Solidcore {
    fn sheet_from_net(&self, net: &NetInput) -> Result<(Body, NetSheet), NetSheetRefused> {
        sheet_body(net)
    }

    fn field_face(&self, body: &Body, face: usize, field: &FaceField, keep_directions: bool) -> Result<Body, NetEditRefused> {
        field_body(body, face, field, keep_directions)
    }

    fn face_field(&self, body: &Body, face: usize, moves: &[PointMove], locks: FieldLocks) -> Result<FaceField, NetEditRefused> {
        moves_field(body, face, moves, locks)
    }

    fn field_plus(&self, field: &FaceField, moves: &[WeightedMove]) -> Result<FaceField, NetEditRefused> {
        moves_added(field, moves)
    }

    fn split_at_parameter(&self, body: &Body, face: usize, along: NetDirection, value: f64) -> Result<ParameterSplit<Body>, ParameterSplitRefused> {
        split_at_parameter(body, face, along, value)
    }

    fn own_surfaces(&self, body: &Body, cut: &[usize]) -> Result<(Option<Body>, OwnSurfaces), NetEditRefused> {
        own_surfaces(body, cut)
    }

    fn soft_points(
        &self,
        count: [usize; 2],
        ties: &[Vec<[usize; 2]>],
        picks: &[[usize; 2]],
        falloff: Falloff,
        locks: FieldLocks,
    ) -> Result<Vec<([usize; 2], f64)>, NetEditRefused> {
        let pairs = |points: &[[usize; 2]]| points.iter().map(|&[i, j]| (i, j)).collect::<Vec<_>>();
        let ties: Vec<Vec<(usize, usize)>> = ties.iter().map(|group| pairs(group)).collect();
        let falloff = OpsFalloff {
            radius: falloff.radius,
            shape: match falloff.shape {
                FalloffShape::Smooth => OpsFalloffShape::Smooth,
                FalloffShape::Linear => OpsFalloffShape::Linear,
            },
        };
        let points = soft_points(count, &ties, &pairs(picks), falloff, ops_locks(locks))
            .map_err(|_| NetEditRefused::Argument("the picked points are not on the face's net"))?;
        Ok(points.into_iter().map(|((i, j), weight)| ([i, j], weight)).collect())
    }

    fn edit_nets(&self, body: &Body, edits: &[FaceEdit], limits: &EditLimits) -> Result<(Body, NetEdited), NetEditRefused> {
        edit_body(body, edits, limits)
    }

    fn convert_to_nurbs(&self, body: &Body, faces: &[usize]) -> Result<(Body, Vec<FaceConverted>), ConvertRefused> {
        convert_body(body, faces)
    }

    fn face_net(&self, body: &Body, face: usize, max_points: usize) -> Result<FaceNet, NetRefused> {
        if body.is_mesh() {
            return Err(NetRefused::NoRecord);
        }
        // A panic in the kernel's reading is its internal error, logged by the guard: the face
        // reads as unreadable.
        let read = crate::guard("control net", || Ok(face_surface_net(body.record(), face, max_points))).map_err(|_| NetRefused::Unreadable)?;
        read.map(face_net).map_err(refused)
    }

    fn edit_net(&self, body: &Body, face: usize, max_points: usize) -> Result<FaceNet, NetRefused> {
        if body.is_mesh() {
            return Err(NetRefused::NoRecord);
        }
        let read = crate::guard("edit net", || Ok(face_edit_net(body.record(), face, max_points))).map_err(|_| NetRefused::Unreadable)?;
        read.map(face_net).map_err(refused)
    }

    fn check_net(&self, body: &Body, face: usize, max_points: usize, tolerance: f64) -> Result<NetCheck, NetRefused> {
        if body.is_mesh() {
            return Err(NetRefused::NoRecord);
        }
        let read = crate::guard("control net check", || Ok(face_net_check(body.record(), face, max_points, tolerance)))
            .map_err(|_| NetRefused::Unreadable)?;
        read.map(net_check).map_err(refused)
    }
}

#[cfg(test)]
mod tests {
    use solidcore_record::Vec3;
    use solidcraft_kernel_api::nets::{MAX_NET_POINTS, NetDirection};
    use solidcraft_kernel_api::{ControlNets, NetRefused};

    use crate::backend::Solidcore;

    /// The API's net limits are the kernel's own: a net the API lets through is one the kernel
    /// takes by size, and the other way round.
    #[test]
    fn the_net_limits_are_the_kernels() {
        assert_eq!(MAX_NET_POINTS, solidcore_ops::net_sheet::MAX_NET_POINTS);
        assert_eq!(solidcraft_kernel_api::nets::MAX_NET_LINE_POINTS, solidcore_ops::net_sheet::MAX_LINE_POINTS);
    }

    /// A box's faces are planes: each is refused by its kind, and a face past the six by its
    /// index; a mesh body has no exact face to read.
    #[test]
    fn a_box_face_is_no_spline_and_a_mesh_has_no_record() {
        let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0)).unwrap();
        assert_eq!(Solidcore.face_net(&b, 0, MAX_NET_POINTS), Err(NetRefused::NotSpline { kind: "plane" }));
        assert_eq!(Solidcore.face_net(&b, 6, MAX_NET_POINTS), Err(NetRefused::NoFace { face: 6, faces: 6 }));
        let points = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        let mesh = crate::mesh_body(&points, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
        assert_eq!(Solidcore.face_net(&mesh, 0, MAX_NET_POINTS), Err(NetRefused::NoRecord));
        // the check refuses as the read does
        assert_eq!(Solidcore.check_net(&b, 0, MAX_NET_POINTS, 0.2), Err(NetRefused::NotSpline { kind: "plane" }));
        assert_eq!(Solidcore.check_net(&b, 9, MAX_NET_POINTS, f64::NAN), Err(NetRefused::NoFace { face: 9, faces: 6 }));
        assert_eq!(Solidcore.check_net(&mesh, 0, MAX_NET_POINTS, 0.2), Err(NetRefused::NoRecord));
    }

    /// solidcraft#32946's review: an edge that would not even meet (no order reached) is passed on
    /// as such, not as G0; an order reached is passed on as it is.
    #[test]
    fn a_continuity_lost_past_g0_is_not_read_as_g0() {
        use solidcore_ops::surface_cvs::EditRefusal;
        use solidcraft_kernel_api::nets::NetEditRefused;
        let lost = |after| EditRefusal::ContinuityLost { edge: 3, before: 1, after, angle_before_deg: 0.0, angle_after_deg: 2.0 };
        let after = |r: NetEditRefused| match r {
            NetEditRefused::ContinuityLost { after, .. } => after,
            other => panic!("{other:?}"),
        };
        assert_eq!(after(super::edit_refused(lost(None))), None);
        assert_eq!(after(super::edit_refused(lost(Some(0)))), Some(0));
    }

    /// solidcraft#32569's review: a cancelled or out-of-fuel edit is passed on as stopped work,
    /// with its own code, not as a failure; another failure stays `failed`.
    #[test]
    fn a_stopped_edit_is_passed_on_as_stopped() {
        use solidcore_ops::surface_cvs::EditRefusal;
        use solidcraft_kernel_api::nets::NetEditRefused;
        for e in [solidcore_ops::Error::Cancelled, solidcore_ops::Error::OutOfFuel { op: "edit_faces", spent: 10, limit: 5 }] {
            let words = e.to_string();
            let r = super::edit_refused(EditRefusal::Failed(e));
            assert_eq!(r, NetEditRefused::Stopped(words));
            assert_eq!(r.code(), "stopped");
        }
        assert!(matches!(super::edit_refused(EditRefusal::Failed(solidcore_ops::Error::Degenerate)), NetEditRefused::Failed(_)));
    }

    /// A conversion stopped by its caller (cancelled, out of fuel) is passed on as stopped, with its
    /// own code, not as a failure; another failure stays `failed`. A mesh body has no record to
    /// convert: `no_record`.
    #[test]
    fn a_stopped_conversion_is_passed_on_as_stopped_and_a_mesh_has_no_record() {
        use solidcore_ops::surface_cvs::ConvertRefusal;
        use solidcraft_kernel_api::nets::ConvertRefused;
        for e in [solidcore_ops::Error::Cancelled, solidcore_ops::Error::OutOfFuel { op: "convert_faces", spent: 10, limit: 5 }] {
            let words = e.to_string();
            let r = super::convert_refused(ConvertRefusal::Failed(e));
            assert_eq!(r, ConvertRefused::Stopped(words));
            assert_eq!(r.code(), "stopped");
        }
        assert!(matches!(super::convert_refused(ConvertRefusal::Failed(solidcore_ops::Error::Degenerate)), ConvertRefused::Failed(_)));
        let fails = ConvertRefusal::Check { tests: vec!["SmFace::Test #1".into(), "SmEdge::Test #2".into()] };
        let r = super::convert_refused(fails);
        assert_eq!((r.clone(), r.code()), (ConvertRefused::Check("SmFace::Test #1; SmEdge::Test #2".into()), "check"));
        let points = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        let mesh = crate::mesh_body(&points, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
        let r = Solidcore.convert_to_nurbs(&mesh, &[0]).unwrap_err();
        assert_eq!((r.clone(), r.code()), (ConvertRefused::NoRecord, "no_record"));
    }

    /// A converted body is its input with faces on new surfaces: the numbering is the identity, so
    /// the input's colour, split lines (and with them its regularization protection) and unchecked
    /// faces carry over unchanged; the converted face is a spline, the others keep their planes.
    #[test]
    fn a_conversion_keeps_the_body_s_colour_split_lines_and_unchecked_faces() {
        let line = vec![Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)];
        let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0))
            .unwrap()
            .with_color(Some([0.25, 0.5, 0.75]))
            .with_split_lines(Some(std::sync::Arc::new(vec![line.clone()])))
            .with_unchecked_faces(vec![5]);
        assert!(b.regularization_protected);
        let (c, report) = Solidcore.convert_to_nurbs(&b, &[0]).unwrap();
        assert_eq!((report.len(), report[0].face, report[0].now), (1, 0, "spline"));
        assert_eq!(c.color(), Some([0.25, 0.5, 0.75]));
        assert_eq!(c.split_lines().map(|l| l.as_slice()), Some(&[line][..]));
        assert!(c.regularization_protected);
        assert_eq!(c.unchecked_faces(), vec![5]);
        assert_eq!(Solidcore.face_net(&b, 1, MAX_NET_POINTS), Err(NetRefused::NotSpline { kind: "plane" }));
        assert_eq!(Solidcore.face_net(&c, 1, MAX_NET_POINTS), Err(NetRefused::NotSpline { kind: "plane" }));
        assert!(Solidcore.face_net(&c, 0, MAX_NET_POINTS).is_ok());
    }

    /// A cubic wall 10 mm high split level at z = 4: a sheet of two faces, both trims of the wall.
    fn split_wall() -> crate::Body {
        let wave = [[0.0, 0.0], [10.0, 10.0], [20.0, -10.0], [30.0, 0.0]];
        let net = solidcraft_kernel_api::nets::NetInput {
            degree: [3, 1],
            knots: None,
            points: wave.iter().map(|&[x, y]| vec![[x, y, 0.0], [x, y, 10.0]]).collect(),
            weights: None,
        };
        let (wall, _) = Solidcore.sheet_from_net(&net).unwrap();
        let level = <solidcore_record::Plane as solidcraft_geom::PlaneGeom>::new(Vec3::new(0.0, 0.0, 4.0), Vec3::X, Vec3::Y).unwrap();
        let split = crate::split_faces(&wall, &[0], &crate::SplitTool::Plane(level)).unwrap();
        assert_eq!(split.face_count(), 2);
        split
    }

    /// Giving faces surfaces of their own changes no more than the surfaces: the body's colour, its
    /// paint (the opacity, the names and each face's own colour), its split lines and its unchecked
    /// faces are the input's.
    #[test]
    fn own_surfaces_keep_the_body_s_colour_and_paint() {
        let face = |face, color| crate::FacePaint { face, color, opacity: 0.8, name: Some("Accent".into()) };
        let paint = crate::Paint {
            opacity: 0.5,
            faces: vec![face(0, [1.0, 0.0, 0.0]), face(1, [0.0, 0.0, 1.0])],
            name: Some("Body grey".into()),
            layer: Some("Walls".into()),
        };
        let b = split_wall().with_color(Some([0.25, 0.5, 0.75])).with_paint(Some(paint)).with_unchecked_faces(vec![1]);
        let (own, done) = Solidcore.own_surfaces(&b, &[0, 1]).unwrap();
        assert_eq!((done.made, done.left), (vec![0, 1], vec![]));
        let own = own.unwrap();
        assert_eq!(own.color(), Some([0.25, 0.5, 0.75]));
        assert!(b.paint().is_some_and(|p| p.faces.len() == 2));
        assert_eq!(own.paint(), b.paint());
        assert_eq!(own.unchecked_faces(), vec![1]);
        assert_eq!(own.split_lines(), b.split_lines());
        assert!((0..2).all(|f| Solidcore.face_net(&own, f, MAX_NET_POINTS).is_ok_and(|net| !net.trimmed)));
    }

    /// A split along a parameter line keeps the body's colour and paint: both pieces of a red face are
    /// red, the blue face beside it stays blue, and so do they once each has a surface of its own.
    #[test]
    fn a_split_along_a_parameter_line_keeps_the_body_s_colour_and_paint() {
        let face = |face, color| crate::FacePaint { face, color, opacity: 0.8, name: None };
        let (red, blue) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let paint = crate::Paint { opacity: 0.5, faces: vec![face(0, red), face(1, blue)], name: Some("Body grey".into()), layer: None };
        let b = split_wall().with_color(Some([0.25, 0.5, 0.75])).with_paint(Some(paint));
        let net = Solidcore.face_net(&b, 0, MAX_NET_POINTS).unwrap();
        // halfway along the wall's cubic, whichever parameter that is
        let way = usize::from(net.degree[1] == 3);
        let along = [NetDirection::U, NetDirection::V][way];
        let value = 0.5 * (net.knots[way][0] + net.knots[way][net.knots[way].len() - 1]);
        let split = Solidcore.split_at_parameter(&b, 0, along, value).unwrap();
        let mut from = split.from.clone();
        from.sort_unstable();
        assert_eq!(from, [0, 0, 1]);
        let pieces: Vec<usize> = (0..3).filter(|&f| split.from[f] == 0).collect();
        let (own, done) = Solidcore.own_surfaces(&split.body, &pieces).unwrap();
        assert_eq!(done.made, pieces);
        for body in [split.body, own.unwrap()] {
            assert_eq!(body.color(), Some([0.25, 0.5, 0.75]));
            let paint = body.paint().unwrap();
            assert_eq!((paint.opacity, paint.name.as_deref()), (0.5, Some("Body grey")));
            let on: Vec<(usize, [f32; 3])> = paint.faces.iter().map(|f| (f.face, f.color)).collect();
            let want: Vec<(usize, [f32; 3])> = split.from.iter().map(|&was| if was == 0 { red } else { blue }).enumerate().collect();
            assert_eq!(on, want);
        }
    }

    /// A sheet's face its shell uses backward, as a loft's is, keeps its u, v, and sense on a
    /// surface of its own, as in a net edit: the cubic runs along u (4 x 2), as the wall's does.
    #[test]
    fn own_surfaces_keep_a_backward_face_s_directions() {
        let turned = crate::reverse_faces(&split_wall(), &[]).unwrap();
        let (own, done) = Solidcore.own_surfaces(&turned, &[0, 1]).unwrap();
        assert_eq!((done.made, done.left), (vec![0, 1], vec![]));
        let own = own.unwrap();
        for f in 0..2 {
            let was = Solidcore.face_net(&turned, f, MAX_NET_POINTS).unwrap();
            let net = Solidcore.face_net(&own, f, MAX_NET_POINTS).unwrap();
            assert_eq!((was.same_sense, was.degree, was.count, was.trimmed), (Some(false), [3, 1], [4, 2], true));
            assert_eq!((net.same_sense, net.degree, net.count, net.trimmed), (Some(false), [3, 1], [4, 2], false));
            for (i, x) in [0.0_f64, 10.0, 20.0, 30.0].into_iter().enumerate() {
                assert!((0..2).all(|j| net.point(i, j).is_some_and(|p| (p[0] - x).abs() < 1e-9)), "{:?}", net.points);
            }
        }
    }

    /// solidcraft#32946's review: a cancelled or out-of-fuel sheet is passed on as stopped work,
    /// with its own code, not as a failure; another failure, and a surface that is not a spline,
    /// stay `failed`.
    #[test]
    fn a_stopped_sheet_refusal_is_passed_on_as_stopped() {
        use solidcore_ops::net_sheet::NetSheetRefusal;
        use solidcraft_kernel_api::nets::NetSheetRefused;
        for e in [solidcore_ops::Error::Cancelled, solidcore_ops::Error::OutOfFuel { op: "sheet_from_net", spent: 10, limit: 5 }] {
            let r = super::sheet_refused(NetSheetRefusal::Failed(e));
            assert!(matches!(r, NetSheetRefused::Stopped(_)), "{r:?}");
            assert_eq!(r.code(), "stopped");
        }
        assert!(matches!(super::sheet_refused(NetSheetRefusal::Failed(solidcore_ops::Error::Degenerate)), NetSheetRefused::Failed(_)));
        assert!(matches!(super::sheet_refused(NetSheetRefusal::NotSpline), NetSheetRefused::Failed(_)));
    }

    /// solidcraft#32946's review: a valid net under a stopped job is stopped work wherever the
    /// stop falls: before the kernel starts (an already stopped scope) and at each of the
    /// kernel's checks short of the one the sheet is made within, never a failure or a refusal.
    #[test]
    fn a_sheet_stopped_anywhere_is_passed_on_as_stopped() {
        use solidcraft_kernel_api::nets::{NetInput, NetSheetRefused};
        use solidcraft_smlib::stop;
        let net = NetInput {
            degree: [1, 1],
            knots: None,
            points: vec![vec![[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]], vec![[10.0, 0.0, 0.0], [10.0, 10.0, 0.0]]],
            weights: None,
        };
        let stopped = stop::Stop::new();
        stopped.stop();
        let r = stopped.within(|| Solidcore.sheet_from_net(&net));
        assert!(matches!(r, Err(NetSheetRefused::Stopped(_))), "{:?}", r.err());
        for polls in 1..=100_000_u64 {
            let (made, spent) = stop::within_polls(polls, || Solidcore.sheet_from_net(&net));
            match made {
                Ok(_) => {
                    assert!(!spent, "made, yet stopped at check {polls}");
                    assert!(polls > 2, "stopped only before it started");
                    return;
                }
                Err(NetSheetRefused::Stopped(_)) => assert!(spent, "check {polls}"),
                Err(other) => panic!("stopped at check {polls}: {other:?} ({})", other.code()),
            }
        }
        panic!("the sheet was not made within 100000 checks");
    }
}
