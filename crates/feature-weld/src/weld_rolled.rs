//! Welds on round sheets built from the sheet's own cylinder: a weld's marks, pin or cap there are the
//! part of a plain tube wall in a plain column, one boolean each. Cut from the part's own face (its
//! footprint, thickened, then a cut per zone) they took some twenty, half of them on fitted faces.

use std::f64::consts::{FRAC_1_SQRT_2, PI, TAU};

use cad_geom::taper::{Course, Taper};
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::profiles::{self, ProfileCurve as Curve, ProfileRefused};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, KernelError, affine, boolean, face_surface, loft_regions};

use crate::weld_seam::{add, len, scale, sub};
use crate::weld_tack::SQUARE;

/// A round face where a weld's line runs straight out from its axis.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Round {
    /// The axis' point the line passes through, and the axis.
    pub(crate) centre: [f64; 3],
    pub(crate) axis: [f64; 3],
    /// The unit direction from the centre to the wall the weld is on.
    pub(crate) way: [f64; 3],
    pub(crate) radius: f64,
}

impl Round {
    /// Face `face` of `b` as the line through `p` along unit `u` meets it, on the side of its axis `p` is
    /// on. `None` where it is not a cylinder, or the line does not cross its axis square, to `tol`.
    pub(crate) fn at(b: &Body, face: usize, p: [f64; 3], u: [f64; 3], tol: f64) -> Option<Self> {
        let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(b, face) else { return None };
        let (origin, axis): ([f64; 3], [f64; 3]) = (origin.into(), axis.vec().into());
        let centre = add(origin, scale(axis, dot(axis, sub(p, origin))));
        let out = dot(sub(p, centre), u);
        let off = len(sub(sub(p, centre), scale(u, out)));
        (dot(axis, u).abs() <= SQUARE && off <= tol && out.abs() > tol).then(|| Self { centre, axis, way: scale(u, out.signum()), radius })
    }

    /// Whether the unit direction `out` leads away from the axis at the weld.
    pub(crate) fn outward(&self, out: [f64; 3]) -> bool {
        dot(self.way, out) > 0.0
    }

    /// The wall between the radii `[inner, outer]` over the half turn the weld is on, over `span` along
    /// the axis from the centre.
    pub(crate) fn wall(&self, radii: [f64; 2], span: [f64; 2]) -> Result<Body, ProfileRefused> {
        turned(self.centre, self.axis, cross(self.way, self.axis), radii, span, PI)
    }

    /// The skin `h` thick on the face, on the side `out` looks to, as [`Round::wall`].
    pub(crate) fn skin(&self, out: [f64; 3], h: f64, span: [f64; 2]) -> Result<Body, ProfileRefused> {
        let r = self.radius;
        self.wall(if self.outward(out) { [r, r + h] } else { [r - h, r] }, span)
    }

    /// All within the radius, over `span` along the axis from the centre; its seam on the far side.
    pub(crate) fn solid(&self, span: [f64; 2]) -> Result<Body, ProfileRefused> {
        turned(self.centre, self.axis, scale(self.way, -1.0), [0.0, self.radius], span, 2.0 * PI)
    }

    /// [`Round::solid`], and all within `deep` more of the axis over the middle `gap` of it: a bore open between two pipes.
    pub(crate) fn slotted(&self, reach: f64, [gap, deep]: [f64; 2]) -> Result<Body, ProfileRefused> {
        let (r, half, from) = (self.radius, gap / 2.0, scale(self.way, -1.0));
        let corners = [[0.0, -reach], [r, -reach], [r, -half], [r + deep, -half], [r + deep, half], [r, half], [r, reach], [0.0, reach]];
        let corners = corners.map(|[out, along]| Vec3::from(add(self.centre, add(scale(from, out), scale(self.axis, along)))));
        profiles::revolve_curves(&outline(&corners), self.centre, self.axis, 2.0 * PI, true, None)
    }

    /// A unit direction square to the weld's line, askew to the axis: a column's seam there runs along
    /// none of the wall's own directions.
    pub(crate) fn askew(&self) -> [f64; 3] {
        scale(add(self.axis, cross(self.axis, self.way)), FRAC_1_SQRT_2)
    }
}

/// The ring between the radii `[inner, outer]` (`inner` 0: solid) about the line through `at` along unit
/// `axis`, over `span` along it from `at`, turned by `angle` from the unit direction `from`, square to it.
pub(crate) fn turned(
    at: [f64; 3],
    axis: [f64; 3],
    from: [f64; 3],
    [inner, outer]: [f64; 2],
    [low, high]: [f64; 2],
    angle: f64,
) -> Result<Body, ProfileRefused> {
    let p = |r: f64, s: f64| add(at, add(scale(from, r), scale(axis, s)));
    let line = |start, end| Curve::Line { start, end };
    let (a, b, c, d) = (p(inner, low), p(outer, low), p(outer, high), p(inner, high));
    profiles::revolve_curves(&[line(a, b), line(b, c), line(c, d), line(d, a)], at, axis, angle, true, None)
}

/// The closed outline through `corners`.
pub(crate) fn outline(corners: &[Vec3]) -> Vec<Curve> {
    let next = corners.iter().cycle().skip(1);
    corners.iter().zip(next).map(|(&start, &end)| Curve::Line { start: start.into(), end: end.into() }).collect()
}

