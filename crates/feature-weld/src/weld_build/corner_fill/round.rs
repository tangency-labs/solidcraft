//! A cutout at a corner whose wall is rolled round it (#24180 W112, step 6): the walls of a tray with rounded
//! corners, or of one drawn or shelled from a rounded block, run on into one another over a cylinder wider than the
//! bends, or over a cone where they lean, and the bend at its foot is a piece of a ring. The sheet there is one
//! section turned about the wall's axis ([`RoundCorner`]), and beside it the bends' own, so the uncut corner needs no
//! offset or extended face: that section turned, both bends carried on to it, and the part taken off. As everywhere in
//! [`super`], the cutout's shape is not read: it can take the whole corner, or lie within the round of it.

use std::collections::BTreeSet;
use std::f64::consts::{FRAC_PI_2, TAU};

use cad_geom::det::DetMath;
use cad_geom::round_corner::{BowedRing, RoundCorner};
use solidcraft_kernel::profiles::{ProfileCurve, revolve_curves};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, face_surface};

use super::bends::all_arms;
use super::relief::{self, Layer};
use super::{
    ALIKE, Arm, BuiltWeld, Carried, Click, Edges, GROUPS, P3, Picked, Result, SAME, Side, TOUCH, Turned, WeldPick, WeldSettings, arr, at_side, away,
    bowed, cross, distance_within, dot, faces_picked, for_corner, laid_in, layers, missing_of, on_cutout, picked_as_saved, points_of, sheet,
    side_laid, under_its_face, vadd, vscale, vsub, vunit, wide_cut,
};

/// Where a flat wall runs on into the round one: the way out of the corner there, square to the axis, and the way
/// along the wall into the corner.
#[derive(Clone, Copy)]
struct Joint {
    out: P3,
    w: P3,
}

/// The sheet beside a rolled wall as one of the bends or rings at its foot has it.
struct Foot {
    shape: RoundCorner,
    radii: [f64; 2],
    joint: Option<Joint>,
}

/// A cutout at a corner whose wall is rolled.
pub(super) struct Round {
    /// Its sheet as a bend's: its radii, the skins a click is read against and the points of the cutout's edges.
    pub(super) arm: Arm,
    /// The cutout's faces.
    pub(super) faces: BTreeSet<usize>,
    shape: RoundCorner,
    /// Where the round starts and where it ends, counter-clockwise about its axis; none for a pan round all over.
    joints: Vec<Joint>,
    /// How high the wall ends, where the cutout goes through its rim.
    rim: Option<f64>,
    /// Whether the cutout's faces all lie square to the corner's ways, so that it is met exactly at them.
    square: bool,
}

/// The axis of a cylinder's or a cone's skin: a point of it and its way.
fn axis_of(skin: &FaceSurface) -> Option<(P3, P3)> {
    match *skin {
        FaceSurface::Cylinder { origin, axis, .. } => Some((arr(origin), arr(axis.vec()))),
        FaceSurface::Cone { apex, axis, .. } => Some((arr(apex), arr(axis.vec()))),
        _ => None,
    }
}

fn on_one_axis(a: (P3, P3), b: (P3, P3)) -> bool {
    let (apart, turned) = (away(b.0, a.0, a.1), cross(a.1, b.1));
    dot(turned, turned) < ALIKE * ALIKE && dot(apart, apart) < SAME * SAME
}

/// Whether both faces lie on one cylinder or one cone.
fn one_skin(a: &FaceSurface, b: &FaceSurface) -> bool {
    let near = |x: f64, y: f64| (x - y).abs() < SAME;
    let alike = match (a, b) {
        (FaceSurface::Cylinder { radius: r, .. }, FaceSurface::Cylinder { radius: s, .. }) => near(*r, *s),
        (FaceSurface::Cone { apex: p, half_angle: g, .. }, FaceSurface::Cone { apex: q, half_angle: h, .. }) => {
            let apart = vsub(arr(*p), arr(*q));
            near(*g, *h) && dot(apart, apart) < SAME * SAME
        }
        _ => false,
    };
    alike && axis_of(a).zip(axis_of(b)).is_some_and(|(a, b)| on_one_axis(a, b))
}

