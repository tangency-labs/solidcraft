//! Not upstream: a skin's walls that lie on a known cylinder as that cylinder.
//!
//! `SmApiCreateSkinPrimitive` makes every side wall a B-spline surface. A caller that knows a
//! wall's sections all lie on one circular cylinder (a profile arc centred on a sweep's axis,
//! carried by turns about that axis and moves along it: a twisted straight sweep's rim) hands the
//! wall and its cylinder here. The skin interpolates exact sections, so between them it strays
//! from the cylinder by its interpolation error only. Where the wall and its edges are proved
//! within [`ROUND_SHARE`] of the B-rep's tolerance of the cylinder, and clear of the half-plane
//! its seam is placed in, by closed-form enclosures over their Bézier pieces ([`bound`]: the
//! distance from the axis as a polynomial in Bernstein form, rounding counted; nothing
//! sampled), the wall takes the cylinder and its UV trims are made again from its edges' 3D
//! curves (`ReplaceSurface` with `bCreateUVTrimCurves`), as [`crate::sweep::skin_flat_walls`]
//! does for flat walls. Everything a cylinder answers in closed form (point projection,
//! intersections, offsets, mass properties) then is. Points on the wall choose only where the
//! seam goes and which way the cylinder faces; the enclosures decide.
//!
//! A wall that turns a whole turn or more about the axis, has no clear side, is not proved
//! within the bound or clear of its seam, or whose replacement fails is left as it was (the
//! replacement is rolled back): a skin that builds never fails here.
//!
//! A loft's ruled wall between two arcs is decided from the arcs themselves, without a cylinder
//! given: [`ruled`].

use std::cmp::Ordering;
use std::f64::consts::{PI, TAU};

mod bound;
pub mod ruled;

use crate::blend::fillet_section::certificate::NurbsCurve;
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::station::Nurbs;
use crate::error::{EntityRef, Result};
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3};
use crate::nurbs::knots::Side;
use crate::surface::cone::Cone;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::topology::brep::p2::{replace_surface, ArenaNotifyState, OldSurface};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{Brep, FaceId};

/// The share of the B-rep's tolerance a wall (and each of its edges) may stray from its cylinder
/// and still be that cylinder: a tenth, so the edges, which lie on the B-spline, stay well within
/// their tolerance of the cylinder.
pub const ROUND_SHARE: f64 = 0.1;

/// Samples across each span of the wall's net, each way, to choose the seam and the side.
const PER_SPAN: usize = 4;

/// The most a wall may turn about its axis and still take one cylinder whose seam lies outside it.
const MOST_TURN: f64 = TAU - 0.2;

/// A cylinder by a point on its axis, the axis' unit direction and the radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundWall {
    /// A point on the axis.
    pub origin: Point3,
    /// The axis' unit direction.
    pub axis: Vec3,
    /// The radius, above 0.
    pub radius: f64,
}

impl RoundWall {
    /// `p`'s height along the axis, its angle about it from `x` (towards `axis × x`) and how far
    /// it lies off the cylinder.
    fn place(&self, p: Point3, x: Vec3) -> (f64, f64, f64) {
        let w = p - self.origin;
        let h = w.dot(self.axis);
        let r = w - self.axis * h;
        let y = self.axis.cross(x);
        (
            h,
            det::atan2(r.dot(y), r.dot(x)),
            (r.length() - self.radius).abs(),
        )
    }
}

/// A station map of a sweep: a point `p` goes to `columns[0] p.x + columns[1] p.y +
/// columns[2] p.z + translation`.
pub type StationMap = ([[f64; 3]; 3], [f64; 3]);

