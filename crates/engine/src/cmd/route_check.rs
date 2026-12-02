//! `route.check`: what a motion asks of a cable, hose or wire route, on a copy (the design is
//! not changed). The route is its anchors, points on parts as Motion Trace's; the motion is
//! walked once, as a trace walks it, and every anchor is read at each pose: the length between
//! the anchors at every pose (the cut length a cable must cover, and the swing, which is what
//! every cycle flexes it by), the turn at each anchor the route bends through, with the bend's
//! arc length and reach at the radius the anchor allows, the slack loop a fixed cut length
//! leaves, and the tube around the route's clearance to chosen parts (part of #24253).

use solidcraft_geom::prelude::*;

use serde_json::{Value, json};
use solidcraft_geom::mesh_distance::TriangleSet;
use solidcraft_kernel::api::record::Vec3;

use crate::params::bad;
use crate::schema::motion_play::{ContactStop, LoopStop};
use crate::schema::route_check::{MAX_ANCHORS, RouteCheckParams, RouteChecked, RouteClearance, RouteLength, RoutePose, RouteSlackLoop, RouteTurn};
use crate::{Result, Session};

pub(crate) const DOC: &str = "anchors: [{occurrence: id|name or occurrence path, point: [x,y,z] world point on it, radius?: mm}…] \
     (2…64, in order along the route); radius?: the bend radius every anchor without its own allows (mm, above 0); od?: the cable's \
     outside diameter (mm, above 0), with against: [parts] the tube around the route is checked against (the parts the anchors sit \
     on usually stay out: the cable passes through their glands); cut_length?: the length the cable is cut to (mm, above 0): the \
     spare length at every pose, and the deepest slack loop a span forms with it; budget_s?: seconds the clearance check runs for \
     (above 0, at most 86400; past it it stops with what it found); study: id|name, or joint: id|name with from and to (degrees for \
     angles, mm for distances, or expressions) and index? (which value, default 0); samples? (2…500, default the study's steps + 1, \
     or 100) → anchors, samples, lengths_mm, length {min_mm, max_mm, swing_mm}, worst {sample, length_mm}, shortest {sample, \
     length_mm}, turns [{anchor, max_deg, at_sample, radius_mm?, arc_mm?, bulge_mm?}], stopped_at, stopped_by_loop, \
     stopped_by_contact, excess_mm?, slack_loop? {span, at_sample, depth_mm}?, clearance? {min_mm, at_sample, part, at, \
     stopped_at?} (the design is not changed)";

/// The sides of the tube's cross-section polygon; its chord comes off every clearance gap.
const TUBE_SIDES: usize = 16;
/// Vertices the clearance check places over the whole motion, the tube's and the checked
/// parts', before it stops with what it found: a work budget, as a contact sweep's.
const MAX_PLACED: usize = 500_000_000;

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

/// The route's tube as triangle buffers in world coordinates: a prism along each span, with
/// caps over the anchors. The cross-section polygon sits inside the cable's round surface by
/// its chord, which the clearance takes off again; a bend's outside is chorded across, short of
/// the cable's real reach at a bend — the turn's `bulge_mm` gives the scale of that. Winding is
/// not read: distance queries do not see it.
fn tube(route: &[[f64; 3]], radius: f64) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut positions: Vec<Vec3> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    let at = |centre: Vec3, u: Vec3, v: Vec3, k: usize| {
        let angle = 2.0 * std::f64::consts::PI * k as f64 / TUBE_SIDES as f64;
        let (across, along) = (radius * angle.cos(), radius * angle.sin());
        Vec3::new(centre.x + u.x * across + v.x * along, centre.y + u.y * across + v.y * along, centre.z + u.z * across + v.z * along)
    };
    for pair in route.windows(2) {
        let (a, b) = (Vec3::new(pair[0][0], pair[0][1], pair[0][2]), Vec3::new(pair[1][0], pair[1][1], pair[1][2]));
        // A span of no length adds nothing; the caps of its neighbours cover the anchor.
        let Some(axis) = (b - a).normalized() else { continue };
        let across = if axis.z.abs() < 0.9 { Vec3::new(0.0, 0.0, 1.0) } else { Vec3::new(1.0, 0.0, 0.0) };
        let Some(u) = axis.cross(across).normalized() else { continue };
        let v = axis.cross(u);
        let ring = |centre: Vec3, positions: &mut Vec<Vec3>| {
            for k in 0..TUBE_SIDES {
                positions.push(at(centre, u, v, k));
            }
        };
        let base = positions.len() as u32;
        ring(a, &mut positions);
        ring(b, &mut positions);
        for k in 0..TUBE_SIDES {
            let next = (k + 1) % TUBE_SIDES;
            let (ra, rb) = (base + k as u32, base + TUBE_SIDES as u32 + k as u32);
            let (na, nb) = (base + next as u32, base + TUBE_SIDES as u32 + next as u32);
            triangles.push([ra, rb, nb]);
            triangles.push([ra, nb, na]);
        }
        positions.push(a);
        let cap = positions.len() as u32 - 1;
        for k in 0..TUBE_SIDES {
            triangles.push([cap, base + k as u32, base + ((k + 1) % TUBE_SIDES) as u32]);
        }
        positions.push(b);
        let cap = positions.len() as u32 - 1;
        for k in 0..TUBE_SIDES {
            triangles.push([cap, base + TUBE_SIDES as u32 + ((k + 1) % TUBE_SIDES) as u32, base + TUBE_SIDES as u32 + k as u32]);
        }
    }
    (positions, triangles)
}

