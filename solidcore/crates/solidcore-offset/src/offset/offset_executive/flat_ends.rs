//! A flat triangle that runs smoothly on from a curved wall, taken into that wall
//! (tangency-labs/solidcraft#42395).
//!
//! Not upstream. An extrude with a taper can run a curved wall on along its end tangents to the
//! next wall: a triangle with its tip at the profile's corner, in the plane the curved wall ends
//! in. In a sharp inward shell whose wall is thicker than the triangle is wide, nothing of the
//! triangle's offset is left: the offsets of the walls on its two sides meet. The offset faces of
//! the triangle and of the curved wall run on into each other there, so the merge finds the
//! corners of the outlines that are left over a few tolerances apart, and can lose the cavity
//! with them.
//!
//! Both walls are one surface: the curved wall's net run on straight, which is C1 where the wall
//! ended. On the private copy the cavity is made from, the two become one face on it, so its
//! offset has no edge there. The body the cavity is taken from keeps both faces.
//!
//! Bounds: no recursion; each triangle is tried once with each wall beside it.

use crate::error::{EntityRef, Result};
use crate::kernel::Kernel;
use crate::math::{Point2, Vec3};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::knots::Side;
use crate::nurbs::math::CPoint;
use crate::offset::construction::sheets::is_exact_bilinear_triangle;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::{p1 as bp1, p2 as bp2, p3 as bp3, p4, p5};
use crate::topology::trimming_tools::check_face;
use crate::topology::{edge, face::p2 as fp2, face::p4 as fp4, Brep, EdgeId, FaceId};

const OP: &str = "offset::offset_executive::flat_ends";

/// How many times its needed length a wall is run on, so that the triangle's far corner lies
/// inside the surface.
const RUN_ON: f64 = 2.0;

/// Whether a shell of `b` with the faces `open` open has a flat triangle to join to the curved wall
/// it runs smoothly on from: only then does [`Kernel::with_flat_ends_joined`] make it otherwise.
///
/// # Errors
///
/// Those of the topology queries and of the copies; a cancellation.
pub fn has_flat_ends(k: &mut Kernel, b: &Brep, open: &[FaceId]) -> Result<bool> {
    let mut trial = b.clone_standing_for_self_keeping_definitions()?;
    join(k, &mut trial, open)
}

/// Makes each flat triangle of `source` and the curved wall it runs smoothly on from one face,
/// faces of `open` left alone. Whether any became one. `source` keeps the faces that do not.
///
/// # Errors
///
/// Those of the topology queries and of the copies; a cancellation.
pub(super) fn join(k: &mut Kernel, source: &mut Brep, open: &[FaceId]) -> Result<bool> {
    let mut triangles = Vec::new();
    for f in bp1::faces(source, None)? {
        if open.contains(&f) {
            continue;
        }
        if let Some(net) = own_net(source, f)? {
            if is_exact_bilinear_triangle(net)? {
                triangles.push(f);
            }
        }
    }
    let mut joined = false;
    for triangle in triangles {
        for e in fp4::edges(&*source, triangle, None, false, None)? {
            k.check_cancelled(OP)?;
            let faces = edge::faces(source, e, None)?;
            let wall = match *faces.as_slice() {
                [a, b] if a == triangle && b != triangle => b,
                [a, b] if b == triangle && a != triangle => a,
                _ => continue,
            };
            if open.contains(&wall) {
                continue;
            }
            let Some(surface) = run_on(k, source, wall, triangle, e)? else {
                continue;
            };
            let mut trial = source.clone_standing_for_self_keeping_definitions()?;
            let one = one_face(k, &mut trial, [wall, triangle], e, &surface);
            if crate::error::ignored(one)?.unwrap_or(false) {
                *source = trial;
                joined = true;
                break;
            }
        }
    }
    Ok(joined)
}

/// The net of `f`'s surface where the surface is a B-spline that stands for nothing else.
fn own_net(b: &Brep, f: FaceId) -> Result<Option<&crate::nurbs::srf_basic::Surface>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    if surface.net_is_fitted() || surface.procedural_definition().is_some() {
        return Ok(None);
    }
    Ok(match surface.kind() {
        SurfaceKind::BSpline(spline) => spline.gw_nurb(),
        _ => None,
    })
}

