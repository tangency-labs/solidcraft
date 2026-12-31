//! The pieces of a thin band all round an axis, where two coaxial walls cross past touching by
//! a hair, classified by their proved distance (not upstream, SolidCraft #31836).
//!
//! Two surfaces of revolution about one axis whose meridians (their sections in a half plane
//! through the axis) cross at the two ends of a short chord cross in two circles about the
//! axis. Between the circles each wall lies within a hair of the other, along a band all round
//! (`crate::boolean::wall_strips`, "A ball centred on a cone's axis"). A torus is seamed along
//! its outer equator, which is where a coaxial cylinder, a ball centred on its axis or a wider
//! torus comes nearest it, so there the torus's own seam circle runs along the middle of the
//! band and splits it in two; and the seam of each wall that crosses the band is imprinted in
//! the other wall's, which splits it again. No piece is then the whole band between the two
//! circles, and every edge of every piece lies within the tolerance of the other wall, so the
//! radial sector at an edge and the points of the edges both read either side: an intersection
//! kept the bands of both walls, a difference dropped both.
//!
//! **The proof** ([`piece_region`]). The two meridians are lines (a cone's or a cylinder's)
//! and circles (a sphere's, a torus's), at least one a circle, the axis the cone's or the
//! torus's. Let `u` be the direction from the circle's centre square to the line, or along the
//! line of the two circles' centres, to where the two come nearest touching, and `t` the
//! coordinate square to it. The meridians cross at `t = ±c` and part furthest at `t = 0`, by
//! `δ`: for a circle of radius `r` and a line at distance `d`, `δ = r − d` and
//! `c² = (r − d)(r + d)`; for circles of radii `r₁`, `r₂` and centres `D` apart, `δ` is the
//! smallest of `r₁ + r₂ − D` (one beside the other) and `D + r₂ − r₁`, `D + r₁ − r₂` (one
//! inside the other), and `4 c² D²` is the product of those three and `r₁ + r₂ + D`. The band is
//! thin where `δ` is within twice the intersection tolerance ([`xsect_tol_3d`]; the radial
//! sector reads its points to the tolerance of both surfaces) and more than the contact
//! tolerance ([`contact_tol_3d`]; up to it the walls touch), and short where `c` is at most half
//! the smaller radius. Over `|t| ≤ c` each meridian is one short arc, a graph over `t`, and the
//! wall that bulges is on the same side of the other throughout.
//!
//! Face `f` is a piece of the band where every edge of it lies in the band: circles about the
//! axis, at two different `t` at least, and lines and arcs from one to another, whose ends and
//! middles lie there. An end on a crossing may lie past `c` as far as where the walls have
//! parted again by half of `δ`: half the chord of the same two meridians moved `δ / 2` further
//! past touching, about `√(3/2) c`. `f` is connected and crosses no edge of its own, so it is
//! then a piece of the band or all of the surface but a piece of it; a point of the band midway
//! between its outermost circles, classified against its loops, tells which. The foot of that
//! point on the other wall must lie in a face of that wall: every edge of the other operand that
//! reaches the band is imprinted in it, so `f` crosses none, and what lies beside it at one
//! point lies beside it everywhere.
//!
//! Where the walls' seams lie at one angle, a hair apart, the intersection can pair one half of
//! the band's seam with a stretch of the other wall's, and not the other half. The two walls are
//! then joined along that stretch, in the middle of the thin band, and no choice of faces leaves
//! a solid: where an edge across the band is one of the common edges, the edge that runs on from
//! it across the band must be too ([`paired_in_part`]), or `f` is left to the radial sector, as
//! before. (The end of a ring cut in two is common all across the band, though the ring's seam
//! circle, which runs along the band's middle, never is.)
//!
//! **All or none.** The pieces of the two walls bound one thin sliver together. One read by its
//! proof beside another read by the radial sector can leave that sliver open, where the sector
//! reads them all alike. So a piece takes its class from the proof only where every face of
//! either wall that lies in the band beside the other wall is proved too
//! ([`Between::all_proved`]).
//!
//! **Another try.** Faces outside the band can still be read by the sectors in a way that does
//! not go with it, and the result is an open shell or bounds no material. An operation whose
//! answer does not stand is then done once more with every piece left to the sectors
//! ([`ContactReadings::by_sectors`](crate::kernel::ContactReadings::by_sectors)).
//!
//! **Solids only.** A sheet has no material, so the bands of a solid and a sheet bound no sliver:
//! a split slices with an open wall, whichever body that is from, and wants the pieces on both
//! sides of it. Without a solid region in both operands no piece is proved.
//!
//! **The class** is the region the other wall's face `g` bounds on the side `f` lies on: `f` is
//! nearer `g` than any other wall can be, since the other operand can be a pipe a fraction of a
//! micrometre thick but no thinner than the tolerance. It is read from `g` itself. A ray cast from
//! a point a hair off `g` can pass the thin band's edges within their tolerance and meet nothing,
//! and gave the inside of a cone for a point outside it.
//!
//! | Rust | What |
//! |------|------|
//! | [`piece_region`] | where a face is such a piece, the region of the other operand it lies in |
//!
//! Deviations: not upstream. Exact circles only: walls whose axes part by more than a hundredth
//! of the contact tolerance over their own size do not cross in circles to what the band is deep,
//! and are left to the radial sector. So is a sphere whose poles are off the axis: its seam then
//! runs at a slant past the other wall's, and the body check can refuse the band it bounds.