fn like(a: &Foot, b: &Foot) -> bool {
    let near = |x: f64, y: f64| (x - y).abs() < SAME;
    let apart = vsub(a.shape.center, b.shape.center);
    dot(apart, apart) < SAME * SAME
        && dot(a.shape.up, b.shape.up) > 1.0 - ALIKE
        && near(a.shape.major, b.shape.major)
        && near(a.shape.turn, b.shape.turn)
        && near(a.radii[0], b.radii[0])
        && near(a.radii[1], b.radii[1])
}

/// The faces with an edge on one of `of`, those too.
fn beside(edges: &Edges, of: &BTreeSet<usize>) -> BTreeSet<usize> {
    let has = |fs: &[u32]| fs.iter().any(|&g| of.contains(&(g as usize)));
    edges.iter().filter(|(fs, _)| has(fs)).flat_map(|(fs, _)| fs.iter().map(|&g| g as usize)).collect()
}

/// The sheet as the ring between the skins `tubes` at the foot of the rolled wall `wall` has it, `high` a point of
/// that wall. `None` where they are no such ring.
fn by_ring(wall: &FaceSurface, high: P3, tubes: [&FaceSurface; 2]) -> Option<Foot> {
    let (FaceSurface::Torus { center, axis, major, minor }, FaceSurface::Torus { center: c, major: m, minor: big, .. }) = (*tubes[0], *tubes[1])
    else {
        return None;
    };
    let (center, along) = (arr(center), arr(axis.vec()));
    let apart = vsub(center, arr(c));
    if big <= minor + TOUCH || (major - m).abs() > SAME || dot(apart, apart) > SAME * SAME || !on_one_axis((center, along), axis_of(wall)?) {
        return None;
    }
    let up = vscale(along, dot(vsub(high, center), along).signum());
    let turn = match *wall {
        FaceSurface::Cone { axis, half_angle, .. } => FRAC_PI_2 - half_angle * dot(arr(axis.vec()), up).signum(),
        _ => FRAC_PI_2,
    };
    Some(Foot { shape: RoundCorner { center, up, major, turn }, radii: [minor, big], joint: None })
}

/// The sheet as the bend `arm`, which stops at the cutout, has it at the foot of a wall rolled about `axis`: one of its
/// two sheets is the base, square to that axis. `None` where it is no such bend, or runs away from it.
fn by_bend(axis: (P3, P3), arm: &Arm) -> Option<Foot> {
    let base = arm.sides.iter().position(|s| dot(s.out, axis.1).abs() > 1.0 - ALIKE)?;
    let (down, wall) = (arm.sides[base].out, arm.sides[1 - base].out);
    let turn = dot(down, wall).clamp(-1.0, 1.0).det_acos();
    let along = vunit(vsub(vscale(down, turn.det_cos()), wall))?;
    let to_axis = vsub(axis.0, arm.origin);
    let end = arm.end.iter().map(|&e| dot(vsub(e, arm.origin), arm.w)).fold(f64::INFINITY, f64::min);
    if dot(to_axis, arm.w) < end - TOUCH {
        return None;
    }
    let up = vscale(down, -1.0);
    let center = vsub(axis.0, vscale(up, dot(to_axis, up)));
    let shape = RoundCorner { center, up, major: dot(to_axis, along), turn };
    Some(Foot { shape, radii: arm.radii, joint: Some(Joint { out: vscale(along, -1.0), w: arm.w }) })
}

/// The cutout at a corner with a rolled wall that the faces `picked` are of. `None` where they are of no cutout, or of
/// one that leaves the bend at the wall's foot whole; where the wall is no wider than the bends (three bends meeting,
/// [`super::closed`]); and where nothing is left of it, which then says nowhere that it was round.
pub(super) fn at(body: &Body, edges: &Edges, picked: &[usize]) -> Option<Round> {
    let picked: BTreeSet<usize> = picked.iter().copied().collect();
    let near = beside(edges, &beside(edges, &picked));
    let skins: Vec<FaceSurface> = near.iter().filter_map(|&f| face_surface(body, f)).collect();
    let rolled: Vec<&FaceSurface> = skins.iter().filter(|s| axis_of(s).is_some()).collect();
    let pairs: Vec<[&FaceSurface; 2]> = rolled.iter().flat_map(|&o| rolled.iter().map(move |&i| [o, i])).filter(|[o, i]| two_sides(o, i)).collect();
    if pairs.is_empty() {
        return None;
    }
    let bends: Vec<Arm> = all_arms(body, edges).into_iter().filter(|arm| arm.faces.iter().any(|f| near.contains(f))).collect();
    let rings: Vec<&FaceSurface> = skins.iter().filter(|s| matches!(s, FaceSurface::Torus { .. })).collect();
    let surfaces: Vec<Option<FaceSurface>> = (0..body.face_count()).map(|f| face_surface(body, f)).collect();
    pairs.into_iter().find_map(|wall| cut_at(edges, &surfaces, &picked, wall, &rings, &bends))
}