/// The band `h` thick on the cone's wall `wall`, on the side `away` (unit) looks to, `span` across the run `course` from `p` on it, square
/// at its ends: turned about the axis along a level run, and along the wall the part of a plain shell in a plain column; in one that turns
/// with the run where it climbs askew.
pub(crate) fn band_on_cone(wall: &Taper, p: [f64; 3], away: [f64; 3], h: f64, span: [f64; 2], course: Course) -> Result<Body, KernelError> {
    let none = || KernelError::Failed("a band on a cone's own axis".to_owned());
    let on: Vec3 = p.into();
    let (Some(way), Some(out), Some(end)) = (wall.way(on), wall.out(on), wall.ends(on, course)) else { return Err(none()) };
    let off = if dot(out.into(), away) > 0.0 { [0.0, h] } else { [-h, 0.0] };
    let (at, axis, from): ([f64; 3], [f64; 3], f64) = (wall.foot(on).into(), wall.axis.into(), wall.along(on));
    let refused = |e: ProfileRefused| KernelError::Failed(e.to_string());
    if let Course::Round(angle) = course {
        let across = outline(&wall.band(way, span.map(|s| from + s), off));
        return profiles::revolve_curves(&across, at, scale(axis, angle.signum()), angle.abs(), true, None).map_err(refused);
    }
    // the half of the shell the band is on, on past both its ends; and the column of the band's own outline over it
    let far = span[0].abs().max(span[1].abs());
    let (low, high) = (from.min(wall.along(end)), from.max(wall.along(end)));
    if far > FRAC_1_SQRT_2 * wall.round(on).min(wall.round(end)) {
        return Err(KernelError::Failed("a seam too wide for how its cone curves".to_owned()));
    }
    let shell = |side: Vec3, turn: f64| {
        let across = outline(&wall.band(side, [(low - far - h).max(0.5 * low), high + far + h], off));
        profiles::revolve_curves(&across, at, axis, turn, true, None).map_err(refused)
    };
    let empty = || KernelError::Failed("a band that came out empty".to_owned());
    let Course::Along(length) = course else {
        // (all round the wall, the shell's own seam on the far side)
        let middle = wall.ends(on, course.part(0.5)).and_then(|p| wall.way(p)).ok_or_else(none)?;
        let column = loft_regions(&wall.column(on, course, span, far + 2.0 * h).ok_or_else(none)?)?;
        return boolean(&shell(middle * -1.0, TAU)?, &column, BoolOp::Intersect)?.ok_or_else(empty);
    };
    let half = shell(cross(way.into(), axis).into(), PI)?;
    let along = scale(sub(end.into(), p), 1.0 / length.abs());
    let left = cross(along, out.into());
    let corner = |[s, z]: [f64; 2]| Vec3::from(add(p, add(scale(left, s), scale(out.into(), z))));
    let tall = far + 2.0 * h;
    let column = [[span[0], -tall], [span[1], -tall], [span[1], tall], [span[0], tall]].map(corner);
    let column = profiles::extrude_curves(&outline(&column), along, length.abs(), true).map_err(refused)?;
    boolean(&half, &column, BoolOp::Intersect)?.ok_or_else(empty)
}

/// What fills the outer side of the corner at `p` between two runs of [`band_on_cone`], `r` out to each side, that meet there on `wall`: the
/// layer `h` thick over it within a slice of a round column, from the end of the one before to the start of the one after. `None` where
/// they run on the same way.
pub(crate) fn corner_on_cone(
    wall: &Taper,
    p: [f64; 3],
    away: [f64; 3],
    [h, r]: [f64; 2],
    [before, after]: [Course; 2],
) -> Result<Option<Body>, KernelError> {
    let none = || KernelError::Failed("a corner on a cone's own axis".to_owned());
    let refused = |e: ProfileRefused| KernelError::Failed(e.to_string());
    let on: Vec3 = p.into();
    let (Some(way), Some(out), Some(turn), Some(dir)) = (wall.way(on), wall.out(on), wall.corner(on, before, after), wall.sets_off(on, before))
    else {
        return Err(none());
    };
    if turn.abs() < 1e-6 {
        return Ok(None);
    }
    let out: [f64; 3] = out.into();
    let left = cross(out, dir.into());
    // a left turn opens on the right, a right turn on the left
    let (side, about) = if turn > 0.0 { (scale(left, -1.0), out) } else { (left, scale(out, -1.0)) };
    let tall = r + 2.0 * h;
    let corner = |[s, z]: [f64; 2]| Vec3::from(add(p, add(scale(side, s), scale(out, z))));
    let slice = profiles::revolve_curves(&outline(&[[0.0, -tall], [r, -tall], [r, tall], [0.0, tall]].map(corner)), p, about, turn.abs(), true, None);
    let (axis, along) = (wall.axis.into(), wall.along(on));
    let off = if dot(out, away) > 0.0 { [0.0, h] } else { [-h, 0.0] };
    let across = outline(&wall.band(cross(way.into(), axis).into(), [(along - r - h).max(0.5 * along), along + r + h], off));
    let half = profiles::revolve_curves(&across, wall.foot(on).into(), axis, PI, true, None).map_err(refused)?;
    boolean(&half, &slice.map_err(refused)?, BoolOp::Intersect)
}

pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    affine::distance_along([0.0; 3], a, b)
}

pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
