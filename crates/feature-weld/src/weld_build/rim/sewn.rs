//! The bead of [`super`] sewn once from its own faces, with no boolean (they took nine tenths of its time): its outside
//! in patches from toe to toe, and on the parts the boss's wall, the plate's top and its side. Each of those ends on the
//! joint line, the rim and the two toes, all known from the sections. Everything is laid twice, from the place nearest the
//! rim round either way to the far side.

use cad_geom::bezier::{HPoint, SpaceBezier};
use cad_geom::det::DetMath;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, EdgeSpec, FaceSpec, SurfSpec};

use super::super::clear::Under;
use super::super::{Ring, arr, dot, ring_foot, vadd, vscale, vsub, vunit};
use super::{P3, Rim, Section};

/// How far (mm) the outside may run off its sections, and its toes off the parts' round faces: the sewing holds an edge to
/// half of 1e-5 mm of its face, or of a millionth of the body where that is more.
const OFF_SECTION: f64 = 5e-3;
const OFF_PART: f64 = 2e-6;
/// How often a stretch is halved for that, at most.
const HALVED: usize = 6;
/// The ledge (mm) up to which the boss touches the rim, and from which there is a face beside it.
const TOUCHES: f64 = 1e-6;
const FACE: f64 = 1e-3;

/// A piece of the outside along the joint, its strips from the upper toe down ([`Section::strips`]): of each the rows its
/// sections' three control points run along.
type Rows = Vec<[SpaceBezier; 3]>;

/// The joint and its sections, by the angle round the boss from its place nearest the rim.
pub(super) struct Course<'a> {
    pub ring: &'a Ring,
    pub rim: &'a Rim,
    /// The angle of that place round the ring.
    pub lead: f64,
    pub section: &'a dyn Fn(f64) -> Section,
    /// Where the lower toe leaves the plate's side for its top (`None`: it is nowhere on the side).
    pub crosses: Option<f64>,
    /// Where the sections change their formula, and from where on they stay the same.
    pub turns: [Option<f64>; 2],
    pub settled: f64,
}

