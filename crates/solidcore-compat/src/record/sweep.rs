// Written for solidcorex. Apache-2.0.
//! A screw-swept wall by its definition, as plain data: what a face's sweep surface holds (the
//! pin's `solidcore_record::brep::sweep`, #23522). A profile curve carried by a screw motion
//! about an axis (a thread's flank, a coil), the stations and half angles that fix the face's
//! parameters across the turns, the map from the face's `(u, v)` to the definition's `(w, t)`,
//! and the net's distance from it as the writer's kernel held it. The face's form is the
//! wall's net.
//!
//! Spelled as solidcore saves it: the motion is tagged by `kind` (`screw`), the law is absent
//! when there is none, every other field is required. Numbers stay as stored; their structure
//! is checked with the body (`IS2`), and nothing here evaluates.

use super::geom::Curve;
use super::read::{Fields, R, boolean, fixed, float, floats, list, tagged, unknown_kind};
use crate::Value;

/// The most stations of one wall: the pin's `MAX_STATIONS` spans, and one more.
pub const MAX_STATIONS: usize = 12_001;
/// The most `(angle, offset)` pairs of a radial law (the pin's `MAX_LAW`).
pub const MAX_LAW: usize = 1024;
/// The widest half angle of a span: an eighth of a turn's span turns at most `pi / 8` (the
/// pin's `MAX_HALF_ANGLE`).
pub const MAX_HALF_ANGLE: f64 = core::f64::consts::TAU / 16.0;

/// A swept wall's definition. The face's form is its net.
#[derive(Debug, Clone, PartialEq)]
pub struct SweepDefinition {
    /// The profile `P(w)`: a 3D [`Curve::Spline`] or [`Curve::RationalSpline`].
    pub profile: Curve,
    /// How the profile is carried.
    pub motion: SweepMotion,
    /// The stations across the turns, radians, strictly ascending, at least two.
    pub stations: Vec<f64>,
    /// Each span's half angle, one per span of `stations`.
    pub half_angles: Vec<f64>,
    /// From the face's `(u, v)` to the definition's `(w, t)`.
    pub map: SweepMap,
    /// The net's distance from the definition as the writer held it, mm. Never taken as proof.
    pub bound: f64,
}

/// How a sweep carries its profile.
#[derive(Debug, Clone, PartialEq)]
pub enum SweepMotion {
    /// About the axis through `origin` along the unit `axis`, rising `pitch` per turn (signed:
    /// positive is right-handed about `axis`), first moved by the radial `law`, if any.
    Screw {
        /// A point of the axis.
        origin: [f64; 3],
        /// The unit axis.
        axis: [f64; 3],
        /// The rise per turn, signed.
        pitch: f64,
        /// The radial law, if any.
        law: Option<RadialLaw>,
    },
}

/// The offset along the unit `direction`, square to the axis, piecewise linear through
/// (`angles`, `offsets`) and held at its first and last offsets beyond them.
#[derive(Debug, Clone, PartialEq)]
pub struct RadialLaw {
    /// The unit direction.
    pub direction: [f64; 3],
    /// The angles of turn, radians, strictly ascending.
    pub angles: Vec<f64>,
    /// The offset at each angle.
    pub offsets: Vec<f64>,
}

/// `(w, t) = (a[0] + b[0] p, a[1] + b[1] q)`, `(p, q)` the face's `(u, v)`, or `(v, u)` when
/// `swapped`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SweepMap {
    /// The offsets.
    pub a: [f64; 2],
    /// The scales.
    pub b: [f64; 2],
    /// Whether `(p, q)` is `(v, u)`.
    pub swapped: bool,
}

impl SweepDefinition {
    pub(super) fn read(v: &Value, depth: usize) -> R<Self> {
        let f = Fields::new(
            v,
            &[
                "bound",
                "half_angles",
                "map",
                "motion",
                "profile",
                "stations",
            ],
        )?;
        Ok(Self {
            profile: f.req("profile", |v| Curve::read(v, depth + 1))?,
            motion: f.req("motion", SweepMotion::read)?,
            stations: f.req("stations", |v| list(v, float))?,
            half_angles: f.req("half_angles", |v| list(v, float))?,
            map: f.req("map", SweepMap::read)?,
            bound: f.req("bound", float)?,
        })
    }
}

impl SweepMotion {
    fn read(v: &Value) -> R<Self> {
        let (kind, obj) = tagged(v)?;
        match kind {
            "screw" => {
                let f = Fields::of(obj, &["axis", "kind", "law", "origin", "pitch"])?;
                Ok(Self::Screw {
                    origin: f.req("origin", floats)?,
                    axis: f.req("axis", floats)?,
                    pitch: f.req("pitch", float)?,
                    law: f.opt("law", RadialLaw::read)?,
                })
            }
            other => unknown_kind(other),
        }
    }
}

impl RadialLaw {
    fn read(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["angles", "direction", "offsets"])?;
        Ok(Self {
            direction: f.req("direction", floats)?,
            angles: f.req("angles", |v| list(v, float))?,
            offsets: f.req("offsets", |v| list(v, float))?,
        })
    }
}

impl SweepMap {
    fn read(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["a", "b", "swapped"])?;
        Ok(Self {
            a: f.req("a", |v| fixed(v, float))?,
            b: f.req("b", |v| fixed(v, float))?,
            swapped: f.req("swapped", boolean)?,
        })
    }
}
