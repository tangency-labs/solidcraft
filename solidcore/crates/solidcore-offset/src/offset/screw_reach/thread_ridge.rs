//! The cavity of a threaded rod whose wall leaves a sharp ridge of its thread
//! (solidcraft#41668).
//!
//! An inset by `t` moves a thread's two flanks towards each other through its ridge while the
//! crest between them sinks by `t`. A crest `c` wide between flanks of angle `a` off the radial
//! closes at `t = c / (2 (sec a - tan a))`. From there until the flanks cross at the sunk root
//! ([`super::thread_core`]) the flanks' insets meet in a helical edge below the crest's inset.
//! The crest is a face eliminated by the offset, as a chamfer thinner than the wall is
//! (`offset_executive/eliminated_strip.rs`): the edge event of a straight skeleton's wavefront,
//! in the thread's section.
//!
//! **How it is decided**, before any face is offset. The flanks' exact sections in the
//! meridian half-plane, enclosed over the whole move ([`Band::surviving_section`]), leave a
//! band from the sunk root land to the flanks' crossing, and prove that crossing the only one
//! and below the sunk crest.
//!
//! **What is built.** The inset is what the caps' insets cut from two solids united: the
//! cylinder of the sunk root land, and the ridge between the two moved flanks. A screw motion
//! carries a moved flank along itself, so the ridge is the screw sweep of its section: the two
//! flanks' meridian curves from their crossing down to a line inside the cylinder. It runs past
//! both caps' insets, so its own ends are cut away. The body's faces are not intersected with
//! each other, and no face is made of the crest.
//!
//! **How close it is.** Each flank's face is defined as the sweep of a cubic that is proved to
//! lie within a thousandth of the body's tolerance ([`SECTION_SHARE`]) of the exact offset's
//! section ([`ScrewOffsetSection::approximate_meridian`]). The motion is rigid, so the face lies
//! as close to the exact offset, and its net within half the tolerance of the sweep.
//!
//! An opened cap is not inset: the cavity ends on its plane.
//!
//! Upstream: none (regularized inner offsets). Deviations: two booleans. No recursion.

use super::thread_core::{Cap, Core};
use super::{bad, Band, Ivl, Kernel, Result, ScrewMotion, Surface, SurfaceKind};
use crate::boolean::api_brep::{boolean_intersection, boolean_union};
use crate::curve::curve::Curve;
use crate::error::EntityRef;
use crate::geom::axis2_placement::Axis2Placement;
use crate::math::{Point2, Vec3};
use crate::offset::offset_executive::consumed::plane;
use crate::offset::offset_executive::p2::copy_local_sweep_attributes;
use crate::offset::offset_faces::outward_normal;
use crate::primitive::api_curves::create_line_segment;
use crate::primitive::api_primitives::create_cylinder_on;
use crate::query::api_queries::brep_is_manifold_solid;
use crate::surface::procedural_sweep::section_order::SectionBoundary;
use crate::sweep::screw::{screw_sweep_with, Walls};
use crate::topology::brep::{p1 as bp1, p2 as bp2};
use crate::topology::{Brep, FaceId};

const OP: &str = "offset::screw_reach::thread_ridge";
/// The share of the body's tolerance that a flank's fitted section may stray from the exact one.
const SECTION_SHARE: f64 = 1e-3;

/// One flank of the ridge an inset leaves.
#[derive(Clone, Copy)]
struct Side {
    /// Its place among the band's flanks.
    flank: usize,
    /// How far along the axis its section stands from the ridge's: whole pitches.
    lift: f64,
    /// The generator's parameters at the ridge's foot and at its edge.
    from: f64,
    to: f64,
}

/// The section of the ridge an inset leaves, in the meridian half-plane: its two flanks, the
/// lower first, from a foot inside the inset of the root land to the edge they meet in. A
/// point is a radius and a height along the screw axis.
pub(super) struct Ridge {
    sides: [Side; 2],
    feet: [Point2; 2],
    edge: Point2,
    /// The enclosure of the edge's radius.
    edge_radius: Ivl,
    /// The enclosure of the heights of the whole section, both flanks from foot to edge.
    heights: Ivl,
}

