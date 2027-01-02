//! A fillet round a boss that stands at or near the rim of its plate (AlexanderMech, 1 Jan): where the ledge beside the
//! boss is narrower than the leg, the bead goes on over the plate's edge and down its side, and is an I-weld on the
//! joint line where the boss is flush with the rim. Its lower toe stopped there, or hung in the air.
//!
//! The parts are never changed: the face passes the plate's sharp corner on the outside, raised where it would not
//! clear it. Every face shape takes the same section over the rim, so a concave one's hollow ends before it.
//!
//! Blended toes run out as they do away from a rim, but the lower one's run-out ends before the rim and the upper one's
//! is shorter there.
//!
//! The section changes only beside the rim; the rest of the ring is turned, exact. All of it is sewn once ([`sewn`]).
//! shortcut: a round boss square on a flat plate, one rim in reach (a full circle or a straight edge), equal legs, one
//! pass; upgrade when another foot or a plate's corner is asked for at a rim.

use cad_geom::det::DetMath;
use cad_geom::ring_section::arch_run_out;
use solidcraft_kernel::{Body, EdgeCurveKind, FaceSurface, face_surface};

use super::{
    BLEND_OVERLAP, BuiltWeld, FilletFace, FilletSize, Ring, TOUCH, WeldNotice, all_touch, arr, dot, fillet_faces, fillet_in_passes, fillet_joints,
    fillet_size, joint_faces, keep_clear, on_face, picked, ring_foot, ring_joint, vadd, vscale, vsub,
};
use crate::weld::WeldSettings;

mod sewn;

type P3 = [f64; 3];

/// Places round the boss the ledge is read at, and the section planned.
const PLACES: usize = 720;
/// How far the face clears the plate's corner (mm), and the drop over the rim (mm) from which it clears it by all of that.
const CLEAR: f64 = 0.03;
const CLEAR_FROM: f64 = 0.6;
/// How gently the lower toe meets the rim and leaves it again, and how far along the joint the face is raised either
/// side of where the corner asks for it, all in throats.
const ROUND: f64 = 0.4;
const EASE: f64 = 0.3;
const SPREAD: f64 = 1.33;
/// The cap of the I-weld when no finish is asked, and of a flat one, the flush mark of a butt weld (mm).
const CAP: f64 = 0.5;
const FLUSH: f64 = 0.2;
/// How far off a boss may stand over the rim and still touch it (mm).
const ON_RIM: f64 = 1e-4;
/// The ledge, as the root of its share of a leg, from which the fillet keeps its legs, and between which a concave
/// face's hollow and longer legs, and the lower blended toe's run-out, begin and are whole.
const KEEPS: f64 = 1.43;
const HOLLOW: [f64; 2] = [1.2, 3.0];
/// How much of its run-out the upper blended toe has at the rim.
const UPPER: f64 = 0.65;

/// What is told of such a bead.
const TOLD: &str = "The plate ends beside the boss: the fillet goes on over the plate's edge as an I-weld and has its full size only where the plate is \
                    wide enough for its leg.";

/// 0 to 1, level and without a bend at both ends.
fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * t * (10.0 - 15.0 * t + 6.0 * t * t)
}

/// The lesser of the two, rounded over `k` where they are near each other.
fn soft_least(a: f64, b: f64, k: f64) -> f64 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * h * k / 6.0
}

/// The edge a plate ends at: a circle round `centre`, or a line `off` the boss's axis along `out`.
enum Rim {
    Circle { centre: P3, radius: f64 },
    Line { out: P3, off: f64 },
}

impl Rim {
    /// The angle round `ring` at which the plate goes on least.
    fn nearest(&self, ring: &Ring) -> f64 {
        let way = match self {
            Self::Circle { centre, .. } => vsub(ring.centre, *centre),
            Self::Line { out, .. } => *out,
        };
        dot(way, ring.z).det_atan2(dot(way, ring.y))
    }

    /// How far the plate goes on from the wall of `ring`, out along `way`.
    fn ledge(&self, ring: &Ring, way: P3) -> f64 {
        match self {
            Self::Circle { centre, radius } => {
                let from = vsub(ring.centre, *centre);
                let along = dot(from, way);
                (along * along - dot(from, from) + radius * radius).max(0.0).sqrt() - along - ring.radius
            }
            Self::Line { out, off } => {
                let share = dot(*out, way);
                if share > 1e-9 { off / share - ring.radius } else { f64::INFINITY }
            }
        }
    }
}