/// The sheet round the cutout that the bend `arm` ends at, where its wall is rolled: its skins among those a click there
/// is read against.
pub(super) fn sheet_at(body: &Body, edges: &Edges, arm: &Arm) -> Option<Arm> {
    at(body, edges, &arm.faces).map(|round| round.arm)
}

/// Whether both are skins about one axis, not one skin.
fn two_sides(a: &FaceSurface, b: &FaceSurface) -> bool {
    axis_of(a).zip(axis_of(b)).is_some_and(|(p, q)| on_one_axis(p, q)) && !one_skin(a, b)
}

/// [`at`] for the wall between the skins `wall`, its outside first, with the `rings` and `bends` near the picks and
/// every face's surface.
fn cut_at(
    edges: &Edges,
    surfaces: &[Option<FaceSurface>],
    picked: &BTreeSet<usize>,
    wall: [&FaceSurface; 2],
    rings: &[&FaceSurface],
    bends: &[Arm],
) -> Option<Round> {
    let surface = |f: usize| surfaces.get(f).and_then(Option::as_ref);
    let faces_where = |keep: &dyn Fn(&FaceSurface) -> bool| -> Vec<usize> { (0..surfaces.len()).filter(|&f| surface(f).is_some_and(keep)).collect() };
    let own = faces_where(&|s| one_skin(s, wall[0]));
    let on_wall = points_of(edges, &own);
    let axis = axis_of(wall[0])?;
    let (sum, n) = on_wall.iter().fold(([0.0; 3], 0.0), |(sum, n), &p| (vadd(sum, p), n + 1.0));
    let high = vscale(sum, 1.0 / f64::max(n, 1.0));
    let mut feet: Vec<Foot> = rings.iter().flat_map(|&a| rings.iter().filter_map(move |&b| by_ring(wall[0], high, [a, b]))).collect();
    let on = |skin: &FaceSurface, p: P3| {
        skin.nearest(p.into()).is_some_and(|q| {
            let off = vsub(arr(q), p);
            dot(off, off) < SAME * SAME
        })
    };
    // (only a bend that leads up into this wall: one at the part's next corner, near by over the base, is another wall's)
    let into_it = |f: &Foot| f.joint.is_none_or(|j| on(wall[0], f.shape.at(j.out, f.radii[1], f.shape.turn, 0.0)));
    feet.extend(bends.iter().filter_map(|arm| by_bend(axis, arm)).filter(into_it));
    // (bends of two radii: no one section goes round, and the corner stays the bends carried on, told)
    let foot = feet.first().filter(|first| feet.iter().all(|f| like(f, first)))?;
    let (shape, [r, big]) = (foot.shape, foot.radii);
    let (up, turn) = (shape.up, shape.turn);
    // the wall stands where the bend leads, on both its sides
    let any = vunit(cross(up, [1.0, 0.0, 0.0])).or_else(|| vunit(cross(up, [0.0, 1.0, 0.0])))?;
    let leads = |skin: &FaceSurface, radius: f64| [0.0, big].iter().all(|&far| on(skin, shape.at(any, radius, turn, far)));
    if shape.major <= SAME || !leads(wall[0], big) || !leads(wall[1], r) {
        return None;
    }

    // where flat walls run on into it: by the bends that stop at the cutout, and by the lines the wall ends in
    let mut joints: Vec<Joint> = Vec::new();
    let mut add = |j: Joint| {
        if !joints.iter().any(|k| dot(k.out, j.out) > 1.0 - ALIKE && dot(k.w, j.w) > 0.0) {
            joints.push(j);
        }
    };
    feet.iter().filter_map(|f| f.joint).for_each(&mut add);
    let mut loose: BTreeSet<usize> = BTreeSet::new();
    for (fs, ps) in edges.iter().filter(|(fs, _)| fs.iter().any(|&f| own.contains(&(f as usize)))) {
        let Some(g) = fs.iter().map(|&f| f as usize).find(|f| !own.contains(f)) else { continue };
        let [Some(p), Some(q)] = [ps.first(), ps.last()].map(|p| p.copied().map(arr)) else { continue };
        let Some(out) = shape.out_of(p) else { continue };
        let straight = |x: &P3| {
            shape.out_of(*x).is_some_and(|o| {
                let off = vsub(o, out);
                dot(off, off) < ALIKE
            })
        };
        if (shape.level(q) - shape.level(p)).abs() < TOUCH || !ps.iter().copied().map(arr).all(|x| straight(&x)) {
            continue;
        }
        match surface(g) {
            Some(FaceSurface::Plane { normal, .. }) if dot(arr(normal.vec()), shape.normal(out)).abs() > 1.0 - ALIKE => {
                let beside = cross(up, out);
                let away: f64 = points_of(edges, &[g]).iter().map(|&x| dot(vsub(x, p), beside)).sum();
                add(Joint { out, w: vscale(beside, -away.signum()) });
            }
            _ => {
                loose.insert(g);
            }
        }
    }
    let ahead: Vec<bool> = joints.iter().map(|j| dot(cross(up, j.out), j.w) > 0.0).collect();
    match ahead[..] {
        [] | [true, false] => {}
        [false, true] => joints.reverse(),
        _ => return None,
    }
    // (a bend at the foot of both walls: where one has none its edge there is a seam, and this a corner of two bends, the
    // wider one read as the round)
    let bent = |j: &Joint| {
        let foot = (shape.at(j.out, 0.0, 0.0, 0.0), j.w);
        surfaces.iter().flatten().any(|s| match s {
            FaceSurface::Cylinder { radius, .. } => (radius - big).abs() < SAME && axis_of(s).is_some_and(|own| on_one_axis(foot, own)),
            _ => false,
        })
    };
    if !joints.iter().all(bent) {
        return None;
    }

    // the sheet's own faces: which are its outside
    let side = |radius: f64| [(big, true), (r, false)].into_iter().find(|(own, _)| (own - radius).abs() < SAME).map(|(_, outside)| outside);
    let skin = |s: &FaceSurface| -> Option<bool> {
        match *s {
            FaceSurface::Plane { normal, point } => {
                let (n, v) = (arr(normal.vec()), vsub(arr(point), shape.center));
                if dot(n, up).abs() > 1.0 - ALIKE {
                    return side(-dot(v, up));
                }
                joints.iter().find_map(|j| {
                    let way = shape.normal(j.out);
                    if dot(n, way).abs() > 1.0 - ALIKE { side(dot(v, way) - shape.major * dot(j.out, way)) } else { None }
                })
            }
            FaceSurface::Torus { center, axis, major, minor } => {
                let ring = on_one_axis((shape.center, up), (arr(center), arr(axis.vec())));
                if ring && shape.level(arr(center)).abs() < SAME && (major - shape.major).abs() < SAME { side(minor) } else { None }
            }
            FaceSurface::Cylinder { origin, axis, radius } if !one_skin(s, wall[0]) && !one_skin(s, wall[1]) => {
                let bend = |j: &Joint| on_one_axis((shape.at(j.out, 0.0, 0.0, 0.0), j.w), (arr(origin), arr(axis.vec())));
                if joints.iter().any(bend) { side(radius) } else { None }
            }
            _ => [(wall[0], true), (wall[1], false)].into_iter().find(|(w, _)| one_skin(s, w)).map(|(_, outside)| outside),
        }
    };
    let of_sheet = |f: usize| surface(f).and_then(skin);
    let top = on_wall.iter().map(|&p| shape.level(p)).fold(f64::NEG_INFINITY, f64::max);
    let on_rim = |f: usize| {
        let Some(FaceSurface::Plane { normal, point }) = surface(f) else { return false };
        dot(arr(normal.vec()), up) > 1.0 - ALIKE && shape.level(arr(*point)) > top - SAME
    };

    // the cutout: from the picks over the faces beside them that are neither the sheet's own nor its rim
    let mut cut: BTreeSet<usize> = picked.iter().copied().filter(|&f| of_sheet(f).is_none() && !on_rim(f)).collect();
    let mut open = false;
    loop {
        let more: Vec<usize> = beside(edges, &cut).into_iter().filter(|f| !cut.contains(f) && of_sheet(*f).is_none()).collect();
        open |= more.iter().any(|&f| on_rim(f));
        let known = cut.len();
        cut.extend(more.into_iter().filter(|&f| !on_rim(f)));
        if cut.len() == known {
            break;
        }
    }
    // (bends end on it, but none that leads into this wall, or one that leads elsewhere: the part's next corner)
    let ending = bends.iter().filter(|arm| arm.faces.iter().any(|f| cut.contains(f)));
    let ending: Vec<Option<bool>> = ending.map(|arm| by_bend(axis, arm).map(|f| like(&f, foot))).collect();
    if ending.contains(&Some(false)) || !(ending.is_empty() || ending.contains(&Some(true))) {
        return None;
    }
    let points = points_of(edges, &cut.iter().copied().collect::<Vec<_>>());
    // through the bend, round it: a hole in the base or the wall alone is no corner, a lip that ends level no cutout
    let bend = |f: usize| {
        let round = |s: &FaceSurface| matches!(s, FaceSurface::Torus { .. } | FaceSurface::Cylinder { .. });
        surface(f).is_some_and(|s| round(s) && !wall.iter().any(|w| one_skin(s, w)) && skin(s).is_some())
    };
    let through_bend = edges.iter().any(|(fs, ps)| {
        let has = |keep: &dyn Fn(usize) -> bool| fs.iter().any(|&f| keep(f as usize));
        let levels = || ps.iter().map(|&p| shape.level(arr(p)));
        has(&|f| cut.contains(&f)) && has(&bend) && levels().fold(f64::NEG_INFINITY, f64::max) - levels().fold(f64::INFINITY, f64::min) > TOUCH
    });
    // (a wall that ends otherwise than at the cutout, a flat wall or a level rim is another shape)
    let past_rim = points.iter().any(|&p| shape.level(p) > top - SAME);
    if !through_bend || !loose.is_subset(&cut) || past_rim != open {
        return None;
    }
    let ways: Vec<P3> = joints.iter().map(|j| j.w).chain([up]).collect();
    let flat_square = |&f: &usize| match surface(f) {
        Some(FaceSurface::Plane { normal, .. }) => ways.iter().any(|&w| dot(arr(normal.vec()), w).abs() > 1.0 - ALIKE),
        _ => false,
    };
    let quarter = |a: P3, b: P3| dot(a, b).abs() < ALIKE;
    let square = (turn - FRAC_PI_2).abs() < ALIKE && matches!(&joints[..], [a, b] if quarter(a.w, b.w)) && cut.iter().all(flat_square);
    let [outer, inner] = [true, false].map(|outside| faces_where(&|s| skin(s) == Some(outside)));
    let skins = [*inner.first()?, *outer.first()?];
    let sides = [Side { out: vscale(up, -1.0), outer, inner }, Side { out: vscale(up, -1.0), outer: Vec::new(), inner: Vec::new() }];
    let arm = Arm {
        face: *cut.first()?,
        faces: cut.iter().copied().collect(),
        flat: None,
        end: points,
        origin: shape.center,
        w: up,
        radii: [r, big],
        skins,
        sides,
    };
    Some(Round { arm, faces: cut, shape, joints, rim: open.then_some(top), square })
}

