//! Evaluation of Move Control Points (`FeatureKind::SurfaceMoveControlPoints`,
//! `kernel::nets::move_net`). The body keeps its name, its faces, edges and their names:
//! only the picked face's surface, and the edges and neighbours a moved boundary row touches, are
//! made again.

use super::*;
use crate::{ControlPointFalloff, ControlPointPicks, FalloffShape, NetCounts, NetKnots};
use kernel::nets::{MAX_NET_POINTS, NetFalloff, NetFalloffShape, NetMove, NetPicks};

/// The largest offset a move takes along each axis, in mm: a control point is not moved farther
/// than a big model is wide.
pub(crate) const MAX_OFFSET_MM: f64 = 1.0e5;

/// The largest falloff radius, in index steps: past it every point of any net the kernel reads
/// moves anyway.
pub(crate) const MAX_FALLOFF_RADIUS: u32 = 4096;

/// Why `points` cannot pick control points of a `net`, or `None` when it can: at least one pick,
/// every index inside the net, a region's ends in order.
pub fn picks_problem(points: &ControlPointPicks, net: NetCounts) -> Option<String> {
    let (u, v) = (net.u, net.v);
    match points {
        ControlPointPicks::Points { points } if points.is_empty() => Some("pick at least one control point".into()),
        ControlPointPicks::Rows { rows } if rows.is_empty() => Some("pick at least one row".into()),
        ControlPointPicks::Columns { columns } if columns.is_empty() => Some("pick at least one column".into()),
        ControlPointPicks::Points { points } => {
            points.iter().find(|[i, j]| *i >= u || *j >= v).map(|[i, j]| format!("control point [{i}, {j}] is past the {u} by {v} net"))
        }
        ControlPointPicks::Rows { rows } => rows.iter().find(|&&i| i >= u).map(|i| format!("row {i} is past the net's {u} rows")),
        ControlPointPicks::Columns { columns } => columns.iter().find(|&&j| j >= v).map(|j| format!("column {j} is past the net's {v} columns")),
        ControlPointPicks::Region { u: [u0, u1], v: [v0, v1] } => {
            if u0 > u1 || v0 > v1 {
                Some("a region's first index must not be past its last".into())
            } else if *u1 >= u || *v1 >= v {
                Some(format!("the region [{u0}..{u1}] by [{v0}..{v1}] is past the {u} by {v} net"))
            } else {
                None
            }
        }
    }
}

/// The kernel's picks for the design's: a region as each of its points.
pub(crate) fn kernel_picks(points: &ControlPointPicks) -> NetPicks {
    let ix = |n: u32| n as usize;
    match points {
        ControlPointPicks::Points { points } => NetPicks::Points(points.iter().map(|&[i, j]| [ix(i), ix(j)]).collect()),
        ControlPointPicks::Rows { rows } => NetPicks::Rows(rows.iter().copied().map(ix).collect()),
        ControlPointPicks::Columns { columns } => NetPicks::Columns(columns.iter().copied().map(ix).collect()),
        ControlPointPicks::Region { u: [u0, u1], v: [v0, v1] } => {
            NetPicks::Points((*u0..=*u1).flat_map(|i| (*v0..=*v1).map(move |j| [ix(i), ix(j)])).collect())
        }
    }
}

/// The kernel's falloff for the design's.
pub(crate) fn kernel_falloff(f: ControlPointFalloff) -> NetFalloff {
    NetFalloff {
        radius: f.radius,
        shape: match f.shape {
            FalloffShape::Linear => NetFalloffShape::Linear,
            FalloffShape::Smooth => NetFalloffShape::Smooth,
        },
    }
}

/// Why the face's net as it is now (`count`, `degree`, `knots`) is not the one the feature was
/// made on, or `None` when it is: the picks are indices into that net, and in another one they
/// would move other points.
pub(crate) fn net_changed(saved: (NetCounts, NetCounts, &NetKnots), count: [usize; 2], degree: [usize; 2], knots: &NetKnots) -> Option<String> {
    let (net, deg, kn) = saved;
    let pair = |n: NetCounts| [n.u as usize, n.v as usize];
    if count != pair(net) {
        return Some(format!("the face's control net is now {} by {} points, not the {} by {} it was picked on", count[0], count[1], net.u, net.v));
    }
    if degree != pair(deg) {
        return Some(format!("the face's surface is now of degree {} by {}, not the {} by {} it was picked on", degree[0], degree[1], deg.u, deg.v));
    }
    if !kn.same(knots) {
        return Some("the face's knots are not the ones its points were picked on".into());
    }
    None
}

