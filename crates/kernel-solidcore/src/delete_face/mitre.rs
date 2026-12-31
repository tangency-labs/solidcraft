//! The curved strip of a chamfer round a corner, taken off by its two flat neighbours running on
//! until they meet.
//!
//! A chamfer round a rounded corner is flat, curved, flat. With the curved strip gone the planes
//! of the flat ones meet in a mitre line, as a chamfer round a sharp corner has. That line runs
//! from the face the chamfer was cut from down to the round of the corner, which ends in the two
//! planes' sections of it. At an inside corner this is the only way to close the gap with the
//! faces beside it: the walls there run away from the flat strips' planes, so no strip could run
//! on to a sharp edge between wall and top.

use super::one_face::{Edges, Taken, without};
use super::*;

/// The faces round strip `d`, and its corners: the flat strips either side, each with its corner
/// on the top and on the round, then the top and the round.
struct Bend {
    flats: [Flat; 2],
    top: (usize, (Vec3, f64)),
    round: (usize, Wrap),
}

struct Flat {
    face: usize,
    plane: (Vec3, f64),
    on_top: u32,
    on_round: u32,
}

/// [`Bend`] of face `d`, where it is a curved strip with four edges: two opposite ones on planes,
/// one on a plane between them and the last on a cylinder.
fn bend(asm: &Assembly, rec: &Brep, d: usize) -> Option<Bend> {
    if !matches!(surf_of(rec, d), Some(Surf::Cone { .. }) | None) {
        return None;
    }
    let [outline] = &asm.faces.get(d)?.as_ref()?.loops[..] else { return None };
    let across = |u: &AUse| match faces_of(rec.edges.get(u.edge as usize)?)[..] {
        [a, b] if a == d => Some(b),
        [a, b] if b == d => Some(a),
        _ => None,
    };
    let sides = outline.iter().map(|u| Some((across(u)?, asm.edges.get(u.edge as usize)?.vertices))).collect::<Option<Vec<_>>>()?;
    let sides: [(usize, [u32; 2]); 4] = sides.try_into().ok()?;
    if sides.iter().map(|s| s.0).collect::<BTreeSet<_>>().len() != 4 {
        return None;
    }
    let round = |f: usize| match surf_of(rec, f) {
        Some(Surf::Cylinder { o, a, r, .. }) => Some(Wrap { origin: arr(o), axis: arr(a), radius: r }),
        _ => None,
    };
    let plane = |f: usize| match surf_of(rec, f) {
        Some(Surf::Plane { n, d }) => Some((n, d)),
        _ => None,
    };
    let at = sides.iter().position(|s| round(s.0).is_some())?;
    let side = |i: usize| sides.get((at + i) % 4).copied();
    let (wall, one, top, other) = (side(0)?, side(1)?, side(2)?, side(3)?);
    let shared = |a: [u32; 2], b: [u32; 2]| a.into_iter().find(|v| b.contains(v));
    let flat = |s: (usize, [u32; 2])| Some(Flat { face: s.0, plane: plane(s.0)?, on_top: shared(s.1, top.1)?, on_round: shared(s.1, wall.1)? });
    Some(Bend { flats: [flat(one)?, flat(other)?], top: (top.0, plane(top.0)?), round: (wall.0, round(wall.0)?) })
}

/// The ends of the mitre line: on the top, and on the round, the nearest to the corners there.
fn mitre(asm: &Assembly, b: &Bend, tol: f64) -> Option<(Vec3, Vec3)> {
    let [one, other] = &b.flats;
    let (n, d) = b.top.1;
    let high = corner_of(one.plane, other.plane, (n, d))?;
    let (p, q) = (asm.point(one.on_round)?, asm.point(other.on_round)?);
    let level = corner_of(one.plane, other.plane, (n, solidcore_ops::measure::distance_along([0.0; 3], arr(n), arr(p))))?;
    let length = level.dist(high);
    if length <= tol {
        return None;
    }
    let far = |x: &Vec3| x.dist(p) + x.dist(q);
    let hits = b.round.1.line_hits(arr(high), arr((level - high) * (1.0 / length)), tol);
    let low = hits.into_iter().map(Vec3::from).min_by(|a, b| far(a).total_cmp(&far(b)))?;
    (low.dist(high) > tol).then_some((high, low))
}

/// The body with curved strip `d` gone and its flat neighbours run on to a mitre, checked. `None`
/// where it is no such strip, or they do not close the gap.
pub(super) fn heal(body: &Body, rec: &Brep, d: usize) -> Result<Option<Body>> {
    let size = body.size().max(1e-9);
    let asm = Assembly::keeping_vertex_loops(rec)?;
    let Some(b) = bend(&asm, rec, d) else { return Ok(None) };
    let Some((high, low)) = mitre(&asm, &b, size * 1e-6) else { return Ok(None) };
    let moved: HashMap<u32, Vec3> = b.flats.iter().map(|f| (f.on_top, high)).collect();
    // Between a flat strip's corner on the round and the mitre, the strip's plane's section.
    let section = |edges: &mut Edges, flat: &Flat, x: Vec3, y: Vec3| match b.round.1.plane_section(arr(flat.plane.0), arr(x), arr(y), size * 1e-7) {
        Some(curve) => edges.shared.conic(edges.asm, x, y, curve).map(Some),
        None => Ok(None),
    };
    without(body, rec, asm, Taken { faces: &BTreeSet::from([d]), ends: &[] }, &moved, |edges, face, _, [(va, from), (vb, to)]| {
        if face == b.top.0 {
            // both ends go to the mitre's
            return Ok(Some(Vec::new()));
        }
        let made = if face == b.round.0 {
            let [Some(first), Some(last)] = [va, vb].map(|v| b.flats.iter().find(|f| f.on_round == v)) else { return Ok(None) };
            [section(edges, first, from, low)?, section(edges, last, low, to)?]
        } else {
            let Some(flat) = b.flats.iter().find(|f| f.face == face) else { return Ok(None) };
            if va == flat.on_round {
                [section(edges, flat, from, low)?, Some(edges.shared.line(edges.asm, low, high)?)]
            } else {
                [Some(edges.shared.line(edges.asm, high, low)?), section(edges, flat, low, to)?]
            }
        };
        Ok(made.into_iter().collect())
    })
}