/// The cylinder every one of `stations` carries a profile arc onto (the arc about `centre` along
/// `axis`, of `radius`): each map rigid (its columns orthonormal to 1e-12), turning the arc's
/// axis onto itself and keeping its centre on the line through it along the axis (to 1e-10 of
/// the arc's size), as a twisted straight sweep's maps carry a rim arc centred on its axis. A
/// candidate only: the wall swept from the arc takes the cylinder once [`walls_as_cylinders`]
/// proves it lies on it. `None` for any other arc, or numbers that are not finite.
#[must_use]
pub fn arc_round_wall(
    centre: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    stations: &[StationMap],
) -> Option<RoundWall> {
    let v = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
    if !(centre.iter().chain(&axis).all(|x| x.is_finite()) && radius.is_finite() && radius > 0.0) {
        return None;
    }
    let (o, a) = (v(centre), v(axis));
    let length = a.length();
    if !(length > 1e-12 && length.is_finite()) {
        return None;
    }
    let n = a * (1.0 / length);
    let scale = 1.0 + o.length() + radius;
    let carried = |(columns, t): &StationMap| {
        let c = columns.map(v);
        let apply = |p: Vec3| c[0] * p.x + c[1] * p.y + c[2] * p.z;
        let rigid = c.iter().enumerate().all(|(i, ci)| {
            c.iter()
                .enumerate()
                .all(|(j, cj)| (ci.dot(*cj) - if i == j { 1.0 } else { 0.0 }).abs() <= 1e-12)
        });
        let m = apply(n);
        let moved = apply(o) + v(*t) - o;
        rigid
            && m.cross(n).length() <= 1e-12
            && (moved - n * moved.dot(n)).length() <= 1e-10 * scale
    };
    stations.iter().all(carried).then_some(RoundWall {
        origin: o,
        axis: n,
        radius,
    })
}

/// Each of `walls` of `b` that lies on its cylinder made that cylinder (see the module). Returns
/// the faces made cylinders.
///
/// # Errors
///
/// Those of [`Brep::with_rollback`]'s snapshot only.
pub fn walls_as_cylinders(
    k: &Kernel,
    b: &mut Brep,
    walls: &[(FaceId, RoundWall)],
) -> Result<Vec<FaceId>> {
    let most = b.tolerance() * ROUND_SHARE;
    let mut made = Vec::new();
    for &(f, wall) in walls {
        let Some(cylinder) = cylinder_of(k, b, f, &wall, most) else {
            continue;
        };
        let replaced = b.with_rollback(
            |b| {
                let mut state = ArenaNotifyState::new(b);
                let mut env = state.env(None);
                let face_ref = (env.key_of)(EntityRef::Face(f));
                replace_surface(
                    k,
                    b,
                    &mut env,
                    f,
                    cylinder,
                    face_ref,
                    OldSurface::Delete,
                    true,
                )
            },
            Result::is_ok,
        );
        if replaced.is_ok() {
            made.push(f);
        }
    }
    Ok(made)
}

/// The points sampled on face `f` across its B-spline wall, `PER_SPAN` each way per span of its
/// net, in rows, and its normal at the middle of its domain: for the choices of the seam and the
/// side. `None` for a face that is not a B-spline wall or whose evaluation fails.
fn samples(k: &Kernel, b: &Brep, f: FaceId) -> Option<(Vec<Vec<Point3>>, Vec3)> {
    let surface = b.face(f).ok()?.surface.as_ref()?;
    let SurfaceKind::BSpline(spline) = surface.kind() else {
        return None;
    };
    // (a span per control point each way: at least as many as the net has)
    let (nu, nv, _) = spline.control_points().ok()?;
    let domain = surface.natural_uv_domain_with_nurb(k).ok()?;
    let (cu, cv) = (nu.max(1) * PER_SPAN, nv.max(1) * PER_SPAN);
    let mut rows = Vec::new();
    for i in 0..=cu {
        let mut row = Vec::new();
        for j in 0..=cv {
            let uv = domain.evaluate(i as f64 / cu as f64, j as f64 / cv as f64);
            row.push(surface.evaluate_point(k, uv).ok()?);
        }
        rows.push(row);
    }
    let middle: Point2 = domain.evaluate(0.5, 0.5);
    let normal = surface
        .evaluate_normal(k, middle, Side::Left, Side::Left)
        .ok()?;
    Some((rows, normal))
}

/// The heights along `wall`'s axis that face `f` and its edges span, once they are proved
/// within `most` of `wall` and clear of the half-plane from its axis towards `x` (`y` the axis
/// across it), enclosed ([`bound`]). `None` when they are not, or the face is not a B-spline
/// wall or an edge has no B-spline form.
fn certified(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    wall: &RoundWall,
    most: f64,
    (x, y): (Vec3, Vec3),
) -> Option<(f64, f64)> {
    let surface = b.face(f).ok()?.surface.as_ref()?;
    let SurfaceKind::BSpline(spline) = surface.kind() else {
        return None;
    };
    let mut pieces = bound::surface_patches(&Nurbs::of(spline).ok()?)?;
    for e in face_edges(b, f).ok()? {
        let curve = b.edge(e).ok()?.curve.as_ref()?;
        let spline = curve.bspline_part(k).ok()??;
        pieces.extend(bound::curve_pieces(&NurbsCurve::of(&spline).ok()?)?);
    }
    let cylinder = bound::Cylinder {
        origin: wall.origin,
        axis: wall.axis,
        radius: wall.radius,
        slope: 0.0,
    };
    let mut budget = bound::PIECE_BUDGET;
    for piece in &pieces {
        if !bound::within(piece, &cylinder, most, &mut budget)
            || !bound::clear_of(piece, wall.origin, x, y, &mut budget)
        {
            return None;
        }
    }
    let h = pieces
        .iter()
        .map(|p| bound::heights(p, &cylinder))
        .reduce(Ivl::hull)?;
    h.is_finite().then_some((h.lo, h.hi))
}

