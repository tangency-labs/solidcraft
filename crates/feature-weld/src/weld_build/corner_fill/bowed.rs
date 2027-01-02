//! The face over a corner's fill that [`super::faced`] does not lay (#24180 W112, step 3): between bends
//! alike that end torn, round or slanted, whose sheets turn away from the corner, or that meet at a
//! corner that is not square, that are cut in steps, and between two bends of different radii. What does not come out as one body of the
//! volume it should have is not laid: the fill then stays flush, and is told.

use cad_geom::bend_corner::{BendSkin, CrownedSkin, mitre_lean};
use cad_geom::det::DetMath;
use solidcraft_geom::bspline::{HPoint, NurbsSurface};
use solidcraft_geom::spline_space::{Cond, Interpolant};
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, extrude_planar_regions};

use super::super::relief;
use super::super::{ReliefFace, cross, dot, vadd, vscale, vsub, vunit};
use super::{ALIKE, Arm, Carried, P3, SAME, TOUCH, Turned, arc, at, ended, inner_arc, joined, lines, missing_of, swept};

/// Steps round a bend and along it that a spline face is read at.
const STEPS: u32 = 12;

fn op(a: &Body, b: &Body, op: BoolOp) -> Option<Body> {
    solidcraft_kernel::boolean(a, b, op).ok().flatten()
}

/// How far the face stands off the flush fill at most (below 0: into it), and whether it leaves the
/// sheets level at its toes.
pub(super) fn rise_of(face: ReliefFace) -> (f64, bool) {
    match face {
        ReliefFace::Convex(h) => (h, false),
        ReliefFace::Concave(h) => (-h, false),
        ReliefFace::Blended(h) => (h, true),
    }
}

/// Whether both bends have one outside radius and turn as far.
fn like([p, q]: &[Carried; 2]) -> bool {
    (p.arm.radii[1] - q.arm.radii[1]).abs() < SAME && (p.turn - q.turn).abs() < ALIKE
}

/// How high a face may stand over `bends`, for what it may at a square corner between two bends as the smaller one
/// ([`relief::fitted`]): half as high as it is long from where it starts to its crease, halfway round each bend. `None`
/// where the bends run side by side.
pub(super) fn reach(bends: &[Carried; 2], turned: Turned) -> Option<f64> {
    let [p, q] = bends;
    // (turned away from the corner, bends sharp inside stand out there in an edge: nothing round to bow)
    if turned == Turned::Out && bends.iter().any(|c| c.arm.radii[0] < SAME) {
        return None;
    }
    // (past the corner the mitre's lean is that run; turned away from it the bends stop short of the mitre, and the lean
    // is what they lack to the corner)
    if turned == Turned::In && like(bends) {
        return mitre_lean(p.arm.w, [p.along, q.along]);
    }
    let run = |c: &Carried, other: &Carried| {
        let face = crowned([c, other], turned, 0.0, false);
        Some((face.crease(c.turn / 2.0)? - face.start).max(0.0))
    };
    let least = bowed_skin(p, turned).0.min(bowed_skin(q, turned).0);
    Some(std::f64::consts::SQRT_2 * run(p, q)?.min(run(q, p)?) / least)
}

/// `flush`, the corner of `body` between `bends`, under the `face` asked for.
pub(super) fn faced(body: &Body, flush: &Body, bends: &[Carried; 2], turned: Turned, face: ReliefFace, far: f64) -> Option<Body> {
    let whole = |laid: &Body| laid.open_edge_count().ok() == Some(0) && laid.lumps().is_ok_and(|lumps| lumps.len() == 1);
    // (ends cut in steps are no one line a face could start at)
    let alike = if like(bends) && bends.iter().all(|c| c.arm.faces.len() == 1) { between_like(body, flush, bends, turned, face, far) } else { None };
    alike.filter(whole).or_else(|| between_any(body, flush, bends, turned, face, far).filter(whole))
}