use crate::boolean::merge::p4::points_in_face;
use crate::boolean::wall_strips::has_solid_region;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::tol::{contact_tol_3d, xsect_tol_3d, SmallTopoType};
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::knots::Side;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::face::p2::face_side_regions;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, Brep, EdgeId, FaceId, RegionId, VertexId};

/// How far two axes may part over the walls' own size and still be one, in contact tolerances:
/// a hundredth of the least depth of a band, so that the walls cross in circles.
const COAXIAL: f64 = 0.01;

/// How near a crossing, in half chords, an edge's points may all lie and not reach into the band.
const CLEAR: f64 = 0.9;

/// How far round the axis from an edge across the band the wall beside it is asked for, in
/// intersection tolerances: clear of the edge.
const STEP_ROUND: f64 = 10.0;

/// An axis: a point of it and its unit direction.
#[derive(Clone, Copy)]
struct Axis {
    origin: Point3,
    direction: Vec3,
}

impl Axis {
    /// The distance of `p` from the axis and its height along it.
    fn section(&self, p: Point3) -> (f64, f64) {
        let v = p - self.origin;
        let h = v.dot(self.direction);
        ((v - h * self.direction).length(), h)
    }

    /// The way from the axis to `p`, square to the axis.
    fn radial(&self, p: Point3) -> Vec3 {
        let v = p - self.origin;
        v - v.dot(self.direction) * self.direction
    }

    /// Whether the axis through `p` along the unit `direction` is this one, to within `tol` at
    /// `p` and over a length of `size`.
    fn is(&self, p: Point3, direction: Vec3, size: f64, tol: f64) -> bool {
        self.section(p).0 <= tol && direction.cross(self.direction).length() * size <= tol
    }
}

/// A surface of revolution's section in the half plane through its axis: distances from the
/// axis and heights along it.
#[derive(Clone, Copy)]
enum Meridian {
    /// Two points of a cone's or a cylinder's side.
    Line { from: (f64, f64), to: (f64, f64) },
    /// A sphere's or a torus's circle.
    Circle { centre: (f64, f64), radius: f64 },
}

/// The axis a surface has of its own: a cone's, a cylinder's or a torus's.
fn own_axis(surface: &SurfaceKind) -> Option<Axis> {
    let position = match surface {
        SurfaceKind::Cone(c) => c.rev().position(),
        SurfaceKind::Torus(t) => t.base().position(),
        _ => return None,
    };
    Some(Axis {
        origin: position.origin(),
        direction: position.z_axis(),
    })
}

