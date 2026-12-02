//! `route.check`: what a motion asks of a cable, hose or wire route, on a copy (the design is
//! not changed). The route is its anchors, points on parts as Motion Trace's; the motion is
//! walked once, as a trace walks it, and every anchor is read at each pose: the length between
//! the anchors at every pose (the cut length a cable must cover, and the swing, which is what
//! every cycle flexes it by), and the turn at each anchor the route bends through, with the
//! bend's arc length and reach at the radius the anchor allows (part of #24253).

use serde_json::{Value, json};

use crate::params::bad;
use crate::schema::motion_play::{ContactStop, LoopStop};
use crate::schema::route_check::{MAX_ANCHORS, RouteCheckParams, RouteChecked, RouteLength, RouteTurn, RouteWorst};
use crate::{Result, Session};

pub(crate) const DOC: &str = "anchors: [{occurrence: id|name or occurrence path, point: [x,y,z] world point on it, radius?: mm}…] \
     (2…64, in order along the route); radius?: the bend radius every anchor without its own allows (mm, above 0); study: id|name, \
     or joint: id|name with from and to (degrees for angles, mm for distances, or expressions) and index? (which value, default 0); \
     samples? (2…500, default the study's steps + 1, or 100) → anchors, samples, lengths_mm, length {min_mm, max_mm, swing_mm}, \
     worst {sample, length_mm}, turns [{anchor, max_deg, at_sample, radius_mm?, arc_mm?, bulge_mm?}], stopped_at, stopped_by_loop, \
     stopped_by_contact (the design is not changed)";

/// A bend radius, in mm: above 0, finite and smaller than 1e7, or the message. `None` stays
/// `None`.
fn radius(r: Option<f64>, cmd: &str, what: &str) -> Result<Option<f64>> {
    match r {
        None => Ok(None),
        Some(r) if r.is_finite() && r > 0.0 && r < 1e7 => Ok(Some(r)),
        Some(_) => Err(bad(cmd, format!("{what} must be above 0, in mm (smaller than 1e7)"))),
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

pub(super) fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.check";
    let params: RouteCheckParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    if params.anchors.len() < 2 || params.anchors.len() > MAX_ANCHORS {
        return Err(bad(cmd, format!("`anchors` lists 2…{MAX_ANCHORS} anchors along the route")));
    }
    for anchor in &params.anchors {
        if anchor.occurrence.is_none() || anchor.point.is_none() {
            return Err(bad(cmd, "each anchor needs `occurrence` and `point`"));
        }
    }
    let default_radius = radius(params.radius, cmd, "`radius`")?;
    let radii = params.anchors.iter().map(|a| radius(a.radius, cmd, "an anchor's `radius`")).collect::<Result<Vec<_>>>()?;

    // Every anchor's point, as Motion Trace reads it; the motion is then walked once, as a trace
    // walks it, and every anchor read at each pose. One walk, not one per anchor: 64 anchors
    // over 500 samples solve the joints 500 times, not 32,000, and the samples line up by
    // construction, stopping together where the motion stops short.
    let mut anchored = Vec::with_capacity(params.anchors.len());
    for anchor in &params.anchors {
        let call = json!({
            "occurrence": anchor.occurrence.clone().unwrap_or(Value::Null),
            "point": anchor.point.clone().unwrap_or(Value::Null),
        });
        anchored.push(super::traced_point(s, &call, cmd)?);
    }
    let mut t = s.scratch();
    // Checked from where the parts are placed: moves only shown (an exploded view, a move not
    // captured yet) are not where the joints are solved.
    t.clear_pending_moves();
    let (default, given, mut plan) = super::motion_plan(s, p, cmd)?;
    let n = super::sample_count(p, default.min(super::MAX_TRACE), super::MAX_TRACE, cmd)?;
    let mut sampled: Vec<Vec<[f64; 3]>> = vec![Vec::new(); anchored.len()];
    let mut stop = (None, Value::Null, Value::Null);
    for k in 0..n {
        let want = plan(&mut t, k, n)?;
        let (r, _) = super::drive_with_contact(&mut t, &want, &given)?;
        for (i, (path, local)) in anchored.iter().enumerate() {
            let at = solidcraft_doc::apply_point(&super::path_world(&t, path, cmd)?, *local);
            sampled[i].push([at.x, at.y, at.z]);
        }
        if r["stopped_by_loop"].is_object() || r["stopped_by_contact"].is_object() {
            stop = (Some(k), r["stopped_by_loop"].clone(), r["stopped_by_contact"].clone());
            break;
        }
    }
    let stopped_at = stop.0;
    let stopped_by_loop: Option<LoopStop> = serde_json::from_value(stop.1).map_err(|e| bad(cmd, e.to_string()))?;
    let stopped_by_contact: Option<ContactStop> = serde_json::from_value(stop.2).map_err(|e| bad(cmd, e.to_string()))?;
    let n = sampled.first().map_or(0, Vec::len);
    if n == 0 {
        return Err(bad(cmd, "the motion took no samples"));
    }
    let m = sampled.len();

    let mut lengths = vec![0.0; n];
    for pair in sampled.windows(2) {
        for (length, (a, b)) in lengths.iter_mut().zip(pair[0].iter().zip(&pair[1])) {
            *length += norm(sub(*b, *a));
        }
    }
    let min = lengths.iter().copied().fold(f64::INFINITY, f64::min);
    let max = lengths.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let worst = lengths.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |(k, _)| k);

    let mut turns = Vec::new();
    for i in 1..m - 1 {
        let mut max_turn = f64::NEG_INFINITY;
        let mut at = 0;
        let legs = sampled[i - 1].iter().zip(&sampled[i]).zip(&sampled[i + 1]);
        for (k, ((prev, this), next)) in legs.enumerate() {
            // The turn is the change of travel direction at the anchor: 0 for a route that runs
            // straight through, 180 for one that folds back on itself.
            let v1 = sub(*this, *prev);
            let v2 = sub(*next, *this);
            let (l1, l2) = (norm(v1), norm(v2));
            // Anchors that coincide leave the direction unreadable: read the worst case.
            let turn = if l1 < 1e-9 || l2 < 1e-9 { std::f64::consts::PI } else { (dot(v1, v2) / (l1 * l2)).clamp(-1.0, 1.0).acos() };
            if turn > max_turn {
                max_turn = turn;
                at = k;
            }
        }
        let r = radii[i].or(default_radius);
        turns.push(RouteTurn {
            anchor: i,
            max_deg: max_turn.to_degrees(),
            at_sample: at,
            radius_mm: r,
            arc_mm: r.map(|rad| rad * max_turn),
            bulge_mm: r.map(|rad| rad * (1.0 - (max_turn / 2.0).cos())),
        });
    }

    super::typed_reply(
        cmd,
        RouteChecked {
            anchors: m,
            samples: n,
            lengths_mm: lengths,
            length: RouteLength { min_mm: min, max_mm: max, swing_mm: max - min },
            worst: RouteWorst { sample: worst, length_mm: max },
            turns,
            stopped_at,
            stopped_by_loop,
            stopped_by_contact,
            param_warnings: Vec::new(),
        },
    )
}
