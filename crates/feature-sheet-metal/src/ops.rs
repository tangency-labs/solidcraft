//! The sheet-metal feature's public calls on plain values: laying a sheet out flat and folding it
//! back ([`crate::flat`]), the rigid motions and bend measures panels are placed with, beads and
//! contours, and the cubic pieces a curve is carried into the flat by ([`hermite`]).
//!
//! The motions and bends take their maths as methods of extension traits ([`Rigid2Ops`],
//! [`Rigid3Ops`], [`BendOps`], [`LapOps`]): bring them into scope to call `motion.point(p)`.
//!
//! A refusal is the typed [`Refusal`]: the panel or joint and the cause. An application words it.

use crate::data::{Anchor, Bead, BeadForm, BeadOutline, Bend, Lap, MitrePlane, Rigid2, Rigid3};
use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};

pub use crate::flat::{
    BeadAgainst, BeadRefusal, Bent, ContourRefusal, CornerTailParent, CornerTailRefusal, CornerTailWithHistory, Fold, HoleBend, HoleRefusal,
    JointRefusal, MAX_JOINTS, MAX_PANELS, MIN_BEAD_RADIUS, PanelRefusal, ProfileFrame, Refusal, RuleRefusal, anchor_past_outer_sharp, bead_against,
    bead_flank_angle, bead_footprint, crossings, curve_through, cut_holes, develop, edge_fractions, flat_hole_masses, fold, hole_masses,
    join_stretches, offset_closed_contour, offset_contour, overlap_across, profile_frame, profile_tilt, retarget_corner_tail,
    retarget_corner_tail_with_history, segment_in_region, set_back_past, set_back_past_to_line, set_back_past_to_line_with_history,
    set_back_past_with_history, shared_edge_ways, shared_sides, shift_along, tear_slit, zone_middle, zones_cross,
};

/// The exact extent `(min, max)` of `region`'s outer contour along `direction` within `eps`.
#[must_use]
pub fn region_extent_along(region: &Region2, direction: Vec2, eps: f64) -> Option<(f64, f64)> {
    solidcraft_kernel::affine::region_extent_along(region, direction, eps)
}

impl Fold {
    /// What bead `b` does to the folded solid of a sheet `t` thick: the footprint its panel's
    /// faces leave open, in the flat, and its faces in space.
    ///
    /// # Errors
    /// [`BeadRefusal`]: a section that does not fit, or a panel with no place.
    pub fn bead_form(&self, b: &Bead, t: f64) -> Result<BeadForm, BeadRefusal> {
        crate::flat::bead_form(self, b, t)
    }

    /// Bead `b` in the flat of a sheet `t` thick; with `mirror`, as a flat pattern is read.
    ///
    /// # Errors
    /// [`BeadRefusal`]: a section that does not fit, or a panel with no place.
    pub fn bead_outline(&self, b: &Bead, t: f64, mirror: bool) -> Result<BeadOutline, BeadRefusal> {
        crate::flat::bead_outline(self, b, t, mirror)
    }

    /// Where a note `height` high along bead `b` stands in the flat: its anchor and its angle
    /// (radians).
    ///
    /// # Errors
    /// [`BeadRefusal`]: a section that does not fit, or a panel with no place.
    pub fn bead_note(&self, b: &Bead, t: f64, mirror: bool, height: f64) -> Result<(Vec2, f64), BeadRefusal> {
        crate::flat::bead_note(self, b, t, mirror, height)
    }

    /// Where a straight line from `a` to `b` on the plane through `origin` with unit `normal` lies
    /// in planar panel `i`'s chart: its ends, and whether the plane is the panel's far face.
    #[must_use]
    pub fn line_in_chart(&self, i: usize, t: f64, origin: Vec3, normal: Vec3, a: Vec3, b: Vec3) -> Option<(Vec2, Vec2, bool)> {
        let place = self.places.get(i).copied().flatten()?;
        crate::flat::line_in_chart(&place, t, origin, normal, a, b)
    }
}