/// The bounded cylinder face `f` lies on, proved within `most` of `wall` ([`certified`]): its
/// seam half a turn from the middle of the wall's turn (as its samples show it, and proved clear
/// of the wall), its height the wall's enclosed with a margin, its natural normal the way the
/// B-spline's points at the middle of its domain. `None` otherwise.
fn cylinder_of(k: &Kernel, b: &Brep, f: FaceId, wall: &RoundWall, most: f64) -> Option<Surface> {
    if !(wall.radius.is_finite() && wall.radius > 0.0 && most.is_finite() && most > 0.0) {
        return None;
    }
    let (rows, normal) = samples(k, b, f)?;
    let first = *rows.first()?.first()?;
    let w = first - wall.origin;
    let r0 = w - wall.axis * w.dot(wall.axis);
    if r0.length() <= most {
        return None;
    }
    let x0 = r0 * (1.0 / r0.length());
    // The wall's turn about the axis from its first sample, unwrapped from sample to sample along
    // the rows and down their first column: where the seam goes.
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut row_start = 0.0;
    let mut last_first: Option<f64> = None;
    for row in &rows {
        let mut prev: Option<f64> = None;
        for (j, &p) in row.iter().enumerate() {
            let (_, a, _) = wall.place(p, x0);
            let unwrapped = match (j, prev, last_first) {
                (0, _, None) => a,
                (0, _, Some(l)) => l + wrap(a - l),
                (_, Some(q), _) => q + wrap(a - q),
                _ => a,
            };
            if j == 0 {
                row_start = unwrapped;
            }
            prev = Some(unwrapped);
            (lo, hi) = (lo.min(unwrapped), hi.max(unwrapped));
        }
        last_first = Some(row_start);
    }
    let below = |a: f64, b: f64| a.partial_cmp(&b) == Some(Ordering::Less);
    if !below(hi - lo, MOST_TURN) {
        return None;
    }
    // Which side: the B-spline's normal along the radius out (the cylinder's natural normal) or in.
    let mid = rows.get(rows.len() / 2)?.get(rows.first()?.len() / 2)?;
    let mw = *mid - wall.origin;
    let out = mw - wall.axis * mw.dot(wall.axis);
    let side = normal.dot(out * (1.0 / out.length()));
    if side.abs() < 0.5 {
        return None;
    }
    // The seam half a turn from the middle of the wall's turn.
    let seam = 0.5 * (lo + hi) + PI;
    let y0 = wall.axis.cross(x0);
    let (sin, cos) = det::sin_cos(seam);
    let x = x0 * cos + y0 * sin;
    let y = wall.axis.cross(x);
    let (zlo, zhi) = certified(k, b, f, wall, most, (x, y))?;
    if !below(zlo, zhi) {
        return None;
    }
    let margin = 0.25 * (zhi - zlo) + 1e-3;
    let base = wall.origin + wall.axis * (zlo - margin);
    Some(Surface::from(Cone::new_cylinder_bounded(
        base,
        x,
        y,
        wall.radius,
        0.0,
        360.0,
        zhi - zlo + 2.0 * margin,
        false,
        side < 0.0,
        false,
    )))
}

/// `a` brought into (-π, π].
fn wrap(a: f64) -> f64 {
    let w = a.rem_euclid(TAU);
    if w > PI {
        w - TAU
    } else {
        w
    }
}

#[cfg(test)]
mod tests {
    use super::{walls_as_cylinders, wrap, RoundWall};
    use crate::curve::curve::Curve;
    use crate::kernel::Kernel;
    use crate::mass::integrator::properties::brep_volume_default;
    use crate::math::det;
    use crate::math::{Point3, Vec3};
    use crate::primitive::api_curves::{create_arc, create_line_segment};
    use crate::surface::surface::p2::SurfaceKind;
    use crate::sweep::api_surfaces::{create_skin_primitive_with_sources, SkinSources};
    use crate::topology::brep::validation::{check_brep, CheckLevel};