/// The prism over `outline`, points (along `x`, along `y`) from `o`, from `from` to `to` along `z`.
pub(super) fn prism(o: P3, [x, y, z]: [P3; 3], outline: &[[f64; 2]], [from, to]: [f64; 2]) -> Option<Body> {
    let frame = Plane { origin: Vec3::from(o), x: Vec3::from(x), y: Vec3::from(y) };
    let outer = Loop2::polygon(&outline.iter().map(|&[a, b]| Vec2::new(a, b)).collect::<Vec<_>>());
    let (from, to) = if dot(cross(x, y), z) > 0.0 { (from, to) } else { (-to, -from) };
    extrude_planar_regions(&frame, &[Region2 { outer, holes: Vec::new() }], from, to).ok()
}

/// The point of `c`'s axis where the other bend's base starts.
pub(super) fn crossing_of(c: &Carried) -> P3 {
    vadd(c.arm.origin, vscale(c.arm.w, c.crossing - dot(c.arm.origin, c.arm.w)))
}

/// A spline face through the grid `place(u, v)`.
pub(super) fn sheet_through(us: &[f64], vs: &[f64], place: impl Fn(usize, usize) -> P3) -> Option<Body> {
    let spline = |at: &[f64]| Interpolant::lowest(at.iter().map(|&t| Cond { t, der: 0 }).collect(), *at.first()?, *at.last()?).ok();
    let (by_u, by_v) = (spline(us)?, spline(vs)?);
    let row = |i: usize| by_v.fit(&(0..vs.len()).map(|j| Vec3::from(place(i, j))).collect::<Vec<_>>()).ok();
    let nets: Vec<Vec<Vec3>> = (0..us.len()).map(row).collect::<Option<_>>()?;
    let mut ctrl = Vec::new();
    for j in 0..vs.len() {
        let line: Vec<Vec3> = nets.iter().map(|net| net[j]).collect();
        ctrl.extend(by_u.fit(&line).ok()?.into_iter().map(|p| HPoint::weighted(p, 1.0)));
    }
    let knots = [by_u.space().knots().to_vec(), by_v.space().knots().to_vec()];
    solidcraft_kernel::nurbs_sheet(&NurbsSurface::from_homogeneous([3, 3], knots, ctrl).ok()?).ok()
}

/// The piece of `body` parted by `sheet` that holds `inside`.
pub(super) fn piece(body: &Body, sheet: &Body, inside: P3) -> Option<Body> {
    let pieces = solidcraft_kernel::split_body_by_sheet_where_it_cuts(body, sheet, 0).ok()??;
    pieces.into_iter().find(|b| b.contains(inside.into()))
}

/// The skin of `c`'s bend that stands out at the corner and is bowed, and the way off it out of the
/// metal: the bend's outside, where the sheets turn away from the corner its inside.
fn bowed_skin(c: &Carried, turned: Turned) -> (f64, f64) {
    let [r, big] = c.arm.radii;
    if turned == Turned::In { (big, 1.0) } else { (r, -1.0) }
}

/// The point `s` along `c`'s axis from the crossing, `rho` from it, `phi` round it from the wall's start.
fn on_bend(c: &Carried, s: f64, rho: f64, phi: f64) -> P3 {
    let base = c.turn - phi;
    let round = vadd(vscale(c.along, -base.det_sin()), vscale(c.down, base.det_cos()));
    vadd(crossing_of(c), vadd(vscale(c.arm.w, s), vscale(round, rho)))
}

/// Round `c`'s bend in [`STEPS`] from the wall's start to the base.
fn rounds(c: &Carried) -> Vec<f64> {
    (0..=STEPS).map(|k| c.turn * f64::from(k) / f64::from(STEPS)).collect()
}

