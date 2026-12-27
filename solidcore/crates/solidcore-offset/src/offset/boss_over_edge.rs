//! Not upstream (solidcraft#42125): an inward shell of a solid with a round boss that stands
//! over an edge, as one on a block's top that hangs over the edge of a pocket.
//!
//! The boss is a cylinder between two caps, and only two planes `A` and `B` (the block's top
//! and the pocket's wall) cut it. Its hollow is the same cylinder a wall smaller, between the
//! two caps moved in. Where that hollow comes no farther in behind `A` or behind `B` than the
//! wall, it meets neither plane's offset: it is a void of its own. The faces of the boss then
//! have offsets that close among themselves (the lower cap's offset is a whole disc, though
//! the cap itself is cut off at `B`), but the offset keeps each face's own loops, so their
//! pieces stay open. The merge drops them, and the shell is refused as not hollow there.
//!
//! [`shell_hollowing_bosses`] takes each such boss off, `A` and `B` run on to their common
//! edge, shells what is left, joins the bosses back on, solid, and cuts their hollows out. A
//! boss no wider or no higher than two walls has no hollow of its own and stays solid.
//!
//! **Why the hollow is right.** The body's offset is mitred, as this kernel's is. Along each
//! edge the boss shares with `A` or `B` the material goes on past both faces, so the hollow
//! there is what lies behind either face's offset: the boss's own hollow and that of the body
//! without the boss, together. No other face comes into the boss's cylinder ([`outside`]), so
//! the whole cylinder is material, and its hollow is the wall or more from every face.
//!
//! **Where it declines** (`None`: the refusal stands). A cap or the side meets anything but
//! `A`, `B` and each other; the boss has a part in the opening; its hollow reaches one of the
//! two offsets (the hollows join, or touch); another face is not shown to stay out of its
//! cylinder; or a step does not build.
//!
//! Deviations: none (no upstream counterpart). No recursion; the searches are bounded by the
//! body's faces.

use std::collections::BTreeSet;

use super::offset_executive::clip::{face_hull, projection};
use super::offset_executive::consumed::{plane, Plane};
use super::offset_executive::p2::{shell_brep_simple, ShellOptions};
use super::thin_features::{boss_cylinder, clear_of, feature_from, remove_cap_rims, MAX_FEATURES};
use crate::blend::feature_executive::{defeature_and_rebuild, RebuildBrepType};
use crate::boolean::api_brep::{boolean_difference, boolean_union};
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO_DEG};
use crate::primitive::api_primitives::create_cylinder_on;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::face::p2 as face2;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, Brep, EdgeId, FaceId};

/// How many of the body's tolerances the boss's hollow has to stay clear of the two offsets
/// beside it, and has to be wide and high to be cut out at all.
const CLEAR: f64 = 10.0;

/// A boss that stands over an edge (module docs).
struct Boss {
    /// Its side and its two caps.
    faces: Vec<FaceId>,
    /// The two planes it stands on, facing out of the body.
    on: [Plane; 2],
    /// The middle of its lower cap's circle.
    base: Point3,
    /// From the lower cap to the upper, a unit vector.
    axis: Vec3,
    radius: f64,
    height: f64,
}

/// The hollow of a [`Boss`]: `None` where the walls fill it.
type Hollow = Option<(Point3, f64, f64)>;

impl Boss {
    /// How far in behind plane `p` the cylinder about the axis reaches that starts at `base`,
    /// `radius` wide and `height` high.
    fn depth(&self, p: Plane, base: Point3, radius: f64, height: f64) -> f64 {
        let along = self.axis.dot(p.normal);
        let across = (p.normal - self.axis * along).length();
        let at_base = -p.normal.dot(base - p.origin);
        at_base.max(at_base - along * height) + across * radius
    }

    /// Its hollow for `wall`; the outer `None` where that reaches the offset of one of the
    /// planes the boss stands on. Two caps nearer than two walls change places: no hollow is
    /// left between them, but the body's own rises to the upper one where the side's offset
    /// reaches it, so what lies between them has to stay clear all the same.
    fn hollow(&self, wall: f64, tolerance: f64) -> Option<Hollow> {
        let clear = CLEAR * tolerance;
        let (radius, height) = (self.radius - wall, self.height - 2.0 * wall);
        if radius <= clear {
            return Some(None);
        }
        let base = self.base + self.axis * wall;
        let apart = self
            .on
            .iter()
            .all(|&p| self.depth(p, base, radius, height) < wall - clear);
        apart.then_some((height > clear).then_some((base, radius, height)))
    }
}