    #[test]
    fn wrap_brings_angles_into_a_half_turn_each_way() {
        for (a, want) in [
            (0.0, 0.0),
            (3.0, 3.0),
            (-3.0, -3.0),
            (4.0, 4.0 - std::f64::consts::TAU),
        ] {
            assert!((wrap(a) - want).abs() < 1e-12, "{a}");
        }
    }

    /// A D at height `z` turned `turn` degrees about Z: the arc of radius 8 about the axis from
    /// -60 to 240 degrees, then its chord back.
    fn d_section(z: f64, turn: f64) -> Vec<Curve> {
        let at = |a: f64| {
            let (sin, cos) = det::sin_cos((a + turn).to_radians());
            Point3::new(8.0 * cos, 8.0 * sin, z)
        };
        vec![
            Curve::from(
                create_arc(Point3::new(0.0, 0.0, z), 8.0, -60.0 + turn, 240.0 + turn).expect("arc"),
            ),
            Curve::from(create_line_segment(at(240.0), at(-60.0)).expect("chord")),
        ]
    }

    /// The D's skin up 20 turning 45 degrees, a station a degree, with its arc's wall handed to
    /// `walls_as_cylinders` on a cylinder of `radius` about Z: the faces made cylinders, the side
    /// walls on cylinders, its volume after the B-rep check passes.
    fn twisted_d(radius: f64) -> (usize, usize, f64) {
        let mut k = Kernel::default();
        let n: u32 = 46;
        let sections: Vec<Vec<Curve>> = (0..n)
            .map(|i| f64::from(i) / f64::from(n - 1))
            .map(|t| d_section(20.0 * t, 45.0 * t))
            .collect();
        let counts: Vec<usize> = sections.iter().map(Vec::len).collect();
        let refs: Vec<Option<&Curve>> = sections.iter().flatten().map(Some).collect();
        let (skin, sources) =
            create_skin_primitive_with_sources(&mut k, &counts, &refs, 3, true).expect("skin");
        let SkinSources::Traced(faces) = sources else {
            panic!("the skin's sources are traced")
        };
        let wall = RoundWall {
            origin: Point3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius,
        };
        // the arc is each section's first curve
        let walls: Vec<_> = faces
            .iter()
            .filter(|(_, c)| c.iter().all(|i| i % 2 == 0))
            .map(|(f, _)| (*f, wall))
            .collect();
        assert_eq!(walls.len(), 1, "one wall on the arc");
        let mut brep = skin.brep;
        let made = walls_as_cylinders(&k, &mut brep, &walls).expect("replace");
        let on_cylinders = skin
            .side_faces
            .iter()
            .filter(|&&f| {
                matches!(
                    brep.face(f)
                        .expect("face")
                        .surface
                        .as_ref()
                        .expect("surface")
                        .kind(),
                    SurfaceKind::Cone(_)
                )
            })
            .count();
        let check = check_brep(&mut k, &mut brep, CheckLevel::Level2).expect("check");
        let failures: Vec<_> = check.failures().collect();
        assert!(
            failures.is_empty(),
            "the skin fails the check: {failures:?}"
        );
        (
            made.len(),
            on_cylinders,
            brep_volume_default(&k, &mut brep, 1e-9).expect("volume"),
        )
    }

    /// The twisted D's arc wall lies within 1e-7 of its cylinder: it is made that cylinder, the
    /// check passes and the volume is the section's area times the height (a turn keeps the
    /// area). On a cylinder half a millimetre wider it stays the B-spline.
    #[test]
    fn a_twisted_arc_about_the_axis_has_a_cylinder_wall() {
        let (a0, a1) = ((-60f64).to_radians(), 240f64.to_radians());
        let area = 32.0 * (a1 - a0) + 32.0 * det::sin(std::f64::consts::TAU - (a1 - a0));
        let (made, on_cylinders, volume) = twisted_d(8.0);
        assert_eq!((made, on_cylinders), (1, 1));
        assert!(
            ((volume - 20.0 * area) / (20.0 * area)).abs() < 1e-7,
            "{volume} vs {}",
            20.0 * area
        );
        let (made, on_cylinders, _) = twisted_d(8.5);
        assert_eq!(
            (made, on_cylinders),
            (0, 0),
            "a cylinder the wall is off stays unused"
        );
    }
}
