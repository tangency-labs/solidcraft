//! A sheet metal part's surfaces as the development takes them: its panels, each drawn in its own
//! chart, the joints where they meet, and the reliefs cut where bends meet. Plain data, beside the
//! record's own (`solidcore-record`'s `develop`, which `solidcore-convert` copies field by field),
//! and what a rip's lap and a bend's allowance, setback and spread come to.
//!
//! Not upstream (SolidCraft's sheet development, moved into the kernel, docs/layers.md §1).
//!
//! Deviations: none (no upstream counterpart). No recursion.
use super::slit::corner_spread;
use crate::data::{Bend, Datum, Lap, Rip};
use cad_geom::bend_side::ahead_of_side;
use cad_geom::det::DetMath;
use cad_values::Vec3;

use solidcraft_math::prelude::*;

/// How far the way into a panel must lean off the halfway plane before a mitre's cut is found by
/// dividing by that lean: a way that runs along the plane (a half turn) cuts nothing.
const LAP_ALONG_TOL: f64 = 1e-9;

impl Rip {
    /// Each side of a balanced return has its own inclination to the
    /// divider. An edited gap must use that plane on both sides.
    #[must_use]
    pub fn cuts_for(&self, lap: Lap, turn: f64, thickness: f64) -> (f64, f64) {
        match (&self.divider, lap) {
            (Some(plane), Lap::Miter { gap }) => plane.insets.at_distance(gap * 0.5),
            _ => lap.cuts(turn, thickness),
        }
    }

    /// The cutbacks in this rip's two panel charts.
    #[must_use]
    pub fn cuts(&self, turn: f64, thickness: f64) -> (f64, f64) {
        self.cuts_for(self.lap, turn, thickness)
    }
}

impl Lap {
    /// What each panel `(a, b)` is cut back from the edge, square to it on its own surface,
    /// where the sheet turns `turn` across it and is `thickness` thick. An overlap's cut below
    /// 0 runs its panel on past the edge; it has one only where the sheet turns more than 0 and
    /// less than a half turn, which the layout checks before it cuts.
    #[must_use]
    pub fn cuts(&self, turn: f64, thickness: f64) -> (f64, f64) {
        match *self {
            Lap::Cut(a, b) => (a.max(0.0), b.max(0.0)),
            Lap::Overlap { covering_a, amount, gap } => {
                let (sin, cos) = turn.det_sin_cos();
                let face = if turn > 0.0 { thickness } else { 0.0 };
                let slope = (turn.signum() * thickness * cos).min(0.0);
                let amount = amount.unwrap_or(thickness);
                let across = sin.abs();
                let covering = (face - slope - amount) / across;
                let covered = if cos > LAP_ALONG_TOL && across > LAP_ALONG_TOL {
                    let beyond = (thickness * cos - amount).max(0.0);
                    let offset = beyond.min(gap * across);
                    let inward = (beyond - offset) / cos;
                    let depth = if turn > 0.0 { thickness - inward } else { inward };
                    let reach = gap * (1.0 - (offset / gap).det_powi(2)).max(0.0).sqrt();
                    -covering * cos + depth * sin + reach
                } else {
                    (face - slope + gap) / across
                };
                if covering_a { (covering, covered) } else { (covered, covering) }
            }
            Lap::Miter { gap } => {
                // In the `a` panel's frame at the edge: y toward its material, z on toward the
                // `b` panel. Into `a` is -z; into `b`, turned by `turn` toward the material, and
                // `b`'s material normal turns with it.
                let (sin, cos) = turn.det_sin_cos();
                let (into_a, into_b, up_b) = (Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, sin, cos), Vec3::new(0.0, cos, -sin));
                // The plane halfway between them holds the edge; its normal toward `a`.
                let half = into_a + into_b;
                let m = match Vec3::new(0.0, -half.z, half.y).normalized() {
                    Some(m) if m.dot(into_a) >= 0.0 => m,
                    Some(m) => -m,
                    None => into_a,
                };
                let cut = |into: Vec3, up: Vec3, m: Vec3| {
                    let along = into.dot(m);
                    if along > LAP_ALONG_TOL { ((gap / 2.0 - (thickness * up.dot(m)).min(0.0)) / along).max(0.0) } else { 0.0 }
                };
                (cut(into_a, Vec3::Y, m), cut(into_b, up_b, -m))
            }
        }
    }
}

impl Bend {
    /// The K-factor the bend unfolds by: its own, else the sheet's `k_factor`.
    #[must_use]
    pub fn k(&self, k_factor: f64) -> f64 {
        self.k_factor.unwrap_or(k_factor)
    }

    /// The radius of the bend's neutral arc, `R + K T`, `K` the bend's own K-factor or else the
    /// sheet's `k_factor`.
    #[must_use]
    pub fn neutral(&self, thickness: f64, k_factor: f64) -> f64 {
        self.radius + self.k(k_factor) * thickness
    }

    /// The flat width of the bend zone: the length of its neutral arc, `θ (R + K T)`, `K` the
    /// bend's own K-factor or else the sheet's `k_factor`.
    #[must_use]
    pub fn allowance(&self, thickness: f64, k_factor: f64) -> f64 {
        self.angle * self.neutral(thickness, k_factor)
    }

    /// How far each anchor lies from its panel's tangent line, toward the other panel: 0 at a
    /// tangent line, `(R + T) tan(θ / 2)` at the virtual sharp of a bend toward the material and
    /// `R tan(θ / 2)` of one away from it.
    #[must_use]
    pub fn setback(&self, thickness: f64) -> f64 {
        match self.datum {
            Datum::Tangent => 0.0,
            Datum::Sharp => {
                let surface_radius = if self.toward_material { self.radius + thickness } else { self.radius };
                surface_radius * (self.angle / 2.0).det_tan()
            }
        }
    }

    /// How much further toward a flange on the other edge of an inside corner the bend and its
    /// panel reach than the side they end on ([`corner_spread`]).
    #[must_use]
    pub fn spread(&self, thickness: f64, k_factor: f64) -> f64 {
        match self.datum {
            Datum::Sharp => corner_spread(self.angle, self.radius, thickness, self.k(k_factor), self.toward_material),
            // Its end runs square to its axis: there is no sharp for its panels' sides to run to.
            Datum::Tangent => ahead_of_side(self.angle, 0.0, self.neutral(thickness, k_factor), self.radius + thickness),
        }
    }
}