/// The rims of `plate`'s flat face `face` that the boss on `ring` stands inside of. `None` where an edge beside it is
/// none of the two kinds.
fn rims(plate: &Body, face: usize, ring: &Ring, reach: f64) -> Option<Vec<Rim>> {
    let mut found = Vec::new();
    for (edge, (faces, points)) in plate.edge_faces_and_points().into_iter().enumerate() {
        let Some(&side) = faces.iter().find(|&&f| f as usize != face).filter(|_| faces.contains(&(face as u32))) else { continue };
        let near = points.iter().any(|&p| {
            let v = vsub(arr(p), ring.centre);
            // (under the boss there is no bead: a bore there is no rim)
            (ring.radius - TOUCH..ring.radius + reach).contains(&dot(v, v).sqrt())
        });
        let rim = match (plate.edge_curve_kind(edge), face_surface(plate, side as usize)) {
            (EdgeCurveKind::Circle { center, radius, span, .. }, Some(FaceSurface::Cylinder { axis, .. }))
                if span > std::f64::consts::TAU - 1e-9 && dot(arr(axis.vec()), ring.n).abs() > 1.0 - 1e-9 =>
            {
                let from = vsub(ring.centre, arr(center));
                let inside = dot(from, from).sqrt() + ring.radius <= radius + ON_RIM;
                inside.then_some(Rim::Circle { centre: arr(center), radius })
            }
            (EdgeCurveKind::Line, Some(FaceSurface::Plane { normal, .. })) if dot(arr(normal.vec()), ring.n).abs() < 1e-9 => {
                let out = arr(normal.vec());
                let off = dot(vsub(points.first().copied().map(arr)?, ring.centre), out);
                (off >= ring.radius - ON_RIM).then_some(Rim::Line { out, off })
            }
            _ => None,
        };
        match rim {
            Some(rim) => found.push(rim),
            // (a hole's mouth, a broken edge: the bead there is another builder's)
            None if near => return None,
            None => {}
        }
    }
    Some(found)
}

/// The sizes the section is made from (mm).
struct Shape {
    /// The throat, the legs of the plain fillet of that throat, and those the weld has away from the rim.
    throat: f64,
    plain: f64,
    leg: f64,
    /// The face's height over the line between its toes: on the fillet, and at the I-weld.
    high: f64,
    cap: f64,
    /// How far blended toes run out (0: they do not).
    by: f64,
    /// Where a concave face, or a blended lower toe, is whole again ([`HOLLOW`]).
    whole: f64,
}

/// The bead's section at one place: how far up the boss it goes, how far out on the plate, how far down the plate's
/// side, and its face's height over the line between the two toes.
#[derive(Clone, Copy)]
struct Section {
    ledge: f64,
    up: f64,
    toe: f64,
    down: f64,
    high: f64,
    /// How far its toes run out past that, up the boss and out on the plate.
    runs: [f64; 2],
}

impl Shape {
    fn of(size: FilletSize, face: FilletFace, standard: bool, by: f64) -> Option<Self> {
        let (dip, high, cap) = match face {
            FilletFace::Flat => (0.0, 0.0, if standard { CAP } else { FLUSH }),
            FilletFace::Convex { height } => (0.0, height, height),
            FilletFace::Concave { depth } => (depth, -depth, CAP),
        };
        let root = std::f64::consts::SQRT_2;
        let (throat, leg) = match size {
            FilletSize::Throat(a) => (a, (a + dip) * root),
            FilletSize::Legs([z1, z2]) if (z1 - z2).abs() <= 1e-9 => (z1 / root, z1),
            FilletSize::Legs(_) => return None,
        };
        let sound = [throat, leg, high, cap].iter().all(|v| v.is_finite()) && throat > TOUCH && cap > 0.0 && cap < throat && dip < throat;
        sound.then_some(Self { throat, plain: throat * root, leg, high, cap, by, whole: HOLLOW[1] })
    }

    /// Whether something of its section ends before the rim ([`HOLLOW`]).
    fn fades(&self) -> bool {
        self.high < 0.0 || self.by > 0.0
    }

    fn up(&self, root: f64) -> f64 {
        self.throat + (self.plain - self.throat) * smooth(root / KEEPS)
    }