/// Where `c`'s bend ends along its axis from the crossing, at each of [`rounds`]: on the skin bowed, the
/// other one and halfway between: on its flat end, else read off the end's own face by a ray along the
/// bend, a hair inside the sheet and the bend's stretch. `lean` as [`half`]'s.
fn ends_of(body: &Body, c: &Carried, turned: Turned, lean: f64) -> Option<Vec<[f64; 3]>> {
    let (arm, [r, big], (skin, side)) = (c.arm, c.arm.radii, bowed_skin(c, turned));
    let end = |rho: f64, phi: f64| -> Option<f64> {
        if let Some(n) = arm.flat {
            let (on, slope) = (*arm.end.first()?, dot(arm.w, n));
            return (slope.abs() > SAME).then(|| dot(vsub(on, on_bend(c, 0.0, rho, phi)), n) / slope);
        }
        let (rho, phi) = (rho.clamp(r + SAME, big - SAME), phi.clamp(SAME, c.turn - SAME));
        let from = side * lean * rho * (c.turn - phi).det_sin() + (big - r) / 2.0;
        let hits = body.face_hits_by_ray(on_bend(c, from, rho, phi), vscale(arm.w, -1.0)).ok()?;
        hits.iter().filter(|h| arm.faces.contains(&h.face)).map(|h| from - h.distance).reduce(f64::max)
    };
    rounds(c).into_iter().map(|phi| Some([end(skin, phi)?, end(r + big - skin, phi)?, end(f64::midpoint(r, big), phi)?])).collect()
}