/// The kernel's rigid motions of the plane on the record's [`Rigid2`]
/// ([`crate::flat::Rigid2`]).
pub trait Rigid2Ops: Sized {
    /// The turn by `angle` radians about the origin.
    fn turn(angle: f64) -> Self;
    /// The motion that puts the point `from` on `to` and turns `from_dir` to `to_dir`; `None`
    /// when either direction has no length.
    fn onto(from: Vec2, from_dir: Vec2, to: Vec2, to_dir: Vec2) -> Option<Self>;
    /// The turn it makes, in radians.
    fn angle(&self) -> f64;
    /// A vector turned.
    fn vector(&self, v: Vec2) -> Vec2;
    /// A point moved.
    fn point(&self, p: Vec2) -> Vec2;
    /// This motion, then `next`.
    #[must_use]
    fn then(&self, next: &Self) -> Self;
    /// The motion undone.
    #[must_use]
    fn inverse(&self) -> Self;
    /// A segment moved, exactly.
    fn seg(&self, s: &Seg2) -> Seg2;
    /// A loop moved.
    fn loop2(&self, l: &Loop2) -> Loop2;
    /// A region moved.
    fn region(&self, r: &Region2) -> Region2;
}

impl Rigid2Ops for Rigid2 {
    fn turn(angle: f64) -> Rigid2 {
        Rigid2::turn(angle)
    }
    fn onto(from: Vec2, from_dir: Vec2, to: Vec2, to_dir: Vec2) -> Option<Rigid2> {
        Rigid2::onto(from, from_dir, to, to_dir)
    }
    fn angle(&self) -> f64 {
        self.angle()
    }
    fn vector(&self, v: Vec2) -> Vec2 {
        self.vector(v)
    }
    fn point(&self, p: Vec2) -> Vec2 {
        self.point(p)
    }
    fn then(&self, next: &Rigid2) -> Rigid2 {
        self.then(next)
    }
    fn inverse(&self) -> Rigid2 {
        self.inverse()
    }
    fn seg(&self, s: &Seg2) -> Seg2 {
        self.seg(s)
    }
    fn loop2(&self, l: &Loop2) -> Loop2 {
        self.loop2(l)
    }
    fn region(&self, r: &Region2) -> Region2 {
        self.region(r)
    }
}

/// The kernel's rigid motions of space on the record's [`Rigid3`]
/// ([`crate::flat::Rigid3`]).
pub trait Rigid3Ops: Sized {
    /// The frame at `origin` whose axes are `x`, `y` and `x × y`; `None` unless `x` and `y` are
    /// unit vectors square to each other.
    fn frame(origin: Vec3, x: Vec3, y: Vec3) -> Option<Self>;
    /// A vector turned.
    fn vector(&self, v: Vec3) -> Vec3;
    /// A point moved.
    fn point(&self, p: Vec3) -> Vec3;
    /// This motion, then `next`.
    #[must_use]
    fn then(&self, next: &Self) -> Self;
    /// The motion undone.
    #[must_use]
    fn inverse(&self) -> Self;
    /// The angle of the turn from this motion's to `other`'s, in radians.
    fn angle_to(&self, other: &Self) -> f64;
}

impl Rigid3Ops for Rigid3 {
    fn frame(origin: Vec3, x: Vec3, y: Vec3) -> Option<Rigid3> {
        Rigid3::frame(origin, x, y)
    }
    fn vector(&self, v: Vec3) -> Vec3 {
        self.vector(v)
    }
    fn point(&self, p: Vec3) -> Vec3 {
        self.point(p)
    }
    fn then(&self, next: &Rigid3) -> Rigid3 {
        self.then(next)
    }
    fn inverse(&self) -> Rigid3 {
        self.inverse()
    }
    fn angle_to(&self, other: &Rigid3) -> f64 {
        self.angle_to(other)
    }
}

/// The kernel's closed forms of a bend on the record's [`Bend`].
pub trait BendOps {
    /// The flat width of the bend zone: its neutral arc's length, `θ (R + K T)`.
    fn allowance(&self, thickness: f64, k_factor: f64) -> f64;
    /// How far each anchor lies from its panel's tangent line, toward the other panel.
    fn setback(&self, thickness: f64) -> f64;
}

