//! Not upstream (solidcraft#42125): an inward shell of a solid with a round boss that stands
//! over an edge, as one on a block's top that hangs over the edge of a pocket.
//!
//! The boss is a cylinder between two caps, and only two planes `A` and `B` (the block's top
//! and the pocket's wall) cut it. Where it stands flush on `A` (solidcraft#43175), its lower cap
//! lies in `A`'s plane and only that cap meets `B`; there it may hang over a corner too, past
//! more than one plane `B`. Its hollow is the same cylinder a wall smaller, between the
//! two caps moved in. Where that hollow comes no farther in behind `A` or behind `B` than the
//! wall, it meets neither plane's offset: it is a void of its own. The faces of the boss then
//! have offsets that close among themselves (the lower cap's offset is a whole disc, though
//! the cap itself is cut off at `B`), but the offset keeps each face's own loops, so their
//! pieces stay open. The merge drops them, and the shell is refused as not hollow there, or
//! made with the boss left solid.
//!
//! [`shell_hollowing_bosses`] takes each such boss off, the planes run on to their common
//! edges, shells what is left, joins the bosses back on, solid, and cuts their hollows out. A
//! boss no wider or no higher than two walls has no hollow of its own and stays solid.
//!
//! **Why the hollow is right.** The body's offset is mitred, as this kernel's is. Along each
//! edge the boss shares with `A` or `B` the material goes on past both faces, so the hollow
//! there is what lies behind either face's offset: the boss's own hollow and that of the body
//! without the boss, together. No other face comes into the boss's cylinder ([`outside`]), so
//! the whole cylinder is material, and its hollow is the wall or more from every face.
//!
//! **Where it declines** (`None`: the refusal stands). A cap or the side meets anything but
//! its planes and each other; the boss has a part in the opening; its hollow reaches one of the
//! two offsets (the hollows join, or touch), or is only a few tolerances wide or high; another
//! face is not shown to stay out of its cylinder; the solid is in more than one piece; or a
//! step does not build.
//!
//! Deviations: none (no upstream counterpart). No recursion; the searches are bounded by the
//! body's faces.

use std::collections::BTreeSet;

use super::offset_executive::cavity::material_at;
use super::offset_executive::clip::{face_hull, projection};
use super::offset_executive::consumed::{plane, Plane};
use super::offset_executive::p2::{shell_brep_simple_reporting, ShellOptions, SimpleShell};
use super::thin_features::{boss_cylinder, clear_of, feature_from, remove_cap_rims, MAX_FEATURES};
use crate::blend::feature_executive::{defeature_and_rebuild, RebuildBrepType};
use crate::boolean::api_brep::{boolean_difference, boolean_union};
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO_DEG};
use crate::primitive::api_primitives::create_cylinder_on;
use crate::query::brep::BrepClassifier;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::face::p2 as face2;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, Brep, EdgeId, FaceId};

/// How many of the body's tolerances the boss's hollow has to stay clear of the two offsets
/// beside it, and has to be wide and high to be cut out. One narrower or lower than that, but
/// more than one tolerance, is neither cut out nor left solid: the shell declines.
const CLEAR: f64 = 10.0;

/// A boss that stands over an edge (module docs).
struct Boss {
    /// Its side and its two caps.
    faces: Vec<FaceId>,
    /// The faces it stands on or hangs past, two or, for a flush one, more, in id order.
    beside: Vec<FaceId>,
    /// Their planes, facing out of the body.
    on: Vec<Plane>,
    /// The middle of its lower cap's circle.
    base: Point3,
    /// From the lower cap to the upper, a unit vector.
    axis: Vec3,
    radius: f64,
    height: f64,
    /// Whether its lower cap lies in the plane of the faces it stands on, so that its whole rim
    /// does (solidcraft#43175).
    flush: bool,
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

    /// Whether it and `other` stand side by side, their axes parallel and farther apart than
    /// their radii together.
    fn apart_from(&self, other: &Self, tolerance: f64) -> bool {
        let between = other.base - self.base;
        let across = between - self.axis * self.axis.dot(between);
        self.axis.is_parallel_to(other.axis, EFF_ZERO_DEG)
            && across.length() >= self.radius + other.radius + CLEAR * tolerance
    }