impl Round {
    /// The corner as if it were not cut, in one `layer` of its sheet, less what of it `body` has, and how far the cutout
    /// goes past the bend into a sheet. The ring in it lies under the `face` asked for. `None` where the kernel makes no such
    /// fill.
    fn filled(&self, body: &Body, layer: Layer, face: Option<super::ReliefFace>) -> Option<(Body, f64)> {
        let op = |a: &Body, b: &Body, op: BoolOp| solidcraft_kernel::boolean(a, b, op).ok().flatten();
        let (shape, points, [r, big]) = (&self.shape, &self.arm.end, self.arm.radii);
        let (center, up, major) = (shape.center, shape.up, shape.major);
        let thick = big - r;
        let margin = if self.square { 0.0 } else { thick };
        // how far a point lies on along a flat wall, past where the round starts
        let beyond = |j: &Joint, p: P3| dot(vsub(center, p), j.w);
        let on_wall = |&p: &P3| {
            if shape.level(p) < SAME - r {
                return 0.0;
            }
            let flat = self.joints.iter().find(|j| beyond(j, p) > TOUCH).map(|j| j.out);
            flat.or_else(|| shape.out_of(p)).map_or(0.0, |out| shape.along_wall(p, out))
        };
        let up_wall = points.iter().map(on_wall).fold(0.0, f64::max);
        let leaning = (shape.turn - FRAC_PI_2).abs() > ALIKE;
        let wall = match self.rim {
            Some(rim) if !leaning => rim,
            _ if up_wall > TOUCH => up_wall + margin,
            _ => 0.0,
        };
        // the base from the axis on, or only from short of the cutout where that leaves the middle
        let in_base: Vec<P3> = points.iter().copied().filter(|&p| shape.level(p) < SAME - r).collect();
        let least = in_base.iter().map(|&p| RoundCorner::distance(shape, p)).fold(major, f64::min);
        let middle = vsub(center, vscale(up, f64::midpoint(r, big)));
        let from = if body.contains(middle.into()) && least > 2.0 * thick { least - thick } else { 0.0 };
        let (out, sweep) = match &self.joints[..] {
            [a, b] => (a.out, shape.sweep(a.out, b.out)),
            // (an opening all round a pan's middle is no cutout in its corner)
            _ if from <= 0.0 => return None,
            _ => shape.span(points, thick / major)?,
        };
        let radii = layer.of(self.arm.radii);
        let mut corner = self.turned(radii, [from, wall], out, sweep)?;
        let mut past = up_wall.max(major - least);
        for j in &self.joints {
            let far = points.iter().map(|&p| beyond(j, p)).fold(0.0, f64::max);
            if far <= TOUCH {
                continue;
            }
            let wide = points.iter().map(|&p| major - dot(vsub(p, center), j.out)).fold(0.0, f64::max);
            past = past.max(wide);
            let arm = Arm { origin: shape.at(j.out, 0.0, 0.0, 0.0), w: j.w, radii, ..self.arm.clone() };
            let crossing = dot(center, j.w);
            let (down, along) = (vscale(up, -1.0), vscale(j.out, -1.0));
            let base = if wide > TOUCH { wide + margin } else { 0.0 };
            let bend = Carried { arm: &arm, down, along, turn: shape.turn, start: crossing - far - margin, crossing, base, wall };
            corner = op(&corner, &sheet(&bend, crossing)?, BoolOp::Union)?;
        }
        if let Some(rim) = self.rim.filter(|_| leaning) {
            // (a leaning wall's rim lies level, not square to it)
            let far = 4.0 * (major + big + wall + past);
            let (x, y) = (out, cross(up, out));
            let under = bowed::prism(center, [x, y, up], &[[-far, -far], [far, -far], [far, far], [-far, far]], [-far, rim])?;
            corner = op(&corner, &under, BoolOp::Intersect)?;
        }
        let corner = match face {
            Some(face) => self.bowed(corner, radii, (out, sweep), face)?,
            None => corner,
        };
        Some((missing_of(&corner, body, &[&self.arm])?, past))
    }