/// The meridian about `axis` of a cone, cylinder, sphere or torus whose own axis (a sphere's
/// from pole to pole) is `axis` to within `tol` over the surface's size; `None` for any other
/// surface.
fn meridian(surface: &SurfaceKind, axis: &Axis, tol: f64) -> Option<Meridian> {
    match surface {
        SurfaceKind::Cone(c) => {
            let position = c.rev().position();
            let (origin, direction) = (position.origin(), position.z_axis());
            // two heights a radius apart
            let span = c.radius(0.0).abs().max(1.0);
            let base = axis.section(origin).1;
            let up = direction.dot(axis.direction).signum();
            axis.is(origin, direction, span, tol)
                .then(|| Meridian::Line {
                    from: (c.radius(0.0), base),
                    to: (c.radius(span), base + up * span),
                })
        }
        SurfaceKind::Sphere(s) => {
            let position = s.base().position();
            let centre = position.origin();
            axis.is(centre, position.z_axis(), s.radius(), tol)
                .then(|| Meridian::Circle {
                    centre: (0.0, axis.section(centre).1),
                    radius: s.radius(),
                })
        }
        SurfaceKind::Torus(t) => {
            let position = t.base().position();
            let (origin, size) = (position.origin(), t.major_radius() + t.minor_radius());
            axis.is(origin, position.z_axis(), size, tol)
                .then(|| Meridian::Circle {
                    centre: (t.major_radius(), axis.section(origin).1),
                    radius: t.minor_radius(),
                })
        }
        _ => None,
    }
}

/// One wall's arc over the band, as a height along `u` over the coordinate `t`.
#[derive(Clone, Copy)]
enum Arc {
    /// A line square to `u`, at this height.
    Flat(f64),
    /// A circle: its centre's height, its radius, and whether the arc bulges along `u`.
    Round(f64, f64, bool),
}

impl Arc {
    /// The arc's height at `t`.
    fn at(&self, t: f64) -> f64 {
        match *self {
            Self::Flat(height) => height,
            Self::Round(centre, radius, out) => {
                let rise = ((radius - t) * (radius + t)).sqrt();
                if out {
                    centre + rise
                } else {
                    centre - rise
                }
            }
        }
    }
}

/// The thin band between the two crossings of two meridians (the module's proof).
struct Band {
    /// The first circle's centre, from which heights along `u` are measured.
    centre: (f64, f64),
    /// The unit direction towards where the meridians come nearest touching.
    u: (f64, f64),
    /// Half the chord between the crossings, `c`.
    half: f64,
    /// The `t` past a crossing where the walls have parted again by half the band's depth.
    past: f64,
    /// The first and the second wall's arcs.
    arcs: [Arc; 2],
    /// Whether the first wall lies further along `u` than the second in the band.
    first_out: bool,
    /// The smaller of the circles' radii.
    radius: f64,
}