impl BendOps for Bend {
    fn allowance(&self, thickness: f64, k_factor: f64) -> f64 {
        self.allowance(thickness, k_factor)
    }
    fn setback(&self, thickness: f64) -> f64 {
        self.setback(thickness)
    }
}

/// The kernel's cut of a rip's lap on the record's [`Lap`].
pub trait LapOps {
    /// What each panel `(a, b)` is cut back from the edge, where the sheet turns `turn` across
    /// it and is `thickness` thick.
    fn cuts(&self, turn: f64, thickness: f64) -> (f64, f64);
}

impl LapOps for Lap {
    fn cuts(&self, turn: f64, thickness: f64) -> (f64, f64) {
        (*self).cuts(turn, thickness)
    }
}

/// The foot of a return in its folded position. Both distances are along
/// the bend anchor on the return, from the same origin.
#[derive(Clone, Copy)]
pub struct ReturnEnd {
    pub frame: Rigid3,
    pub anchor: Anchor,
    pub corner: f64,
    pub end: f64,
}

/// A pair of square cuts, one in each panel, sharing a clearance plane.
pub struct ReturnMitre {
    pub directions: [Vec2; 2],
    pub corners: [f64; 2],
    pub line: Vec3,
    pub divider: MitrePlane,
}

/// Near parallel, intersecting the two faces can send the cut almost along
/// one bend. Bisect the directions away from the corner in space instead.
/// Intersect that plane with each face to keep the cuts square to the stock.
#[must_use]
pub fn return_mitre(ends: [ReturnEnd; 2], gap: f64, thickness: f64, reach: f64) -> Option<ReturnMitre> {
    use solidcraft_math::prelude::*;

    let [a, b] = &ends;
    let away = |e: &ReturnEnd| if e.end == 0.0 { e.anchor.dir } else { -e.anchor.dir };
    // Only returns lying within 15 degrees of the same plane qualify.
    // A conventional seam still handles intersecting walls and exact coplanarity.
    let cut =
        cad_geom::rigid::bisect_rays([a.frame, b.frame], [away(a), away(b)], [-a.anchor.dir.perp(), -b.anchor.dir.perp()], 15_f64.to_radians())?;
    let foot = |e: &ReturnEnd| e.anchor.origin + e.anchor.dir * e.corner;
    let middle = a.frame.point(foot(a).extend(0.0)).lerp(b.frame.point(foot(b).extend(0.0)), 0.5);
    let normal = cut.normal;
    let (ca, cb) = Lap::Miter { gap }.cuts(cut.turn, thickness);
    // After the ordinary lap trim, the nearest skin clears the divider by half the gap.
    let along = |e: &ReturnEnd, n: Vec3, trim: f64| {
        let delta = e.frame.offset_to_plane((foot(e), e.anchor.dir), (middle, n), thickness, gap * 0.5, trim)?;
        let at = e.corner + delta;
        ((at - e.end).abs() <= reach).then_some(at)
    };
    let chart = a.frame.inverse();
    Some(ReturnMitre {
        directions: cut.directions,
        corners: [along(a, normal, ca)?, along(b, -normal, cb)?],
        line: cut.line,
        divider: MitrePlane { normal: chart.vector(normal), point: chart.point(middle) },
    })
}

impl MitrePlane {
    /// Bend clearance is measured from the same plane on both sides, even
    /// though the two nominal bend endpoints no longer coincide.
    #[must_use]
    pub fn bend_clearance(&self, frame: &Rigid3, end: Vec3, side: f64, gap: f64) -> Option<(Vec3, f64)> {
        use solidcraft_math::PlaneGeom;
        let normal = frame.vector(self.normal) * side;
        let plane = cad_values::Plane::from_normal(frame.point(self.point), normal)?;
        Some((normal, gap - 2.0 * plane.height(end)))
    }
}