/// `bend` carried from its `ends` ([`ends_of`]) to the mitre under its own bowed skin, and the volume the
/// bow adds to the flush fill. The skin stands `rise · f(u) · g(φ)` off the bend: `φ` runs from the
/// wall's start to the base, `g` half a sine wave over it, `u` from where the bend really ends there (0) to
/// the crease on the mitre (1), `f` as `relief_half`'s. The mitre stands `lean` as far along the bend as
/// it does at a square corner ([`mitre_lean`]).
fn half(bend: &Carried, ends: &[[f64; 3]], turned: Turned, [rise, lean]: [f64; 2], blended: bool, far: f64) -> Option<(Body, f64)> {
    let (arm, turn, c) = (bend.arm, bend.turn, crossing_of(bend));
    let ([r, big], w, wall, (skin, side)) = (arm.radii, arm.w, vscale(bend.along, -1.0), bowed_skin(bend, turned));
    // (how far along the bend the mitre is, for each millimetre off its axis)
    let to_mitre = |phi: f64| lean * (turn - phi).det_sin();
    let place = |s: f64, rho: f64, phi: f64| on_bend(bend, s, rho, phi);
    let round = rounds(bend);
    // (past the wall's start and the base the end runs on as it comes there)
    let past = |k: usize| -> Option<[f64; 2]> {
        let (a, b) = (*ends.first()?, *ends.get(1)?);
        let (y, z) = (*ends.last()?, *ends.get(ends.len().checked_sub(2)?)?);
        let on = 0.1 * f64::from(STEPS) / turn;
        Some([a[k] - (b[k] - a[k]) * on, y[k] + (y[k] - z[k]) * on])
    };
    let ext: Vec<f64> = std::iter::once(-0.1).chain(round.iter().copied()).chain([turn + 0.1]).collect();
    let run = |k: usize| -> Option<Vec<f64>> {
        let [first, last] = past(k)?;
        Some(std::iter::once(first).chain(ends.iter().map(|e| e[k])).chain([last]).collect())
    };
    let (toes, others) = (run(0)?, run(1)?);
    let wave = |phi: f64| (std::f64::consts::PI * phi.min(turn * (1.0 - 1e-6)) / turn).det_sin();
    let crease = |phi: f64| side * (skin + side * rise * wave(phi)) * to_mitre(phi.min(turn * (1.0 - 1e-6)));
    let bow = |t: f64, long: f64| {
        let u = (t / long.max(1e-9)).min(1.0);
        if blended { u.max(0.0) * u.max(0.0) * (3.0 - 2.0 * u) } else { u * (2.0 - u.max(0.0)) }
    };
    // (past the base as at it: where the end meets the mitre there, the way between them is none, and the toe run on past
    // it made the face there stand 5 m off, W672)
    let lift = |j: usize, t: f64| rise * wave(ext[j]) * bow(t, crease(ext[j]) - toes[j.min(round.len())]);
    let longest = (1..=round.len()).map(|j| crease(ext[j]) - toes[j]).fold(0.0, f64::max);
    if longest <= TOUCH {
        return None;
    }

    // the bend's own ring, a little past the skin, up to the mitre
    let room = 1.5 * rise.abs();
    let [low, high] = if turned == Turned::In { [r, big + room] } else { [r - room, big] };
    let first = ends.iter().flatten().copied().fold(f64::INFINITY, f64::min);
    let square = arm.flat.is_some_and(|n| dot(n, w).abs() > 1.0 - ALIKE);
    let start = if square { first } else { first - (big - r) };
    let mut outline = vec![arc(high, 0.0, turn)];
    outline.extend(lines(&[at(high, turn, 0.0), at(low, turn, 0.0)]));
    outline.extend(inner_arc(low, turn, -turn));
    outline.extend(lines(&[at(low, 0.0, 0.0), at(high, 0.0, 0.0)]));
    let ring = swept(bend, outline, bend.crossing + start, bend.crossing + 1.2 * lean.max(1.0) * high)?;
    let (behind, aslant) = (-(1.0 + lean) * far, side * lean * far);
    let own = [[behind, -far], [-aslant, -far], [aslant, far], [behind, far]];
    let mut solid = op(&ring, &prism(c, [w, wall, bend.down], &own, [-far, far])?, BoolOp::Intersect)?;

    // a point well inside: halfway along, by the skin that is not bowed
    let (k, mid) = (round.len() / 2, turn / 2.0);
    let by = r + big - skin + side * (0.05 * (big - r)).min(0.1);
    let (from, to) = (ends[k][1], side * by * to_mitre(mid));
    if to - from <= SAME {
        return None;
    }
    let inside = place(f64::midpoint(from, to), by, mid);
    if !square {
        solid = match arm.flat {
            Some(n) => {
                let x = vunit(cross(n, bend.down)).or_else(|| vunit(cross(n, wall)))?;
                let behind = [[-far, -far], [far, -far], [far, far], [-far, far]];
                op(&solid, &prism(*arm.end.first()?, [x, cross(n, x), n], &behind, [-far, 0.0])?, BoolOp::Cut)?
            }
            None => {
                // the end's face run on past the sheet both ways: straight on through its two skins
                let across = [0.5 * r, r, f64::midpoint(r, big), big, big + 2.0 * rise.abs() + 0.1 * (big - r)];
                let (at_in, at_out) = if turned == Turned::In { (&others, &toes) } else { (&toes, &others) };
                let s = |i: usize, j: usize| {
                    let straight = at_in[j] + (at_out[j] - at_in[j]) * (across[i] - r) / (big - r);
                    // (as far off that as the middle of the sheet reads, none at both skins)
                    let bent = ends.get(j.wrapping_sub(1)).map_or(0.0, |e| e[2] - f64::midpoint(at_in[j], at_out[j]));
                    if i == 2 { straight + bent } else { straight }
                };
                piece(&solid, &sheet_through(&across, &ext, |i, j| place(s(i, j), across[i], ext[j]))?, inside)?
            }
        };
    }
    let runs: Vec<f64> = std::iter::once(-0.1 * skin)
        .chain((0..=2 * STEPS).map(|k| (1.05 * longest + rise.abs() * lean.max(1.0)) * f64::from(k) / f64::from(2 * STEPS)))
        .collect();
    let bowed = sheet_through(&runs, &ext, |i, j| place(toes[j] + runs[i], skin + side * lift(j, runs[i]), ext[j]))?;
    let solid = piece(&solid, &bowed, inside)?;

    // what the bow adds, on the same grid: at (s, φ) from one skin to the other, on this side of the mitre
    let mut adds = 0.0;
    for j in 1..=round.len() {
        let run = to_mitre(ext[j]);
        let long = (side * skin * run).max(crease(ext[j])) - toes[j];
        let n = 4 * STEPS;
        let step = long.max(0.0) / f64::from(n);
        let share = if j == 1 || j == round.len() { 0.5 } else { 1.0 };
        for k in 0..n {
            let t = (f64::from(k) + 0.5) * step;
            let mitre = side * (toes[j] + t) / run.max(ALIKE);
            let now = skin + side * lift(j, t);
            let slice = if turned == Turned::In {
                let m = mitre.max(0.0);
                now.max(m) * now.max(m) - skin.max(m) * skin.max(m)
            } else {
                let m = mitre.clamp(0.0, big);
                skin.min(m) * skin.min(m) - now.min(m) * now.min(m)
            };
            adds += share * step * slice / 2.0 * turn / f64::from(STEPS);
        }
    }
    Some((solid, adds))
}

