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
//! One cylinder face needs a seam clear of the wall, so a wall that turns a whole turn or more
//! about the axis cannot be one: it is cut along its iso lines into pieces of at most
//! [`PIECE_TURN`], each proved and made the cylinder on its own, all of them or none.
//!
//! A wall that has no clear side, is not proved within the bound or clear of its seam, or whose
//! cutting or replacement fails is left as it was (rolled back): a skin that builds never fails
//! here.

use std::cmp::Ordering;
use std::f64::consts::{PI, TAU};

mod bound;

use crate::blend::fillet_section::certificate::NurbsCurve;
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::station::Nurbs;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::object::ObjectRef;
use crate::geom::tol::ZONE_TOL_3D;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::knots::Side;
use crate::surface::cone::Cone;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::topology::brep::p10::merge_curves_on_surface;
use crate::topology::brep::p2::{replace_surface, ArenaNotifyState, OldSurface};
use crate::topology::face::p1::calculate_uv_domain_from_uv_trim_curves;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{Brep, EdgeId, FaceId};

/// The share of the B-rep's tolerance a wall (and each of its edges) may stray from its cylinder
/// and still be that cylinder: a tenth, so the edges, which lie on the B-spline, stay well within
/// their tolerance of the cylinder.
pub const ROUND_SHARE: f64 = 0.1;

const OP: &str = "sweep::skin_round_walls::walls_as_cylinders";

/// Samples across each span of the wall's net, each way, to choose the seam and the side.
const PER_SPAN: usize = 4;

/// The most a wall may turn about its axis and still take one cylinder whose seam lies outside it.
const MOST_TURN: f64 = TAU - 0.2;

/// The most a piece of a wall cut because it turns past [`MOST_TURN`] turns, both ways together:
/// three quarters of a turn, so its seam lies an eighth of a turn or more from it.
const PIECE_TURN: f64 = 1.5 * PI;

/// The most pieces a wall is cut into each way; one that needs more stays as it was.
const MOST_PIECES: usize = 256;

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

/// Each of `walls` of `b` that lies on its cylinder made that cylinder, in pieces where it turns
/// too far about it for one face (see the module). Returns the faces made cylinders.
///
/// # Errors
///
/// Those of [`Brep::with_rollback`]'s snapshot only.
pub fn walls_as_cylinders(
    k: &mut Kernel,
    b: &mut Brep,
    walls: &[(FaceId, RoundWall)],
) -> Result<Vec<FaceId>> {
    let most = b.tolerance() * ROUND_SHARE;
    let mut made = Vec::new();
    for &(f, wall) in walls {
        let cuts = match turn_of(k, b, f, &wall, most) {
            Some(turn) if turn.fits_one_face() => None,
            Some(turn) => match turn.cuts() {
                Some(cuts) => Some(cuts),
                None => continue,
            },
            None => continue,
        };
        let faces = b.with_rollback(
            |b| {
                let pieces = match &cuts {
                    None => vec![f],
                    Some(cuts) => cut_wall(k, b, f, cuts)?,
                };
                for &piece in &pieces {
                    let cylinder = cylinder_of(k, b, piece, &wall, most)
                        .ok_or(SolidError::invalid_input(OP, "a piece off its cylinder"))?;
                    replace_wall(k, b, piece, cylinder)?;
                }
                Ok(pieces)
            },
            Result::is_ok,
        );
        if let Ok(faces) = faces {
            made.extend(faces);
        }
    }
    Ok(made)
}

/// Face `f` of `b` given the surface `cylinder`, its old surface deleted and its UV trims made
/// from its edges.
fn replace_wall(k: &Kernel, b: &mut Brep, f: FaceId, cylinder: Surface) -> Result<()> {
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
    .map(|_| ())
}

/// Face `f` cut along the iso lines of its surface at `cuts` (its u and its v parameters), each
/// piece's surface trimmed to its own cell between them.
fn cut_wall(k: &mut Kernel, b: &mut Brep, f: FaceId, cuts: &[Vec<f64>; 2]) -> Result<Vec<FaceId>> {
    let no_surface = || SolidError::invalid_input(OP, "a wall without a surface");
    let [us, vs] = cuts;
    let surface = b.face(f)?.surface.as_ref().ok_or_else(no_surface)?;
    let mut lines = Vec::new();
    for (way, at) in us
        .iter()
        .map(|&u| (SurfParamType::U, u))
        .chain(vs.iter().map(|&v| (SurfParamType::V, v)))
    {
        lines.push(
            surface
                .create_iso_parametric_curve(k, way, at, 0.0, None, false)?
                .curve,
        );
    }
    let mut state = ArenaNotifyState::new(b);
    let mut env = state.env(None);
    let key_of = env.key_of;
    let curve_ref = |e: EdgeId, kind: i64| ObjectRef {
        key: key_of(EntityRef::Edge(e)).key,
        type_code: kind,
    };
    let (mut pieces, _) = merge_curves_on_surface(
        k,
        b,
        &mut env,
        &curve_ref,
        f,
        ZONE_TOL_3D,
        &lines,
        None,
        true,
    )?;
    if !pieces.contains(&f) {
        pieces.push(f);
    }
    if pieces.len() != (us.len() + 1) * (vs.len() + 1) {
        return Err(SolidError::invalid_input(
            OP,
            "a wall not cut into its pieces",
        ));
    }
    for &piece in &pieces {
        let middle = calculate_uv_domain_from_uv_trim_curves(k, b, piece, true, false, false)?
            .domain
            .mid();
        let surface = b.face_mut(piece)?.surface.as_mut().ok_or_else(no_surface)?;
        let whole = surface.natural_uv_domain_with_nurb(k)?;
        let (u0, u1) = cell(us, middle.x, whole.min().x, whole.max().x);
        let (v0, v1) = cell(vs, middle.y, whole.min().y, whole.max().y);
        surface.trim_with_domain(k, &mut Extent2d::from_bounds(u0, v0, u1, v1))?;
    }
    Ok(pieces)
}