    /// Whether the hollow of a flush boss, run on down to the offset of the face it stands on,
    /// stays clear of the planes it hangs past: nothing of the body lies between the two there
    /// but the boss's foot, so where it comes in behind them the hollows are one.
    fn column_clear(&self, wall: f64, clear: f64) -> bool {
        let foot = self.base - self.axis * wall;
        self.on
            .iter()
            .filter(|p| !p.normal.is_parallel_to(self.axis, EFF_ZERO_DEG))
            .all(|&p| self.depth(p, foot, self.radius - wall, self.height) < wall - clear)
    }

    /// Its hollow for `wall`; the outer `None` where that reaches the offset of one of the
    /// planes the boss stands on, or is too thin to cut out ([`CLEAR`]). Two caps nearer than
    /// two walls change places: no hollow is left between them, but the body's own rises to the
    /// upper one where the side's offset reaches it, so what lies between them has to stay
    /// clear all the same.
    fn hollow(&self, wall: f64, tolerance: f64) -> Option<Hollow> {
        let clear = CLEAR * tolerance;
        let (radius, height) = (self.radius - wall, self.height - 2.0 * wall);
        let thin = |size: f64| size > tolerance && size <= clear;
        if radius <= tolerance {
            return Some(None);
        }
        if thin(radius) || thin(height) {
            return None;
        }
        let base = self.base + self.axis * wall;
        let apart = self
            .on
            .iter()
            .all(|&p| self.depth(p, base, radius, height) < wall - clear)
            && (!self.flush || self.column_clear(wall, clear));
        apart.then_some((height > tolerance).then_some((base, radius, height)))
    }
}

/// The faces of the rest of `b` that the edges between it and `faces` lie on, in id order, where
/// those edges close up among themselves; `None` for any other rim.
fn rim_faces(b: &Brep, faces: &[FaceId]) -> Result<Option<Vec<FaceId>>> {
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
    Ok(closed.then(|| on.into_iter().collect()))
}

/// The faces that share an edge with face `f` of `b`, without `f`.
fn neighbours(b: &Brep, f: FaceId) -> Result<BTreeSet<FaceId>> {
    let mut beside = BTreeSet::new();
    for e in face_edges(b, f)? {
        beside.extend(edge::faces(b, e, None)?);
    }
    beside.remove(&f);
    Ok(beside)
}