impl Ridge {
    /// The ridge that the move of `band` by `t` leaves on the root land's inset, of the radius
    /// `root`; `None` where the crest keeps some of its inset, and where the ridge's foot has
    /// no room: the turns' feet would meet, or the foot comes within `tolerance` of the root's
    /// inset.
    ///
    /// # Errors
    /// The surviving section is not proved, or a meridian point is not finite.
    pub(super) fn left(band: &Band, root: f64, t: f64, tolerance: f64) -> Result<Option<Self>> {
        let [SectionBoundary::Cylinder { index: 0, .. }, SectionBoundary::Crossing {
            winding,
            radius: edge_radius,
            sources: tips,
        }] = band.surviving_section(1.0)?
        else {
            return Ok(None);
        };
        // The foot: half the wall inside the root's inset, on the flanks run on past it. The
        // sections are read as far as that and further (`Flank::domain`).
        let foot = root - 0.5 * t;
        if foot <= 0.0 || root - foot <= tolerance {
            return Ok(None);
        }
        let feet = band.sources_at(Ivl::from(foot), 1.0)?;
        // Outwards the gap from the first flank to the second closes to nothing, and the ridge
        // stands between them, or it opens to a whole pitch, and the ridge stands between the
        // second and the first's next turn (`Band::surviving_section`).
        let lift = winding as f64 * band.pitch;
        let order: [(usize, f64); 2] = if winding == band.winding {
            [(0, 0.0), (1, lift)]
        } else {
            [(1, lift), (0, 0.0)]
        };
        let mut sides = Vec::new();
        let mut points = Vec::new();
        let mut heights: Option<Ivl> = None;
        for (flank, lift) in order {
            let (Some(tip), Some(foot), Some(wall)) =
                (tips.get(flank), feet.get(flank), band.flanks.get(flank))
            else {
                return Err(bad("a thread ridge has two flanks"));
            };
            let side = Side {
                flank,
                lift,
                from: foot.mid(),
                to: tip.mid(),
            };
            let at = |x: f64| -> Result<Point2> {
                let p = wall.section.meridian(x, wall.radial)?.point;
                Ok(Point2::new(p.x, p.y + lift))
            };
            points.push([at(side.from)?, at(side.to)?]);
            // enclosed in parts, which keeps each part's chart regular and the hull close
            let part = |i: u32| side.from + (side.to - side.from) * (f64::from(i) / 16.0);
            for i in 0..16 {
                let ends = Ivl::from(part(i)).hull(Ivl::from(part(i + 1)));
                let bounds = wall
                    .section
                    .meridian_bounds(ends.lo, ends.hi, wall.radial)?;
                let height = bounds.height + Ivl::from(lift);
                heights = Some(heights.map_or(height, |all| all.hull(height)));
            }
            sides.push(side);
        }
        let (&[low, high], &[lower, upper], Some(heights)) =
            (sides.as_slice(), points.as_slice(), heights)
        else {
            return Err(bad("a thread ridge has two flanks"));
        };
        let feet = [lower[0], upper[0]].map(|p| Point2::new(foot, p.y));
        let width = feet[1].y - feet[0].y;
        if !(width > 0.0 && width < band.pitch) {
            return Ok(None);
        }
        let edge = Point2::new(
            0.5 * (lower[1].x + upper[1].x),
            0.5 * (lower[1].y + upper[1].y),
        );
        Ok(Some(Self {
            sides: [low, high],
            feet,
            edge,
            edge_radius,
            heights,
        }))
    }

    /// How far the ridge's edge stands out from the axis at most.
    pub(super) const fn edge_radius(&self) -> f64 {
        self.edge_radius.hi
    }