    /// The section where the plate goes on for `ledge` from the boss, before its face is raised over the corner.
    fn at(&self, ledge: f64) -> Section {
        let (a, z) = (self.throat, self.plain);
        let ledge = ledge.max(0.0);
        let root = (ledge / z).sqrt();
        let fade = if self.fades() { smooth((root - HOLLOW[0]) / (self.whole - HOLLOW[0])) } else { 0.0 };
        let up = self.up(root);
        // how far out the lower toe lies, laid flat: the face keeps its width as the ledge gives out
        let laid = if ledge < z {
            let full = self.up(1.0);
            let first = (z * z + full * full).sqrt();
            let wide = first + (2.0 * a - first) * smooth(1.0 - root);
            ledge + ((wide * wide - ledge * ledge).max(0.0).sqrt() - up).max(0.0)
        } else {
            z
        };
        let over = laid - ledge - ROUND * a;
        let eased = |v: f64| v * v / (v + EASE * a);
        let (toe, down) = if over > 0.0 { (ledge, eased(over) * a / eased(a - ROUND * a)) } else { (soft_least(laid, ledge, ROUND * a), 0.0) };
        let on = smooth(ledge / z);
        let plain = self.high.max(0.0) * on + self.cap * (1.0 - on);
        let hollow = if self.high < 0.0 { fade } else { 0.0 };
        let more = (self.leg - z) * hollow;
        let runs = [self.by * (UPPER + (1.0 - UPPER) * fade), self.by * fade];
        Section { ledge, up: up + more, toe: toe + more, down, high: plain * (1.0 - hollow) + self.high * hollow, runs }
    }
}

impl Section {
    /// How high the face has to be over the line between its toes to clear the plate's corner.
    fn asked(&self) -> f64 {
        if self.down <= 0.0 {
            return f64::NEG_INFINITY;
        }
        let tall = self.up + self.down;
        let wide = self.toe * self.toe + tall * tall;
        let share = (self.toe * self.toe + self.up * tall) / wide;
        let off = self.toe * self.down / wide.sqrt() + CLEAR * (self.down / CLEAR_FROM).min(1.0);
        off / (4.0 * share * (1.0 - share)).max(1e-9)
    }

    /// The face, a parabola from toe to toe, as the conic between its places `from` and `to` (0 and 1 at the toes,
    /// past them inside the parts): out from the boss's wall and up from the plate.
    fn face(&self, [from, to]: [f64; 2]) -> [[f64; 2]; 3] {
        let tall = self.up + self.down;
        let wide = (self.toe * self.toe + tall * tall).sqrt();
        let apex = [0.5 * self.toe + 2.0 * self.high * tall / wide, 0.5 * (self.up - self.down) + 2.0 * self.high * self.toe / wide];
        let ends = [[0.0, self.up], [self.toe, -self.down]];
        let blossom = |s: f64, t: f64| {
            let (p, q, r) = ((1.0 - s) * (1.0 - t), (1.0 - s) * t + s * (1.0 - t), s * t);
            [0, 1].map(|i: usize| p * ends[0][i] + q * apex[i] + r * ends[1][i])
        };
        [blossom(from, from), blossom(from, to), blossom(to, to)]
    }

    /// The run-out of the upper toe (`end` 0) or the lower one (1) as a conic ([`arch_run_out`]): the place where the face
    /// goes over into it, where its tangents meet and its weight there, and its end.
    fn run_out(&self, end: usize) -> Option<(f64, [f64; 3], [f64; 2])> {
        let [upper, apex, lower] = self.face([0.0, 1.0]);
        if end == 0 {
            return arch_run_out([upper, apex, lower], [0.0, 1.0], self.runs[0]);
        }
        let (share, corner, end) = arch_run_out([lower, apex, upper], [1.0, 0.0], self.runs[1])?;
        Some((1.0 - share, corner, end))
    }

    /// The outside from the upper toe's end down to the lower one's, as conics (each control point with its weight): the
    /// face, for blended toes after the upper one's run-out, and with `lower` before the lower one's.
    fn strips(&self, lower: bool) -> Option<Vec<[[f64; 3]; 3]>> {
        let plain = |p: [f64; 2]| [p[0], p[1], 1.0];
        let upper = if self.runs[0] > 0.0 { Some(self.run_out(0)?) } else { None };
        let lower = if lower { Some(self.run_out(1)?) } else { None };
        let face = self.face([upper.map_or(0.0, |u| u.0), lower.map_or(1.0, |l| l.0)]).map(plain);
        let first = upper.map(|(_, corner, end)| [plain(end), corner, face[0]]);
        let last = lower.map(|(_, corner, end)| [face[2], corner, plain(end)]);
        Some(first.into_iter().chain([face]).chain(last).collect())
    }

    /// Its two ends: up the boss's wall, and out and up on the plate.
    fn ends(&self) -> [[f64; 2]; 2] {
        [[0.0, self.up + self.runs[0]], [self.toe + self.runs[1], -self.down]]
    }
}