/// Between two bends alike: each bend's own [`half`], the second the first's mirror image where they end
/// alike, and `flush`'s metal in the base beside them.
fn between_like(body: &Body, flush: &Body, bends: &[Carried; 2], turned: Turned, face: ReliefFace, far: f64) -> Option<Body> {
    let [p, q] = bends;
    let (rise, blended) = rise_of(face);
    let lean = mitre_lean(p.arm.w, [p.along, q.along])?;
    let ends = [ends_of(body, p, turned, lean)?, ends_of(body, q, turned, lean)?];
    let (one, adds) = half(p, &ends[0], turned, [rise, lean], blended, far)?;
    let alike = ends[0].iter().flatten().zip(ends[1].iter().flatten()).all(|(a, b)| (a - b).abs() < SAME);
    let mirrored = if alike { relief::with_its_image(&one, crossing_of(p), vsub(p.arm.w, q.arm.w)) } else { None };
    let (bent, adds) = match mirrored {
        Some(both) => (both, 2.0 * adds),
        None => {
            let (two, more) = half(q, &ends[1], turned, [rise, lean], blended, far)?;
            (op(&one, &two, BoolOp::Union)?, adds + more)
        }
    };
    let laid = if p.base <= 0.0 && q.base <= 0.0 {
        bent
    } else {
        // (back along both axes from where they cross, whatever the angle between them)
        let (w, beside) = (p.arm.w, p.along);
        let [on, off] = [w, beside].map(|way| -far * dot(q.arm.w, way));
        let behind = [[0.0, 0.0], [-far, 0.0], [on - far, off], [on, off]];
        let behind = prism(crossing_of(p), [w, beside, p.down], &behind, [-far, far])?;
        let keep = if turned == Turned::In { BoolOp::Intersect } else { BoolOp::Cut };
        // (nothing of the fill there: the volume below tells a refusal from that)
        match op(flush, &behind, keep) {
            Some(base) => op(&bent, &base, BoolOp::Union)?,
            None => bent,
        }
    };
    let (is, was) = (laid.volume_at(1e-9)?, flush.volume_at(1e-9)?);
    ((is - was - adds).abs() <= 0.01 * was).then_some(laid)
}

/// The face over `c`'s bend as it runs on to the `other`'s, `rise` off the metal (below 0: into it): from where the
/// other bend's sheet starts, or its own end where that stands past it, so that the cutout does not shape it.
fn crowned([c, other]: [&Carried; 2], turned: Turned, rise: f64, level_toe: bool) -> CrownedSkin {
    let skin = |c: &Carried, radius: f64| BendSkin { origin: crossing_of(c), axis: c.arm.w, along: c.along, down: c.down, radius, turn: c.turn };
    let end = c.arm.end.iter().map(|&e| dot(e, c.arm.w) - c.crossing).fold(f64::NEG_INFINITY, f64::max);
    let start = match turned {
        Turned::In => 0.0,
        // (the other bend turns away from the corner: its own metal reaches so far back)
        Turned::Out => {
            let wide = other.arm.radii[1] * other.turn.min(std::f64::consts::FRAC_PI_2).det_sin();
            -wide / dot(c.arm.w, other.along).abs().max(ALIKE)
        }
    };
    let ((radius, side), next) = (bowed_skin(c, turned), skin(other, bowed_skin(other, turned).0));
    CrownedSkin { bend: skin(c, radius), next, start: start.max(end), rise: side * rise, level_toe }
}