/// Following a record curve carried into the flat by cubic pieces, each proved within a tolerance
/// of it ([`crate::flat::hermite`]): the pieces of its parameter over which it is smooth,
/// with bounds on its derivatives, the bound on a piece's distance from the curve, the nodes
/// between which pieces stand within the tolerance, and each piece. Each call converts through
/// `solidcore-convert` and runs the kernel's; nothing here computes.
pub mod hermite {
    pub use solidcraft_kernel::developables::{ROUNDING, Smooth, cubic, fourth, nodes, remainder, smooth_pieces};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_skin_of_an_off_plane_return_clears_the_divider() {
        use solidcraft_math::prelude::*;

        // Two perpendicular bend roots. Tilt the second sheet around its
        // root so its nearest face changes when the tilt changes sign.
        let (gap, thickness) = (0.5, 2.5);
        let anchor = |x| Anchor { panel: 0, origin: Vec2::new(x, 0.0), dir: Vec2::X };
        let a = ReturnEnd { frame: Rigid3::IDENTITY, anchor: anchor(0.0), corner: 0.0, end: 0.0 };
        let tilted = |degrees: f64| {
            let (s, c) = degrees.to_radians().det_sin_cos();
            let frame = Rigid3::frame(Vec3::ZERO, Vec3::Y, Vec3::new(-c, 0.0, s)).unwrap();
            ReturnEnd { frame, anchor: anchor(-40.0), corner: 40.0, end: 40.0 }
        };
        for tilt in [-5.0, -0.01, 0.01, 5.0] {
            let b = tilted(tilt);
            let m = return_mitre([a, b], gap, thickness, 10.0).unwrap();
            let n = m.divider.normal;
            assert!((n.x - n.y).abs() < 1e-10 && n.z.abs() < 1e-10);
            let way = if m.directions[0].perp().dot(Vec2::X) > 0.0 { m.line } else { -m.line };
            let across = (-b.frame.z).cross(way);
            let turn = across.dot(Vec3::Z).det_atan2(across.dot(way.cross(Vec3::Z)));
            let (ca, cb) = Lap::Miter { gap }.cuts(turn, thickness);
            for (i, e, normal, trim) in [(0, a, n, ca), (1, b, -n, cb)] {
                let dir = e.frame.vector(m.directions[i].extend(0.0));
                let foot = e.frame.point((e.anchor.origin + e.anchor.dir * m.corners[i]).extend(0.0));
                let into = (normal - e.frame.z * normal.dot(e.frame.z)).normalized().unwrap();
                for along in [0.0, 12.0] {
                    let p = foot + dir * along + into * trim;
                    let distances = [0.0, thickness].map(|z| normal.dot(p + e.frame.z * z));
                    assert!((distances[0].min(distances[1]) - gap / 2.0).abs() < 1e-8, "{distances:?}");
                }
            }
        }
        for tilt in [0.0, 45.0, 180.0] {
            assert!(return_mitre([a, tilted(tilt)], gap, thickness, 10.0).is_none());
        }
    }