/// The two planes the edges between `faces` and the rest of `b` lie on, where those edges
/// close up among themselves; `None` for any other rim.
fn rim_planes(b: &Brep, faces: &[FaceId]) -> Result<Option<[FaceId; 2]>> {
    let mut on = BTreeSet::new();
    let mut ends = Vec::new();
    let mut seen: BTreeSet<EdgeId> = BTreeSet::new();
    for &f in faces {
        for e in face_edges(b, f)? {
            let beside = edge::faces(b, e, None)?;
            let mut other = beside.iter().filter(|g| !faces.contains(g));
            let Some(&g) = other.next() else {
                continue;
            };
            if beside.len() != 2 || other.next().is_some() {
                return Ok(None);
            }
            if seen.insert(e) {
                let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
                    return Ok(None);
                };
                ends.extend([s, t]);
                on.insert(g);
            }
        }
    }
    ends.sort_unstable();
    let closed = ends.chunk_by(|a, z| a == z).all(|run| run.len() == 2);
    Ok(match (on.first(), on.last()) {
        (Some(&one), Some(&two)) if on.len() == 2 && closed => Some([one, two]),
        _ => None,
    })
}

/// The boss whose side is face `f` of `b`, if it is one that stands over an edge. `probe` is a
/// measurement copy of `b`.
fn boss(k: &Kernel, b: &Brep, probe: &mut Brep, f: FaceId) -> Result<Option<Boss>> {
    let Some((origin, axis, radius)) = boss_cylinder(k, b, f)? else {
        return Ok(None);
    };
    let Some(reached) = feature_from(k, probe, f)? else {
        return Ok(None);
    };
    let faces = reached.faces;
    if reached.tangent_rim || faces.len() != 3 {
        return Ok(None);
    }
    // the caps, square to the axis, and how far along it each lies
    let (mut lower, mut upper) = (None, None);
    for &g in faces.iter().filter(|&&g| g != f) {
        let Some(p) = plane(b, g)? else {
            return Ok(None);
        };
        if !p.normal.is_parallel_to(axis, EFF_ZERO_DEG)
            || face2::loops(b, g, false, None)?.len() != 1
        {
            return Ok(None);
        }
        let at = axis.dot(p.origin - origin);
        if p.normal.dot(axis) > 0.0 {
            upper = Some(at);
        } else {
            lower = Some(at);
        }
    }
    let (Some(lower), Some(upper)) = (lower, upper) else {
        return Ok(None);
    };
    let Some([one, two]) = rim_planes(b, &faces)? else {
        return Ok(None);
    };
    let (Some(p), Some(q)) = (plane(b, one)?, plane(b, two)?) else {
        return Ok(None);
    };
    let boss = Boss {
        faces,
        on: [p, q],
        base: origin + axis * lower,
        axis,
        radius,
        height: upper - lower,
    };
    if boss.height.partial_cmp(&b.tolerance()) != Some(core::cmp::Ordering::Greater) {
        return Ok(None);
    }
    for g in b.faces().ids() {
        k.check_cancelled("offset::boss_over_edge")?;
        if !boss.faces.contains(&g) && g != one && g != two && !outside(k, b, g, &boss)? {
            return Ok(None);
        }
    }
    Ok(Some(boss))
}