/// How far a span of chord `d` bulges when its cable is `length` long (a circular arc): a slack
/// loop's depth. A span of no length, or spare length that dwarfs it, loops at a point: a
/// circle, across its diameter (past a billion to one the bisection's range ends anyway, and
/// the circle is that exact).
fn loop_depth(d: f64, length: f64) -> f64 {
    if d < 1e-9 || length / d > 1e9 {
        return length / std::f64::consts::PI;
    }
    // theta / sin(theta) grows from 1 to infinity on (0, pi): bisect it to length / d.
    let want = length / d;
    let (mut lo, mut hi) = (1e-9, std::f64::consts::PI - 1e-9);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if mid / mid.sin() < want {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let theta = 0.5 * (lo + hi);
    (d / (2.0 * theta.sin())) * (1.0 - theta.cos())
}

/// The clearance check's setup: the tube's size, the parts it is measured against (their
/// tessellations as triangle sets, in their own coordinates), and its budgets.
struct Clearance {
    radius: f64,
    chord: f64,
    bodies: Vec<super::contact_sweep::AgainstBody>,
    sets: Vec<TriangleSet>,
    verts: usize,
    deadline: Option<web_time::Instant>,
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
    let od = radius(params.od, cmd, "`od`")?;
    let cut_length = radius(params.cut_length, cmd, "`cut_length`")?;
    let budget_s = match params.budget_s {
        None => None,
        Some(v) if v > 0.0 && v <= super::analysis::MAX_BUDGET_S => Some(v),
        Some(_) => return Err(bad(cmd, format!("`budget_s` must be a number of seconds above 0, at most {}", super::analysis::MAX_BUDGET_S))),
    };

    // With `od`, the tube around the route is checked against the chosen parts at every pose.
    let clearance = match (od, p.get("against")) {
        (None, None) => None,
        (Some(od), Some(raw)) => {
            // A study that keys configuration switches or parameter overrides rebuilds parts as
            // it plays: the anchors ride placements and stay right, but the checked meshes would
            // be the ones from before the rebuild.
            if p.get("study").is_some() && s.doc.assembly.studies.get(super::study_index(s, p, cmd)?).is_some_and(|m| m.has_model_keys()) {
                return Err(bad(
                    cmd,
                    "clearance does not follow a study that rebuilds parts: give a study without model keys, or drive a `joint` from `from` to `to`",
                ));
            }
            let ids = super::occurrences(s, &json!({"occurrences": raw}), cmd)?;
            let bodies = super::contact_sweep::against_bodies(s, &ids)?;
            if bodies.is_empty() {
                return Err(bad(cmd, "`against` lists no parts with bodies"));
            }
            let verts = bodies.iter().map(|b| b.mesh.positions.len()).sum();
            let sets = bodies.iter().map(|b| TriangleSet::new(&b.mesh)).collect();
            let radius = od / 2.0;
            let chord = radius * (1.0 - (std::f64::consts::PI / TUBE_SIDES as f64).cos());
            let deadline =
                budget_s.and_then(|v| std::time::Duration::try_from_secs_f64(v).ok()).and_then(|d| web_time::Instant::now().checked_add(d));
            Some(Clearance { radius, chord, bodies, sets, verts, deadline })
        }
        _ => return Err(bad(cmd, "give `od` and `against` together: the tube's size, and the parts it is checked against")),
    };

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
    let mut clearance_best: Option<(usize, String, [f64; 3], f64)> = None;
    let mut clearance_work = 0usize;
    let mut clearance_stop: Option<usize> = None;
    for k in 0..n {
        let want = plan(&mut t, k, n)?;
        let (r, _) = super::drive_with_contact(&mut t, &want, &given)?;
        let mut at = Vec::with_capacity(anchored.len());
        for (path, local) in anchored.iter() {
            let point = solidcraft_doc::apply_point(&super::path_world(&t, path, cmd)?, *local);
            at.push([point.x, point.y, point.z]);
        }
        for (column, point) in sampled.iter_mut().zip(&at) {
            column.push(*point);
        }
        if let Some(clearance) = &clearance
            && clearance_stop.is_none()
        {
            // The parts' vertex count stands for each pose's query cost, as a contact sweep's
            // placed vertices stand for its samples; past the budget the check stops.
            clearance_work = clearance_work.saturating_add(at.len() * TUBE_SIDES + clearance.verts);
            if clearance_work > MAX_PLACED || clearance.deadline.is_some_and(|d| web_time::Instant::now() >= d) {
                clearance_stop = Some(k);
            } else {
                let (verts, tris) = tube(&at, clearance.radius);
                for (body, set) in clearance.bodies.iter().zip(&clearance.sets) {
                    let frame = super::contact_sweep::path_frame(&t.doc, &body.path, &body.offset)?;
                    let Some(inverse) = solidcraft_doc::mat_inverse(&frame) else {
                        return Err(bad(cmd, "a checked part's placement is not invertible"));
                    };
                    let tube_set = TriangleSet::try_from_indexed(&verts, &tris, &[], Some(&inverse)).map_err(|e| bad(cmd, e.to_string()))?;
                    if let Some(hit) = set.closest(&tube_set, f64::INFINITY) {
                        let gap = (hit.distance - clearance.chord - body.chord).max(0.0);
                        if clearance_best.as_ref().is_none_or(|&(_, _, _, best)| gap < best) {
                            let point = solidcraft_doc::apply_point(&frame, hit.a);
                            clearance_best = Some((k, body.name.clone(), [point.x, point.y, point.z], gap));
                        }
                    }
                }
            }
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
    let shortest = lengths.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |(k, _)| k);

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

    // With `cut_length`, the spare length at every pose, and the deepest slack loop a span forms
    // with it: every span checked as if it held all the spare length, the worst case.
    let (excess_mm, slack_loop) = match cut_length {
        None => (None, None),
        Some(cut) => {
            let excess: Vec<f64> = lengths.iter().map(|l| cut - l).collect();
            let mut deepest: Option<(usize, usize, f64)> = None;
            for (k, length) in lengths.iter().enumerate() {
                let spare = cut - length;
                if spare <= 0.0 {
                    continue;
                }
                for j in 0..m - 1 {
                    let span = norm(sub(sampled[j + 1][k], sampled[j][k]));
                    let depth = loop_depth(span, span + spare);
                    if deepest.as_ref().is_none_or(|&(_, _, best)| depth > best) {
                        deepest = Some((j, k, depth));
                    }
                }
            }
            (Some(excess), deepest)
        }
    };

    super::typed_reply(
        cmd,
        RouteChecked {
            anchors: m,
            samples: n,
            lengths_mm: lengths,
            length: RouteLength { min_mm: min, max_mm: max, swing_mm: max - min },
            worst: RoutePose { sample: worst, length_mm: max },
            shortest: RoutePose { sample: shortest, length_mm: min },
            turns,
            stopped_at,
            stopped_by_loop,
            stopped_by_contact,
            excess_mm,
            slack_loop: slack_loop.map(|(span, at_sample, depth_mm)| RouteSlackLoop { span, at_sample, depth_mm }),
            clearance: clearance.is_some().then(|| RouteClearance {
                min_mm: clearance_best.as_ref().map(|&(_, _, _, gap)| gap),
                at_sample: clearance_best.as_ref().map(|&(sample, _, _, _)| sample),
                part: clearance_best.as_ref().map(|(_, part, _, _)| part.clone()),
                at: clearance_best.as_ref().map(|&(_, _, at, _)| at),
                stopped_at: clearance_stop,
            }),
            param_warnings: Vec::new(),
        },
    )
}