    #[test]
    fn a_tear_slit_on_record_values_is_the_kernels() {
        // A flange 30 along its anchor and 20 out, laid in the flat 5 up from the base's tangent
        // line; the zone's end at the anchor's length, from the base's tangent line to the
        // flange's, cut 2 deep into the base.
        let ends = Anchor { panel: 1, origin: Vec2::new(0.0, 0.0), dir: Vec2::new(1.0, 0.0) };
        let outline = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 20.0), Vec2::new(0.0, 20.0)]);
        let place = Rigid2::shifted(Vec2::new(0.0, 5.0));
        let (from, to) = (Vec2::new(30.0, 0.0), Vec2::new(30.0, 5.0));
        assert_eq!(tear_slit(from, to, 2.0, &ends, 30.0, &outline, &place), Some([Vec2::new(30.0, -2.0), Vec2::new(30.0, 25.0)]));
        assert_eq!(tear_slit(from, from, 2.0, &ends, 30.0, &outline, &place), None);
    }

    fn x_axis() -> Anchor {
        Anchor { panel: 1, origin: Vec2::new(0.0, 0.0), dir: Vec2::new(1.0, 0.0) }
    }

    #[test]
    fn a_profile_frame_on_record_values_is_the_kernels() {
        let outline = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, -20.0), Vec2::new(0.0, -20.0)]);
        let f = profile_frame(&x_axis(), true, 1.5, 2.0, &outline);
        assert_eq!(f, ProfileFrame { origin: Vec2::new(0.0, 0.0), x: Vec2::new(1.0, 0.0), y: Vec2::new(0.0, -1.0), depth: 0.0, height: 20.0 });
        assert_eq!(anchor_past_outer_sharp(true, 1.5, 2.0), 0.0);
        let away = profile_frame(&x_axis(), false, 1.5, 2.0, &outline);
        let past = anchor_past_outer_sharp(false, 1.5, 2.0);
        assert_eq!(away.origin, Vec2::new(0.0, past));
        assert_eq!(away.depth, 2.0);
        assert_eq!(away.height, 20.0 + past);
    }

    #[test]
    fn a_profiles_tilt_stretch_and_shift_on_record_values_are_the_kernels() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        assert_eq!(profile_tilt(z, z), 0.0);
        assert_eq!(profile_tilt(Vec3::new(0.0, 1.0, 0.0), z), 1.0);
        let edge = (Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0));
        assert_eq!(edge_fractions(edge.0, edge.1, &x_axis(), [10.0, 0.0]), Some([0.0, 1.0]));
        assert_eq!(edge_fractions(edge.0, edge.0, &x_axis(), [10.0, 0.0]), None);
        let to = Anchor { panel: 2, origin: Vec2::new(4.0, 3.0), dir: Vec2::new(1.0, 0.0) };
        assert_eq!(shift_along(&x_axis(), &to), 4.0);
    }

    /// A contour's surfaces come back as record segments: an L of two lines shifted 1 with the
    /// material on the right meets at (9, 1); lines that turn back are the kernel's refusal.
    #[test]
    fn a_contour_offset_comes_back_as_record_segments() {
        let at = |x: f64, y: f64| Vec2 { x, y };
        let ell = [Seg2::Line { a: Vec2::ZERO, b: at(10.0, 0.0) }, Seg2::Line { a: at(10.0, 0.0), b: at(10.0, 10.0) }];
        let out = offset_contour(&ell, 1.0, 2.0, false, 1e-6);
        assert_eq!(out, Ok(vec![Seg2::Line { a: at(0.0, 1.0), b: at(9.0, 1.0) }, Seg2::Line { a: at(9.0, 1.0), b: at(9.0, 10.0) },]));
        let back = [Seg2::Line { a: Vec2::ZERO, b: at(10.0, 0.0) }, Seg2::Line { a: at(10.0, 0.0), b: Vec2::ZERO }];
        assert_eq!(offset_contour(&back, 1.0, 2.0, false, 1e-6), Err(ContourRefusal::TurnsBack));
    }

    /// A closed profile comes back as record segments: the square from (0, 0) to (10, 10) run
    /// counter-clockwise, moved 1 to the left of the travel, is the square from (1, 1) to (9, 9),
    /// joined at (1, 1) where it closes too.
    #[test]
    fn a_closed_contour_offset_comes_back_as_record_segments() {
        let at = |x: f64, y: f64| Vec2 { x, y };
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let corners = [at(0.0, 0.0), at(10.0, 0.0), at(10.0, 10.0), at(0.0, 10.0)];
        let moved = [at(1.0, 1.0), at(9.0, 1.0), at(9.0, 9.0), at(1.0, 9.0)];
        let square: Vec<Seg2> = (0..4).map(|i| line(corners[i], corners[(i + 1) % 4])).collect();
        let inside: Vec<Seg2> = (0..4).map(|i| line(moved[i], moved[(i + 1) % 4])).collect();
        assert_eq!(offset_closed_contour(&square, 1.0, 0.0, false, 1e-6), Ok(inside));
    }
}