    /// How high a face may stand on the ring's skin of `radius` ([`RoundCorner::highest`]); no limit where the cutout
    /// leaves no stretch for one ([`Self::bowed`] lays none there).
    fn highest(&self, radius: f64) -> f64 {
        let (shape, points, [r, big]) = (&self.shape, &self.arm.end, self.arm.radii);
        let round = match &self.joints[..] {
            [a, b] => Some((a.out, shape.sweep(a.out, b.out))),
            _ => shape.span(points, (big - r) / shape.major),
        };
        let open = round.and_then(|(from, sweep)| shape.open_bend(points, from, sweep));
        open.map_or(f64::INFINITY, |(_, sweep)| shape.highest(radius, sweep))
    }

    /// `corner` with the ring in it between `radii` under `face`: one crown or dip over the stretch of the bend that the
    /// cutout leaves open all across, of the turn `sweep` from `from` on, run out to nothing at its ends, along the base and
    /// where the wall starts, as on the round piece between three bends (AlexanderMech, 24 Dec 2026).
    fn bowed(&self, corner: Body, radii: [f64; 2], (from, sweep): (P3, f64), face: super::ReliefFace) -> Option<Body> {
        let ([r, big], (rise, level)) = (radii, bowed::rise_of(face));
        let (out, sweep) = self.shape.open_bend(&self.arm.end, from, sweep)?;
        let ring = BowedRing { corner: self.shape, out, sweep, radius: big, rise, level };
        // (a step or more past each side, so that the face cuts the thicker ring through)
        let around: Vec<f64> = (-1..=25).map(|k| f64::from(k) / 24.0).collect();
        let round: Vec<f64> = (-1..=13).map(|k| self.shape.turn * f64::from(k) / 12.0).collect();
        let bowed = bowed::sheet_through(&around, &round, |i, j| ring.at(around[i], round[j]))?;
        let thicker = |inner: f64| self.turned([inner, big + 1.5 * rise.abs()], [self.shape.major, 0.0], out, sweep);
        let inside = ring.place(0.5, self.shape.turn / 2.0, f64::midpoint(r, big + rise.min(0.0)));
        let ring_laid = bowed::piece(&thicker(r)?, &bowed, inside)?;
        let metal = ring.metal(r);
        if (ring_laid.volume_at(1e-9)? - metal).abs() > 0.01 * metal {
            return None;
        }
        // in the place of the flush ring, taken out wider than it is
        match solidcraft_kernel::boolean(&corner, &thicker(0.9 * r)?, BoolOp::Cut).ok()? {
            Some(rest) => solidcraft_kernel::boolean(&rest, &ring_laid, BoolOp::Union).ok()?,
            None => Some(ring_laid),
        }
    }