/// The sections all the way round for the `ledges` read, each face raised over the plate's corner, and evenly either
/// side of it so that no step shows.
fn planned(shape: &Shape, ledges: &[f64], radius: f64) -> Vec<Section> {
    let mut all: Vec<Section> = ledges.iter().map(|&w| shape.at(w)).collect();
    let n = all.len();
    let more: Vec<f64> = all.iter().map(|s| (s.asked() - s.high).max(0.0)).collect();
    let step = std::f64::consts::TAU * radius / n as f64;
    let reach = ((SPREAD * shape.throat / step).round() as usize).clamp(1, n / 8);
    let round = |v: &[f64], i: usize, j: usize| v[(i + n + j - reach) % n];
    let most: Vec<f64> = (0..n).map(|i| (0..=2 * reach).map(|j| round(&more, i, j)).fold(0.0, f64::max)).collect();
    let weight: Vec<f64> =
        (0..=2 * reach).map(|j| 1.0 + (std::f64::consts::PI * (j as f64 - reach as f64) / (reach as f64 + 1.0)).det_cos()).collect();
    let sum: f64 = weight.iter().sum();
    for (i, section) in all.iter_mut().enumerate() {
        section.high += weight.iter().enumerate().map(|(j, w)| w * round(&most, i, j)).sum::<f64>() / sum;
    }
    all
}

/// The one stretch of places that `changes`, as its first place and how many; `None` for none, all or several.
fn stretch(changes: &[bool]) -> Option<(usize, usize)> {
    let n = changes.len();
    let starts: Vec<usize> = (0..n).filter(|&i| changes[i] && !changes[(i + n - 1) % n]).collect();
    let &[first] = starts.as_slice() else { return None };
    Some((first, (0..n).take_while(|&k| changes[(first + k) % n]).count()))
}