/// Gives both `faces` of `b`, a wall and its triangle, the surface `on` and takes the edge `e`
/// between them out. Whether they are one face then: the wall, run on, with the wall's
/// attributes alone, so its offset is the offset of the wall and of no other face. The caller
/// works on a copy.
fn one_face(
    k: &mut Kernel,
    b: &mut Brep,
    faces: [FaceId; 2],
    e: EdgeId,
    on: &Surface,
) -> Result<bool> {
    let (start, end) = edge::start_end_vertices(b, e)?;
    let [_, triangle] = faces;
    b.clear_attributes(EntityRef::Face(triangle))?;
    bp3::edit_brep(k, b, |k, b, scope| {
        for f in faces {
            let face_ref = (scope.env.key_of)(EntityRef::Face(f));
            bp2::replace_surface(
                k,
                b,
                scope.env,
                f,
                on.clone(),
                face_ref,
                bp2::OldSurface::Delete,
                true,
            )?;
        }
        let mut delete = p4::DeleteEnv::from_notify(scope.env);
        p4::delete_edge(k, b, &mut delete, e, faces.first().copied())
    })?;
    let left: Vec<FaceId> = faces
        .iter()
        .copied()
        .filter(|&f| b.face(f).is_ok())
        .collect();
    let &[one] = left.as_slice() else {
        return Ok(false);
    };
    fp2::set_uv_domain(b, one, &on.natural_uv_domain_with_nurb(k)?)?;
    // the rim that ran along both faces is one curve again
    let ends: Vec<_> = [start, end].into_iter().flatten().collect();
    p5::remove_topological_joins_between_curves(k, b, &ends)?;
    b.refresh_cached_topology();
    let tolerance = b.face(one)?.tolerance;
    check_face(k, b, one, tolerance, None, false)?;
    Ok(true)
}

/// The surface of `wall` run on straight past its end at the edge `e`, over all of `triangle`;
/// `None` where `wall` is not a ruled net that ends in that edge, or the triangle is not where
/// its end tangents lead.
fn run_on(
    k: &Kernel,
    b: &Brep,
    wall: FaceId,
    triangle: FaceId,
    e: EdgeId,
) -> Result<Option<Surface>> {
    let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    let mut others = Vec::new();
    for v in fp4::vertices(b, triangle, None, false, None)? {
        if v != s && v != t {
            others.push(b.vertex(v)?.point);
        }
    }
    let &[far] = others.as_slice() else {
        return Ok(None);
    };
    let ends = [b.vertex(s)?.point, b.vertex(t)?.point];
    let tol = b.tolerance();
    let Some(net) = own_net(b, wall)? else {
        return Ok(None);
    };
    // rows of the net along the wall's curves, one for each end of its rulings
    let (p, q) = net.degrees();
    let along_u = q == 1 && net.m() == 1 && p >= 2;
    let along_v = p == 1 && net.n() == 1 && q >= 2;
    if along_u == along_v {
        return Ok(None);
    }
    let cpts = net.cpts();
    let (degree, knots, cross) = if along_u {
        (p, net.u_knots(), net.v_knots())
    } else {
        (q, net.v_knots(), net.u_knots())
    };
    let row = |j: usize| -> Option<Vec<Vec3>> {
        let points: Vec<&CPoint> = if along_u {
            cpts.iter().map(|r| r.get(j)).collect::<Option<_>>()?
        } else {
            cpts.get(j)?.iter().collect()
        };
        points
            .into_iter()
            .map(|c| {
                (c.w == crate::nurbs::math::NOW || c.w == 1.0).then(|| Vec3::new(c.x, c.y, c.z))
            })
            .collect()
    };
    let (Some(one), Some(other)) = (row(0), row(1)) else {
        return Ok(None);
    };
    let mut made = None;
    for back in [false, true] {
        let (rows, along) = if back {
            let turned = |r: &[Vec3]| r.iter().rev().copied().collect::<Vec<_>>();
            let along: Vec<f64> = knots.iter().rev().map(|u| -u).collect();
            ([turned(&one), turned(&other)], along)
        } else {
            ([one.clone(), other.clone()], knots.to_vec())
        };
        let Some((rows, along)) = run_rows_on(&rows, &along, degree, ends, far, tol) else {
            continue;
        };
        made = Some(if back {
            let turned = rows.map(|r| r.into_iter().rev().collect::<Vec<_>>());
            (turned, along.iter().rev().map(|u| -u).collect())
        } else {
            (rows, along)
        });
        break;
    }
    let Some(([one, other], along)) = made else {
        return Ok(None);
    };
    let point = |v: &Vec3| CPoint::new(v.x, v.y, v.z, crate::nurbs::math::NOW);
    let last = one.len().saturating_sub(1);
    let ends_of = |knots: &[f64]| knots.len().saturating_sub(1);
    let spline = if along_u {
        let pw: Vec<Vec<CPoint>> = one
            .iter()
            .zip(&other)
            .map(|(a, b)| vec![point(a), point(b)])
            .collect();
        let (r, s) = (ends_of(&along), ends_of(cross));
        BSplineSurface::from_data(last, 1, degree, 1, r, s, &pw, &along, cross)?
    } else {
        let pw: Vec<Vec<CPoint>> = [&one, &other]
            .iter()
            .map(|r| r.iter().map(point).collect())
            .collect();
        let (r, s) = (ends_of(cross), ends_of(&along));
        BSplineSurface::from_data(1, last, 1, degree, r, s, &pw, cross, &along)?
    };
    let made = Surface::from(spline);
    // both faces lie the same way round on the one surface
    for f in [wall, triangle] {
        let face = b.face(f)?;
        let Some(own) = face.surface.as_ref() else {
            return Ok(None);
        };
        let domain = own.natural_uv_domain_with_nurb(k)?;
        let had = own.evaluate_normal(k, domain.mid(), Side::Right, Side::Right)?;
        let ends_at = made.natural_uv_domain_with_nurb(k)?;
        let at = if f == wall {
            domain.mid()
        } else {
            let (lo, hi) = (ends_at.min(), ends_at.max());
            let was = b.face(wall)?.surface.as_ref();
            let was = was.map(|s| s.natural_uv_domain_with_nurb(k)).transpose()?;
            let past = was.is_some_and(|w| hi.x > w.max().x || hi.y > w.max().y);
            // just inside the end the wall was run on to, halfway along the ruling
            let near = |lo: f64, hi: f64| {
                if past {
                    hi - (hi - lo) * 1.0e-6
                } else {
                    lo + (hi - lo) * 1.0e-6
                }
            };
            if along_u {
                Point2::new(near(lo.x, hi.x), 0.5 * (lo.y + hi.y))
            } else {
                Point2::new(0.5 * (lo.x + hi.x), near(lo.y, hi.y))
            }
        };
        let has = made.evaluate_normal(k, at, Side::Right, Side::Right)?;
        if had.dot(has) <= 0.0 {
            return Ok(None);
        }
    }
    Ok(Some(made))
}

