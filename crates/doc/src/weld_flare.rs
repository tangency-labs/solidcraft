//! Flare grooves (T350, T50): the bead in the channel a round leaves beside another wall, filled
//! flush with the line touching both (Q216 a), on the kernel's bridge ([`bridge_walls`]) and
//! channel fill ([`fill_channel`]), swept along the joint ([`extrude_planar_regions`]). The parts
//! are only read.
//!
//! - [`flare_bead`] builds one channel from its two walls in a section square to the joint and the
//!   side it opens to. Any reader that has the walls calls it: a rod on a plate here, a tube's
//!   rounded corner beside a flat face is the same call with its own walls.
//! - [`rod_on_plate`] reads a round bar lying on a plate along a line (its side and the plate's
//!   face share no edge, so a fillet finds no corner) and builds the flare-bevel on each side of
//!   the line. Each bead is flush with the rod's side: its face square to the plate where the rod
//!   is widest, its toe on the plate under that point, its root the line of contact.
//!
//! | Rust              | What it is                                                  |
//! |-------------------|-------------------------------------------------------------|
//! | [`flare_bead`]    | One flare channel's bead, from its walls in a section        |
//! | [`rod_on_plate`]  | The flare-bevels each side of a rod lying on a plate         |
//! | [`FlareBead`]     | A bead's body and its toes in the section                    |
//! | [`FlareRefusal`]  | Why a flare is refused                                       |
//!
//! # Not covered
//!
//! The two sides of a rod are two bodies: they touch only along the line of contact. A rod running
//! past its plate's end or edge, or a plate face with a hole under a toe, is refused (the toe is
//! read at the rod's two ends and its middle). A rod tilted to the plate, or lying on a face that
//! is not flat, is refused. A flare-V (two rounds side by side) is [`flare_bead`] with two arcs;
//! no reader picks one yet. The weld record's builder (`weld_build`) does not call this yet.

use std::f64::consts::TAU;

use solidcraft_kernel::api::{Plane, Seg2, Vec2, Vec3};
use solidcraft_kernel::{
    Body, FaceSurface, FillFailure, FillOptions, KernelError, affine, bridge_walls, cylinder_between_rims, extrude_planar_regions, face_surface,
    fill_channel, profiles,
};

use crate::weld_groove::ALLOWANCE;

