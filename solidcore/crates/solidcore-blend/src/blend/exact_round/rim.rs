//! A chamfer (by one distance, two, or a distance and an angle) or a constant round, circular or
//! curvature-continuous, of a whole circular rim between two faces of revolution
//! about its axis (each a plane square to it, a cylinder or a cone), and a chamfer of a
//! straight edge between two planes, in closed form, as plain data. solidcore-ops' blends (its
//! `blend::exact_round::rim`) put them into the body's record.
//!
//! In the half-plane through the axis the two faces are straight lines from the rim, at the wedge
//! `alpha`. A chamfer's feet lie its setbacks along the lines from the rim
//! ([`ChamferDefinition::setbacks`] at `alpha`, the same all round); a round of radius `r`
//! touches each line `r / tan(alpha / 2)` from it, its centre on the bisector `r / sin(alpha / 2)`
//! from it. Turned about the axis the feet are circles, the chamfer a cone (a cylinder for feet at
//! one radius) and the round a torus. A curvature-continuous round has the round's feet; its
//! section is the sessions' of order 2 at the wedge's equal area thumbweight, the same in every
//! half-plane, with its control points on the two lines between the rim and the feet
//! ([`section_row`]).
//!
//! Not upstream (fillet speed). Every curve and net here is the rim's own NURBS form with its
//! control points moved by an affine map (scaled about the axis and carried along it), which
//! takes a rational curve to a rational curve at the same weights and parameter (Piegl & Tiller,
//! *The NURBS Book*, §4.2), so the contact circles, the new face and their pcurves run at the
//! rim's parameter, and a pcurve on an iso-line of a face's net moves to another iso-line.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::{
    add, arc, at_most, cross, dot, exceeds, norm, outward_normal, scale, sub, unit, Bounds, Plane,
    Side, V3,
};
use crate::blend::fillet_section::section::GnSectionFsg;
use crate::blend::fillet_section::turned_section::section_row;
use crate::eval::{Curve, Frame, Surface};
use crate::math::det;
use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};
use crate::Vec3;

/// How far from square or from one line, as one less the cosine, axes may be.
const SQUARE: f64 = 1e-12;
/// The least wedge, and the least short of a flat one, in radians.
const LEAST_WEDGE: f64 = 1e-3;

/// What a rim is blended with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RimSize {
    /// A round of this radius.
    Round(f64),
    /// A chamfer of these sizes, the first along the face of side 0.
    Chamfer(ChamferSize),
    /// A curvature-continuous round between the contacts of the round of this radius.
    Curvature(f64),
}

/// A section's control points in the half-plane through the axis: (radius, height), weight.
type Section = Vec<([f64; 2], f64)>;

/// A face beside a rim: its surface (a plane, a cylinder or a cone), and a vector into the face
/// from the rim's start: along the face's seam, or square to the rim in a plane.
#[derive(Clone, Copy)]
pub struct RimFace<'a> {
    /// The surface.
    pub surface: &'a Surface,
    /// The vector.
    pub into: V3,
}

/// The vector from the rim `curve` at `p` into the plane face `side` ([`RimFace::into`]):
/// `side.forward` says that the face's loop runs along the rim's `form`.
#[must_use]
pub fn into_plane(form: &Curve, side: Side<'_>) -> Option<V3> {
    let Curve::RationalSpline { homogeneous, .. } = form else {
        return None;
    };
    let along = unit(sub(
        point(homogeneous.get(1)?)?,
        point(homogeneous.first()?)?,
    ))?;
    let along = if side.forward {
        along
    } else {
        scale(along, -1.0)
    };
    // the face lies to the left of its loop seen from its natural normal
    unit(cross(Plane::of(side.plane)?.normal, along))
}

fn point(h: &[f64; 4]) -> Option<V3> {
    exceeds(h[3], 0.0).then(|| [h[0] / h[3], h[1] / h[3], h[2] / h[3]])
}

/// A cylinder's or cone's line in the half-plane of the axis `n` through `c`: its radius at the
/// height of `c` and what that grows by along `n`. `None` for another surface or another axis (to
/// `tol` over `reach` from `c`).
fn line_of(surface: &Surface, c: V3, n: V3, reach: f64, tol: f64) -> Option<[f64; 2]> {
    let (frame, r0, tan) = match surface {
        Surface::Cylinder { frame, radius } => (frame, *radius, 0.0),
        Surface::Cone {
            frame,
            radius_at_origin,
            half_angle,
        } => (frame, *radius_at_origin, det::tan(*half_angle)),
        _ => return None,
    };
    let axis = unit(cross(frame.x_axis, frame.y_axis))?;
    let off = sub(c, frame.origin);
    let height = dot(off, axis);
    let apart = norm(sub(off, scale(axis, height)));
    let turned = norm(cross(axis, n));
    if !at_most(apart + turned * reach, tol) {
        return None;
    }
    let sense = if dot(axis, n) > 0.0 { 1.0 } else { -1.0 };
    Some([r0 + height * tan, tan * sense])
}

/// A rim's chamfer or round.
#[derive(Clone, Debug)]
pub struct Rim {
    centre: V3,
    /// The axis, the rim's form turning right-handed about it.
    axis: V3,
    /// The unit direction from the axis to the rim's start.
    start: V3,
    radius: f64,
    knots: Vec<f64>,
    homogeneous: Vec<[f64; 4]>,
    size: RimSize,
    wedge: f64,
    /// How far from the rim along each face its contact is.
    setbacks: [f64; 2],
    /// (radius, height) of the contact on each face, and of the ball's centre (a chamfer's:
    /// where the faces' normals at its feet meet).
    feet: [[f64; 2]; 2],
    ball: [f64; 2],
}