    /// The sheet between `radii` turned about the axis from `out` on by `sweep`: its base `from` so far out, its bend, and
    /// `wall` of its wall.
    fn turned(&self, radii: [f64; 2], [from, wall]: [f64; 2], out: P3, sweep: f64) -> Option<Body> {
        let (s, [r, big]) = (&self.shape, radii);
        let middle = s.at(out, 0.0, 0.0, 0.0);
        let on = |radius: f64, far: f64| s.at(out, radius, s.turn, far);
        let foot = |radius: f64, far: f64| s.at(out, radius, 0.0, far - s.major);
        let about = cross(out, s.up);
        let arc = |axis: P3, start: P3, radius: f64| ProfileCurve::Arc {
            center: middle,
            axis,
            reference: vsub(start, middle),
            radius,
            start: 0.0,
            end: s.turn,
        };
        let mut section = vec![arc(about, foot(1.0, s.major), big)];
        section.extend(through(&[on(big, 0.0), on(big, wall), on(r, wall), on(r, 0.0)]));
        section.push(arc(vscale(about, -1.0), on(1.0, 0.0), r));
        section.extend(through(&[foot(r, s.major), foot(r, from), foot(big, from), foot(big, s.major)]));
        revolve_curves(&section, s.center, s.up, sweep, sweep < TAU, None).ok()
    }
}