/// The fillet `s` round a boss at its plate's rim. `None` for any other weld, for a boss with room for its leg all round
/// or that stands out over the rim, and where the kernel does not make it: the other builders' then.
pub(super) fn laid(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<BuiltWeld> {
    let whole = s.spans.is_none() && s.extent.is_none() && s.other_extent.is_none() && s.stretch.is_none();
    let plain = !s.both_sides && s.side != "other" && s.other_side.is_none() && !s.size.contains_key("s");
    if s.weld_type != "fillet" || !whole || !plain || fillet_in_passes(s) {
        return None;
    }
    let (size, (face, None)) = (fillet_size(s).ok()?, fillet_faces(s)) else { return None };
    let by = if s.blend_toes { s.overlap.unwrap_or(BLEND_OVERLAP) } else { 0.0 };
    if s.blend_toes && !(by.is_finite() && by > TOUCH) {
        return None;
    }
    let mut shape = Shape::of(size, face, s.face == "standard", by)?;
    // (the plate one leg needs, and how near another rim or opening may come)
    let (leg, room) = (shape.plain + by, 1.5 * shape.leg + by);
    let line = picked(s, "line", parts).ok()?;
    let (pair, on) = match line.as_slice() {
        // (a boss that touches the rim parts the plate's face from its foot: no edge between the two is found there)
        [p, q] if !p.edge && !q.edge && p.part != q.part => {
            let read = |p: &super::Picked| {
                let (at, n) = on_face(parts.get(p.part)?.1, p.index, p.at?, TOUCH)?;
                Some((at, (p.part, p.index, n)))
            };
            let ((p, on_p), (q, on_q)) = (read(p)?, read(q)?);
            ([p, q], [on_p, on_q])
        }
        _ => match fillet_joints(&line, parts) {
            (joints, 0) if joints.len() == 1 => joint_faces(joints.first()?, parts)?,
            _ => return None,
        },
    };
    if on[0].0 == on[1].0 {
        return None;
    }
    let reading = solidcraft_profile::span("weld", "rim joint read");
    let ring = ring_joint(pair, on, parts).filter(|ring| ring.out > 0.0)?;
    let (plate, boss) = (parts.get(on[ring.flat].0)?.1, parts.get(on[1 - ring.flat].0)?.1);
    drop(reading);

    let read = solidcraft_profile::span("weld", "rim ledge");
    let rims = rims(plate, on[ring.flat].1, &ring, room)?;
    // (told from the place nearest the rim: the sections are the same either way from there)
    let near_rim = |rim: &Rim| rim.ledge(&ring, ring_foot(ring.centre, ring.radius, ring.y, ring.z, rim.nearest(&ring)).1);
    let rim = rims.iter().min_by(|a, b| near_rim(a).total_cmp(&near_rim(b)))?;
    let lead = rim.nearest(&ring);
    let angle = |place: f64| lead + std::f64::consts::TAU * place / PLACES as f64;
    let foot = |place: f64| ring_foot(ring.centre, ring.radius, ring.y, ring.z, angle(place));
    // (the nearest rim, and the next one: a plate's corner has two in reach)
    let ledges_at = |place: f64| {
        let way = foot(place).1;
        rims.iter().map(|rim| rim.ledge(&ring, way)).fold([f64::INFINITY; 2], |[a, b], w| if w < a { [w, a] } else { [a, b.min(w)] })
    };
    let ledges: Vec<[f64; 2]> = (0..PLACES).map(|i| ledges_at(i as f64)).collect();
    let (least, most) = ledges.iter().fold((f64::INFINITY, 0.0_f64), |(a, b), &[w, _]| (a.min(w), b.max(w)));
    if !(-ON_RIM..leg).contains(&least) || ledges.iter().any(|&[_, next]| next < room) {
        return None;
    }
    // (a small plate: the hollow is whole again sooner, where it still can be)
    shape.whole = shape.whole.min(0.9 * (most / shape.plain).sqrt());
    if shape.fades() && shape.whole <= HOLLOW[0] + 0.3 {
        return None;
    }
    let nearest: Vec<f64> = ledges.iter().map(|w| w[0]).collect();
    let sections = planned(&shape, &nearest, ring.radius);
    drop(read);

    let far = shape.at(f64::MAX.sqrt());
    let same = |s: &Section| [s.up - far.up, s.toe - far.toe, s.down, s.high - far.high, s.runs[1] - far.runs[1]].iter().all(|d| d.abs() < 1e-9);
    let (first, count) = stretch(&sections.iter().map(|s| !same(s)).collect::<Vec<_>>())?;
    // both toes on their parts all along it
    let place_of = |i: usize, [out, up]: [f64; 2]| {
        let (at, way) = foot(i as f64);
        vadd(at, vadd(vscale(way, out), vscale(ring.n, up)))
    };
    let touching = solidcraft_profile::span("weld", "rim toes on the parts");
    let ends = sections.iter().enumerate().step_by(4).map(|(i, s)| {
        let [up, out] = s.ends().map(|end| place_of(i, end));
        (up, out)
    });
    let (on_boss, on_plate): (Vec<P3>, Vec<P3>) = ends.unzip();
    if !all_touch(boss, &on_boss) || !all_touch(plate, &on_plate) {
        return None;
    }
    drop(touching);
    if first + count != PLACES + count / 2 + 1 || count / 2 + 2 >= PLACES / 2 {
        return None;
    }
    let settled = count / 2 + 1;
    // the section at an angle from the place nearest the rim, its height read between the places
    let section = |turn: f64| {
        let place = turn * PLACES as f64 / std::f64::consts::TAU;
        if place >= settled as f64 - 1e-9 {
            return far;
        }
        let (from, t) = (place.floor(), place - place.floor());
        let high = |k: usize| sections[(from as usize + PLACES + k - 1) % PLACES].high;
        let [a, b, c, d] = [0, 1, 2, 3].map(high);
        let high = b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)));
        Section { high, ..shape.at(ledges_at(place)[0]) }
    };
    let end = std::f64::consts::TAU * settled as f64 / PLACES as f64;
    // the last angle at which it `holds`, to the last bit on the side where it does not
    let until = |holds: &dyn Fn(&Section) -> bool| {
        let (mut a, mut b) = (0.0, end);
        if !holds(&section(a)) || holds(&section(b)) {
            return None;
        }
        for _ in 0..60 {
            let middle = 0.5 * (a + b);
            if holds(&section(middle)) { a = middle } else { b = middle }
        }
        Some(b)
    };
    let (crosses, turns) = (until(&|s| s.down > 0.0), [until(&|s| s.ledge < shape.plain), until(&|s| s.runs[1] <= 0.0)]);
    let course = sewn::Course { ring: &ring, rim, lead, section: &section, crosses, turns, settled: end };
    let bead = course.bead()?;
    let slack = solidcraft_weld_curved::slack(shape.plain);
    let clear: Vec<bool> = parts.iter().map(|(_, part)| (part.same_shape(plate) || part.same_shape(boss)) && course.clear_of(part, slack)).collect();
    keep_clear(std::slice::from_ref(&bead), parts, &clear);
    Some(BuiltWeld {
        bodies: vec![bead],
        notices: vec![WeldNotice::PathLength { length: std::f64::consts::TAU * ring.radius }, WeldNotice::Curved(TOLD.to_owned())],
    })
}