/// All on the axis' side of `c`'s skin that stands out at the corner, the bend's part of it under its `face`; `ended`: up
/// to where the wall is carried, as [`super::within`]'s. Behind the face's toe the bend is its own cylinder: one spline over
/// both rang at the angle the face leaves the bend at, and stood millimetres off the bend farther back.
fn under_face(c: &Carried, face: &CrownedSkin, far: f64, ended: bool) -> Option<Body> {
    let (a, radius, axis) = (c.turn, face.bend.radius, Vec2::new(0.0, 0.0));
    let (from, to) = (c.start.min(c.crossing) - far, c.crossing + far);
    // the bend's part, round its axis
    let sector = |radius: f64, from: f64, to: f64| {
        let mut outline = vec![arc(radius, 0.0, a)];
        outline.extend(lines(&[at(radius, a, 0.0), axis, at(radius, 0.0, 0.0)]));
        swept(c, outline, from, to)
    };
    // (twice as many round it as [`rounds`]: at the toe the spline lies within 1e-5 of the bend it goes on from)
    let turns: Vec<f64> = (0..=2 * STEPS).map(|k| a * f64::from(k) / f64::from(2 * STEPS)).collect();
    let runs: Vec<f64> = turns.iter().map(|&angle| Some(face.crease(angle)? - face.start)).collect::<Option<_>>()?;
    let round: Vec<f64> = std::iter::once(-0.1).chain(turns).chain([a + 0.1]).collect();
    let longest = runs.into_iter().fold(0.0, f64::max);
    if longest <= TOUCH {
        return None;
    }
    let step = longest / f64::from(2 * STEPS);
    let on = (0..=2 * STEPS + 1).map(|k| face.start + step * f64::from(k));
    // (then each time twice as far, up to the bend's end: over one gap of 60 faces' lengths the spline swung 5 mm off the bend)
    let twice = std::iter::successors(Some(3.0_f64), |k| Some(2.0 * k)).take_while(|k| face.start + k * longest < to - c.crossing);
    let beyond = [1.3, 1.8].into_iter().chain(twice).map(|k| face.start + k * longest);
    let along: Vec<f64> = std::iter::once(face.start - step).chain(on).chain(beyond).chain([to - c.crossing + step]).collect();
    // (points along the bend by points round it, all on the face)
    let grid: Vec<Vec<P3>> =
        along.iter().map(|&s| round.iter().map(|&angle| face.at(s, angle)).collect::<Option<Vec<P3>>>()).collect::<Option<_>>()?;
    // from the toe on, a little past the face and then up to it
    let toe = c.crossing + face.start;
    let bowed = sector(radius + 1.5 * face.rise.abs(), toe, to)?;
    let bowed = piece(&bowed, &sheet_through(&along, &round, |i, j| grid[i][j])?, on_bend(c, face.start + step, radius / 2.0, a / 2.0))?;
    let bend = op(&sector(radius, from, toe)?, &bowed, BoolOp::Union)?;
    // beside the bend, from its axis: along the wall and along the base
    let long = [far * a.det_cos(), far * a.det_sin()];
    let mut points = vec![axis];
    if ended && c.wall <= SAME {
        points.push(Vec2::new(long[0], long[1]));
    } else if ended {
        let top = at(radius, a, c.wall);
        points.extend([at(radius, a, 0.0), top, Vec2::new(top.x + long[0], top.y + long[1])]);
    } else {
        // (a corner between the wall's far end and the base's, as in [`super::within`])
        let (x, y) = (a.det_sin(), 1.0 - a.det_cos());
        let share = 2.0 * far / (x * x + y * y).sqrt();
        points.extend([at(radius, a, 0.0), at(radius, a, far), Vec2::new(share * x, share * y)]);
    }
    points.extend([Vec2::new(-radius, far), at(radius, 0.0, 0.0), axis]);
    op(&bend, &swept(c, lines(&points).collect(), from, to)?, BoolOp::Union)
}

