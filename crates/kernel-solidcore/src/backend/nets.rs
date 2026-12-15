//! solidcore's control nets ([`ControlNets`]): `solidcore_ops::surface_cvs::face_surface_net` on
//! the body's record, its answer copied into the interface's types.

use cad_geom::vec_geom::Vec3Geom;
use solidcore_ops::surface_cvs::{
    CreaseRun as OpsRun, Direction, FaceNet as OpsNet, GapTrend as OpsTrend, KnotCheck as OpsKnots, KnotSkip as OpsSkip, NetCheck as OpsCheck,
    NetRefusal, RemovedKnot as OpsRemoved, face_net_check, face_surface_net,
};
use solidcore_ops::surface_cvs::{Falloff as OpsFalloff, Picks as OpsPicks, Shape as OpsShape, move_face_net};
use solidcraft_kernel_api::nets::{
    CreaseRun, GapLaw, GapOutlier, GapTrend, KnotCheck, KnotSkip, MAX_NET_POINTS, NearPair, NetCheck, NetDirection, NetFalloffShape, NetMove,
    NetMoveRefused, NetMoved, NetPicks, RemovedKnot, RunGap,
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

/// The interface's picks as solidcore's.
fn picks(p: &NetPicks) -> OpsPicks {
    match p {
        NetPicks::Points(v) => OpsPicks::Cvs(v.iter().map(|&[i, j]| (i, j)).collect()),
        NetPicks::Rows(v) => OpsPicks::Rows(v.clone()),
        NetPicks::Columns(v) => OpsPicks::Columns(v.clone()),
    }
}

/// `body` with the control points `mv` picks moved (`surface_cvs::move_face_net` on its record) and what moved,
/// taken back as a body whose faces and edges are the input's, each in its place: its history the
/// identity, each face whose record the move changed (the moved face, a neighbour whose edge or
/// pcurves followed it) modified.
fn move_body(body: &Body, mv: &NetMove) -> Result<(Body, NetMoved), NetMoveRefused> {
    if body.is_mesh() {
        return Err(NetMoveRefused::Net(NetRefused::NoRecord));
    }
    // the face's own refusal first (not a spline, trimmed, periodic), in the interface's words
    let read = crate::guard("control net", || Ok(face_surface_net(body.record(), mv.face, MAX_NET_POINTS)))
        .map_err(|_| NetMoveRefused::Net(NetRefused::Unreadable))?;
    let read = read.map_err(|r| NetMoveRefused::Net(refused(r)))?;
    if let Some(why) = read.edit_refusal() {
        return Err(NetMoveRefused::Net(refused(why)));
    }
    // net_weights scans every pick for each point. Regions expand to individual picks,
    // and saved designs can bypass the command's list limit.
    let picks_len = match &mv.picks {
        NetPicks::Points(v) => v.len(),
        NetPicks::Rows(v) | NetPicks::Columns(v) => v.len(),
    };
    if picks_len.saturating_mul(read.net.points.len()) > 1 << 24 {
        return Err(NetMoveRefused::Refused("too many control points for this net; select a smaller region or use rows or columns".into()));
    }
    let falloff = mv.falloff.map(|f| OpsFalloff {
        radius: f.radius,
        shape: match f.shape {
            NetFalloffShape::Linear => OpsShape::Linear,
            NetFalloffShape::Smooth => OpsShape::Smooth,
        },
    });
    let ops_picks = picks(&mv.picks);
    let made = crate::guard("control point move", || Ok(move_face_net(body.record(), mv.face, &ops_picks, mv.offset, falloff)))
        .map_err(|e| NetMoveRefused::Refused(e.to_string()))?;
    let record = made.map_err(|e| match e {
        solidcore_ops::Error::Argument => NetMoveRefused::Argument,
        e => NetMoveRefused::Refused(e.to_string()),
    })?;
    let failed = |e: crate::KernelError| NetMoveRefused::Refused(e.to_string());
    let smlib = solidcraft_smlib::Brep::from_record(&record, true).map_err(|e| failed(crate::smlib_error("control point move: SMLib", e)))?;
    let (result, order) = crate::native::body_from_smlib_ordered(&smlib).map_err(failed)?;
    // The topology is the body's own, so the order is the body's: anything else is a failure,
    // not a result with no history.
    let kept = order.is_some_and(|o| o.faces.iter().enumerate().all(|(i, f)| i == *f) && o.edges.iter().enumerate().all(|(i, e)| i == *e));
    if !kept || result.face_count() != body.face_count() || result.edge_count() != body.edge_count() {
        return Err(NetMoveRefused::Refused("the moved body's faces or edges are not the input's".into()));
    }
    let mut history = <crate::history::History as crate::history::BodyHistory>::identity(body);
    let mut changed_faces = Vec::new();
    for (i, (before, after)) in body.record().faces.iter().zip(&record.faces).enumerate() {
        if before != after
            && let Some(f) = history.faces.get_mut(i)
        {
            f.change = crate::history::Change::Modified;
            changed_faces.push(i);
        }
    }
    // what moved: the face's net before and after, point by point
    let after = crate::guard("moved control net", || Ok(face_surface_net(&record, mv.face, MAX_NET_POINTS)))
        .map_err(failed)?
        .map_err(|r| NetMoveRefused::Refused(refused(r).to_string()))?;
    let (mut moved_points, mut largest_move) = (0usize, 0.0f64);
    for (a, b) in read.net.points.iter().zip(&after.net.points) {
        let d = solidcore_record::Vec3::from(*a).dist((*b).into());
        if d > 0.0 {
            moved_points += 1;
            largest_move = largest_move.max(d);
        }
    }
    let report = NetMoved { face: mv.face, moved_points, largest_move, changed_faces };
    Ok((result.with_history(history, &[body]).map_err(failed)?, report))
}

impl ControlNets for Solidcore {
    fn move_net(&self, body: &Body, mv: &NetMove) -> Result<(Body, NetMoved), NetMoveRefused> {
        move_body(body, mv)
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
    use solidcraft_kernel_api::nets::MAX_NET_POINTS;
    use solidcraft_kernel_api::{ControlNets, NetRefused};

    use crate::backend::Solidcore;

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
}