    /// The section as the closed profile of a screw sweep in the half-plane of the band's
    /// radial, moved by `lift` along the axis: up the lower flank, down the upper one and
    /// along the foot. The flanks are fitted within `tolerance`.
    fn profile(
        &self,
        k: &Kernel,
        band: &Band,
        motion: &ScrewMotion,
        lift: f64,
        tolerance: f64,
    ) -> Result<Vec<Curve>> {
        let mut profile = Vec::new();
        for ((side, foot), outwards) in self.sides.iter().zip(self.feet).zip([true, false]) {
            let Some(wall) = band.flanks.get(side.flank) else {
                return Err(bad("a thread ridge has two flanks"));
            };
            // the ends as the flank's own section has them, before its lift
            let own = |p: Point2| Point2::new(p.x, p.y - side.lift);
            let (domain, ends) = if side.from < side.to {
                ([side.from, side.to], [own(foot), own(self.edge)])
            } else {
                ([side.to, side.from], [own(self.edge), own(foot)])
            };
            let (curve, _) = wall.section.approximate_meridian(
                domain,
                wall.radial,
                ends,
                side.lift + lift,
                tolerance,
                k.cancel_token(),
            )?;
            let mut curve = Curve::from(curve);
            if (side.from < side.to) != outwards {
                let natural = curve.natural_interval();
                curve.reverse_parameterization(k, &natural)?;
            }
            profile.push(curve);
        }
        let Some(radial) = band.flanks.first().map(|flank| flank.radial) else {
            return Err(bad("a thread ridge has two flanks"));
        };
        let out = radial.unitize()?;
        let [low, high] = self
            .feet
            .map(|p| motion.origin() + out * p.x + motion.axis() * (p.y + lift));
        profile.push(Curve::from(create_line_segment(high, low)?));
        Ok(profile)
    }
}