/// `SurfaceMoveControlPoints`: the picked control points of the face of `body` at the feature's
/// pick moved in place.
pub(super) fn eval(vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState) -> Result<()> {
    let FeatureKind::SurfaceMoveControlPoints { body, face, net, degree, knots, points, offset, falloff } = &f.kind else {
        return Err(DocError::Invalid("Move Control Points: not a control point move".into()));
    };
    let what = "Move Control Points";
    let mut delta = [0.0; 3];
    for (d, e) in delta.iter_mut().zip(offset) {
        *d = val(vals, e, Kind::Length)?;
    }
    if !delta.iter().all(|d| d.is_finite() && d.abs() <= MAX_OFFSET_MM) {
        return Err(DocError::Invalid(format!("{what}: each offset must be a number of at most {MAX_OFFSET_MM} mm either way")));
    }
    if falloff.is_some_and(|f| f.radius > MAX_FALLOFF_RADIUS) {
        return Err(DocError::Invalid(format!("{what}: the falloff radius must be at most {MAX_FALLOFF_RADIUS}")));
    }
    if let Some(why) = picks_problem(points, *net) {
        return Err(DocError::Invalid(format!("{what}: {why}")));
    }
    let i = st.bodies.iter().position(|b| &b.name == body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
    let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
    let fi = crate::appearance::face_index_at(&mb, face.0).ok_or_else(|| DocError::Invalid(format!("{what}: no face of `{body}` at {}", face.0)))?;
    // The pick was moved onto its named face before the feature runs; a pick that found another
    // face by its geometry is refused, so the points are never moved on a face they were not
    // picked on.
    if let Some(saved) = f.face_names.first().filter(|n| !n.is_empty()) {
        let names = crate::naming::face_names(&mb);
        if names.get(fi) != Some(saved) {
            return Err(DocError::Invalid(format!("{what}: the face `{saved}` the points were picked on is gone; pick the face again")));
        }
    }
    // The picks are indices into the net the feature was made on: when an earlier step gave the
    // face another net, they would move other points, so the feature refuses instead.
    let read = kernel::nets::face_net(&mb.body, fi, MAX_NET_POINTS).map_err(|why| DocError::Invalid(format!("{what}: {why} ({})", why.code())))?;
    let [ku, kv] = read.knots;
    if let Some(why) = net_changed((*net, *degree, knots), read.count, read.degree, &NetKnots { u: ku, v: kv }) {
        return Err(DocError::Invalid(format!("{what}: {why}; pick the points again")));
    }
    let mv = NetMove { face: fi, picks: kernel_picks(points), offset: delta, falloff: falloff.map(kernel_falloff) };
    let (moved, report) = kernel::nets::move_net(&mb.body, &mv).map_err(|why| DocError::Invalid(format!("{what}: {why} ({})", why.code())))?;
    // The kernel's history maps every face and edge to the one it was, only the faces it changed
    // marked modified, so the body keeps its names.
    let remade = mb.remade(mb.traced().then(moved));
    if let Some(slot) = st.bodies.get_mut(i) {
        *slot = remade;
    }
    st.control_point_moves.insert(f.id, report);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BodyName, Expr};

    fn net(u: u32, v: u32) -> NetCounts {
        NetCounts { u, v }
    }

    /// Picks inside the net pass; an empty pick, an index past the net and a region turned round
    /// are each refused, naming what is wrong.
    #[test]
    fn picks_are_checked_against_the_net_they_were_made_on() {
        let n = net(4, 2);
        assert_eq!(picks_problem(&ControlPointPicks::Points { points: vec![[3, 1]] }, n), None);
        assert_eq!(picks_problem(&ControlPointPicks::Rows { rows: vec![0, 3] }, n), None);
        assert_eq!(picks_problem(&ControlPointPicks::Region { u: [1, 2], v: [0, 1] }, n), None);
        let past = picks_problem(&ControlPointPicks::Points { points: vec![[4, 0]] }, n).unwrap_or_default();
        assert!(past.contains("[4, 0]") && past.contains("4 by 2"), "{past}");
        assert!(picks_problem(&ControlPointPicks::Columns { columns: vec![2] }, n).is_some());
        assert!(picks_problem(&ControlPointPicks::Rows { rows: vec![] }, n).is_some());
        assert!(picks_problem(&ControlPointPicks::Region { u: [2, 1], v: [0, 0] }, n).is_some());
        assert!(picks_problem(&ControlPointPicks::Region { u: [0, 1], v: [0, 2] }, n).is_some());
    }

    /// A net of another size, degree or knots than the one the points were picked on is named;
    /// the same net, its knots read back through text, is not.
    #[test]
    fn a_changed_net_is_refused() {
        let knots = NetKnots { u: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], v: vec![0.0, 0.0, 1.0, 1.0] };
        let saved = (net(4, 2), net(3, 1), &knots);
        assert_eq!(net_changed(saved, [4, 2], [3, 1], &knots), None);
        let mut nudged = knots.clone();
        if let Some(k) = nudged.u.get_mut(4) {
            *k = 1.0 + 1e-14;
        }
        assert_eq!(net_changed(saved, [4, 2], [3, 1], &nudged), None, "within the text round trip");
        assert!(net_changed(saved, [5, 2], [3, 1], &knots).is_some_and(|w| w.contains("5 by 2")));
        assert!(net_changed(saved, [4, 2], [2, 1], &knots).is_some_and(|w| w.contains("degree 2 by 1")));
        let mut moved = knots.clone();
        if let Some(k) = moved.u.get_mut(4) {
            *k = 0.9;
        }
        assert!(net_changed(saved, [4, 2], [3, 1], &moved).is_some_and(|w| w.contains("knots")));
    }

    #[test]
    fn translating_the_knot_origin_does_not_hide_a_changed_interior_knot() {
        for start in [0.0, 1e9] {
            let end = start + 1.0;
            let knots = |mid| NetKnots { u: vec![start, start, start, mid, end, end, end], v: vec![0.0, 0.0, 1.0, 1.0] };
            assert!(!knots(start + 0.5).same(&knots(start + 0.5005)));
        }
    }

    /// A region is every point of its rectangle, ends included, row by row.
    #[test]
    fn a_region_is_each_of_its_points() {
        let picks = kernel_picks(&ControlPointPicks::Region { u: [1, 2], v: [0, 1] });
        assert_eq!(picks, NetPicks::Points(vec![[1, 0], [1, 1], [2, 0], [2, 1]]));
    }

    /// The feature saves as `surface_move_control_points` with its picks tagged by kind, leaves
    /// out a missing falloff, and reads back the same.
    #[test]
    fn a_move_saves_and_reads_back() {
        let kind = FeatureKind::SurfaceMoveControlPoints {
            body: BodyName::from("Sheet".to_string()),
            face: crate::FacePick(cad_values::Vec3::new(15.0, 0.0, 10.0)),
            net: net(4, 2),
            degree: net(3, 1),
            knots: NetKnots { u: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], v: vec![0.0, 0.0, 1.0, 1.0] },
            points: ControlPointPicks::Rows { rows: vec![1] },
            offset: [Expr::new("0"), Expr::new("0"), Expr::new("5")],
            falloff: None,
        };
        let saved = serde_json::to_value(&kind).unwrap_or_default();
        assert_eq!(saved["type"], "surface_move_control_points", "{saved}");
        assert_eq!(saved["points"], serde_json::json!({"kind": "rows", "rows": [1]}), "{saved}");
        assert!(saved.get("falloff").is_none(), "{saved}");
        let back: FeatureKind = serde_json::from_value(saved).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(back, kind);
        assert_eq!(kind.face_body(), Some("Sheet"));
    }
}
