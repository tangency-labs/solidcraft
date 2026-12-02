//! `route.check`: what a motion asks of a cable, hose or wire route, on a copy (the design is
//! not changed). The route is its anchors, points on parts as Motion Trace's; each is sampled
//! over the motion as a trace is, and the check reads the samples together: the length between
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

/// The motion keys Route Check passes to each anchor's trace, as Motion Trace reads them.
const MOTION_KEYS: [&str; 6] = ["study", "joint", "from", "to", "index", "samples"];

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

    // Each anchor is sampled over the same motion as a trace is, so the samples align; a motion
    // that stops short stops every anchor's trace at the same sample.
    let mut sampled: Vec<Vec<[f64; 3]>> = Vec::with_capacity(params.anchors.len());
    let mut stopped_at: Option<usize> = None;
    let mut stopped_by_loop: Option<LoopStop> = None;
    let mut stopped_by_contact: Option<ContactStop> = None;
    for anchor in &params.anchors {
        let mut call = json!({});
        for key in MOTION_KEYS {
            if let Some(v) = p.get(key) {
                call[key] = v.clone();
            }
        }
        call["occurrence"] = anchor.occurrence.clone().unwrap_or(Value::Null);
        call["point"] = anchor.point.clone().unwrap_or(Value::Null);
        let (points, run) = super::sample_trace(s, &call, cmd)?;
        if stopped_by_loop.is_none() {
            stopped_by_loop = run.stopped_by_loop;
        }
        if stopped_by_contact.is_none() {
            stopped_by_contact = run.stopped_by_contact;
        }
        stopped_at = match (stopped_at, run.stopped_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, b) => b,
        };
        sampled.push(points.iter().map(|v| [v.x, v.y, v.z]).collect());
    }
    let n = sampled.iter().map(Vec::len).min().unwrap_or(0);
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
            let v1 = sub(*prev, *this);
            let v2 = sub(*next, *this);
            let (l1, l2) = (norm(v1), norm(v2));
            // Two anchors at one point: the route folds back on itself there.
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