impl Band {
    /// The band of a circle and another meridian; `None` where they do not cross in one deeper
    /// than `deep.0`, at most `deep.1` deep and at most half the smaller radius to each side.
    fn of(centre: (f64, f64), radius: f64, other: Meridian, deep: (f64, f64)) -> Option<Self> {
        let round = Arc::Round(0.0, radius, true);
        let (u, squares, arc, first_out, depth, smaller) = match other {
            Meridian::Line { from, to } => {
                let (x, y) = (to.0 - from.0, to.1 - from.1);
                let length = det::hypot(x, y);
                let normal = (y / length, -x / length);
                let d = (from.0 - centre.0) * normal.0 + (from.1 - centre.1) * normal.1;
                let u = (normal.0 * d.signum(), normal.1 * d.signum());
                let d = d.abs();
                let depth = radius - d;
                let square = |d: f64| (radius - d) * (radius + d);
                let squares = [square(d), square(d - 0.5 * depth)];
                (u, squares, Arc::Flat(d), true, depth, radius)
            }
            Meridian::Circle {
                centre: next,
                radius: r,
            } => {
                let (x, y) = (next.0 - centre.0, next.1 - centre.1);
                let d = det::hypot(x, y);
                let (beside, within, around) = (radius + r - d, d + r - radius, d + radius - r);
                let square = |d: f64| {
                    let (beside, within, around) = (radius + r - d, d + r - radius, d + radius - r);
                    beside * within * around * (radius + r + d) / (4.0 * d * d)
                };
                let at = |moved: f64| [square(d), square(d + moved)];
                let u = (x / d, y / d);
                let smaller = radius.min(r);
                if beside <= within && beside <= around {
                    let squares = at(-0.5 * beside);
                    (u, squares, Arc::Round(d, r, false), true, beside, smaller)
                } else if within <= around {
                    let squares = at(0.5 * within);
                    (u, squares, Arc::Round(d, r, true), false, within, smaller)
                } else {
                    let (u, squares) = ((-u.0, -u.1), at(0.5 * around));
                    (u, squares, Arc::Round(-d, r, true), true, around, smaller)
                }
            }
        };
        let [half, past] = squares.map(f64::sqrt);
        // (a NaN depth or chord is no band)
        (depth > deep.0 && depth <= deep.1 && half > 0.0 && half <= 0.5 * smaller).then_some(Self {
            centre,
            u,
            half,
            past,
            arcs: [round, arc],
            first_out,
            radius: smaller,
        })
    }

    /// The coordinates of a point of the half plane: `t` and the height along `u`.
    fn coordinates(&self, p: (f64, f64)) -> (f64, f64) {
        let (x, y) = (p.0 - self.centre.0, p.1 - self.centre.1);
        (y * self.u.0 - x * self.u.1, x * self.u.0 + y * self.u.1)
    }

    /// The point of the half plane at `t`, the height `height` along `u`.
    fn point(&self, t: f64, height: f64) -> (f64, f64) {
        (
            self.centre.0 + height * self.u.0 - t * self.u.1,
            self.centre.1 + height * self.u.1 + t * self.u.0,
        )
    }

    /// The `t` of a point that lies in the band, on `arc` to within `tol`.
    fn within(&self, arc: &Arc, p: (f64, f64), tol: f64) -> Option<f64> {
        let (t, height) = self.coordinates(p);
        (t.abs() <= self.past && (height - arc.at(t)).abs() <= tol).then_some(t)
    }
}

/// One operand of the merge: its B-rep and those of its edges that are paired with an edge of
/// the other operand.
#[derive(Clone, Copy)]
pub(crate) struct Operand<'a> {
    pub brep: &'a Brep,
    pub common: &'a [EdgeId],
}

/// The thin band of two walls and where it lies.
struct Between {
    axis: Axis,
    band: Band,
    /// The arcs of the wall asked for and of the wall beside it.
    arcs: [Arc; 2],
    /// Whether the wall asked for lies further along the band's `u` than the other.
    out: bool,
}

impl Between {
    /// The thin band between the walls `own` and `wall`, where they are coaxial and cross past
    /// touching by a hair (the module's proof); `None` otherwise.
    fn of(k: &Kernel, own: &SurfaceKind, wall: &SurfaceKind) -> Option<Self> {
        let contact = contact_tol_3d(k);
        let deep = (contact, 2.0 * xsect_tol_3d(k, SmallTopoType::NormalSize));
        let axis = own_axis(own).or_else(|| own_axis(wall))?;
        let mine = meridian(own, &axis, COAXIAL * contact)?;
        let theirs = meridian(wall, &axis, COAXIAL * contact)?;
        let (band, first) = match (mine, theirs) {
            (Meridian::Circle { centre, radius }, other) => {
                (Band::of(centre, radius, other, deep)?, true)
            }
            (other, Meridian::Circle { centre, radius }) => {
                (Band::of(centre, radius, other, deep)?, false)
            }
            _ => return None,
        };
        let [a, b] = band.arcs;
        Some(Self {
            axis,
            arcs: if first { [a, b] } else { [b, a] },
            out: first == band.first_out,
            band,
        })
    }