/// The two `rows` of a net over the clamped `knots` of degree `degree`, run on straight past
/// their last points where those are the points `ends`, until the point `far` lies on one of them
/// with room; `None` where they end elsewhere or do not lead there. The knot where the rows ended
/// is one fewer times in the vector than the degree, as they go on in the same direction at the
/// same speed.
fn run_rows_on(
    rows: &[Vec<Vec3>; 2],
    knots: &[f64],
    degree: usize,
    ends: [Vec3; 2],
    far: Vec3,
    tol: f64,
) -> Option<([Vec<Vec3>; 2], Vec<f64>)> {
    let n = rows.first()?.len().checked_sub(1)?;
    let before = *knots.get(n)?;
    let end = *knots.last()?;
    let clamped = |mut run: std::slice::Iter<'_, f64>, at: f64| run.all(|&u| u == at);
    let first = *knots.first()?;
    if knots.len() != n + degree + 2
        || !clamped(knots.get(..=degree)?.iter(), first)
        || !clamped(knots.get(n + 1..)?.iter(), end)
        || before >= end
    {
        return None;
    }
    let [a, b] = rows.each_ref().map(|r| {
        let (last, prior) = (r.get(n)?, r.get(n.checked_sub(1)?)?);
        Some((*last, (*last - *prior) * (degree as f64 / (end - before))))
    });
    let (a, b) = (a?, b?);
    let met = |[s, t]: [Vec3; 2]| s.distance(a.0) <= tol && t.distance(b.0) <= tol;
    if !(met(ends) || met([ends[1], ends[0]])) || a.1.dot(b.1) <= 0.0 {
        return None;
    }
    // how far along one of the rows the far corner is
    let reach = [a, b].into_iter().find_map(|(from, speed)| {
        let to = far - from;
        let s = to.dot(speed) / speed.dot(speed);
        (s > 0.0 && (from + speed * s).distance(far) <= tol).then_some(s)
    })?;
    let normal = (a.0 - far).cross(b.0 - far).unitize().ok()?;
    let length = RUN_ON * reach;
    if [a, b]
        .iter()
        .any(|(_, v)| (normal.dot(*v) * length).abs() > tol)
    {
        return None;
    }
    let run = |r: &[Vec3], (from, speed): (Vec3, Vec3)| -> Vec<Vec3> {
        let steps = (1..=degree).map(|i| from + speed * (length * i as f64 / degree as f64));
        r.iter().take(n).copied().chain(steps).collect()
    };
    let [ra, rb] = rows;
    let along = knots
        .iter()
        .take(n + 1)
        .copied()
        .chain(std::iter::repeat_n(end, degree - 1))
        .chain(std::iter::repeat_n(end + length, degree + 1))
        .collect();
    Some(([run(ra, a), run(rb, b)], along))
}