/// `points` one after the other by lines, those in one place once.
fn through(points: &[P3]) -> impl Iterator<Item = ProfileCurve> + '_ {
    points.windows(2).filter_map(|ab| {
        let &[start, end] = ab else { return None };
        let long = vsub(end, start);
        (dot(long, long) > ALIKE * ALIKE).then_some(ProfileCurve::Line { start, end })
    })
}

/// The corner `round` of `parts[part]` filled in one `layer` of its sheet, flush, and told where another face was asked.
pub(super) fn corner(s: &WeldSettings, parts: &[(&str, &Body)], part: usize, round: &Round, layer: Layer) -> Option<BuiltWeld> {
    let body = parts[part].1;
    let (fill, past) = round.filled(body, layer, None)?;
    let mut notices = wide_cut(past, &round.arm);
    let one = |laid: &Body| laid.open_edge_count().is_ok_and(|open| open == 0) && laid.lumps().is_ok_and(|lumps| lumps.len() == 1);
    let laid = |face| round.filled(body, layer, Some(face)).map(|(laid, _)| laid).filter(one);
    let radii = layer.of(round.arm.radii);
    let fill = under_its_face(s, radii, round.highest(radii[1]), fill, &mut notices, laid);
    Some(laid_in(s, parts, part, fill, notices))
}