    /// The point at `t`, the height `height` along `u`, in the direction `out` from the axis.
    fn at(&self, t: f64, height: f64, out: Vec3) -> Point3 {
        let (radius, up) = self.band.point(t, height);
        self.axis.origin + radius * out + up * self.axis.direction
    }

    /// Where face `f` of `own` is proved to be a piece of the band beside face `g` of
    /// `opposite` (the module's proof): the `t` of its middle and the direction from the axis
    /// to it.
    ///
    /// # Errors
    ///
    /// Those of the queries of the faces, edges, vertices and curves.
    fn proved(
        &self,
        k: &Kernel,
        own: Operand<'_>,
        f: FaceId,
        opposite: &Brep,
        g: FaceId,
    ) -> Result<Option<(f64, Vec3)>> {
        let contact = contact_tol_3d(k);
        let [arc, beside] = &self.arcs;
        let Some((middle, out)) = piece(k, own.brep, f, &self.axis, &self.band, arc)? else {
            return Ok(None);
        };
        let on = |arc: &Arc| [self.at(middle, arc.at(middle), out)];
        let proved = points_in_face(k, own.brep, f, &on(arc), contact)?
            && points_in_face(k, opposite, g, &on(beside), contact)?
            && !paired_in_part(k, own, &self.axis, &self.band, arc)?;
        Ok(proved.then_some((middle, out)))
    }

    /// The region that face `g` of `opposite`, the wall beside the one asked for, bounds on that
    /// wall's side of it, at `t` in the direction `out` from the axis; `None` where the kernel
    /// gives no normal there.
    ///
    /// # Errors
    ///
    /// Those of the queries of the face, its surface and its two sides.
    fn region_beside(
        &self,
        k: &Kernel,
        opposite: &Brep,
        g: FaceId,
        t: f64,
        out: Vec3,
    ) -> Result<Option<RegionId>> {
        let Some(surface) = opposite.face(g)?.surface.as_ref() else {
            return Ok(None);
        };
        let [_, beside] = &self.arcs;
        let foot = self.at(t, beside.at(t), out);
        let further = if self.out { 1.0 } else { -1.0 };
        let towards = self.at(t, beside.at(t) + further * self.band.radius, out) - foot;
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let normal = surface
            .drop_point::<NoObject>(k, foot, &domain, &DropPointOptions::default())
            .and_then(|at| surface.evaluate_normal(k, at.result_uv, Side::Left, Side::Left));
        let along = match normal {
            Ok(normal) => normal.dot(towards),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };
        let [above, below] = face_side_regions(opposite, g)?;
        Ok(if along > 0.0 {
            above
        } else if along < 0.0 {
            below
        } else {
            None
        })
    }