/// Why a flare is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FlareRefusal {
    /// Input the flare cannot take.
    #[error("{0}")]
    Invalid(&'static str),
    /// A point picked on the rod or the plate (named) lies on no face of it.
    #[error("the point picked on the {0} lies on no face of it")]
    NoFace(&'static str),
    /// The rod's face picked is not a round bar's side: not a cylinder between two rims, or a
    /// hole's wall.
    #[error("the rod's face is not the side of a round bar")]
    NotRound,
    /// The plate's face picked is not flat.
    #[error("the plate's face is not flat")]
    NotFlat,
    /// The rod does not lie on the plate's face along a line: its axis stands off the face by
    /// more or less than its radius, `off` (mm) the most at either end, past the zone tolerance
    /// allowance.
    #[error("the rod does not lie on the plate along a line: it is {off:.4} mm off")]
    NotLyingOn { off: f64 },
    /// The plate's face is not under the toe on side `side` (0 or 1) all along the rod: the rod
    /// runs past the plate's end or edge there, or the face has a hole under the toe.
    #[error("the plate's face does not reach the bead's toe on side {side} all along the rod")]
    PlateShort { side: usize },
    /// The channel cannot be filled as asked ([`FillFailure`]); `fit` is the nearest size that
    /// builds, where there is one.
    #[error("{}", fill_text(why, *fit))]
    Fill { why: FillFailure, fit: Option<f64> },
    /// A kernel call failed.
    #[error(transparent)]
    Kernel(#[from] KernelError),
    /// A placement call refused its numbers, in the kernel's words.
    #[error(transparent)]
    Placement(#[from] affine::AffineRefused),
}

type Result<T> = std::result::Result<T, FlareRefusal>;

/// One flare channel's bead.
#[derive(Debug)]
pub struct FlareBead {
    /// The bead, swept along the joint.
    pub body: Body,
    /// Where the bead's face meets each wall (its toes), left then right, in the section.
    pub toes: [Vec2; 2],
}

/// The bead filling the channel between `walls` (left, then right, looking out along `up`: each
/// one line or one arc in `frame`'s coordinates) from the side `up`, flush with the line touching
/// both walls from that side ([`bridge_walls`]), its face as `options` asks ([`fill_channel`]),
/// swept from `frame` along its normal for `length`.
///
/// # Errors
/// [`FlareRefusal::Invalid`] for a length that is not finite and positive;
/// [`FlareRefusal::Fill`] for walls no line touches from that side, or a fill the channel cannot
/// take, with the size that builds where there is one; the kernel's errors otherwise.
pub fn flare_bead(frame: &Plane, length: f64, walls: [&Seg2; 2], up: Vec2, options: &FillOptions) -> Result<FlareBead> {
    if !(length.is_finite() && length > 0.0) {
        return Err(FlareRefusal::Invalid("a flare bead needs a length that is finite and positive"));
    }
    let bridged = match bridge_walls(walls[0], walls[1], up, 0.0)? {
        Ok(b) => b,
        Err(refusal) => return Err(FlareRefusal::Fill { why: refusal.why, fit: refusal.fit }),
    };
    let fill = match fill_channel(&bridged.left, &bridged.right, None, options)? {
        Ok(f) => f,
        Err(refusal) => return Err(FlareRefusal::Fill { why: refusal.why, fit: refusal.fit }),
    };
    let body = extrude_planar_regions(frame, std::slice::from_ref(&fill.region), 0.0, length)?;
    Ok(FlareBead { body, toes: bridged.toes })
}

/// The flare-bevel on each side of a round bar lying on a plate: `rod_at` a point on the rod's
/// side, `plate_at` one on the plate's face it lies on. Side 0 lies along `n × a` from the line of
/// contact (`n` the plate face's outward normal, `a` the rod's axis as the kernel gives it), side
/// 1 the other way. Each bead fills the channel between the plate and the rod up to the line
/// square to the plate where the rod is widest, flush with the rod's side (Q216 a), its face as
/// `options` asks, along the rod's whole length.
///
/// # Errors
/// [`FlareRefusal::NoFace`] for a point on no face; [`FlareRefusal::NotRound`],
/// [`FlareRefusal::NotFlat`] for faces of another shape; [`FlareRefusal::NotLyingOn`] for a rod
/// off the plate or tilted to it; [`FlareRefusal::PlateShort`] for a plate face that does not
/// reach a toe all along; [`flare_bead`]'s refusals; the kernel's errors otherwise.
pub fn rod_on_plate(rod: &Body, rod_at: [f64; 3], plate: &Body, plate_at: [f64; 3], options: &FillOptions) -> Result<[FlareBead; 2]> {
    let zone = profiles::zone_tolerance().map_err(|e| KernelError::Failed(format!("zone tolerance: {e}")))?;
    let rod_face = rod.face_within(Vec3::from(rod_at), zone)?.ok_or(FlareRefusal::NoFace("rod"))?;
    let plate_face = plate.face_within(Vec3::from(plate_at), zone)?.ok_or(FlareRefusal::NoFace("plate"))?;
    let cylinder = cylinder_between_rims(rod, rod_face).filter(|c| !c.internal).ok_or(FlareRefusal::NotRound)?;
    let Some(FaceSurface::Plane { normal, point }) = face_surface(plate, plate_face) else {
        return Err(FlareRefusal::NotFlat);
    };
    let (n, q) = (xyz(normal.vec()), xyz(point));
    let (o, a, r) = (xyz(cylinder.axis_point), xyz(cylinder.axis.vec()), cylinder.radius);
    // the axis at the rod's two ends, each its radius above the plate's face
    let ends = [cylinder.start, cylinder.end].map(|t| affine::parallelogram_point(o, a, o, t, 0.0));
    let off = ends.iter().map(|&p| (affine::distance_along(q, n, p) - r).abs()).fold(0.0, f64::max);
    if off > zone * ALLOWANCE {
        return Err(FlareRefusal::NotLyingOn { off });
    }
    let length = cylinder.end - cylinder.start;
    // the section at the rod's start: its origin on the line of contact, y the plate's normal,
    // x = y × a across the plate, its normal along the rod
    let origin = affine::parallelogram_point(ends[0], n, o, -r, 0.0);
    let [x, y] = affine::frame_axes(a, n)?;
    let frame = Plane { origin: Vec3::from(origin), x: Vec3::from(x), y: Vec3::from(y) };
    // in the section the plate's face is y = 0 and the rod the circle about (0, r)
    let round = Seg2::Arc { center: Vec2::new(0.0, r), radius: r, start: 0.0, sweep: TAU };
    let bead_on = |side: usize, s: f64| -> Result<FlareBead> {
        // the toe on the plate under the rod's widest point, read at the rod's ends and middle
        for t in [0.0, 0.5, 1.0] {
            let toe = affine::parallelogram_point(origin, x, a, s * r, t * length);
            if plate.face_within(Vec3::from(toe), zone)? != Some(plate_face) {
                return Err(FlareRefusal::PlateShort { side });
            }
        }
        // the plate's wall from the toe through the line of contact; looking out along `up` the
        // rod is on the left on side 0, the plate on side 1
        let plate_wall = Seg2::Line { a: Vec2::new(s * r, 0.0), b: Vec2::new(-s * r, 0.0) };
        let walls = if s > 0.0 { [&round, &plate_wall] } else { [&plate_wall, &round] };
        flare_bead(&frame, length, walls, Vec2::new(s, 0.0), options)
    };
    Ok([bead_on(0, 1.0)?, bead_on(1, -1.0)?])
}

fn xyz(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// A fill's refusal in weld words.
fn fill_text(why: &FillFailure, fit: Option<f64>) -> String {
    match fit {
        Some(fit) => format!("the flare groove cannot be filled as asked ({why:?}): {fit:.3} mm builds"),
        None => format!("the flare groove cannot be filled as asked ({why:?})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel::{Contour, box_solid, cylinder};

    const FLUSH: FillOptions = FillOptions { face: Contour::Flat, second_face: None, depth: None };

    /// A plate 100 × 60 × 10 and a rod of radius 5, 80 long along x, lying on its top along
    /// y = 30 (axis at z = 15), `lift` above it.
    fn rod_and_plate(lift: f64, plate_width: f64) -> (Body, Body) {
        let rod = cylinder(Vec3::new(10.0, 30.0, 15.0 + lift), Vec3::new(1.0, 0.0, 0.0), 5.0, 80.0).unwrap();
        let plate = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, plate_width, 10.0)).unwrap();
        (rod, plate)
    }

    const ON_ROD: [f64; 3] = [50.0, 30.0, 20.0];
    const ON_PLATE: [f64; 3] = [50.0, 10.0, 10.0];

    /// T350: a rod lying on a plate gets a flare-bevel each side of its line of contact, flush
    /// with its side: each the square r × r beside the line, less the rod's quarter disc
    /// (r² (1 − π/4)), along the rod's 80, from the plate's top (z = 10) up to the rod's widest
    /// point (z = 15), y 30 to 35 on one side and 25 to 30 on the other. Neither part changes.
    #[test]
    fn a_rod_lying_on_a_plate_gets_a_flush_flare_bevel_each_side() {
        let (rod, plate) = rod_and_plate(0.0, 60.0);
        let before = (rod.record().clone(), plate.record().clone());
        let beads = rod_on_plate(&rod, ON_ROD, &plate, ON_PLATE, &FLUSH).unwrap();
        let want = 25.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 80.0;
        let mut sides = Vec::new();
        for bead in &beads {
            let v = bead.body.volume_at(1e-9).unwrap();
            assert!((v - want).abs() <= 1e-6 * want, "{v} against {want}");
            let b = bead.body.exact_bounds().unwrap();
            assert!((b.min.x - 10.0).abs() < 1e-6 && (b.max.x - 90.0).abs() < 1e-6, "{b:?}");
            assert!((b.min.z - 10.0).abs() < 1e-6 && (b.max.z - 15.0).abs() < 1e-6, "{b:?}");
            assert!((b.max.y - b.min.y - 5.0).abs() < 1e-6, "{b:?}");
            sides.push((b.min.y + b.max.y) / 2.0);
        }
        sides.sort_by(f64::total_cmp);
        assert!((sides[0] - 27.5).abs() < 1e-6 && (sides[1] - 32.5).abs() < 1e-6, "{sides:?}");
        assert!(rod.record() == &before.0 && plate.record() == &before.1, "a part changed");
    }

    /// A rod lifted 1 mm off the plate, a plate too narrow for one toe (it ends at y = 33, the
    /// toe on that side is at y = 35), a box's face picked as the rod and the rod's side picked
    /// as the plate are refused, each by name.
    #[test]
    fn a_rod_off_the_plate_a_plate_too_narrow_and_faces_of_another_shape_are_refused() {
        let (lifted, plate) = rod_and_plate(1.0, 60.0);
        let got = rod_on_plate(&lifted, [50.0, 30.0, 21.0], &plate, ON_PLATE, &FLUSH).unwrap_err();
        assert!(matches!(got, FlareRefusal::NotLyingOn { off } if (off - 1.0).abs() < 1e-6), "{got:?}");
        let (rod, narrow) = rod_and_plate(0.0, 33.0);
        let got = rod_on_plate(&rod, ON_ROD, &narrow, ON_PLATE, &FLUSH).unwrap_err();
        assert!(matches!(got, FlareRefusal::PlateShort { .. }), "{got:?}");
        let (rod, plate) = rod_and_plate(0.0, 60.0);
        assert_eq!(rod_on_plate(&plate, ON_PLATE, &plate, ON_PLATE, &FLUSH).unwrap_err(), FlareRefusal::NotRound);
        assert_eq!(rod_on_plate(&rod, ON_ROD, &rod, ON_ROD, &FLUSH).unwrap_err(), FlareRefusal::NotFlat);
        assert_eq!(rod_on_plate(&rod, [50.0, 30.0, 40.0], &plate, ON_PLATE, &FLUSH).unwrap_err(), FlareRefusal::NoFace("rod"));
    }
}