/// Whether face `g` of `b` is shown to stay out of the boss's cylinder: a plane parts the two,
/// one along a cap, along a plane the boss stands on, along `g`'s own plane, or square to the
/// way from the axis to the middle of `g`'s hull ([`face_hull`]).
fn outside(k: &Kernel, b: &Brep, g: FaceId, boss: &Boss) -> Result<bool> {
    let mut hull = Vec::new();
    let bounded = face_hull(k, b, g, &mut |q| {
        hull.push(q);
        q.x.is_finite() && q.y.is_finite() && q.z.is_finite()
    })?;
    let Some(&first) = hull.first() else {
        return Ok(false);
    };
    if !bounded {
        return Ok(false);
    }
    let mut middle = Vec3::ZERO;
    for &q in &hull {
        middle = middle + (q - first);
    }
    let middle = first + middle * (1.0 / hull.len() as f64) - boss.base;
    let mut ways = vec![
        boss.axis,
        middle - boss.axis * boss.axis.dot(middle),
        boss.on[0].normal,
        boss.on[1].normal,
    ];
    ways.extend(plane(b, g)?.map(|p| p.normal));
    for way in ways {
        let Some((_, way)) = way.length_and_unit() else {
            continue;
        };
        for way in [way, way * -1.0] {
            // how far the boss reaches this way from the middle of its lower cap
            let along = boss.axis.dot(way);
            let across = (way - boss.axis * along).length();
            let reach = (along * boss.height).max(0.0) + across * boss.radius;
            let nearest = hull
                .iter()
                .map(|&q| projection(q, boss.base, way).0)
                .fold(f64::INFINITY, f64::min);
            if nearest >= reach - b.tolerance() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// `b` without the boss, the two planes it stands on run on to their common edge, and the boss
/// closed by the same planes; `None` where the two do not come apart as solids.
fn take_off(k: &mut Kernel, b: &Brep, boss: &Boss) -> Result<Option<(Brep, Brep)>> {
    let mut base = b.clone_standing_for_self_keeping_definitions()?;
    let Some(mut feature) = defeature_and_rebuild(
        k,
        &mut base,
        &boss.faces,
        RebuildBrepType::ExtendSurface,
        RebuildBrepType::FromOtherBrep,
    )?
    else {
        return Ok(None);
    };
    base.refresh_cached_topology();
    feature.refresh_cached_topology();
    remove_cap_rims(k, b, &mut base, &boss.faces)?;
    Ok((is_manifold_solid(&base)? && is_manifold_solid(&feature)?).then_some((base, feature)))
}

/// The inward shell of `b` (`options`, `open` left open) with each boss that stands over an
/// edge hollowed on its own (module docs). For a shell the offset refused; `None` where `b` has
/// no such boss, or one of the steps declines.
///
/// # Errors
///
/// A cancellation, or an unported step, of any call made.
pub(super) fn shell_hollowing_bosses(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
) -> Result<Option<Brep>> {
    match hollowing(k, b, options, open) {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
        ok => ok,
    }
}

/// [`shell_hollowing_bosses`], any failure of a step its own.
fn hollowing(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
) -> Result<Option<Brep>> {
    let wall = -options.offset.distance;
    if !(wall.is_finite() && wall > 0.0 && options.create_offset_solid && is_manifold_solid(b)?) {
        return Ok(None);
    }
    let mut probe = b.clone_standing_for_self()?;
    let mut found = Vec::new();
    for f in b.faces().ids().collect::<Vec<_>>() {
        if let Some(boss) = boss(k, b, &mut probe, f)? {
            // one whose hollow runs into the body's is the offset's own to build
            if let Some(hollow) = boss.hollow(wall, b.tolerance()) {
                if clear_of(b, &boss.faces, open)? {
                    found.push((boss, hollow));
                }
            }
        }
    }
    if found.is_empty() || found.len() > MAX_FEATURES {
        return Ok(None);
    }
    let mut base = b.clone_standing_for_self_keeping_definitions()?;
    let mut features = Vec::new();
    for (boss, _) in &found {
        let Some((rest, feature)) = take_off(k, &base, boss)? else {
            return Ok(None);
        };
        base = rest;
        features.push(feature);
    }
    let mut result = shell_brep_simple(k, &base, options, open)?;
    for feature in features {
        result = boolean_union(k, result, feature)?;
    }
    for (boss, hollow) in &found {
        let Some((at, radius, height)) = *hollow else {
            continue;
        };
        let x = boss.axis.cross(any_square_to(boss.axis)).unitize()?;
        let frame = Axis2Placement::from_stored(at, x, boss.axis.cross(x));
        let void = create_cylinder_on(k, &frame, radius, height)?;
        result = boolean_difference(k, result, void)?;
    }
    result.refresh_cached_topology();
    Ok(is_manifold_solid(&result)?.then_some(result))
}

/// The coordinate axis farthest from `axis`.
fn any_square_to(axis: Vec3) -> Vec3 {
    let (x, y, z) = (axis.x.abs(), axis.y.abs(), axis.z.abs());
    if x <= y && x <= z {
        Vec3::X
    } else if y <= z {
        Vec3::Y
    } else {
        Vec3::Z
    }
}