    /// Whether every face of `own` is proved to be a piece of the band ([`Self::proved`]), or
    /// has nothing of the band beside a wall of `opposite` ([`Self::beside`]).
    ///
    /// # Errors
    ///
    /// Those of the queries of the faces, edges, vertices and curves.
    fn all_proved(&self, k: &Kernel, own: Operand<'_>, opposite: &Brep) -> Result<bool> {
        let coaxial = COAXIAL * contact_tol_3d(k);
        for f in bp1::faces(own.brep, None)? {
            let Some(mine) = own.brep.face(f)?.surface.as_ref().map(Surface::kind) else {
                continue;
            };
            if meridian(mine, &self.axis, coaxial).is_none() {
                continue;
            }
            let (mut beside, mut proved) = (false, false);
            for g in bp1::faces(opposite, None)? {
                let Some(wall) = opposite.face(g)?.surface.as_ref().map(Surface::kind) else {
                    continue;
                };
                let Some(between) = Self::of(k, mine, wall) else {
                    continue;
                };
                proved = between.proved(k, own, f, opposite, g)?.is_some();
                if proved {
                    break;
                }
                beside = beside || between.beside(k, own.brep, f, opposite, g)?;
            }
            if beside && !proved {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether face `f` of `b` lies in the band beside face `g` of `opposite` next to an edge of
    /// it that lies in the band, clear of the two circles the walls cross in: a point of `f` a
    /// step off the edge's middle, to either side, whose foot on the other wall lies in `g`. (A
    /// face beyond a crossing has that circle for an edge and none further in. The wall that
    /// runs on past the end of a cut ring's band has the end for an edge, and no ring beside
    /// it.)
    ///
    /// # Errors
    ///
    /// Those of the queries of the faces, edges, vertices and curves.
    fn beside(&self, k: &Kernel, b: &Brep, f: FaceId, opposite: &Brep, g: FaceId) -> Result<bool> {
        let contact = contact_tol_3d(k);
        let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
        let [arc, other] = &self.arcs;
        for e in face4::edges(b, f, None, false, None)? {
            let Some(([s, m, z], middle)) = edge_in_band(k, b, e, &self.axis, &self.band, arc)?
            else {
                continue;
            };
            if m.abs() >= CLEAR * self.band.half {
                continue;
            }
            let radial = self.axis.radial(middle);
            let distance = radial.length();
            if distance <= 0.0 {
                continue;
            }
            let out = radial / distance;
            for side in [-1.0, 1.0] {
                let (t, out) = if (z - s).abs() > 2.0 * reach {
                    // across the band: a step round the axis
                    let turned = out
                        + (side * STEP_ROUND * reach / distance) * self.axis.direction.cross(out);
                    (m, turned / turned.length())
                } else {
                    (m + side * (1.0 - CLEAR) * self.band.half, out)
                };
                if points_in_face(k, b, f, &[self.at(t, arc.at(t), out)], contact)?
                    && points_in_face(k, opposite, g, &[self.at(t, other.at(t), out)], contact)?
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

/// Where face `f` of `source` is a piece of the thin band along which its wall and a coaxial
/// wall of `opposite` cross past touching by a hair, and so is every other face of either wall
/// that lies in that band (the module's proof): the region of `opposite` it lies in, the one
/// that wall bounds on the piece's side; `None` where that is not proved, or where an operand is
/// a sheet, which has no material for the bands of the two walls to bound, or where the pieces are
/// left to the radial sectors.
///
/// # Errors
///
/// Those of the queries of the regions, faces, edges, vertices and curves.
pub(crate) fn piece_region(
    k: &Kernel,
    source: Operand<'_>,
    f: FaceId,
    opposite: Operand<'_>,
) -> Result<Option<RegionId>> {
    if k.contact_readings().reads_by_sectors() {
        return Ok(None);
    }
    // (a split slices with an open wall)
    if !has_solid_region(source.brep)? || !has_solid_region(opposite.brep)? {
        return Ok(None);
    }
    let Some(own) = source.brep.face(f)?.surface.as_ref().map(Surface::kind) else {
        return Ok(None);
    };
    for g in bp1::faces(opposite.brep, None)? {
        let Some(wall) = opposite.brep.face(g)?.surface.as_ref().map(Surface::kind) else {
            continue;
        };
        let Some(between) = Between::of(k, own, wall) else {
            continue;
        };
        let Some((middle, out)) = between.proved(k, source, f, opposite.brep, g)? else {
            continue;
        };
        // the pieces fit together only where they are all read alike
        let Some(beside) = Between::of(k, wall, own) else {
            continue;
        };
        let all = between.all_proved(k, source, opposite.brep)?
            && beside.all_proved(k, opposite, source.brep)?;
        if !all {
            return Ok(None);
        }
        let region = between.region_beside(k, opposite.brep, g, middle, out)?;
        if region.is_some() {
            k.contact_readings().note_band_piece();
        }
        return Ok(region);
    }
    Ok(None)
}

/// The `t` of an edge's ends and middle and its middle, where all three lie in `band`, on `arc`;
/// `None` otherwise, and for an edge without a curve or without ends.
///
/// # Errors
///
/// Those of the queries of the edge, its vertices and curve.
fn edge_in_band(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    axis: &Axis,
    band: &Band,
    arc: &Arc,
) -> Result<Option<([f64; 3], Point3)>> {
    let tol = 2.0 * xsect_tol_3d(k, SmallTopoType::NormalSize);
    let within = |p: Point3| band.within(arc, axis.section(p), tol);
    let (Some(s), Some(z)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    let (Some(s), Some(z)) = (within(b.vertex(s)?.point), within(b.vertex(z)?.point)) else {
        return Ok(None);
    };
    let data = b.edge(e)?;
    let Some(curve) = data.curve.as_ref() else {
        return Ok(None);
    };
    let middle = curve.evaluate_point(k, data.interval.evaluate(0.5))?;
    Ok(within(middle).map(|m| ([s, m, z], middle)))
}

/// Whether an edge of `b` across `band` is one of its common edges while the edge that runs on
/// from it across the band, on `arc` in the same half plane, is not (the module's note on seams
/// at one angle).
///
/// # Errors
///
/// Those of the queries of the edges, their vertices and curves.
fn paired_in_part(
    k: &Kernel,
    own: Operand<'_>,
    axis: &Axis,
    band: &Band,
    arc: &Arc,
) -> Result<bool> {
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
    // the edges across the band: whether each is common, its ends' vertices and its middle
    let mut across = Vec::new();
    for e in bp1::edges(own.brep, None)? {
        let Some(([s, _, z], middle)) = edge_in_band(k, own.brep, e, axis, band, arc)? else {
            continue;
        };
        if (z - s).abs() > 2.0 * reach {
            let ends = edge::start_end_vertices(own.brep, e)?;
            across.push((own.common.contains(&e), [ends.0, ends.1], middle));
        }
    }
    let runs_on = |a: &[Option<VertexId>; 2], b: &[Option<VertexId>; 2]| {
        a.iter().any(|v| v.is_some() && b.contains(v))
    };
    // (two edges from one point of the band's thin width lie in one half plane where their
    // middles lie at one angle about the axis)
    Ok(across.iter().any(|(common, ends, middle)| {
        *common
            && across.iter().any(|(other, others, at)| {
                !other
                    && runs_on(ends, others)
                    && axis.radial(*middle).distance(axis.radial(*at)) <= 4.0 * reach
            })
    }))
}

/// Where every edge of face `f` lies in `band`, on `arc` (the module's proof): the `t` midway
/// between the outermost of its circles, and the direction from the axis to the middle of one
/// of them; `None` otherwise.
///
/// # Errors
///
/// Those of the queries of the face's edges, their vertices and curves.
fn piece(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    axis: &Axis,
    band: &Band,
    arc: &Arc,
) -> Result<Option<(f64, Vec3)>> {
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut out = None;
    for e in face4::edges(b, f, None, false, None)? {
        let Some((coordinates, middle)) = edge_in_band(k, b, e, axis, band, arc)? else {
            return Ok(None);
        };
        for t in coordinates {
            low = low.min(t);
            high = high.max(t);
        }
        match b.edge(e)?.curve.as_ref().map(Curve::kind) {
            // a line from one circle to another
            Some(CurveKind::Line(_)) => {}
            Some(CurveKind::Ellipse(c)) if c.is_circle() => {
                let position = c.position();
                let (centre, normal, size) = (position.origin(), position.z_axis(), c.x_radius());
                if axis.is(centre, normal, size, reach) {
                    // a circle about the axis
                    let v = axis.radial(middle);
                    let length = v.length();
                    if out.is_none() && length > 0.0 {
                        out = Some(v / length);
                    }
                } else if normal.dot(axis.direction).abs() * size > reach
                    || (centre - axis.origin).dot(normal).abs() > reach
                {
                    // neither about the axis nor in a half plane through it
                    return Ok(None);
                }
            }
            _ => return Ok(None),
        }
    }
    let Some(out) = out else {
        return Ok(None);
    };
    let middle = 0.5 * (low + high);
    Ok((high - low > 2.0 * reach && middle.abs() < band.half).then_some((middle, out)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The crossings of the circle about `(x, 0)` of radius `radius` and `other`, `depth` past
    /// touching, are where both meridians have the same height over the band's `t`, and between
    /// them the wall that bulges is the one the band says, by `depth` at the middle.
    fn crossings_of(x: f64, radius: f64, other: Meridian, depth: f64) {
        let band = Band::of((x, 0.0), radius, other, (1e-5, 4e-5)).unwrap();
        let [first, second] = band.arcs;
        let part = |t: f64| {
            let apart = first.at(t) - second.at(t);
            if band.first_out {
                apart
            } else {
                -apart
            }
        };
        assert!((part(0.0) - depth).abs() < 1e-12, "{}", part(0.0));
        for t in [-band.half, band.half] {
            assert!(part(t).abs() < 1e-12, "{}", part(t));
            assert!(part(0.9 * t) > 0.0);
            // the coordinates and the point are each other's inverse
            let (back, height) = band.coordinates(band.point(t, 3.0));
            assert!((back - t).abs() < 1e-12 && (height - 3.0).abs() < 1e-12);
        }
        // how far past it a crossing's circle may lie: where the walls part by half the depth
        assert!(band.past > band.half);
        for t in [-band.past, band.past] {
            assert!((part(t) + 0.5 * depth).abs() < 1e-12, "{}", part(t));
        }
    }

    /// [`crossings_of`] the circle about `(30, 0)` of radius 8.
    fn crossings(other: Meridian, depth: f64) {
        crossings_of(30.0, 8.0, other, depth);
    }

    #[test]
    fn a_band_ends_where_the_meridians_cross() {
        let d = 2e-5;
        let line = |x: f64| Meridian::Line {
            from: (x, -3.0),
            to: (x, 5.0),
        };
        // a cylinder outside and one inside, and either way up
        crossings(line(38.0 - d), d);
        crossings(line(22.0 + d), d);
        crossings(
            Meridian::Line {
                from: (22.0 + d, 5.0),
                to: (22.0 + d, -3.0),
            },
            d,
        );
        let circle = |x: f64, y: f64, radius: f64| Meridian::Circle {
            centre: (x, y),
            radius,
        };
        // beside it, inside it reaching out, and round it
        crossings(circle(30.0, 14.0 - d, 6.0), d);
        crossings(circle(32.0, 0.0, 6.0 + d), d);
        crossings(circle(0.0, 0.0, 38.0 - d), d);
        // tiny circles nearly alike, whose arcs part faster past the crossings than parabolas
        crossings_of(1.0, 0.0039, circle(1.000429, 0.0, 0.00429), 3.9e-5);
        crossings_of(1.0, 0.00429, circle(1.000429, 0.0, 0.0039), 3.9e-5);
    }

    #[test]
    fn walls_apart_or_well_crossed_or_alike_have_no_thin_band() {
        let of = |other: Meridian| Band::of((30.0, 0.0), 8.0, other, (1e-5, 4e-5));
        let line = |x: f64| Meridian::Line {
            from: (x, 0.0),
            to: (x, 1.0),
        };
        let circle = |x: f64, radius: f64| Meridian::Circle {
            centre: (x, 0.0),
            radius,
        };
        for other in [
            line(38.0 + 1e-6),
            line(38.0 - 9e-6),
            line(38.0 - 5e-5),
            line(30.0),
            circle(32.0, 5.9),
            circle(32.0, 6.1),
            circle(44.0, 5.9),
            // the same circle, and one that parts from it by 2e-5 at the most all round
            circle(30.0, 8.0),
            circle(30.0 + 2e-5, 8.0),
        ] {
            assert!(of(other).is_none());
        }
    }
}