/// Between any two bends, whatever their radii, their turns, the corner's angle and the cutout: both sheets carried on,
/// thicker than they are, and cut back to under both faces ([`crowned`]), which run out to nothing at the base and at the
/// walls (AlexanderMech, 24 Dec 2026); beside a bend its sheet is flush.
fn between_any(body: &Body, flush: &Body, bends: &[Carried; 2], turned: Turned, face: ReliefFace, far: f64) -> Option<Body> {
    let [p, q] = bends;
    let ((rise, level_toe), lean) = (rise_of(face), mitre_lean(p.arm.w, [p.along, q.along])?);
    let room = 1.5 * rise.abs();
    let thicker = |arm: &Arm| {
        let [r, big] = arm.radii;
        let radii = if turned == Turned::In { [r, big + room] } else { [(r - room).max(r / 2.0), big] };
        Arm { radii, ..arm.clone() }
    };
    let (on_p, on_q) = (thicker(p.arm), thicker(q.arm));
    // (an end square to its bend, the base beside it whole, is met exactly at it, as [`half`] does: carried back into the
    // part, a sheet there crosses the part's own edge where the face's toe lies on it)
    let start = |c: &Carried| match (c.arm.flat, c.arm.end.first()) {
        (Some(n), Some(&end)) if c.base <= 0.0 && dot(n, c.arm.w).abs() > 1.0 - ALIKE => dot(end, c.arm.w),
        _ => c.start,
    };
    let thick = [Carried { arm: &on_p, start: start(p), ..*p }, Carried { arm: &on_q, start: start(q), ..*q }];
    let under = |c: &Carried, other: &Carried| under_face(c, &crowned([c, other], turned, rise, level_toe), far, ended(bends, c, turned));
    let toe = |c: &Carried, other: &Carried| crowned([c, other], turned, rise, level_toe).start;
    let limits = if turned == Turned::In && like(bends) && (toe(p, q) - toe(q, p)).abs() < SAME {
        // two faces alike meet in the mitre between them, and are cut there as [`half`] is. By the base two crowns cross beside
        // it too, in three lines that run into one: no clean cut of the one face by the other
        let long = 0.9 * far;
        let to_mitre = |c: &Carried, other: &Carried| {
            let n = vunit(vsub(c.arm.w, other.arm.w))?;
            let square = [[-long, -long], [long, -long], [long, long], [-long, long]];
            let side = prism(crossing_of(c), [c.down, cross(n, c.down), n], &square, [-long, 0.0])?;
            op(&under(c, other)?, &side, BoolOp::Intersect)
        };
        vec![op(&to_mitre(p, q)?, &to_mitre(q, p)?, BoolOp::Union)?]
    } else {
        vec![under(p, q)?, under(q, p)?]
    };
    let laid = missing_of(&joined(&thick, turned, far, &limits)?, body, &[p.arm, q.arm])?;
    // more metal than flush under a crown, less over a dip, no more than the face's height over both bends
    let grown = (laid.volume_at(1e-9)? - flush.volume_at(1e-9)?) * rise.signum();
    let high = p.arm.radii[1].max(q.arm.radii[1]) + rise.abs();
    let most = 2.0 * rise.abs() * p.turn.max(q.turn) * high * high * lean.max(1.0 / lean);
    (grown > 0.0 && grown < most).then_some(laid)
}
