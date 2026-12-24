//! A flank's definition: the ball rolling between the cap and the wall, which its fitted net is
//! kept with and proved against, as every other round's is (`docs/definitions-and-certificates.md`).
//!
//! The kernel has this round's closed form and its certificate
//! ([`crate::blend::fillet_section::wall_plane`]): a plane, a wall that is its profile pushed
//! straight out of it, and the wall's own edge of the round as the leader. A flank's definition
//! is given so. Its wall is the profile carried on past the rim's ends, where the round runs on
//! to the planes the rim ends on: over the rim it is the wall itself.

use super::{own_knots, Frame2, Profile, V3};
use crate::blend::fillet_section::recertify::precision_floor;
use crate::math::{Point2, Point3};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_surface::p1::CanonicalSurfaceData;
use crate::nurbs::b_spline_surface::{BSplineSurface, BSplineSurfaceForm};
use crate::nurbs::planar_offset::{profile_on_knots, PlanarSpline};
use crate::surface::procedural_blend::{BlendDefinitionInput, ProceduralBlend};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::FaceId;
use crate::{Brep, Kernel, SolidError};

const OP: &str = "blend::exact_round::wall_tips::flank";

/// The degree the closed form reads a wall's profile in.
const WALL_DEGREE: usize = 3;

/// What a flank's definition is made of, beside the cap it lies on.
#[derive(Clone, Debug)]
pub struct Flank {
    /// The wall's profile carried on, at its top and at its foot, on `wall_knots`.
    wall: [Vec<V3>; 2],
    wall_knots: Vec<f64>,
    /// The round's edge on the wall, on `knots` (full), of `degree`.
    foot: Vec<V3>,
    knots: Vec<f64>,
    degree: usize,
    /// Where between its top and its foot the wall has that edge, of `[0, 1]`.
    down: f64,
    /// The cap's normal out of the material.
    out: V3,
    /// The ball's side of the wall, along its natural normal.
    side: f64,
    radius: f64,
    /// The offset fit's proved bound, and how far the wall is from its top pushed straight down.
    bound: f64,
}

impl Flank {
    /// The definition of the flank whose edge on the wall is `row` (in the cap's plane), its
    /// contact on the cap, and the wall itself, within `bound`; the wall runs between the `heights`, top first.
    pub(super) fn new(
        prof: &Profile,
        frame: &Frame2,
        row: &PlanarSpline,
        heights: [f64; 2],
        radius: f64,
        bound: f64,
    ) -> Option<Self> {
        let wall_knots = own_knots(&prof.pieces, WALL_DEGREE)?;
        let own = profile_on_knots(&prof.pieces, WALL_DEGREE, &wall_knots)?;
        let [top, foot] = heights;
        let at = |points: &[Point2], h: f64| points.iter().map(|&p| frame.at(p, h)).collect();
        Some(Self {
            wall: heights.map(|h| at(&own.points, h)),
            wall_knots,
            foot: at(&row.points, -radius),
            knots: row.knots.clone(),
            degree: row.degree,
            down: (top + radius) / (top - foot),
            out: frame.n,
            side: prof.side,
            radius,
            bound,
        })
    }
}

/// Knots as each once and how often.
fn counted(full: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let (mut knots, mut times): (Vec<f64>, Vec<usize>) = (Vec::new(), Vec::new());
    for &k in full {
        match (knots.last(), times.last_mut()) {
            (Some(&last), Some(n)) if last == k => *n += 1,
            _ => {
                knots.push(k);
                times.push(1);
            }
        }
    }
    (knots, times)
}