/// The boss whose side may be face `f` of `b`, read off the planes beside it: two caps square to
/// its axis, the outermost of those that face away along it, and the rest it stands on. Those are
/// two, but for a flush boss (solidcraft#43175): the planes it hangs past meet only its lower cap,
/// so they are read off the caps too, and may be more. [`stands_over_an_edge`] tells whether it is
/// one.
fn candidate(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Boss>> {
    let beside = neighbours(b, f)?;
    if beside.len() < 3 {
        return Ok(None);
    }
    let Some((origin, axis, radius)) = boss_cylinder(k, b, f)? else {
        return Ok(None);
    };
    let mut planes = Vec::new();
    for g in beside {
        let Some(p) = plane(b, g)? else {
            return Ok(None);
        };
        planes.push((g, p));
    }
    // each cap's place in `planes`, and how far along the axis it lies
    let mut caps: [Option<(usize, f64)>; 2] = [None; 2];
    for (i, (_, p)) in planes.iter().enumerate() {
        if !p.normal.is_parallel_to(axis, EFF_ZERO_DEG) {
            continue;
        }
        let at = axis.dot(p.origin - origin);
        let [lower, upper] = &mut caps;
        if p.normal.dot(axis) > 0.0 {
            if upper.is_none_or(|(_, far)| at > far) {
                *upper = Some((i, at));
            }
        } else if lower.is_none_or(|(_, far)| at < far) {
            *lower = Some((i, at));
        }
    }
    let [Some((lower, from)), Some((upper, to))] = caps else {
        return Ok(None);
    };
    let mut faces = vec![f];
    let mut on = Vec::new();
    for (i, &(g, p)) in planes.iter().enumerate() {
        if i == lower || i == upper {
            faces.push(g);
        } else {
            on.push((g, p));
        }
    }
    let mut past = BTreeSet::new();
    for &cap in faces.iter().skip(1) {
        past.extend(neighbours(b, cap)?);
    }
    for g in past {
        if faces.contains(&g) || on.iter().any(|&(h, _)| h == g) {
            continue;
        }
        let Some(p) = plane(b, g)? else {
            return Ok(None);
        };
        on.push((g, p));
    }
    // whether a face it stands on faces the other way in the plane of the cap at `end`
    let flush_at = |end: f64, way: f64| {
        on.iter().any(|(_, p)| {
            p.normal.is_parallel_to(axis, EFF_ZERO_DEG)
                && p.normal.dot(axis) * way > 0.0
                && (axis.dot(p.origin - origin) - end).abs() <= b.tolerance()
        })
    };
    let flush = [flush_at(from, 1.0), flush_at(to, -1.0)];
    let right = match flush {
        [false, false] => on.len() == 2,
        [true, true] => false,
        _ => on.len() >= 2,
    };
    if !right || to - from <= b.tolerance() {
        return Ok(None);
    }
    // a flush one's axis starts at the cap in the plane it stands on
    let (base, axis) = if flush == [false, true] {
        (origin + axis * to, axis * -1.0)
    } else {
        (origin + axis * from, axis)
    };
    faces.sort_unstable();
    on.sort_unstable_by_key(|&(g, _)| g);
    let (beside, on) = on.into_iter().unzip();
    Ok(Some(Boss {
        faces,
        beside,
        on,
        base,
        axis,
        radius,
        height: to - from,
        flush: flush != [false, false],
    }))
}

/// Whether the faces of `boss` in `b` are a feature of their own: they meet each other at convex
/// edges and its planes at concave ones, and each cap has one loop. `probe` is a measurement copy
/// of `b`.
fn is_a_feature(k: &Kernel, b: &Brep, probe: &mut Brep, boss: &Boss) -> Result<bool> {
    for &f in &boss.faces {
        let reached = match feature_from(k, probe, f)? {
            Some(reached) if !reached.tangent_rim => reached.faces,
            _ => return Ok(false),
        };
        if reached != boss.faces {
            return Ok(false);
        }
        if plane(b, f)?.is_some() && face2::loops(b, f, false, None)?.len() != 1 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `boss` of `b` stands over an edge (module docs): the edges on its planes close up, and
/// every other face stays out of its cylinder. `all` are the bosses of `b`, each a feature
/// ([`is_a_feature`]).
fn stands_over_an_edge(k: &Kernel, b: &Brep, boss: &Boss, all: &[Boss]) -> Result<bool> {
    if rim_faces(b, &boss.faces)?.as_ref() != Some(&boss.beside) {
        return Ok(false);
    }
    for g in b.faces().ids() {
        k.check_cancelled("offset::boss_over_edge")?;
        if boss.faces.contains(&g) || boss.beside.contains(&g) {
            continue;
        }
        let of_another = all.iter().find(|other| other.faces.contains(&g));
        if !of_another.is_some_and(|other| boss.apart_from(other, b.tolerance()))
            && !outside(k, b, g, boss)?
        {
            return Ok(false);
        }
    }
    Ok(true)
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
        middle += q - first;
    }
    let middle = first + middle * (1.0 / hull.len() as f64) - boss.base;
    let mut ways = vec![boss.axis, middle - boss.axis * boss.axis.dot(middle)];
    ways.extend(boss.on.iter().map(|p| p.normal));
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

/// `b` without the boss, the planes it stands on run on to their common edges, and the boss
/// closed by the same planes; `None` where the two do not come apart as solids. A flush boss's rim
/// lies in one plane, so a flat cap closes both: the planes it hangs past only touch that cap.
fn take_off(k: &mut Kernel, b: &Brep, boss: &Boss) -> Result<Option<(Brep, Brep)>> {
    let mut base = b.clone_standing_for_self_keeping_definitions()?;
    let [for_base, for_feature] = if boss.flush {
        [RebuildBrepType::PlanarCap, RebuildBrepType::PlanarCap]
    } else {
        [
            RebuildBrepType::ExtendSurface,
            RebuildBrepType::FromOtherBrep,
        ]
    };
    let made = defeature_and_rebuild(k, &mut base, &boss.faces, for_base, for_feature)?;
    let Some(mut feature) = made else {
        return Ok(None);
    };
    base.refresh_cached_topology();
    feature.refresh_cached_topology();
    remove_cap_rims(k, b, &mut base, &boss.faces)?;
    Ok((is_manifold_solid(&base)? && is_manifold_solid(&feature)?).then_some((base, feature)))
}

/// The bosses of `b` that stand over an edge and have no part in the opening `open`, each with
/// its hollow for `wall`. None at all where one has a hollow this does not build
/// ([`Boss::hollow`]): the shell of what is left could leave that one solid.
fn bosses(k: &Kernel, b: &Brep, open: &[FaceId], wall: f64) -> Result<Vec<(Boss, Hollow)>> {
    let mut read = Vec::new();
    for f in b.faces().ids() {
        read.extend(candidate(k, b, f)?);
    }
    if read.is_empty() {
        return Ok(Vec::new());
    }
    let mut probe = b.clone_standing_for_self()?;
    let mut all = Vec::new();
    for boss in read {
        if is_a_feature(k, b, &mut probe, &boss)? {
            all.push(boss);
        }
    }
    let mut stands = Vec::new();
    for boss in &all {
        if !clear_of(b, &boss.faces, open)? || !stands_over_an_edge(k, b, boss, &all)? {
            stands.push(None);
            continue;
        }
        let Some(hollow) = boss.hollow(wall, b.tolerance()) else {
            return Ok(Vec::new());
        };
        stands.push(Some(hollow));
    }
    let pairs = all.into_iter().zip(stands);
    Ok(pairs.filter_map(|(boss, h)| Some((boss, h?))).collect())
}

/// Whether every face of `b` is reached from the first across edges. A boss that only touches the
/// body along a line and is still part of this `Brep` is a piece of its own, and no step here is
/// shown to hollow it.
fn one_piece(b: &Brep) -> Result<bool> {
    let mut seen: BTreeSet<FaceId> = b.faces().ids().take(1).collect();
    let mut rest: Vec<FaceId> = seen.iter().copied().collect();
    while let Some(f) = rest.pop() {
        for e in face_edges(b, f)? {
            for g in edge::faces(b, e, None)? {
                if seen.insert(g) {
                    rest.push(g);
                }
            }
        }
    }
    Ok(seen.len() == b.faces().ids().count())
}

/// Whether the shell `made` left one of the hollows of `found` solid, read at its middle.
fn left_solid(k: &Kernel, made: &Brep, found: &[(Boss, Hollow)]) -> Result<bool> {
    let mut read = made.clone_standing_for_self()?;
    let zone = brep_zone_tol_3d(k, &read, SmallTopoType::NormalSize);
    read.refresh_cached_topology();
    let mut classifier = BrepClassifier::of_brep(&read);
    for (boss, hollow) in found {
        if let Some((at, _, height)) = *hollow {
            let middle = at + boss.axis * (0.5 * height);
            if material_at(k, &mut classifier, zone, middle)? == Some(true) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The inward shell of `b` (`options`, `open` left open) with each boss that stands over an
/// edge hollowed on its own (module docs). For a shell the offset refused, or one it `made` with
/// the hollow of such a boss missing; `None` where `b` has no such boss, `made` has all their
/// hollows, or one of the steps declines. The inside corners it has sharp are those of the shell
/// without the bosses: a boss stands on planes and meets no round.
///
/// # Errors
///
/// A cancellation of any call made. A step that fails any other way, an unported one too,
/// declines: this only adds to a shell that was made or refused without it.
pub(super) fn shell_hollowing_bosses(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
    made: Option<&Brep>,
) -> Result<Option<SimpleShell>> {
    match hollowing(k, b, options, open, made) {
        Err(e) if e.is_cancelled() => Err(e),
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
    made: Option<&Brep>,
) -> Result<Option<SimpleShell>> {
    let wall = -options.offset.distance;
    if !(wall.is_finite() && wall > 0.0 && options.create_offset_solid) {
        return Ok(None);
    }
    let found = bosses(k, b, open, wall)?;
    if found.is_empty() || found.len() > MAX_FEATURES || !is_manifold_solid(b)? || !one_piece(b)? {
        return Ok(None);
    }
    if let Some(made) = made {
        if !left_solid(k, made, &found)? {
            return Ok(None);
        }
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
    let mut shelled = shell_brep_simple_reporting(k, &base, options, open)?;
    let mut result = shelled.shell;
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
    let whole = is_manifold_solid(&result)?;
    shelled.shell = result;
    Ok(whole.then_some(shelled))
}

/// The coordinate axis farthest from `axis`.
pub(super) fn any_square_to(axis: Vec3) -> Vec3 {
    let (x, y, z) = (axis.x.abs(), axis.y.abs(), axis.z.abs());
    if x <= y && x <= z {
        Vec3::X
    } else if y <= z {
        Vec3::Y
    } else {
        Vec3::Z
    }
}