/// The part of `lo..hi` between the neighbouring `cuts` that `at` lies in.
fn cell(cuts: &[f64], at: f64, lo: f64, hi: f64) -> (f64, f64) {
    cuts.iter().fold((lo, hi), |(lo, hi), &c| {
        if c < at {
            (lo.max(c), hi)
        } else {
            (lo, hi.min(c))
        }
    })
}

/// A wall's turn about its axis, as its samples show it.
struct Turn {
    /// The direction from the axis to the wall's first sample, that angles are from.
    x0: Vec3,
    /// The least and the most angle on the wall, unwrapped.
    lo: f64,
    hi: f64,
    /// The turn so far (angles gone through either way) at each sample along the first column
    /// (u) and the first row (v), evenly spaced in the surface's domain.
    along: [Vec<f64>; 2],
    domain: Extent2d,
    /// The radius out at the wall's middle sample.
    out: Vec3,
    /// The wall's normal at the middle of its domain.
    normal: Vec3,
}

impl Turn {
    /// Whether one cylinder face can carry the wall, its seam outside it.
    fn fits_one_face(&self) -> bool {
        self.hi - self.lo < MOST_TURN
    }

    /// The u and the v parameters that cut the wall into the fewest pieces of at most
    /// [`PIECE_TURN`], each way in equal turns. `None` for a wall that needs more than [`MOST_PIECES`] either way.
    fn cuts(&self) -> Option<[Vec<f64>; 2]> {
        let total = |way: &[f64]| way.last().copied().unwrap_or(0.0);
        let [u, v] = &self.along;
        let (nu, nv) = (1..=MOST_PIECES)
            .filter_map(|nu| {
                let left = PIECE_TURN - total(u) / nu as f64;
                let nv = (total(v) / left).ceil().max(1.0);
                (left > 0.0 && nv <= MOST_PIECES as f64).then_some((nu, nv as usize))
            })
            .min_by_key(|(nu, nv)| nu * nv)?;
        // the parameter's share of the domain where the turn first reaches each equal part
        let shares = |way: &[f64], n: usize| -> Vec<f64> {
            let last = way.len().saturating_sub(1).max(1) as f64;
            (1..n)
                .filter_map(|i| {
                    let want = total(way) * i as f64 / n as f64;
                    way.iter().position(|&t| t >= want)
                })
                .map(|at| at as f64 / last)
                .collect()
        };
        let at = |s: f64| self.domain.evaluate(s, s);
        Some([
            shares(u, nu).into_iter().map(|s| at(s).x).collect(),
            shares(v, nv).into_iter().map(|s| at(s).y).collect(),
        ])
    }
}

/// The points sampled on face `f` across its B-spline wall, `PER_SPAN` each way per span of its
/// net, in rows, its normal at the middle of its domain, and that domain: for the choices of the
/// cuts, the seam and the side. `None` for a face that is not a B-spline wall or whose evaluation fails.
fn samples(k: &Kernel, b: &Brep, f: FaceId) -> Option<(Vec<Vec<Point3>>, Vec3, Extent2d)> {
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
    Some((rows, normal, domain))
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

/// How face `f` turns about `wall`'s axis, by its samples ([`samples`]). `None` for a face that is
/// not a B-spline wall, or that starts on the axis.
fn turn_of(k: &Kernel, b: &Brep, f: FaceId, wall: &RoundWall, most: f64) -> Option<Turn> {
    if !(wall.radius.is_finite() && wall.radius > 0.0 && most.is_finite() && most > 0.0) {
        return None;
    }
    let (rows, normal, domain) = samples(k, b, f)?;
    let first = *rows.first()?.first()?;
    let w = first - wall.origin;
    let r0 = w - wall.axis * w.dot(wall.axis);
    if r0.length() <= most {
        return None;
    }
    let x0 = r0 * (1.0 / r0.length());
    // The wall's turn about the axis from its first sample, unwrapped from sample to sample along
    // the rows and down their first column.
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut firsts, mut first_row) = (Vec::new(), Vec::new());
    for row in &rows {
        let mut prev: Option<f64> = firsts.last().copied();
        for (j, &p) in row.iter().enumerate() {
            let (_, a, _) = wall.place(p, x0);
            let unwrapped = prev.map_or(a, |q| q + wrap(a - q));
            if j == 0 {
                firsts.push(unwrapped);
            }
            if firsts.len() == 1 {
                first_row.push(unwrapped);
            }
            prev = Some(unwrapped);
            (lo, hi) = (lo.min(unwrapped), hi.max(unwrapped));
        }
    }
    let so_far = |angles: &[f64]| -> Vec<f64> {
        let mut turn = 0.0;
        let mut before = angles.first().copied().unwrap_or(0.0);
        angles
            .iter()
            .map(|&a| {
                turn += (a - before).abs();
                before = a;
                turn
            })
            .collect()
    };
    let mid = rows.get(rows.len() / 2)?.get(rows.first()?.len() / 2)?;
    let mw = *mid - wall.origin;
    (lo.is_finite() && hi.is_finite()).then(|| Turn {
        x0,
        lo,
        hi,
        along: [so_far(&firsts), so_far(&first_row)],
        domain,
        out: mw - wall.axis * mw.dot(wall.axis),
        normal,
    })
}