/// The cavity of the inset by `t` of the rod `rod` of `body`, which leaves `ridge` of its
/// thread (module docs). The caps in `open` stay where they are. The cavity's faces carry the
/// attributes of the faces they are the insets of. `None` where the insets of the caps pass
/// each other, or what is built is no manifold solid with both flanks of the ridge.
///
/// # Errors
///
/// Those of the fitted section, the sweep and the booleans, and a cancellation.
pub(super) fn cavity(
    k: &mut Kernel,
    body: &Brep,
    rod: &Core,
    (band, ridge): (&Band, &Ridge),
    motion: &ScrewMotion,
    open: &[FaceId],
    t: f64,
) -> Result<Option<Brep>> {
    let tolerance = body.tolerance();
    let inset = |cap: Cap| if open.contains(&cap.face) { 0.0 } else { t };
    let low = rod.low.height + inset(rod.low);
    let high = rod.high.height - inset(rod.high);
    if high - low <= tolerance {
        return Ok(None);
    }
    let root = rod.radius - t;
    let pitch = band.pitch;
    // The sweep starts where its whole section, every height of it enclosed, is past one cap's
    // inset by an eighth of a pitch, and ends where it is past the other's: the turn before the
    // first would lie past that cap as well. A left-handed thread's sweep runs down the axis.
    let Ivl {
        lo: bottom,
        hi: top,
    } = ridge.heights;
    let margin = 0.125 * pitch;
    let (lift, run) = if motion.pitch() > 0.0 {
        let lift = ((low - margin - top) / pitch).floor() * pitch;
        (lift, high + margin - (bottom + lift))
    } else {
        let lift = ((high + margin - bottom) / pitch).ceil() * pitch;
        (lift, top + lift - (low - margin))
    };
    k.check_cancelled(OP)?;
    let profile = ridge.profile(k, band, motion, lift, tolerance * SECTION_SHARE)?;
    let swept = screw_sweep_with(
        k,
        &profile,
        motion.origin(),
        motion.axis(),
        motion.pitch(),
        run / pitch,
        None,
        tolerance * 0.5,
        Walls::Joined,
    )?;
    // Cylinders about the axis, their seams a quarter turn from the plane the sweep starts on.
    let across = rod.axis.cross(rod.radial);
    let mut cylinder = |radius: f64, from: f64, to: f64| -> Result<Brep> {
        let frame = Axis2Placement::new(rod.origin + rod.axis * from, across, -rod.radial);
        let mut made = create_cylinder_on(k, &frame, radius, to - from)?;
        bp2::set_tolerance(k, &mut made, tolerance, false, true)?;
        Ok(made)
    };
    // the sweep starts and ends within two pitches and its section's height of the insets of the
    // caps, so its foot lies inside this cylinder all along
    let past = top - bottom + 2.0 * pitch;
    let core = cylinder(root, low - past, high + past)?;
    let between = cylinder(ridge.edge_radius() + pitch, low, high)?;
    let united = boolean_union(k, core, swept)?;
    k.check_cancelled(OP)?;
    let mut cavity = boolean_intersection(k, united, between)?;
    bp2::set_tolerance(k, &mut cavity, tolerance, false, true)?;
    cavity.refresh_cached_topology();
    if !brep_is_manifold_solid(&cavity)? {
        return Ok(None);
    }
    // each face's source: a cap, a flank by the way it faces along the axis, or the root land
    let up = |normal: Vec3| normal.dot(rod.axis) > 0.0;
    let mut flanks = [None, None];
    for f in bp1::faces(body, None)? {
        k.check_cancelled(OP)?;
        let surface = body.face(f)?.surface.as_ref();
        if surface.is_some_and(|s| s.kept_sweep().is_some()) {
            if let Some((_, normal)) = outward_normal(k, body, f)? {
                let [lower, upper] = &mut flanks;
                (if up(normal) { upper } else { lower }).get_or_insert(f);
            }
        }
    }
    let mut pairs = Vec::new();
    for f in bp1::faces(&cavity, None)? {
        k.check_cancelled(OP)?;
        let from = if let Some(cap) = plane(&cavity, f)? {
            Some(if up(cap.normal) {
                rod.high.face
            } else {
                rod.low.face
            })
        } else if matches!(
            cavity.face(f)?.surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::Cone(_))
        ) {
            Some(rod.root)
        } else if let Some((_, normal)) = outward_normal(k, &cavity, f)? {
            let [lower, upper] = flanks;
            if up(normal) {
                upper
            } else {
                lower
            }
        } else {
            None
        };
        let Some(from) = from else {
            return Ok(None);
        };
        pairs.push((EntityRef::Face(from), EntityRef::Face(f)));
    }
    // between the caps' insets the ridge has both its flanks: a cavity without one lost it
    let both = flanks.iter().all(|flank| {
        pairs
            .iter()
            .any(|(from, _)| flank.map(EntityRef::Face) == Some(*from))
    });
    if !both {
        return Ok(None);
    }
    copy_local_sweep_attributes(k, body, &pairs, &mut cavity)?;
    Ok(Some(cavity))
}

#[cfg(test)]
mod tests {
    use super::super::thread_core::{rod_inset, RodInset};
    use super::*;
    use crate::boolean::api_brep::boolean_difference;
    use crate::kernel::CancelToken;
    use crate::mass::integrator::properties::brep_volume_default;
    use crate::math::{det, Point3};
    use crate::primitive::api_primitives::create_cylinder;
    use std::f64::consts::PI;

    /// The root radius of the basic M8 x 1.25 profile (ISO 68-1): `4 - 5 sqrt(3) / 16 P`.
    fn root() -> f64 {
        4.0 - 5.0 * 3f64.sqrt() / 16.0 * 1.25
    }

    /// The slopes of the basic profile's flanks: how far each rises along the axis for each
    /// unit away from it, the upper flank of the ridge falling and the lower one rising.
    const BASIC: [f64; 2] = [0.577_350_269_189_625_8, -0.577_350_269_189_625_8];

