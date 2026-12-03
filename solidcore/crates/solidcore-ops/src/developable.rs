//! Developable surfaces laid flat: where a plane's, a cylinder's or a cone's parameters lie once
//! the surface is developed onto the plane ([`FlatMap`]), and the cubic pieces that follow a
//! curve carried into the flat, each proved within a tolerance of it ([`smooth_pieces`]).
//!
//! Each call converts through `solidcore-convert` and runs the kernel's
//! (`solidcore::develop`); nothing here computes. What a sheet is made of (panels, joints,
//! bends, where the neutral surface lies through the thickness) is the application's: it hands
//! the surface to flatten and reads the map.

use solidcore::develop::{chart, hermite as k};
use solidcore_convert as convert;
use solidcore_record::brep::Curve;
use solidcore_record::{Region2, Seg2, Vec2, Vec3};

/// From a developable surface's parameters to the surface laid flat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlatMap {
    /// A plane: its parameters are its own coordinates.
    Same,
    /// A cylinder of this radius: length along the axis stays, and the angle round it becomes
    /// arc length.
    Roll {
        /// The radius of the surface that is laid flat.
        radius: f64,
    },
    /// A cone: (distance from the apex along a ruling, angle round the axis) to polar
    /// coordinates in the flat.
    Cone {
        /// How far the surface that is laid flat is moved along the rulings.
        shift: f64,
        /// The sine of the cone's half angle: what the angle round the axis is scaled by.
        scale: f64,
    },
}

/// Why a region is not laid flat ([`flat_region`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlatRefusal {
    /// A cone's region reaches its apex, where the map has no direction.
    ConeApex,
    /// A line across a cone's parameters needs more cubic pieces than the kernel follows it by.
    ConeSpiral,
}

fn kernel_map(map: &FlatMap) -> chart::Flatten {
    match *map {
        FlatMap::Same => chart::Flatten::Same,
        FlatMap::Roll { radius } => chart::Flatten::Roll { radius },
        FlatMap::Cone { shift, scale } => chart::Flatten::Cone { shift, scale },
    }
}

/// Where the surface's point of parameters `p` lies in the flat.
#[must_use]
pub fn flat_point(map: &FlatMap, p: Vec2) -> Vec2 {
    convert::record_vec2(kernel_map(map).point(convert::vec2(p)))
}

/// The parameters of the flat's point `p`: [`flat_point`] undone. A cone's angle is the one
/// nearest `near` (radians round its axis).
#[must_use]
pub fn flat_param(map: &FlatMap, p: Vec2, near: f64) -> Vec2 {
    convert::record_vec2(kernel_map(map).param(convert::vec2(p), near))
}

/// The parameter direction `v` at `p`, laid flat, as a unit vector: `None` for a direction of no
/// length.
#[must_use]
pub fn flat_dir(map: &FlatMap, p: Vec2, v: Vec2) -> Option<Vec2> {
    kernel_map(map)
        .dir(convert::vec2(p), convert::vec2(v))
        .map(convert::record_vec2)
}

/// The region laid flat, and for every segment of each of its loops the index of the segment
/// of the region's own loop it came from: an arc on a cylinder becomes exact conics, a line
/// across a cone's parameters cubic pieces within the kernel's tolerance.
///
/// # Errors
///
/// [`FlatRefusal`]: a cone's region that reaches its apex, or a line the kernel does not follow
/// within its budget of pieces.
pub fn flat_region(
    map: &FlatMap,
    region: &Region2,
) -> Result<(Region2, Vec<Vec<usize>>), FlatRefusal> {
    kernel_map(map)
        .region(&convert::region2(region))
        .map(|(flat, from)| (convert::record_region2(&flat), from))
        .map_err(|e| match e {
            chart::FlattenRefusal::ConeApex => FlatRefusal::ConeApex,
            chart::FlattenRefusal::ConeSpiral => FlatRefusal::ConeSpiral,
        })
}

/// The circular arc about `center` from angle `start` through `sweep` as exact conic segments.
#[must_use]
pub fn arc_as_conics(center: Vec2, radius: f64, start: f64, sweep: f64) -> Vec<Seg2> {
    chart::arc_as_conics(convert::vec2(center), radius, start, sweep)
        .iter()
        .map(convert::record_seg2)
        .collect()
}

/// The relative rounding a cubic piece's control points carry ([`cubic`]).
pub const ROUNDING: f64 = k::ROUNDING;

/// A piece of a curve's parameter over which the curve is smooth ([`smooth_pieces`]), kept in
/// the kernel's form.
#[derive(Clone, Debug, PartialEq)]
pub struct Smooth(k::Smooth);

impl Smooth {
    /// The piece of the parameter.
    #[must_use]
    pub fn span(&self) -> [f64; 2] {
        self.0.span()
    }

    /// At least the length of each of the curve's first four derivatives anywhere on the piece.
    #[must_use]
    pub fn rates(&self) -> [f64; 4] {
        self.0.rates()
    }

    /// At most how far a point of the piece, as [`Smooth::at`] reads it, lies from the curve the
    /// record holds at the same parameter.
    #[must_use]
    pub fn slack(&self) -> f64 {
        self.0.slack()
    }

    /// The curve's point and first derivative at `t`, from the piece's own form: at an end of
    /// the piece, the rate from its side.
    #[must_use]
    pub fn at(&self, t: f64) -> Option<(Vec3, Vec3)> {
        self.0
            .at(t)
            .map(|(p, d)| (convert::record_vec3(p), convert::record_vec3(d)))
    }
}

/// The pieces of `curve` from parameter `a` to `b` over which it is smooth, in order, each with
/// bounds on its first four derivatives. `None` for a traced intersection, a spline whose pieces
/// cannot be had, a parameter range the curve does not cover, and a curve the conversion refuses.
#[must_use]
pub fn smooth_pieces(curve: &Curve, span: [f64; 2]) -> Option<Vec<Smooth>> {
    let curve = convert::curve(curve).ok()?;
    k::smooth_pieces(&curve, span).map(|pieces| pieces.into_iter().map(Smooth).collect())
}

/// A bound on the length of the fourth derivative of a map of a curve, from bounds on the
/// curve's first four derivatives and the map's.
#[must_use]
pub fn fourth(c: [f64; 4], g: [f64; 4]) -> f64 {
    k::fourth(c, g)
}

/// How far a cubic piece over a step `h` lies at most from the carried curve it follows, where
/// the curve's fourth derivative is at most `fourth` long over the step.
#[must_use]
pub fn remainder(h: f64, fourth: f64) -> f64 {
    k::remainder(h, fourth)
}

/// The parameters from `a` to `b`, in order, between which cubic pieces stand proved within
/// `tol` of the curve they follow, `off(t0, t1)` bounding how far the piece from `t0` to `t1`
/// lies from it.
pub fn nodes(off: impl Fn(f64, f64) -> Option<f64>, span: [f64; 2], tol: f64) -> Option<Vec<f64>> {
    k::nodes(off, span, tol)
}

/// The cubic from `p0`, leaving it at the rate `d0`, to `p3`, reaching it at the rate `d3`, over
/// a step `h` of the parameter.
#[must_use]
pub fn cubic(p0: Vec2, d0: Vec2, p3: Vec2, d3: Vec2, h: f64) -> Seg2 {
    convert::record_seg2(&k::cubic(
        convert::vec2(p0),
        convert::vec2(d0),
        convert::vec2(p3),
        convert::vec2(d3),
        h,
    ))
}