/// Gives the face `face` of `b`, a flank lying on the cap `cap`, its definition, its net proved
/// against it.
///
/// # Errors
/// A net that is not proved; those of the kernel's evaluations; a stop.
pub fn keep_flank(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    cap: FaceId,
    flank: &Flank,
) -> crate::Result<()> {
    let refused = |why: &'static str| SolidError::invalid_input(OP, why);
    let p3 = |p: V3| Point3::new(p[0], p[1], p[2]);
    let cap = b
        .face(cap)?
        .surface
        .as_ref()
        .ok_or_else(|| refused("a cap without its surface"))?
        .copy(k)?;
    let SurfaceKind::Plane(plane) = cap.kind() else {
        return Err(refused("the cap is a plane"));
    };
    // the cap's own parameters: affine
    let o = plane.evaluate_point_fast(Point2::new(0.0, 0.0));
    let u = plane.evaluate_point_fast(Point2::new(1.0, 0.0)) - o;
    let v = plane.evaluate_point_fast(Point2::new(0.0, 1.0)) - o;
    let (uu, uv, vv) = (u.dot(u), u.dot(v), v.dot(v));
    let det = uu * vv - uv * uv;
    let out = p3(flank.out) - Point3::new(0.0, 0.0, 0.0);
    // the ball is under the cap
    let side = if u.cross(v).dot(out) > 0.0 { -1.0 } else { 1.0 };

    let (wall_knots, wall_times) = counted(&flank.wall_knots);
    let [top, foot] = &flank.wall;
    let rows: Vec<Point3> = top
        .iter()
        .zip(foot)
        .flat_map(|(&a, &b)| [p3(a), p3(b)])
        .collect();
    let wall = Surface::from(BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: WALL_DEGREE,
        v_degree: 1,
        control_points: &rows,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &wall_times,
        v_multiplicities: &[2, 2],
        u_knots: &wall_knots,
        v_knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: None,
        uv_domain: None,
    })?);

    let (knots, times) = counted(&flank.knots);
    let curve = |dim: u64, points: &[Point3]| {
        BSplineCurve::create_canonical(&CanonicalData {
            dim,
            degree: flank.degree,
            control_points: points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &times,
            knots: &knots,
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
    };
    let feet: Vec<Point3> = flank.foot.iter().map(|&p| p3(p)).collect();
    let leader = curve(3, &feet)?;
    // the wall's foot runs along the profile's own parameter
    #[allow(clippy::cast_precision_loss)]
    let degree = flank.degree as f64;
    let on_wall: Vec<Point3> = (0..feet.len())
        .map(|i| {
            let sum: f64 = flank.knots.iter().skip(i + 1).take(flank.degree).sum();
            Point3::new(sum / degree, flank.down, 0.0)
        })
        .collect();
    let surface = b
        .face(face)?
        .surface
        .as_ref()
        .ok_or_else(|| refused("a flank without its net"))?;
    let SurfaceKind::BSpline(net) = surface.kind() else {
        return Err(refused("a flank is a net"));
    };
    // the net's first row, on the cap
    let on_cap: Vec<Point3> = net
        .canonical()?
        .control_points
        .iter()
        .take(feet.len())
        .map(|&p| {
            let d = p - o;
            let (du, dv) = (d.dot(u), d.dot(v));
            Point3::new((du * vv - dv * uv) / det, (dv * uu - du * uv) / det, 0.0)
        })
        .collect();
    let supports = [&cap, &wall];
    let bound = flank.bound + 3.0 * precision_floor(k, supports, 1, net)?;
    let mut blend = ProceduralBlend::create(
        k,
        net,
        &BlendDefinitionInput {
            supports,
            sides: [side, flank.side],
            offsets: [flank.radius; 2],
            law: None,
            order: 1,
            thumbweight: 0.0,
            leader: &leader,
            seeds: [&curve(2, &on_cap)?, &curve(2, &on_wall)?],
            bound,
            chamfer: None,
        },
        |order, _| order == 1,
    )?;
    // the net runs across the section first, the definition along the leader
    blend.toggle_swap_uv_bit();
    blend.recertify(k)?;
    let held = b
        .face_mut(face)?
        .surface
        .as_mut()
        .ok_or_else(|| refused("a flank without its net"))?;
    let owner = held.set_owner(None);
    let mut kept = Surface::from(blend);
    kept.set_owner(owner);
    *held = kept;
    b.sync_face_surface_tolerance(face)
}