    /// A rod of radius 4, 10 long up the z axis from the origin, with a thread to the root
    /// radius of M8 x 1.25, its groove `P / 4` wide there and swept as the Thread feature does.
    /// `slopes` are those of the ridge's lower and upper flank ([`BASIC`]). A negative `pitch`
    /// is a left-handed thread, whose groove runs down the rod.
    fn rod(k: &mut Kernel, pitch: f64, [lower, upper]: [f64; 2]) -> Brep {
        let p = pitch.abs();
        let start = if pitch > 0.0 { -p } else { 10.0 + p };
        let (root, outer) = (root(), 4.05);
        // the groove lies between the upper flank of the ridge under it and the lower flank of
        // the one above
        let at = |r: f64, z: f64| Point3::new(r, 0.0, start + z);
        let c = [
            at(root, -p / 8.0),
            at(outer, -p / 8.0 + upper * (outer - root)),
            at(outer, p / 8.0 + lower * (outer - root)),
            at(root, p / 8.0),
        ];
        let profile: Vec<Curve> = (0..4)
            .map(|i| Curve::from(create_line_segment(c[i], c[(i + 1) % 4]).unwrap()))
            .collect();
        let origin = Point3::new(0.0, 0.0, start);
        let walls = Walls::Joined;
        let groove =
            screw_sweep_with(k, &profile, origin, Vec3::Z, pitch, 10.0, None, 1e-4, walls).unwrap();
        let rod = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), 4.0, 10.0).unwrap();
        boolean_difference(k, rod, groove).unwrap()
    }

    /// The area of the cavity's section square to the axis, by hand. With `h = P / 2 pi`, a
    /// flank `z = h phi + z0 + s (r - R)` has its normal along `(-s, -h / r, 1)` in the radial,
    /// turning and axial directions, of length `q`. Moved by `t` into the ridge, down for the
    /// upper flank and up for the lower, its point stands at the radius `r'` of the components
    /// `r -+ t s / q` and `t h / (r q)`, and at a height whose turn is taken back by the angle
    /// between them. At `r'` the ridge fills its height over `P` of the circle, so its area is
    /// `pi / P` times the integral of its height over `r'^2`, from the root's inset to where
    /// the two flanks meet.
    fn section(pitch: f64, slopes: [f64; 2], wall: f64) -> f64 {
        let p = pitch.abs();
        let h = pitch / (2.0 * PI);
        // the lower flank stands 3/8 P under the ridge's middle at the root and moves up
        let moved = |i: usize, r: f64| {
            let (slope, z0, way) = (slopes[i], [-0.375, 0.375][i] * p, [1.0, -1.0][i] * wall);
            let q = (1.0 + slope * slope + h * h / (r * r)).sqrt();
            let (out, round) = (r - way * slope / q, -way * h / (r * q));
            let height = z0 + slope * (r - root()) + way / q - h * det::atan2(round, out);
            (out * out + round * round, height)
        };
        // the flank's height where its moved point stands at the squared radius `square`
        let height = |i: usize, square: f64| {
            let (mut lo, mut hi) = (1.0, 8.0);
            for _ in 0..60 {
                let mid = 0.5 * (lo + hi);
                if moved(i, mid).0 < square {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            moved(i, 0.5 * (lo + hi)).1
        };
        let width = |square: f64| height(1, square) - height(0, square);
        let from = (root() - wall) * (root() - wall);
        let (mut lo, mut hi) = (from, 16.0);
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if width(mid) > 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let to = 0.5 * (lo + hi);
        assert!(from < to && to < (4.0 - wall) * (4.0 - wall));
        // Simpson's rule
        let n = 200;
        let sum: f64 = (0..=n)
            .map(|i| {
                let weight = if i == 0 || i == n {
                    1.0
                } else {
                    f64::from(2 + 2 * (i % 2))
                };
                weight * width(from + (to - from) * f64::from(i) / f64::from(n))
            })
            .sum();
        PI * from + PI / p * sum * (to - from) / f64::from(3 * n)
    }

    /// The cavity [`rod_inset`] makes of the rod's ridge; `None` where it makes none.
    fn ridged(k: &mut Kernel, body: &Brep, open: &[FaceId], t: f64) -> Result<Option<Brep>> {
        Ok(rod_inset(k, body, open, t)?.and_then(|inset| match inset {
            RodInset::Cavity(cavity) => Some(cavity),
            RodInset::Core(..) => None,
        }))
    }

    /// solidcraft#41668: the cavity of a wall that uses up the crest of the thread has the
    /// volume worked out by hand ([`section`]), two flanks swept by the thread's own motion, and
    /// no face of another radius than the root's inset. So it does for a left-handed thread, and
    /// for one whose flanks both fall away from the axis, where the ridge's edge stands lower
    /// than its foot.
    #[test]
    fn the_ridge_between_the_moved_flanks_is_left_on_the_roots_inset() {
        let mut k = Kernel::default();
        let leaning = [-0.1, -1.0];
        for (slopes, wall) in [
            (BASIC, 0.21875),
            (BASIC, 0.75),
            (leaning, 0.3),
            (leaning, 0.5),
        ] {
            for pitch in [1.25, -1.25] {
                let what = format!("slopes {slopes:?}, wall {wall}, pitch {pitch}");
                let body = rod(&mut k, pitch, slopes);
                let mut cavity = ridged(&mut k, &body, &[], wall).unwrap().expect(&what);
                let (mut flanks, mut caps) = (0, 0);
                for f in bp1::faces(&cavity, None).unwrap() {
                    let surface = cavity.face(f).unwrap().surface.as_ref().unwrap();
                    match surface.kind() {
                        SurfaceKind::Plane(_) => caps += 1,
                        SurfaceKind::Cone(c) => {
                            let off = c.canonical().radius - (root() - wall);
                            assert!(off.abs() < 1e-12, "{what}");
                        }
                        SurfaceKind::BSpline(_) => {
                            // a wall of the thread's own motion, not a fitted net
                            let sweep = surface.kept_sweep().unwrap();
                            assert_eq!(sweep.screw().unwrap().pitch(), pitch, "{what}");
                            assert!(!sweep.is_label(), "{what}");
                            flanks += 1;
                        }
                        other => panic!("{what}: {other:?}"),
                    }
                }
                assert_eq!((flanks, caps), (2, 2), "{what}");
                let volume = brep_volume_default(&k, &mut cavity, 1e-10).unwrap();
                let want = section(pitch, slopes, wall) * (10.0 - 2.0 * wall);
                assert!(
                    (volume - want).abs() < 1e-6 * want,
                    "{what}: {volume}, {want}"
                );
            }
        }
    }

    /// The crest, `P / 8` wide, closes at 0.108 P = 0.135 and the ridge at 0.65 P = 0.812:
    /// below the first the ordinary offset keeps the crest, above the second the rod's core is
    /// the source, and only between them is a ridge's cavity made. A cancelled kernel stops it.
    #[test]
    fn a_ridge_is_made_only_where_the_crest_closes_and_the_ridge_does_not() {
        let mut k = Kernel::default();
        let body = rod(&mut k, 1.25, BASIC);
        assert!(rod_inset(&mut k, &body, &[], 0.13).unwrap().is_none());
        assert!(ridged(&mut k, &body, &[], 0.14).unwrap().is_some());
        assert!(ridged(&mut k, &body, &[], 0.80).unwrap().is_some());
        assert!(matches!(
            rod_inset(&mut k, &body, &[], 0.82).unwrap(),
            Some(RodInset::Core(..))
        ));
        let faces = bp1::faces(&body, None).unwrap().len() as u64;
        for polls in [0, 2 * faces + 1] {
            k.set_cancel_token(CancelToken::after_polls(polls));
            let stopped = rod_inset(&mut k, &body, &[], 0.4375);
            assert!(
                stopped.is_err_and(|e| e.is_cancelled()),
                "after {polls} polls"
            );
        }
    }
}