/// The bounded cylinder face `f` lies on, proved within `most` of `wall` ([`certified`]): its
/// seam half a turn from the middle of the wall's turn (as its samples show it, and proved clear
/// of the wall), its height the wall's enclosed with a margin, its natural normal the way the
/// B-spline's points at the middle of its domain. `None` otherwise.
fn cylinder_of(k: &Kernel, b: &Brep, f: FaceId, wall: &RoundWall, most: f64) -> Option<Surface> {
    let turn = turn_of(k, b, f, wall, most)?;
    if !turn.fits_one_face() {
        return None;
    }
    let (x0, lo, hi) = (turn.x0, turn.lo, turn.hi);
    let below = |a: f64, b: f64| a.partial_cmp(&b) == Some(Ordering::Less);
    // Which side: the B-spline's normal along the radius out (the cylinder's natural normal) or in.
    let side = turn.normal.dot(turn.out * (1.0 / turn.out.length()));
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
        // (an arc's angles lie within a turn of 0)
        let start = (turn - 60.0).rem_euclid(360.0) - 360.0;
        vec![
            Curve::from(
                create_arc(Point3::new(0.0, 0.0, z), 8.0, start, start + 300.0).expect("arc"),
            ),
            Curve::from(create_line_segment(at(240.0), at(-60.0)).expect("chord")),
        ]
    }

    /// The D's skin up 20 turning `turn` degrees, a station a degree, with its arc's wall handed to
    /// `walls_as_cylinders` on a cylinder of `radius` about Z: the faces made cylinders, the
    /// faces on cylinders, its volume after the B-rep check passes.
    fn twisted_d(radius: f64, turn: u32) -> (usize, usize, f64) {
        let mut k = Kernel::default();
        let n: u32 = turn + 1;
        let sections: Vec<Vec<Curve>> = (0..n)
            .map(|i| f64::from(i) / f64::from(n - 1))
            .map(|t| d_section(20.0 * t, f64::from(turn) * t))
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
        let made = walls_as_cylinders(&mut k, &mut brep, &walls).expect("replace");
        let on_cylinders = brep
            .faces()
            .iter()
            .filter(|(_, face)| {
                matches!(
                    face.surface.as_ref().expect("surface").kind(),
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
        let (made, on_cylinders, volume) = twisted_d(8.0, 45);
        assert_eq!((made, on_cylinders), (1, 1));
        assert!(
            ((volume - 20.0 * area) / (20.0 * area)).abs() < 1e-7,
            "{volume} vs {}",
            20.0 * area
        );
        let (made, on_cylinders, _) = twisted_d(8.5, 45);
        assert_eq!(
            (made, on_cylinders),
            (0, 0),
            "a cylinder the wall is off stays unused"
        );
    }

    /// The D's arc spans 300 degrees, so turned 60 degrees or more its wall goes a whole turn
    /// about the axis and no one cylinder face has room for its seam: it is cut into pieces, each
    /// the cylinder, the caps still 20 apart and the volume still the section's area times 20.
    /// Off the cylinder no piece is made and nothing stays cut.
    #[test]
    fn a_wall_that_turns_past_a_whole_turn_is_cut_into_cylinder_faces() {
        let (a0, a1) = ((-60f64).to_radians(), 240f64.to_radians());
        let area = 32.0 * (a1 - a0) + 32.0 * det::sin(std::f64::consts::TAU - (a1 - a0));
        for (turn, pieces) in [(90, 2), (330, 6), (400, 8)] {
            let (made, on_cylinders, volume) = twisted_d(8.0, turn);
            assert_eq!((made, on_cylinders), (pieces, pieces), "{turn} degrees");
            assert!(
                ((volume - 20.0 * area) / (20.0 * area)).abs() < 1e-7,
                "{turn} degrees: {volume} vs {}",
                20.0 * area
            );
        }
        let (made, on_cylinders, _) = twisted_d(8.5, 400);
        assert_eq!((made, on_cylinders), (0, 0), "a cylinder the wall is off");
    }
}