impl Rim {
    /// The blend of `size` of the whole circle `curve`, held on `form` over `interval`, between
    /// `faces`; `None` where the rim or a face is of another kind, a face is not about the rim's
    /// axis (to `tolerance`), the faces nearly fold or run on into each other, the feet reach the
    /// axis, the new face is a flat ring, or a round's tube reaches the axis.
    #[must_use]
    pub fn new(
        curve: &Curve,
        form: &Curve,
        interval: [f64; 2],
        faces: [RimFace<'_>; 2],
        size: RimSize,
        tolerance: f64,
    ) -> Option<Rim> {
        let (Curve::Circle { frame, radius }, Curve::RationalSpline { knots, homogeneous }) =
            (curve, form)
        else {
            return None;
        };
        let given = match size {
            RimSize::Round(r) | RimSize::Curvature(r) => r,
            RimSize::Chamfer(size) => size.right_wedge_reach(),
        };
        if !(given > 0.0 && given.is_finite() && *radius > 0.0) {
            return None;
        }
        // the whole form, once round, its ends at one point
        let degree = knots.len().checked_sub(homogeneous.len() + 1)?;
        let whole = [*knots.get(degree)?, *knots.get(homogeneous.len())?];
        let span = whole[1] - whole[0];
        if !interval
            .iter()
            .zip(&whole)
            .all(|(a, b)| (a - b).abs() <= 1e-12 * span)
        {
            return None;
        }
        let centre = frame.origin;
        let mut axis = unit(cross(frame.x_axis, frame.y_axis))?;
        let points: Vec<V3> = homogeneous.iter().map(point).collect::<Option<_>>()?;
        let (first, last) = (*points.first()?, *points.last()?);
        if norm(sub(first, last)) > 1e-9 * radius.max(1.0) {
            return None;
        }
        if dot(
            cross(sub(first, centre), sub(*points.get(1)?, centre)),
            axis,
        ) < 0.0
        {
            axis = scale(axis, -1.0);
        }
        // every control point in the rim's plane, the start on the rim, one turn in all
        let flat = |p: &V3| dot(sub(*p, centre), axis).abs() <= tolerance;
        let turn: f64 = points
            .windows(2)
            .map(|w| match w {
                [a, b] => {
                    let (a, b) = (sub(*a, centre), sub(*b, centre));
                    det::atan2(dot(cross(a, b), axis), dot(a, b))
                }
                _ => 0.0,
            })
            .sum();
        if !points.iter().all(flat)
            || (norm(sub(first, centre)) - radius).abs() > tolerance
            || (turn - std::f64::consts::TAU).abs() > 1e-6
        {
            return None;
        }
        let from = sub(first, centre);
        let start = unit(sub(from, scale(axis, dot(from, axis))))?;
        // each face's line from the rim: (radius, height) of a unit step into the face
        let reach = radius + given;
        let mut rays = [[0.0; 2]; 2];
        for (ray, face) in rays.iter_mut().zip(&faces) {
            let into = unit(face.into)?;
            let step = [dot(into, start), dot(into, axis)];
            *ray = if let Some(plane) = Plane::of(face.surface) {
                if 1.0 - dot(plane.normal, axis).abs() > SQUARE
                    || dot(sub(centre, plane.origin), plane.normal).abs() > tolerance
                {
                    return None;
                }
                [step[0].signum(), 0.0]
            } else {
                let [r, slope] = line_of(face.surface, centre, axis, reach, tolerance)?;
                if (r - radius).abs() > tolerance {
                    return None;
                }
                let long = (1.0 + slope * slope).sqrt();
                let sense = step[1].signum();
                [sense * slope / long, sense / long]
            };
            // (the step comes from the body's vertices or control points: it only says which way)
            if ray[0] * step[0] + ray[1] * step[1] < 1.0 - 1e-6 {
                return None;
            }
        }
        let [a, b] = rays;
        let wedge = det::atan2((a[0] * b[1] - a[1] * b[0]).abs(), a[0] * b[0] + a[1] * b[1]);
        if !(wedge > LEAST_WEDGE && wedge < std::f64::consts::PI - LEAST_WEDGE) {
            return None;
        }
        let at = |ray: [f64; 2], s: f64| [radius + ray[0] * s, ray[1] * s];
        let (setbacks, ball) = match size {
            RimSize::Round(r) | RimSize::Curvature(r) => {
                let (bx, by) = (a[0] + b[0], a[1] + b[1]);
                let half = det::hypot(bx, by);
                let ball = at([bx / half, by / half], r / det::sin(wedge / 2.0));
                ([r / det::tan(wedge / 2.0); 2], ball)
            }
            RimSize::Chamfer(size) => {
                let chamfer = ChamferDefinition::new(size, wedge).ok()?;
                let setbacks = chamfer.setbacks();
                // from side 0's foot square to its line, on side 1's side of it
                let [offset, _] = chamfer.offsets().ok()?;
                let offset = offset * (a[0] * b[1] - a[1] * b[0]).signum();
                let [r, h] = at(a, setbacks[0]);
                (setbacks, [r - a[1] * offset, h + a[0] * offset])
            }
        };
        let feet = [at(a, setbacks[0]), at(b, setbacks[1])];
        let largest = setbacks[0].max(setbacks[1]);
        let room = 1e-6 * reach.max(radius + largest) + 10.0 * tolerance;
        if !feet.iter().all(|f| f[0] > room) || !setbacks.iter().all(|s| exceeds(*s, room)) {
            return None;
        }
        match size {
            // a flat ring (feet at one height): the sessions' own way
            RimSize::Chamfer(_) => {
                if (feet[1][1] - feet[0][1]).abs() <= 1e-3 * largest {
                    return None;
                }
            }
            // a ring torus: its tube clear of its axis
            RimSize::Round(r) | RimSize::Curvature(r) => {
                if !exceeds(ball[0], r + room) {
                    return None;
                }
            }
        }
        Some(Rim {
            centre,
            axis,
            start,
            radius: *radius,
            knots: knots.clone(),
            homogeneous: homogeneous.clone(),
            size,
            wedge,
            setbacks,
            feet,
            ball,
        })
    }

    /// What the rim is blended with.
    #[must_use]
    pub fn size(&self) -> RimSize {
        self.size
    }

    /// The rim's start.
    #[must_use]
    pub fn start_point(&self) -> V3 {
        self.at_start([self.radius, 0.0])
    }

    /// How far from the rim along each face its contact is.
    #[must_use]
    pub fn setbacks(&self) -> [f64; 2] {
        self.setbacks
    }

    /// The larger of [`Rim::setbacks`].
    #[must_use]
    pub fn largest_setback(&self) -> f64 {
        self.setbacks[0].max(self.setbacks[1])
    }

    /// The angle between the two faces, on the side of the blend.
    #[must_use]
    pub fn wedge(&self) -> f64 {
        self.wedge
    }

    /// How far from its curve a pcurve of the rim, `tolerance` from it, can be once moved to a
    /// contact: scaled as the wider of the rim and its contacts is to the rim.
    #[must_use]
    pub fn moved_tolerance(&self, tolerance: f64) -> f64 {
        let spread = self
            .feet
            .iter()
            .fold(1.0, |m: f64, f| m.max(f[0] / self.radius));
        tolerance * spread
    }

    /// The point at (radius, height) `p` in the half-plane through the rim's start.
    fn at_start(&self, p: [f64; 2]) -> V3 {
        add(
            self.centre,
            add(scale(self.start, p[0]), scale(self.axis, p[1])),
        )
    }

    /// The contact's start on face `side`.
    #[must_use]
    pub fn foot(&self, side: usize) -> Option<V3> {
        self.feet.get(side).map(|f| self.at_start(*f))
    }

    /// The ball's centre at the rim's start (a chamfer's: where the normals at its feet meet).
    #[must_use]
    pub fn ball(&self) -> V3 {
        self.at_start(self.ball)
    }

    /// The rim's form moved to the circle of (radius, height) `p`, its weights times `w`.
    fn moved(&self, p: [f64; 2], w: f64) -> Vec<[f64; 4]> {
        let ratio = p[0] / self.radius;
        let centre = add(self.centre, scale(self.axis, p[1]));
        self.homogeneous
            .iter()
            .map(|h| {
                let q = sub([h[0] / h[3], h[1] / h[3], h[2] / h[3]], self.centre);
                let q = sub(q, scale(self.axis, dot(q, self.axis)));
                let x = add(centre, scale(q, ratio));
                let w = w * h[3];
                [x[0] * w, x[1] * w, x[2] * w, w]
            })
            .collect()
    }

    fn frame(&self, height: f64) -> Frame {
        Frame {
            origin: add(self.centre, scale(self.axis, height)),
            x_axis: self.start,
            y_axis: cross(self.axis, self.start),
        }
    }

    /// The contact circle on face `side`, and its form at the rim's parameter.
    #[must_use]
    pub fn contact(&self, side: usize) -> Option<(Curve, Curve)> {
        let f = *self.feet.get(side)?;
        Some((
            Curve::Circle {
                frame: self.frame(f[1]),
                radius: f[0],
            },
            Curve::RationalSpline {
                knots: self.knots.clone(),
                homogeneous: self.moved(f, 1.0),
            },
        ))
    }

    /// A curvature-continuous round's section: its control points (radius, height) and weights.
    fn curvature(&self) -> Option<Section> {
        let w = GnSectionFsg::equal_area_thumbweight(2, self.wedge).ok()?;
        let arms = self.feet.map(|f| [f[0] - self.radius, f[1]]);
        let row = section_row(2, w, [self.radius, 0.0], arms);
        Some(
            row.into_iter()
                .map(|(p, w)| (p.map(|x| x / w), w))
                .collect(),
        )
    }

    /// The new face's seam at the rim's start, over [0, 1] from the contact on side 0 to the one
    /// on side 1: a line, an arc with its form, or a curvature-continuous round's section.
    #[must_use]
    pub fn seam(&self) -> Option<(Curve, Option<Curve>)> {
        let [a, b] = [self.foot(0)?, self.foot(1)?];
        Some(match self.size {
            RimSize::Chamfer(_) => (Curve::Line { start: a, end: b }, None),
            RimSize::Round(r) => {
                let (circle, form) = arc(self.ball(), r, a, b)?;
                (circle, Some(form))
            }
            RimSize::Curvature(_) => {
                let homogeneous: Vec<[f64; 4]> = self
                    .curvature()?
                    .into_iter()
                    .map(|(p, w)| {
                        let x = self.at_start(p);
                        [x[0] * w, x[1] * w, x[2] * w, w]
                    })
                    .collect();
                let knots = one_span(homogeneous.len());
                (Curve::RationalSpline { knots, homogeneous }, None)
            }
        })
    }

    /// The new face: its cone, cylinder or torus (a curvature-continuous round's: its net), and
    /// its net, u the rim's parameter and v the seam's.
    #[must_use]
    pub fn face(&self) -> Option<(Surface, Surface)> {
        let [a, b] = self.feet;
        // the section's control points: (radius, height), weight
        let (label, v_knots, section): (Option<Surface>, Vec<f64>, Section) = match self.size {
            RimSize::Chamfer(_) => {
                let tan = (b[0] - a[0]) / (b[1] - a[1]);
                let frame = self.frame(a[1]);
                let label = if tan.abs() <= 1e-12 {
                    Surface::Cylinder {
                        frame,
                        radius: a[0],
                    }
                } else {
                    Surface::Cone {
                        frame,
                        radius_at_origin: a[0],
                        half_angle: det::atan2(tan, 1.0),
                    }
                };
                (Some(label), one_span(2), vec![(a, 1.0), (b, 1.0)])
            }
            RimSize::Curvature(_) => {
                let section = self.curvature()?;
                (None, one_span(section.len()), section)
            }
            RimSize::Round(r) => {
                let (_, Some(Curve::RationalSpline { knots, homogeneous })) = self.seam()? else {
                    return None;
                };
                let section = homogeneous
                    .iter()
                    .map(|h| {
                        let d = sub(point(h)?, self.centre);
                        Some(([dot(d, self.start), dot(d, self.axis)], h[3]))
                    })
                    .collect::<Option<_>>()?;
                let label = Surface::Torus {
                    frame: self.frame(self.ball[1]),
                    major_radius: self.ball[0],
                    minor_radius: r,
                    tube_start: 0.0,
                };
                (Some(label), knots, section)
            }
        };
        let columns: Vec<Vec<[f64; 4]>> = section.iter().map(|(p, w)| self.moved(*p, *w)).collect();
        let homogeneous = (0..self.homogeneous.len())
            .map(|i| {
                columns
                    .iter()
                    .map(|c| c.get(i).copied())
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>()?;
        let net = Surface::RationalSpline {
            u_knots: self.knots.clone(),
            v_knots,
            homogeneous,
        };
        Some((label.unwrap_or_else(|| net.clone()), net))
    }

    /// The ring of material the blend takes away or adds lies in the triangle of the rim and its
    /// feet turned about the axis (an arc lies inside the tangents at its ends, a
    /// curvature-continuous section in the hull of its control points on them): that triangle.
    fn triangle(&self) -> [[f64; 2]; 3] {
        [[self.radius, 0.0], self.feet[0], self.feet[1]]
    }

    /// The box round that ring.
    #[must_use]
    pub fn reach(&self) -> Bounds {
        let mut out = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
        for [r, h] in self.triangle() {
            let c = add(self.centre, scale(self.axis, h));
            let half = |n: f64| r * (1.0 - n * n).max(0.0).sqrt();
            let grow = [half(self.axis[0]), half(self.axis[1]), half(self.axis[2])];
            for ((o, x), g) in out[0].iter_mut().zip(c).zip(grow) {
                *o = o.min(x - g);
            }
            for ((o, x), g) in out[1].iter_mut().zip(c).zip(grow) {
                *o = o.max(x + g);
            }
        }
        out
    }

    /// Whether the ring keeps `margin` clear of a face on `surface` whose points lie in the hull
    /// of `points`; `false` where neither a plane beside the ring nor a surface about the same
    /// axis says so.
    #[must_use]
    pub fn clear_of_face(&self, surface: &Surface, points: &[V3], margin: f64) -> bool {
        if let Some(plane) = Plane::of(surface) {
            let lean = norm(cross(plane.normal, self.axis));
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for [r, h] in self.triangle() {
                let c = add(self.centre, scale(self.axis, h));
                let s = dot(plane.normal, sub(c, plane.origin));
                lo = lo.min(s - r * lean);
                hi = hi.max(s + r * lean);
            }
            return lo > margin || hi < -margin;
        }
        let heights = points.iter().map(|p| dot(sub(*p, self.centre), self.axis));
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for h in heights {
            lo = lo.min(h);
            hi = hi.max(h);
        }
        if !(lo.is_finite() && hi.is_finite()) {
            return false;
        }
        let far = lo.abs().max(hi.abs()) + self.radius + self.largest_setback();
        let Some([r, slope]) = line_of(surface, self.centre, self.axis, far, margin / 4.0) else {
            return false;
        };
        apart(
            &self.triangle(),
            &[[r + slope * lo, lo], [r + slope * hi, hi]],
            margin,
        )
    }

    /// Whether the ring keeps `margin` clear of a face on `surface`, a cylinder along the rim's
    /// axis but not about it, whose boundary lies in the hull of `boundary`: seen along the axis.
    /// The cylinder's lines run out of a face with an end, so the face covers no more there than
    /// its boundary does. `false` for another surface.
    #[must_use]
    pub fn clear_of_wall(&self, surface: &Surface, boundary: &[V3], margin: f64) -> bool {
        let frame = match surface {
            Surface::Cylinder { frame, .. } => frame,
            Surface::Cone {
                frame, half_angle, ..
            } if *half_angle == 0.0 => frame,
            _ => return false,
        };
        let far = boundary
            .iter()
            .map(|p| norm(sub(*p, self.centre)))
            .fold(self.radius, f64::max);
        let Some(axis) = unit(cross(frame.x_axis, frame.y_axis)) else {
            return false;
        };
        // (what the lean moves a point of the face by is within the second margin)
        if !at_most(norm(cross(axis, self.axis)) * 2.0 * far, margin) {
            return false;
        }
        let flat: Vec<V3> = boundary
            .iter()
            .map(|p| sub(*p, scale(self.axis, dot(sub(*p, self.centre), self.axis))))
            .collect();
        let [a, b, c] = self.triangle().map(|t| t[0]);
        let ring = Ring {
            centre: self.centre,
            radii: [a.min(b).min(c), a.max(b).max(c)],
        };
        ring.clear_of_hull(&flat, 2.0 * margin)
    }

    /// Where this rim's contact on the plane face `sides[0]` and `other`'s on the same face,
    /// `sides[1]`, touch from outside each other. `None` where they do not, or where a blend
    /// reaches farther out along the plane than its contact there: what the two take away or add
    /// then meets nowhere but on the normal at the touch ([`super::touch`]).
    #[must_use]
    pub fn touches(&self, other: &Rim, sides: [usize; 2], tol: f64) -> Option<V3> {
        let disc = |rim: &Rim, side: usize| {
            let widest = rim.feet.get(side)?[0];
            let inner = rim.radius.max(rim.feet.get(1 - side.min(1))?[0]);
            let covered = exceeds(widest, inner) && !matches!(rim.size, RimSize::Curvature(_));
            covered.then_some(widest)
        };
        let radii = [disc(self, sides[0])?, disc(other, sides[1])?];
        super::touch::discs_touch([self.centre, other.centre], radii, tol)
    }

    /// Whether the ring keeps `margin` clear of `other`'s: about the same axis in its half-plane,
    /// about a parallel one seen along it, where each ring lies in the disc of its widest point.
    /// `false` for any other axis.
    #[must_use]
    pub fn clear_of_rim(&self, other: &Rim, margin: f64) -> bool {
        let off = sub(other.centre, self.centre);
        let height = dot(off, self.axis);
        let far = height.abs()
            + self.radius
            + other.radius
            + self.largest_setback()
            + other.largest_setback();
        let aside = norm(sub(off, scale(self.axis, height)));
        // (how far the lean moves a point of the other ring, seen along this axis)
        let lean = norm(cross(self.axis, other.axis)) * far;
        if aside + lean > margin / 4.0 {
            let widest = |rim: &Rim| rim.triangle().iter().fold(0.0, |m: f64, p| m.max(p[0]));
            return at_most(lean, margin / 4.0)
                && exceeds(aside, widest(self) + widest(other) + 1.25 * margin);
        }
        let sense = if dot(self.axis, other.axis) > 0.0 {
            1.0
        } else {
            -1.0
        };
        let theirs = other.triangle().map(|[r, h]| [r, height + sense * h]);
        apart(&self.triangle(), &theirs, margin)
    }

    /// The flat ring the blend sweeps on a plane face `side`: its centre and its inner and outer
    /// radius.
    #[must_use]
    pub fn swept(&self, side: usize) -> Option<Ring> {
        let r = self.feet.get(side)?[0];
        Some(Ring {
            centre: self.centre,
            radii: [r.min(self.radius), r.max(self.radius)],
        })
    }
}

/// A blend's contact on a plane face, with the edge it is of.
#[derive(Clone, Copy, Debug)]
pub enum OnPlane {
    /// A rim's: the centre, the rim's radius and the contact's.
    Circle {
        /// The centre of both.
        centre: V3,
        /// The rim's radius, then the contact's.
        radii: [f64; 2],
    },
    /// A straight edge's.
    Line {
        /// The edge's ends.
        ends: [V3; 2],
        /// The step from the edge to the contact.
        step: V3,
        /// How much of the contact the corners may take at each end ([`mitred`]).
        cut: [f64; 2],
    },
}

/// Where a contact runs inside another blend's strip ([`Rim::holds`]): the way from the contact's
/// edge to its point deepest in the strip, and how far from there the strip is sure to hold it.
#[derive(Clone, Copy, Debug)]
pub struct Held {
    way: [V3; 2],
    half: f64,
}

impl Held {
    /// Whether the circle at `centre` of `radius` keeps off it, to `slack`: beside it or round it.
    #[must_use]
    pub fn off_circle(&self, centre: V3, radius: f64, slack: f64) -> bool {
        let [p, q] = self.way;
        let (from, along) = (sub(centre, p), sub(q, p));
        let l2 = dot(along, along);
        let t = if l2 > 0.0 {
            (dot(from, along) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let least = norm(sub(from, scale(along, t)));
        let most = norm(from).max(norm(sub(centre, q)));
        least >= radius + self.half - slack || most + self.half <= radius + slack
    }

    /// Whether the box of `points` keeps more than `slack` off it.
    #[must_use]
    pub fn off_box(&self, points: &[V3], slack: f64) -> bool {
        let (Some([lo, hi]), Some(theirs)) = (super::bounds(&self.way), super::bounds(points))
        else {
            return false;
        };
        let grown = [lo.map(|x| x - self.half), hi.map(|x| x + self.half)];
        !super::overlap(&grown, &theirs, slack)
    }
}

/// The length of `v`.
#[must_use]
pub fn length(v: V3) -> f64 {
    norm(v)
}

/// Whether a chamfer of these setbacks may have one offset for both its faces, as a ball has: the
/// sessions then size it as one. (The offsets differ by the setbacks' difference times
/// `1 / tan(wedge / 2)`; a millionth is well over what the sessions take for none.)
#[must_use]
pub fn one_offset(setbacks: [f64; 2]) -> bool {
    let [a, b] = setbacks;
    at_most((a - b).abs(), 1e-6 * a.max(b))
}

/// The setbacks of a chamfer of `size` between faces square to each other; `None` where it has
/// none there, or is given by its chord.
#[must_use]
pub fn square_setbacks(size: ChamferSize) -> Option<[f64; 2]> {
    match size {
        ChamferSize::Distances(setbacks) => Some(setbacks),
        ChamferSize::DistanceAngle { distance, angle } if angle < std::f64::consts::FRAC_PI_2 => {
            Some([distance, distance * det::tan(angle)])
        }
        _ => None,
    }
}

/// How much two strips must overlap for the fillet sessions' band check to be sure to see it, the
/// largest setback being `setback` and the least known edge or face known to `tolerance`: twice
/// the margin blends are built at in closed form, which is twenty of the check's own tolerances.
#[must_use]
pub fn sure_depth(setback: f64, tolerance: f64) -> f64 {
    2.0 * super::margin(setback, tolerance)
}

/// How far past an edge a contact still counts as touching it, on a body of `tolerance`: a tenth
/// of what the sessions take for a touch.
#[must_use]
pub fn touching(tolerance: f64) -> f64 {
    0.1 * tolerance
}

/// Whether two strips `setbacks` wide cover more than `depth` of the `land` between their edges
/// twice.
#[must_use]
pub fn overlaps(land: f64, setbacks: [f64; 2], depth: f64) -> bool {
    exceeds(setbacks[0] + setbacks[1], land + depth)
}

/// How far a contact `setback` from its edge falls short of the edge's end, where the edge meets
/// one of no larger setback on the same face: `into` and `other` run into the two edges from
/// there.
#[must_use]
pub fn mitred(into: V3, other: V3, setback: f64) -> f64 {
    let turn = det::atan2(norm(cross(into, other)), dot(into, other));
    setback / det::tan(turn / 2.0)
}

impl Rim {
    /// The blend's contact on a plane face `side`.
    #[must_use]
    pub fn on_plane(&self, side: usize) -> Option<OnPlane> {
        Some(OnPlane::Circle {
            centre: self.centre,
            radii: [self.radius, self.feet.get(side)?[0]],
        })
    }

    /// The width of the plane face between the rim of a hole in it and the edge of `other`;
    /// `None` where they are not beside each other on it.
    #[must_use]
    pub fn land(&self, other: &OnPlane) -> Option<f64> {
        let land = match *other {
            OnPlane::Circle {
                centre,
                radii: [edge, contact],
            } => {
                let apart = norm(sub(centre, self.centre));
                if contact > edge {
                    apart - edge - self.radius
                } else {
                    edge - apart - self.radius
                }
            }
            OnPlane::Line { ends: [p, q], .. } => {
                let along = unit(sub(q, p))?;
                let from = sub(self.centre, p);
                let at = dot(from, along);
                if at < 0.0 || at > norm(sub(q, p)) {
                    return None;
                }
                norm(sub(from, scale(along, at))) - self.radius
            }
        };
        exceeds(land, 0.0).then_some(land)
    }

    /// The part of the contact `other` that the strip this rim's blend takes off the plane face
    /// `side` holds deeper than `depth`; `None` where that is not told, or where the fillet
    /// sessions' band check (`geometry_bands_clear_other_rails`) might pass over it.
    ///
    /// That check cuts `other` where it crosses this rim's contact and tests the middle, by the
    /// curve's parameter, of each piece: a piece whose middle lies in the strip, between the
    /// contact and the rim, by more than the solvers' tolerance refuses. It leaves out a middle
    /// whose foot on the rim is the rim's vertex, and one off the face. So here:
    ///
    /// - `other` crosses the contact at two points, the same way from their middle (by symmetry).
    ///   The middle of the piece, or of the longer of its two parts where the closed curve's
    ///   own start splits it, lies within two thirds of the way from there to a crossing, for any
    ///   parameter that runs at most twice as fast in one place of the piece as in another. The
    ///   depth falls from the middle to the crossings, so it is asked at two thirds.
    /// - The rim's vertex lies outside the angle that part is seen under from this rim's centre.
    /// - It is no nearer the centre than the rim, to `slack`. That no other edge of the face comes
    ///   between is the caller's to ask ([`Held::off_circle`], [`Held::off_box`]).
    #[must_use]
    pub fn holds(&self, side: usize, other: &OnPlane, depth: f64, slack: f64) -> Option<Held> {
        let (lo, hi) = (self.radius, self.feet.get(side)?[0]);
        // the strip round a hole, wider than the check takes for one
        if !exceeds(hi - lo, 2.0 * depth) {
            return None;
        }
        // the nearest of the contact: how far, which way, how far it is back to its edge
        // from there; at two thirds of the way to a crossing: how far, and how far along; and
        // the half of the angle the contact up to there is seen under
        let (near, to, back, [far, half], seen) = match *other {
            OnPlane::Circle {
                centre,
                radii: [edge, contact],
            } => {
                let off = sub(centre, self.centre);
                let apart = norm(off);
                let hole = contact > edge;
                let near = if hole {
                    apart - contact
                } else {
                    contact - apart
                };
                if !(exceeds(apart, slack) && exceeds(near, 0.0)) {
                    return None;
                }
                let square = apart * apart + contact * contact;
                let cos = (square - hi * hi) / (2.0 * apart * contact);
                if !exceeds(1.0, cos.abs()) || (!hole && contact * cos <= apart) {
                    return None;
                }
                let turn = det::atan2((1.0 - cos * cos).max(0.0).sqrt(), cos) * 2.0 / 3.0;
                let far = square - 2.0 * apart * contact * det::cos(turn);
                let (across, along) = (contact * det::sin(turn), contact * det::cos(turn));
                // (a hole's contact is seen the widest where the line of sight touches it)
                let widest = hole && along * apart <= contact * contact;
                let seen = if widest {
                    det::atan2(contact, (apart * apart - contact * contact).sqrt())
                } else {
                    det::atan2(across, (apart - along).abs())
                };
                let way = if hole { 1.0 } else { -1.0 };
                (
                    near,
                    scale(off, way / apart),
                    (contact - edge).abs(),
                    [far.max(0.0).sqrt(), contact * turn],
                    seen,
                )
            }
            OnPlane::Line {
                ends: [p, q],
                step,
                cut,
            } => {
                let along = unit(sub(q, p))?;
                let start = add(p, step);
                let at = dot(sub(self.centre, start), along);
                let off = sub(add(start, scale(along, at)), self.centre);
                let near = norm(off);
                // the edge lies past its contact, seen from the centre
                if !exceeds(-dot(step, off), 0.0) || !exceeds(hi, near) {
                    return None;
                }
                let half = (hi * hi - near * near).sqrt();
                if at - half <= cut[0] || at + half >= norm(sub(q, p)) - cut[1] {
                    return None;
                }
                let half = half * 2.0 / 3.0;
                (
                    near,
                    unit(off)?,
                    norm(step),
                    [det::hypot(near, half), half],
                    det::atan2(half, near),
                )
            }
        };
        let vertex = det::atan2(norm(cross(self.start, to)), dot(self.start, to));
        if near < lo - slack || !at_most(far, hi - depth) || !exceeds(vertex, seen + 1e-3) {
            return None;
        }
        let at = add(self.centre, scale(to, near));
        Some(Held {
            way: [add(at, scale(to, back)), at],
            half,
        })
    }
}

/// The knots of one span over [0, 1] on `count` control points.
fn one_span(count: usize) -> Vec<f64> {
    [vec![0.0; count], vec![1.0; count]].concat()
}

/// A flat ring on a plane, or a circle (its radii equal).
#[derive(Clone, Copy, Debug)]
pub struct Ring {
    /// The centre.
    pub centre: V3,
    /// The inner and the outer radius.
    pub radii: [f64; 2],
}

impl Ring {
    /// A box that holds the ring.
    #[must_use]
    pub fn bounds(&self) -> Bounds {
        let (c, hi) = (self.centre, self.radii[1]);
        [c.map(|x| x - hi), c.map(|x| x + hi)]
    }

    /// Whether the ring keeps `margin` clear of `other` on its plane: beside it, inside it or
    /// round it.
    #[must_use]
    pub fn clear_of(&self, other: &Ring, margin: f64) -> bool {
        let d = norm(sub(self.centre, other.centre));
        let ([lo, hi], [low, high]) = (self.radii, other.radii);
        d > hi + high + margin || d + hi < low - margin || d + high < lo - margin
    }

    /// Whether the ring keeps `margin` clear of the hull of `points` on its plane.
    #[must_use]
    pub fn clear_of_hull(&self, points: &[V3], margin: f64) -> bool {
        let from: Vec<V3> = points.iter().map(|p| sub(*p, self.centre)).collect();
        if from.is_empty() {
            return false;
        }
        if from.iter().all(|p| norm(*p) < self.radii[0] - margin) {
            return true;
        }
        // a line that has the hull on its far side from the ring: square to the way to the
        // hull's middle or to a point of it, or along a side of its control polygon
        let past = |d: V3| {
            unit(d).is_some_and(|d| from.iter().all(|p| dot(*p, d) > self.radii[1] + margin))
        };
        let middle = scale(
            from.iter().fold([0.0; 3], |m, p| add(m, *p)),
            1.0 / from.len() as f64,
        );
        past(middle)
            || from.iter().any(|p| past(*p))
            || from.windows(2).any(|w| match w {
                [a, b] => {
                    let along = sub(*b, *a);
                    let l2 = dot(along, along);
                    l2 > 0.0 && past(sub(*a, scale(along, dot(*a, along) / l2)))
                }
                _ => false,
            })
    }
}

/// Whether a line with the direction of a side of the convex polygons `a` or `b` parts them by
/// more than `margin`.
fn apart(a: &[[f64; 2]], b: &[[f64; 2]], margin: f64) -> bool {
    let parts = |poly: &[[f64; 2]]| {
        poly.iter().zip(poly.iter().cycle().skip(1)).any(|(p, q)| {
            let n = [p[1] - q[1], q[0] - p[0]];
            let l = det::hypot(n[0], n[1]);
            if !exceeds(l, 1e-12) {
                return false;
            }
            let span = |poly: &[[f64; 2]]| {
                poly.iter()
                    .map(|x| (x[0] * n[0] + x[1] * n[1]) / l)
                    .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], x| {
                        [lo.min(x), hi.max(x)]
                    })
            };
            let ([a0, a1], [b0, b1]) = (span(a), span(b));
            b0 > a1 + margin || a0 > b1 + margin
        })
    };
    parts(a) || parts(b)
}

/// A chamfer of a convex straight edge between two planes.
#[derive(Clone, Copy, Debug)]
pub struct Bevel {
    /// The step from the edge to the contact line on each side's plane.
    pub steps: [V3; 2],
    /// The angle between the planes, in the material.
    pub wedge: f64,
    /// The unit normal of the chamfer's plane, out of the material.
    pub normal: V3,
    /// The step from the edge to where the planes' normals at the feet meet.
    pub ball: V3,
}

impl Bevel {
    /// The chamfer of `size`, its first setback along side 0, on the planes `sides` of the edge
    /// from `a` to `b`; `None` for a concave edge, planes that do not hold the edge, or nearly
    /// folded or flat ones, and a size the planes' angle does not take.
    #[must_use]
    pub fn new(a: V3, b: V3, sides: [Side<'_>; 2], size: ChamferSize) -> Option<Bevel> {
        // a round's own checks, whatever its radius: the edge on both planes, the faces' sides,
        // the convexity
        let round = super::Round::new(a, b, sides, 1.0)?;
        if !round.convex() {
            return None;
        }
        let d = unit(sub(b, a))?;
        let mut into = [[0.0; 3]; 2];
        for (m, side) in into.iter_mut().zip(&sides) {
            let along = if side.forward { d } else { scale(d, -1.0) };
            *m = unit(cross(Plane::of(side.plane)?.normal, along))?;
        }
        let [m0, m1] = into;
        let wedge = det::atan2(norm(cross(m0, m1)), dot(m0, m1));
        if !(wedge > LEAST_WEDGE && wedge < std::f64::consts::PI - LEAST_WEDGE) {
            return None;
        }
        let chamfer = ChamferDefinition::new(size, wedge).ok()?;
        let ([s0, s1], [offset, _]) = (chamfer.setbacks(), chamfer.offsets().ok()?);
        let steps = [scale(m0, s0), scale(m1, s1)];
        // square to the edge and to the line between the feet, out of the material: away from
        // the feet, seen from the edge
        let normal = unit(cross(d, sub(steps[1], steps[0])))?;
        let normal = if dot(normal, m0) > 0.0 {
            scale(normal, -1.0)
        } else {
            normal
        };
        let inward = scale(outward_normal(sides[0].plane, sides[0].outward)?, -1.0);
        Some(Bevel {
            steps,
            wedge,
            normal,
            ball: add(steps[0], scale(inward, offset)),
        })
    }

    /// The larger of the chamfer's setbacks.
    #[must_use]
    pub fn largest_setback(&self) -> f64 {
        norm(self.steps[0]).max(norm(self.steps[1]))
    }

    /// The chamfer's plane through `at`, its u along `along`, its natural normal out of the
    /// material.
    #[must_use]
    pub fn plane(&self, at: V3, along: V3) -> Option<Surface> {
        let u = unit(along)?;
        Some(Surface::Plane {
            origin: at,
            u_axis: u,
            v_axis: cross(self.normal, u),
        })
    }
}

/// The point of a pcurve's homogeneous control point; `None` where its weight is not positive.
#[must_use]
pub fn unweighted(h: [f64; 3]) -> Option<[f64; 2]> {
    (h[2] > 0.0).then(|| [h[0] / h[2], h[1] / h[2]])
}

/// Moves a pcurve's homogeneous control point to the value `to` of axis `a`.
#[must_use]
pub fn put_on_iso_line(h: &mut [f64; 3], a: usize, to: f64) -> Option<()> {
    let w = h[2];
    *h.get_mut(a)? = to * w;
    Some(())
}

/// Whether two control points' weights are one, to rounding.
#[must_use]
pub fn same_weight(p: f64, q: f64) -> bool {
    (p - q).abs() <= 1e-14 * p.abs()
}

/// The axis of a net's (u, v) along a face's seam, from what its rim's pcurve covers on each: the
/// one it covers less of.
#[must_use]
pub fn seam_axis([a, b]: [[f64; 2]; 2]) -> usize {
    usize::from(b[1] - b[0] < a[1] - a[0])
}

/// The rim's parameter along its seam, and what a millimetre along the seam is in it: `rim` what
/// the rim's pcurve covers there, `seam` the parameters at the seam's end at the rim and its far
/// end, for each of its uses, `into` the seam itself. `None` where the seam does not start on the
/// rim, its uses differ, or the rim is not on one iso-line (to a tenth of `tolerance`).
#[must_use]
pub fn seam_run(rim: [f64; 2], seam: &[[f64; 2]], into: V3, tolerance: f64) -> Option<[f64; 2]> {
    let [lo, hi] = rim;
    let from = 0.5 * (lo + hi);
    let mut far_at = None;
    for &[h, t] in seam {
        if (h - from).abs() > 1e-9 * (t - from).abs()
            || far_at.is_some_and(|q: f64| (q - t).abs() > 1e-9 * (t - from).abs())
        {
            return None;
        }
        far_at = Some(t);
    }
    let run = far_at? - from;
    let per = run / norm(into);
    if !(per.is_finite() && per != 0.0) || (hi - lo) > 0.1 * tolerance * per.abs() {
        return None;
    }
    Some([from, per])
}

/// The parameter `setback` along a seam from `from` ([`seam_run`]).
#[must_use]
pub fn parameter_at(from: f64, setback: f64, per: f64) -> f64 {
    from + setback * per
}

/// What `length` along a seam is in its parameter ([`seam_run`]).
#[must_use]
pub fn in_parameter(length: f64, per: f64) -> f64 {
    length * per.abs()
}

/// The upper end `end` of a span with `margin` past it.
#[must_use]
pub fn widened(end: f64, margin: f64) -> f64 {
    end + margin
}

/// Whether the blend `size` of a rim reaches further along a cone or cylinder beside it than that
/// face goes: `into` a vector into each face from the rim, for a cone or cylinder to its far end,
/// and whether the face is a plane (its vector then in or out). The setbacks are [`Rim`]'s, from
/// the angle between the faces, less a hundredth for how far the vectors may be off the faces;
/// `false` too where that says nothing.
#[must_use]
pub fn runs_past(into: [(Vec3, bool); 2], size: RimSize) -> bool {
    let [(i, plane_i), (j, plane_j)] = into;
    let flat = plane_i || plane_j;
    let cos = i.dot(j) / (i.length() * j.length());
    // (of a plane's two ways the one that gives the shorter setback)
    let cos = if flat { -cos.abs() } else { cos };
    if !exceeds(0.99, cos.abs()) {
        return false;
    }
    let setback = match size {
        // `r / tan(wedge / 2)`
        RimSize::Round(r) | RimSize::Curvature(r) => r * ((1.0 + cos) / (1.0 - cos)).sqrt(),
        RimSize::Chamfer(ChamferSize::Distances([a, b])) => a.min(b),
        RimSize::Chamfer(ChamferSize::DistanceAngle { distance, angle }) if !flat => {
            let (sin_a, cos_a) = det::sin_cos(angle);
            let lean = (1.0 - cos * cos).sqrt() * cos_a + cos * sin_a;
            if !(sin_a > 0.0 && lean > 1e-3) {
                return false;
            }
            distance.min(distance * sin_a / lean)
        }
        RimSize::Chamfer(_) => return false,
    };
    let room = |v: Vec3, plane: bool| if plane { f64::INFINITY } else { v.length() };
    0.99 * setback > room(i, plane_i).min(room(j, plane_j))
}

/// Where the planes `(a point, the normal)` meet; `None` where they nearly share a line.
#[must_use]
pub fn planes_meet(planes: [(V3, V3); 3]) -> Option<V3> {
    let [(p, a), (q, b), (s, c)] = planes;
    let det = dot(a, cross(b, c));
    if !exceeds(det.abs(), 1e-6) {
        return None;
    }
    // about p, so that a part far from the origin loses nothing
    let (hb, hc) = (dot(b, sub(q, p)), dot(c, sub(s, p)));
    Some(add(
        p,
        scale(
            add(scale(cross(c, a), hb), scale(cross(a, b), hc)),
            1.0 / det,
        ),
    ))
}

/// Whether `p` and `q` lie within `d` of each other.
#[must_use]
pub fn near(p: V3, q: V3, d: f64) -> bool {
    at_most(norm(sub(p, q)), d)
}

/// The step from `p` to `q`.
#[must_use]
pub fn between(p: V3, q: V3) -> V3 {
    sub(q, p)
}

/// `p` moved by `step`.
#[must_use]
pub fn stepped(p: V3, step: V3) -> V3 {
    add(p, step)
}

/// The middle of `p` and `q`.
#[must_use]
pub fn middle(p: V3, q: V3) -> V3 {
    scale(add(p, q), 0.5)
}

/// Whether `p` lies more than `margin` behind the plane through `at` with the unit `normal`.
#[must_use]
pub fn under(p: V3, at: V3, normal: V3, margin: f64) -> bool {
    dot(sub(p, at), normal) < -margin
}

/// Whether the way from `a` to `b` runs more than `margin` along the way from `p` to `q`.
#[must_use]
pub fn runs_on(a: V3, b: V3, p: V3, q: V3, margin: f64) -> bool {
    unit(sub(q, p)).is_some_and(|d| exceeds(dot(sub(b, a), d), margin))
}