impl Course<'_> {
    fn way(&self, side: f64, angle: f64) -> P3 {
        ring_foot(self.ring.centre, self.ring.radius, self.ring.y, self.ring.z, self.lead + side * angle).1
    }

    fn at(&self, side: f64, angle: f64, [out, up]: [f64; 2]) -> P3 {
        let level = vadd(self.ring.centre, vscale(self.way(side, angle), self.ring.radius + out));
        vadd(level, vscale(self.ring.n, up))
    }

    /// The place on the rim.
    fn on_rim(&self, side: f64, angle: f64) -> P3 {
        self.at(side, angle, [self.rim.ledge(self.ring, self.way(side, angle)).max(0.0), 0.0])
    }

    /// The rows from the angle `a` to `b`, halved until they keep to the sections and the parts. `lower`: the lower toe runs
    /// out there.
    fn fitted(&self, side: f64, [a, b]: [f64; 2], lower: bool, halved: usize, pieces: &mut Vec<Rows>) -> Option<()> {
        let places = |t: f64| -> Option<Vec<[HPoint; 3]>> {
            let angle = a + t * (b - a);
            let strips = (self.section)(angle).strips(lower)?;
            Some(strips.into_iter().map(|strip| strip.map(|[out, up, w]| HPoint::weighted(self.at(side, angle, [out, up]).into(), w))).collect())
        };
        let read: Vec<Vec<[HPoint; 3]>> = (0..6).map(|k| places(f64::from(k) / 5.0)).collect::<Option<_>>()?;
        let row = |strip: usize, j: usize| {
            let through: Vec<HPoint> = read.iter().filter_map(|strips| Some(strips.get(strip)?[j])).collect();
            SpaceBezier::through(through.as_slice().try_into().ok()?)
        };
        let laid: Rows = (0..read.first()?.len()).map(|i| Some([row(i, 0)?, row(i, 1)?, row(i, 2)?])).collect::<Option<_>>()?;
        let on_side = self.crosses.is_some_and(|end| b <= end);
        let keeps = |t: f64| {
            let asked: Vec<P3> = places(t)?.into_iter().flatten().filter_map(|p| p.project().map(arr)).collect();
            let got: Vec<P3> = laid.iter().flatten().map(|row| row.point(t).map(arr)).collect::<Option<_>>()?;
            let near = got.len() == asked.len() && got.iter().zip(&asked).all(|(p, q)| long(vsub(*p, *q)) <= OFF_SECTION);
            Some(near && self.off_wall(*got.first()?).abs() <= OFF_PART && (!on_side || self.off_side(*got.last()?).abs() <= OFF_PART))
        };
        if [0.1, 0.3, 0.5, 0.7, 0.9].into_iter().all(|t| keeps(t) == Some(true)) {
            pieces.push(laid);
            return Some(());
        }
        let middle = 0.5 * (a + b);
        let left = halved.checked_sub(1)?;
        self.fitted(side, [a, middle], lower, left, pieces)?;
        self.fitted(side, [middle, b], lower, left, pieces)
    }

    /// The way from the boss's axis to `p`, along the plate.
    fn off_axis(&self, p: P3) -> P3 {
        let v = vsub(p, self.ring.centre);
        vsub(v, vscale(self.ring.n, dot(v, self.ring.n)))
    }

    fn off_wall(&self, p: P3) -> f64 {
        long(self.off_axis(p)) - self.ring.radius
    }

    fn off_side(&self, p: P3) -> f64 {
        let v = self.off_axis(p);
        vunit(v).map_or(f64::INFINITY, |way| long(v) - self.ring.radius - self.rim.ledge(self.ring, way))
    }

    /// The rows from the angle `a` to `b` where the section stays the same, exact.
    fn turned(&self, side: f64, [a, b]: [f64; 2]) -> Option<Rows> {
        let (half, middle) = (0.5 * (b - a), 0.5 * (a + b));
        let weight = half.det_cos();
        let row = |[out, up, w]: [f64; 3]| {
            let corner = [(self.ring.radius + out) / weight - self.ring.radius, up];
            let [from, mid, to] = [(a, [out, up], w), (middle, corner, weight * w), (b, [out, up], w)]
                .map(|(angle, q, w)| HPoint::weighted(self.at(side, angle, q).into(), w));
            SpaceBezier::new(&[from, mid, to])
        };
        let section = (self.section)(b);
        let strips = section.strips(section.runs[1] > 0.0)?;
        strips.into_iter().map(|[upper, apex, lower]| Some([row(upper)?, row(apex)?, row(lower)?])).collect()
    }

    /// The faces from the place nearest the rim round one way (`side` 1 or -1) to the far side.
    fn half(&self, side: f64) -> Option<Vec<FaceSpec>> {
        use std::f64::consts::{FRAC_PI_2, PI, TAU};
        let mut stops: Vec<f64> = self.turns.into_iter().chain([self.crosses]).flatten().filter(|t| *t > 0.0 && *t < self.settled).collect();
        stops.extend([0.0, self.settled]);
        stops.sort_by(f64::total_cmp);
        stops.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        let (mut rows, mut over): (Vec<Rows>, usize) = (Vec::new(), 0);
        for two in stops.windows(2) {
            let lower = (self.section)(0.5 * (two[0] + two[1])).runs[1] > 0.0;
            self.fitted(side, [two[0], two[1]], lower, HALVED, &mut rows)?;
            if self.crosses.is_some_and(|end| two[1] <= end + 1e-6) {
                over = rows.len();
            }
        }
        let rest = ((PI - self.settled) / FRAC_PI_2).ceil().max(1.0);
        for k in 0..rest as usize {
            let angle = |k: usize| self.settled + (PI - self.settled) * k as f64 / rest;
            rows.push(self.turned(side, [angle(k), angle(k + 1)])?);
        }

        let ahead = side > 0.0;
        // (each loop below is written counter-clockwise about the way out of the bead, or into it, round the way the angle grows)
        let run = |edges: Vec<EdgeSpec>, as_is: bool| if as_is { edges } else { edges.iter().rev().map(EdgeSpec::reversed).collect() };
        let curve = |s: &SpaceBezier| EdgeSpec::Rational(Box::new(*s));
        let line = |a: P3, b: P3| EdgeSpec::Line { a: a.into(), b: b.into() };
        let mut faces = Vec::new();
        for [upper, apex, lower] in rows.iter().flatten() {
            // (none where a run-out begins, in a point)
            let across = |end: fn(&[HPoint]) -> Option<&HPoint>| -> Option<Option<EdgeSpec>> {
                let ctrl = [end(upper.ctrl())?, end(apex.ctrl())?, end(lower.ctrl())?].map(|p| *p);
                let made = SpaceBezier::new(&ctrl)?;
                Some((long(vsub(arr(made.start()), arr(made.end()))) > TOUCHES).then(|| curve(&made)))
            };
            let mut edges = vec![curve(lower)];
            edges.extend(across(<[HPoint]>::last)?.map(|e| e.reversed()));
            edges.push(curve(upper).reversed());
            edges.extend(across(<[HPoint]>::first)?);
            faces.push(FaceSpec { loops: vec![run(edges, ahead)], surface: SurfSpec::Patch { rows: vec![*upper, *apex, *lower] }, probe: None });
        }

        let [near, far] = [0.0, PI].map(|angle| self.at(side, angle, [0.0, 0.0]));
        let joint = EdgeSpec::Arc { a: near.into(), b: far.into(), mid: self.at(side, FRAC_PI_2, [0.0, 0.0]).into() };
        // the two toes all along, piece by piece
        let toes: Vec<[SpaceBezier; 2]> = rows.iter().map(|piece| Some([piece.first()?[0], piece.last()?[2]])).collect::<Option<_>>()?;
        let ([up_near, toe_near], [up_far, toe_far]) = (toes.first()?.map(|r| arr(r.start())), toes.last()?.map(|r| arr(r.end())));
        let round = |centre: P3, seam: P3, probe: (P3, P3)| {
            let a = vadd(centre, seam);
            let surface =
                SurfSpec::Revolved { a: a.into(), b: vadd(a, self.ring.n).into(), axis_origin: centre.into(), axis: self.ring.n.into(), angle: TAU };
            (surface, Some((Vec3::from(probe.0), Vec3::from(probe.1))))
        };

        let mut wall = vec![joint.clone(), line(far, up_far)];
        wall.extend(toes.iter().rev().map(|r| curve(&r[0]).reversed()));
        wall.push(line(up_near, near));
        let out = self.way(side, FRAC_PI_2);
        let probe = (self.at(side, FRAC_PI_2, [0.0, 0.5 * (self.section)(FRAC_PI_2).up]), vscale(out, -1.0));
        let (surface, probe) = round(self.ring.centre, vscale(out, -self.ring.radius), probe);
        faces.push(FaceSpec { loops: vec![run(wall, !ahead)], surface, probe });

        let mut top = Vec::new();
        let mut edge = toe_near;
        if let Some(end) = self.crosses {
            let (from, mid, to) = (self.on_rim(side, 0.0), self.on_rim(side, 0.5 * end), self.on_rim(side, end));
            edge = from;
            let rim = match self.rim {
                Rim::Circle { .. } => EdgeSpec::Arc { a: from.into(), b: to.into(), mid: mid.into() },
                Rim::Line { .. } => line(from, to),
            };
            let mut face: Vec<EdgeSpec> = toes.iter().take(over).map(|r| curve(&r[1])).collect();
            face.extend([rim.reversed(), line(from, toe_near)]);
            top.push(rim);
            let (surface, probe) = match *self.rim {
                Rim::Circle { centre, radius } => {
                    let v = vsub(mid, centre);
                    let out = vunit(vsub(v, vscale(self.ring.n, dot(v, self.ring.n))))?;
                    let probe = vsub(mid, vscale(self.ring.n, 0.5 * (self.section)(0.5 * end).down));
                    round(centre, vscale(out, -radius), (probe, vscale(out, -1.0)))
                }
                Rim::Line { .. } => (SurfSpec::Plane, None),
            };
            faces.push(FaceSpec { loops: vec![run(face, !ahead)], surface, probe });
        }
        top.extend(toes.iter().skip(over).map(|r| curve(&r[1])));
        top.extend([line(toe_far, far), joint.reversed()]);
        if long(vsub(edge, near)) > TOUCHES {
            top.push(line(near, edge));
        }
        faces.push(FaceSpec { loops: vec![run(top, !ahead)], surface: SurfSpec::Plane, probe: None });
        Some(faces)
    }

    /// The bead. `None` where the boss stands between touching the rim and off it, or the faces do not close.
    pub(super) fn bead(&self) -> Option<Body> {
        let _span = solidcraft_profile::span("weld", "rim sewn");
        let least = self.rim.ledge(self.ring, self.way(1.0, 0.0));
        if least < -TOUCHES || (least > TOUCHES && least < FACE) {
            return None;
        }
        let mut faces = self.half(1.0)?;
        faces.extend(self.half(-1.0)?);
        solidcraft_kernel::sew(&faces).ok()
    }

    /// Whether `part` is proved to hold none of the bead, but for `slack` under its skin: cell by cell round it, what lies
    /// over the plate's top and what lies beside its side each on their own.
    pub(super) fn clear_of(&self, part: &Body, slack: f64) -> bool {
        let Some(under) = Under::of(part) else { return false };
        // (a cell's flat back dips into the round boss: by no more than half of `slack`)
        let widest = 2.0 * (1.0 - 0.5 * slack / self.ring.radius).clamp(0.0, 1.0).det_acos();
        let count = (std::f64::consts::TAU / widest).ceil().clamp(72.0, 2000.0) as usize;
        let at = |k: usize| std::f64::consts::TAU * k as f64 / count as f64;
        // the section at a place: its corners over the plate, and those beside it
        let read = |k: usize| -> Option<[Vec<Vec3>; 2]> {
            // (the sections are told from the place nearest the rim, the same either way)
            let (side, angle) = if at(k) > std::f64::consts::PI { (-1.0, std::f64::consts::TAU - at(k)) } else { (1.0, at(k)) };
            let section = (self.section)(angle);
            let strips = section.strips(section.runs[1] > 0.0)?;
            let face = strips.iter().flat_map(|strip| {
                (0..=12).map(move |i| {
                    let t = f64::from(i) / 12.0;
                    let by = [(1.0 - t) * (1.0 - t) * strip[0][2], 2.0 * t * (1.0 - t) * strip[1][2], t * t * strip[2][2]];
                    [0, 1].map(|i: usize| (by[0] * strip[0][i] + by[1] * strip[1][i] + by[2] * strip[2][i]) / (by[0] + by[1] + by[2]))
                })
            });
            let (mut over, mut beside): (Vec<[f64; 2]>, Vec<[f64; 2]>) = face.partition(|q| q[1] >= 0.0);
            over.extend([[0.0, 0.0], [section.toe + section.runs[1], 0.0]]);
            if !beside.is_empty() {
                beside.push([section.toe, 0.0]);
            }
            Some([over, beside].map(|corners| corners.into_iter().map(|q| self.at(side, angle, q).into()).collect()))
        };
        let Some(sections) = (0..=count).map(read).collect::<Option<Vec<[Vec<Vec3>; 2]>>>() else { return false };
        let between = |of: usize| sections.windows(2).map(move |two| [two[0][of].as_slice(), two[1][of].as_slice()].concat());
        let cells: Vec<Vec<Vec3>> = [0, 1].into_iter().flat_map(between).filter(|cell| !cell.is_empty()).collect();
        under.clear_of(&cells, slack)
    }
}

fn long(v: P3) -> f64 {
    dot(v, v).sqrt()
}