/// The part the picks of `s` lie on and the cutouts at corners with a rolled wall that they are of, by any of their faces
/// or edges, each with the picks on it; of `rest`, the picks of `s` that a corner between bends leaves, alone. `None` for any
/// other picks, and where another part touches one.
fn named(s: &WeldSettings, parts: &[(&str, &Body)], rest: Option<&[(&str, &WeldPick)]>) -> Option<(usize, Vec<(Round, Vec<Click>)>)> {
    let read = |pick: &WeldPick| rest.is_none_or(|rest| rest.iter().any(|(_, left)| std::ptr::eq(*left, pick)));
    let mut picks: Vec<(usize, Picked)> = Vec::new();
    for k in GROUPS {
        let Some(saved) = s.picks.get(k) else { continue };
        if saved.iter().any(|p| p.point.is_some()) {
            return None;
        }
        // (its place among all the picks, as the sides saved count them)
        let before: usize = s.picks.iter().take_while(|(group, _)| group.as_str() != k).map(|(_, picks)| picks.len()).sum();
        let found = saved.iter().zip(picked_as_saved(s, k, parts).ok()?);
        picks.extend((before..).zip(found).filter(|(_, (pick, _))| read(pick)).map(|(place, (_, on))| (place, on)));
    }
    let part = picks.first()?.1.part;
    let touched = |at: P3| parts.iter().enumerate().any(|(k, (_, other))| k != part && distance_within(other, at, TOUCH) <= TOUCH);
    if picks.iter().any(|(_, p)| p.part != part || p.at.is_some_and(touched)) {
        return None;
    }
    let body = parts[part].1;
    let edges = body.edge_faces_and_points();
    let mut rounds: Vec<(Round, Vec<Click>)> = Vec::new();
    for (place, pick) in &picks {
        let faces = faces_picked(&edges, pick);
        let click = pick.at.map(|at| (*place, at, true));
        match rounds.iter_mut().find(|(round, _)| faces.iter().any(|f| round.faces.contains(f))) {
            Some((_, clicks)) => clicks.extend(click),
            None => rounds.push((at(body, &edges, &faces)?, click.into_iter().collect())),
        }
    }
    Some((part, rounds))
}

/// [`super::each_corner`] for the cutouts that [`named`] finds, among the `rest` of the picks or all, which no two bends end at.
pub(super) fn each<T>(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    rest: Option<&[(&str, &WeldPick)]>,
    read: impl Fn(&WeldSettings, &Body, &[&Arm], Turned, &[Click]) -> T,
) -> Vec<T> {
    let Some((part, rounds)) = named(s, parts, rest) else { return Vec::new() };
    rounds.iter().map(|(round, clicks)| read(&for_corner(s, clicks), parts[part].1, &[&round.arm], Turned::In, clicks)).collect()
}

/// [`super::skins_clicked`] for the first cutout that [`named`] finds.
pub(super) fn skins_clicked(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(P3, [P3; 2])> {
    let (part, rounds) = named(s, parts, None)?;
    let (round, clicks) = rounds.first()?;
    let (body, arms, at) = (parts[part].1, [&round.arm], on_cutout(clicks));
    at_side(body, &arms, side_laid(&for_corner(s, clicks), body, &arms, Turned::In, &at)?, &at)
}

/// The weld whose picks are all of cutouts at corners with a rolled wall ([`named`]), each filled whole, on the side saved for
/// it. `None` for any other picks, and where another part stands in one: a nozzle in its hole is that joint's.
pub(super) fn picked(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Result<BuiltWeld>> {
    let (part, rounds) = named(s, parts, None)?;
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    for (round, clicks) in &rounds {
        let asked = layers(&for_corner(s, clicks), parts[part].1, &[&round.arm], Turned::In, &on_cutout(clicks));
        let one = relief::in_layers(asked, |own, layer| corner(own, parts, part, round, layer))?;
        built.bodies.extend(one.bodies);
        for notice in one.notices {
            if !built.notices.contains(&notice) {
                built.notices.push(notice);
            }
        }
    }
    let stands_in = |other: &Body| built.bodies.iter().any(|fill| !matches!(solidcraft_kernel::boolean(fill, other, BoolOp::Intersect), Ok(None)));
    if parts.iter().enumerate().any(|(k, (_, other))| k != part && stands_in(other)) {
        return None;
    }
    Some(Ok(built))
}
