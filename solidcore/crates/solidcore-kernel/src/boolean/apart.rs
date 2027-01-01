//! Solids a union joins without intersecting them: two B-reps proved apart united side by side
//! ([`union_if_apart`]) (not upstream).
//!
//! The union of two solids that lie apart is the two solids as they are: no point of either is
//! inside the other or within a tolerance of it, so no face is cut or dropped and nothing merges.
//! A boolean of them finds nothing in whatever face pairs it tries, imprints nothing, classifies
//! every face outside, and its clean-up, which visits only the intersection's edges and
//! vertices, does nothing. What it gives is the second operand's topology copied into the first,
//! then the union's whole-body tail. [`union_if_apart`] builds that without the intersection
//! work, after the same operand preparation as the boolean: both operands' self-touching edge
//! copies glued, then the manifold test the boolean takes its manifold path by.
//!
//! **The proof.** Each shell of a solid region of a B-rep gets a box that holds every face of the
//! shell within its tolerances ([`proved_face_box`]): for a face on a plane, the vertices and the
//! certified boxes of its edges' curves over intervals inside their curves' natural ones (a plane
//! region lies in the hull of its boundary); for a curved face, [`proved_bounding_box`] (the
//! certified box of its net over the face's stored UV domain, narrowed by its trims, which
//! assumes that domain holds the face, as the boolean's own face pairing does), grown by the
//! certified bound of the definition the net approximates, if it keeps one. Each box is grown by
//! the zone tolerance of twice the largest tolerance of the face, its edges and its vertices. A
//! B-rep with a face that has no such box (a curve on a surface, an offset, a blend patch), or
//! with a face no solid region's shell uses, is proved apart from nothing, and so is one whose
//! walk fails anywhere: a failed proof only sends the pair to the boolean. Two B-reps are proved
//! apart when every shell box of one lies farther than the larger of the two B-reps'
//! intersection tolerances from every shell box of the other, or, where two of the boxes come
//! nearer, the two shells lie that far apart along a direction of their own
//! ([`crate::boolean::apart_across`]). A solid region's material lies within its outer shell's
//! hull, so neither solid then holds a point of the other, and the margin
//! is at least four times the intersection tolerance a boolean of the two works at (half the
//! smaller B-rep tolerance at most, `MergeState::with_breps`). The boxes of the shells' vertices
//! lie inside the shell boxes, so where they come within the margin and the vertices do so along
//! every direction tried, the B-reps are not proved apart, and no face box is computed.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`union_if_apart`] | `SmBrep::MergeBrep` (as `SmMerge::BooleanLists` merges a list operand), with `SmApiBooleanUnion`'s operand preparation and tail |
//!
//! Deviations: not upstream.

use crate::boolean::apart_across::{apart_across, Side};
use crate::boolean::api_brep::{glue_self_touching_edges, Cracks};
use crate::curve::curve::p2::{Curve, CurveKind};
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::context::{with_mark_lock, ALL_MARKS};
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::{brep_xsect_tol_3d, SmallTopoType};
use crate::kernel::Kernel;
use crate::math::Point2;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots;
use crate::query::face::p1::{probe, proved_face_box};
use crate::query::faces_continue::outward_orientation;
use crate::query::pull_side::normal_at;
use crate::surface::surface::p2::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as edgeuse;
use crate::topology::face::p2 as face;
use crate::topology::shell::{shell_set_faceuses, ShellMembers, ShellType};
use crate::topology::topology_traverser::{collect_faces, faceuse_traversal, Marks};
use crate::topology::{loopuse, vertex, Brep, FaceId};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const OP: &str = "boolean::apart";

/// The union of solids `a` and `b` (consumed), or both handed back (boxed: a B-rep is large).
#[derive(Debug)]
pub enum Apart {
    /// They were proved apart: their union, side by side.
    United(Box<Brep>),
    /// They were not: the operands, their self-touching edge copies glued (as the boolean glues
    /// them first, so the boolean finds nothing more to glue).
    NotProved(Box<Brep>, Box<Brep>),
}

/// The union of `a` and `b` side by side when they are proved apart (the module's proof), else
/// both back. As a boolean union does first, each operand's self-touching edge copies are glued;
/// then the two must be at the same B-rep tolerance (the side by side union keeps the first's,
/// which an entity of a finer second operand would sit below, where a boolean reconciles them),
/// both closed manifold solids (the test a boolean takes its manifold path by, on the operands
/// glued, as the boolean makes it), and every shell box of each farther from every shell box of
/// the other than the larger of their intersection tolerances, or the two shells that far apart
/// along a direction of their own. Then `b`'s topology is copied
/// into `a` (`MergeBrep`, as a list boolean merges its list operand: its regions but the infinite
/// one, which becomes `a`'s, its shells, faces, edges and vertices with their geometry and
/// attributes), and the union's tail runs: solid and void regions set again by nesting, each
/// region's outer shell first, then the zero-area inner loops where solids touch and the faces
/// of no area between coinciding edges removed, the attributes kept on the objects left. The
/// proof reads the glued B-reps and writes nothing on them (missing UV trims are made on
/// copies). A union made is counted in [`crate::kernel::WorkCounters::apart_unions`], not as a
/// boolean.
///
/// # Errors
/// A cancellation; those of the gluing, the merge and the tail. A failure of the proof itself
/// gives [`Apart::NotProved`].
pub fn union_if_apart(k: &mut Kernel, mut a: Brep, mut b: Brep) -> Result<Apart> {
    k.check_cancelled(OP)?;
    glue_self_touching_edges(k, &mut a, Cracks::Left)?;
    glue_self_touching_edges(k, &mut b, Cracks::Left)?;
    match proved_apart(k, &a, &b)? {
        Proof::None => return Ok(Apart::NotProved(Box::new(a), Box::new(b))),
        Proof::Boxes => {}
        Proof::Across => list_as_copied(k, &mut b)?,
    }
    k.work_counters.add_apart_union();
    side_by_side(k, &mut a, &b)?;
    Ok(Apart::United(Box::new(a)))
}

/// How two solids are proved apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Proof {
    /// Not at all.
    None,
    /// By their shells' boxes alone.
    Boxes,
    /// By a direction of their own, for some two shells.
    Across,
}

/// Puts the faces, edges and vertices of `b` in the order in which a boolean copies them into its
/// first operand, so the union side by side of two solids a boolean used to unite lists them as
/// that one did: each piece from its first listed face on, over the edges ([`collect_faces`]), its
/// shell inside `b` from its last face on, over the edges ([`faceuse_traversal`]), and
/// each face's vertices and edges as they come round its loops, seen from outside `b`
/// (`make_faceuse_with`). The trims of straight edges on planes go, as a boolean's copy does not
/// carry them over either: they are the edge's ends projected onto the plane, made where they are
/// first read.
///
/// # Errors
/// A cancellation; those of the walk, for a `b` that does not hold together.
fn list_as_copied(k: &mut Kernel, b: &mut Brep) -> Result<()> {
    let outside = b.infinite_region();
    // a face's uses: the one outside `b` first, where only one is
    let uses = |b: &Brep, f: FaceId| {
        let (Some(one), Some(two)) = face::faceuses(b, f)? else {
            return Ok(None);
        };
        let out = |u| Ok::<_, SolidError>(edgeuse::faceuse_region(b, u)? == outside);
        Ok::<_, SolidError>(Some(if out(two)? && !out(one)? {
            (two, one)
        } else {
            (one, two)
        }))
    };
    let (mut faces, mut turns) = (Vec::new(), Vec::new());
    with_mark_lock(k, ALL_MARKS, |k, mark| {
        let mut marks = Marks::default();
        for &f in b.face_list() {
            k.check_cancelled(OP)?;
            let mut piece = Vec::new();
            collect_faces(k, b, &mut marks, Some(f), mark, &mut piece, None, None)?;
            // the piece's shell closes with its last face, and is walked from there
            if let Some((_, inside)) = piece.last().map(|&f| uses(b, f)).transpose()?.flatten() {
                let mut walked = Vec::new();
                faceuse_traversal(k, b, &mut marks, inside, mark, Some(&mut walked))?;
                turns.append(&mut walked);
            }
            faces.append(&mut piece);
        }
        Ok(())
    })??;
    let (mut edges, mut vertices, mut dropped) = (Vec::new(), Vec::new(), Vec::new());
    for &f in &faces {
        let Some((seen, inside)) = uses(b, f)? else {
            continue;
        };
        turns.extend([seen, inside]);
        let surface = b.face(f)?.surface.as_ref().map(Surface::kind);
        let plane = matches!(surface, Some(SurfaceKind::Plane(_)));
        for l in edgeuse::faceuse_loopuses(b, seen, false, None)? {
            for u in loopuse::vertexuses(b, l, None)?.into_iter().flatten() {
                vertices.extend(b.vertexuse(u)?.vertex);
            }
            for u in loopuse::edgeuses(b, l, None, None)? {
                let Some(e) = edgeuse::edge(b, u)? else {
                    continue;
                };
                edges.push(e);
                let curve = b.edge(e)?.curve.as_ref().map(Curve::kind);
                if plane && matches!(curve, Some(CurveKind::Line(_))) {
                    dropped.push(u);
                }
            }
        }
    }
    for u in dropped {
        edgeuse::set_uv_trim_curve(b, u, edgeuse::UvTrimCurveArg::Null, 0.0, true, None)?;
    }
    let mut place = BTreeMap::new();
    for (n, u) in turns.into_iter().enumerate() {
        place.entry(u).or_insert(n);
    }
    let shells: Vec<_> = b.shells().ids().collect();
    for s in shells {
        let ShellMembers::Faceuses(mut uses) = b.shell(s)?.members.clone() else {
            continue;
        };
        uses.sort_by_key(|u| place.get(u).copied());
        shell_set_faceuses(b, s, uses)?;
    }
    let (edges, vertices) = (
        met_first(&edges, b.edge_list()),
        met_first(&vertices, b.vertex_list()),
    );
    b.set_face_list(faces)?;
    b.set_edge_list(edges)?;
    b.set_vertex_list(vertices)
}

/// Each of `met` where it first comes, then those of `all` not in it.
fn met_first<I: Copy + Ord>(met: &[I], all: &[I]) -> Vec<I> {
    let mut seen = BTreeSet::new();
    let both = met.iter().chain(all).copied();
    both.filter(|&i| seen.insert(i)).collect()
}

/// Whether solids `a` and `b` are proved apart ([`union_if_apart`]'s conditions after the
/// gluing). Any failure of the proof gives [`Proof::None`].
///
/// # Errors
/// A cancellation.
fn proved_apart(k: &Kernel, a: &Brep, b: &Brep) -> Result<Proof> {
    let manifold = |x: &Brep| probe(crate::topology::brep::p2::is_manifold_solid(x));
    if a.tolerance().partial_cmp(&b.tolerance()) != Some(core::cmp::Ordering::Equal)
        || manifold(a)? != Some(true)
        || manifold(b)? != Some(true)
    {
        return Ok(Proof::None);
    }
    let (Some(ours), Some(theirs)) = (solid_shell_faces(k, a)?, solid_shell_faces(k, b)?) else {
        return Ok(Proof::None);
    };
    let margin = brep_xsect_tol_3d(k, a, SmallTopoType::NormalSize).max(brep_xsect_tol_3d(
        k,
        b,
        SmallTopoType::NormalSize,
    ));
    // every vertex lies in its shell's box: vertex boxes within the margin rule it out cheaply
    let (Some(near), Some(far)) = (vertex_boxes(a, &ours)?, vertex_boxes(b, &theirs)?) else {
        return Ok(Proof::None);
    };
    // each pair of shells whose boxes come together may still be apart across a direction of its own
    let (mut ours_across, mut theirs_across) = (Side::new(a, &ours), Side::new(b, &theirs));
    if near.len() == ours.len() && far.len() == theirs.len() {
        // (a shell without vertices has no vertex box, and the boxes no longer name the shells)
        let open = all_apart(k, &near, &far, margin, |i, j| {
            let pair = ((&mut ours_across, i), (&mut theirs_across, j));
            apart_across(k, pair.0, pair.1, margin, false)
        })?;
        if !open {
            return Ok(Proof::None);
        }
    }
    let (Some(near), Some(far)) = (shell_boxes(k, a, &ours)?, shell_boxes(k, b, &theirs)?) else {
        return Ok(Proof::None);
    };
    let mut proof = Proof::Boxes;
    let apart = all_apart(k, &near, &far, margin, |i, j| {
        proof = Proof::Across;
        let pair = ((&mut ours_across, i), (&mut theirs_across, j));
        apart_across(k, pair.0, pair.1, margin, true)
    })?;
    Ok(if apart { proof } else { Proof::None })
}

/// Whether every box of `ours` lies farther than `margin` from every box of `theirs`, or, where
/// two do not, `otherwise` holds of their places in the two lists: the boxes swept together along
/// x, so only boxes whose x ranges come within `margin` are compared.
///
/// # Errors
/// A cancellation, polled once per box of the sweep; those of `otherwise`.
fn all_apart(
    k: &Kernel,
    ours: &[Extent3d],
    theirs: &[Extent3d],
    margin: f64,
    mut otherwise: impl FnMut(usize, usize) -> Result<bool>,
) -> Result<bool> {
    // each box with its side (`theirs` or not) and its place there, by least x
    let mut order: Vec<(bool, usize, &Extent3d)> = ours
        .iter()
        .enumerate()
        .map(|(i, x)| (false, i, x))
        .chain(theirs.iter().enumerate().map(|(j, x)| (true, j, x)))
        .collect();
    order.sort_by(|p, q| p.2.min().x.total_cmp(&q.2.min().x));
    for (n, &(side, i, a)) in order.iter().enumerate() {
        k.check_cancelled(OP)?;
        for &(other, j, b) in order.iter().skip(n + 1) {
            // sorted by least x: no later box comes within `margin` of `a`
            if b.min().x > a.max().x + margin {
                break;
            }
            if side != other && !a.are_disjoint(b, margin) {
                let (i, j) = if side { (j, i) } else { (i, j) };
                if !otherwise(i, j)? {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

/// The faces of each face shell of every solid region of `b`, by shell (the infinite region's
/// shells hold the same faces from outside, all lumps at once, so they are left out). `None`
/// when a solid region has a shell of another kind or a face use without face, a shell has no
/// face, some face of `b` is in none of these shells (a closed shell whose inside is no region),
/// or the walk fails.
///
/// # Errors
/// A cancellation.
fn solid_shell_faces(k: &Kernel, b: &Brep) -> Result<Option<Vec<Vec<FaceId>>>> {
    let infinite = b.infinite_region();
    let mut shells = Vec::new();
    let mut seen = BTreeSet::new();
    for (id, region) in b.regions().iter() {
        if Some(id) == infinite {
            continue;
        }
        let Some(ids) = probe(region.get_shells(None, |_, _| Ok(false)))? else {
            return Ok(None);
        };
        for s in ids {
            k.check_cancelled(OP)?;
            let Some(shell) = probe(b.shell(s))? else {
                return Ok(None);
            };
            if !matches!(shell.shell_type, ShellType::Faceuse) {
                return Ok(None);
            }
            let Some(uses) = probe(shell.get_faceuses())? else {
                return Ok(None);
            };
            let mut faces = Vec::new();
            for fu in uses {
                let Some(Some(f)) = probe(b.faceuse(fu))?.map(|u| u.face) else {
                    return Ok(None);
                };
                seen.insert(f);
                faces.push(f);
            }
            if faces.is_empty() {
                return Ok(None);
            }
            shells.push(faces);
        }
    }
    let all = b.faces().iter().count();
    Ok((!shells.is_empty() && seen.len() == all).then_some(shells))
}

/// The box of each of `shells`' vertices (faces of `b`, [`solid_shell_faces`]), grown by the
/// vertices' tolerances, for the shells that have vertices; it lies inside that shell's box
/// ([`shell_boxes`]). `None` when the walk fails.
///
/// # Errors
/// A cancellation.
fn vertex_boxes(b: &Brep, shells: &[Vec<FaceId>]) -> Result<Option<Vec<Extent3d>>> {
    let mut boxes = Vec::new();
    for faces in shells {
        let mut held = Extent3d::new();
        for &f in faces {
            let Some(vertices) = probe(crate::query::face::p2::face_vertices(b, f, false, None))?
            else {
                return Ok(None);
            };
            for v in vertices {
                let (Some(p), Some(t)) =
                    (probe(vertex::point(b, v))?, probe(vertex::tolerance(b, v))?)
                else {
                    return Ok(None);
                };
                let mut at = Extent3d::from_point(p);
                at.expand_absolute(t);
                held = held.union(&at);
            }
        }
        // a shell without vertices (a whole sphere) leaves the box as it began, inside out:
        // it gives no vertex box, and no early answer
        if !held.has_negative_volume() {
            boxes.push(held);
        }
    }
    Ok(Some(boxes))
}

/// The box of each of `shells` (faces of `b`, [`solid_shell_faces`]): the union of its faces'
/// boxes ([`face_box`]). `None` when a face has no box.
///
/// # Errors
/// A cancellation.
fn shell_boxes(k: &Kernel, b: &Brep, shells: &[Vec<FaceId>]) -> Result<Option<Vec<Extent3d>>> {
    let mut scratch = None;
    let mut boxes = Vec::new();
    for faces in shells {
        let mut held = Extent3d::new();
        for &f in faces {
            k.check_cancelled(OP)?;
            let Some(x) = proved_face_box(k, b, f, &mut scratch)? else {
                return Ok(None);
            };
            held = held.union(&x);
        }
        boxes.push(held);
    }
    Ok(Some(boxes))
}

/// A box round each of `groups` (faces of `b`), for finding the groups that may touch, and
/// whether two groups touch at a face of each. Two groups whose boxes are disjoint lie farther
/// apart than `b`'s intersection tolerance. `None` for a group with a face that has no such box
/// ([`proved_face_box`]): it may touch any other. To find faces that touch, such a face counts with
/// the box of its vertices.
///
/// Two faces touch where they are on one plane, cone, sphere or torus, facing each other, and
/// their boxes have more than a line in common. Faces on other surfaces are not compared.
///
/// # Errors
/// A cancellation; those of comparing two faces.
pub fn group_boxes(
    k: &Kernel,
    b: &Brep,
    groups: &[Vec<FaceId>],
) -> Result<(Vec<Option<Extent3d>>, bool)> {
    let margin = brep_xsect_tol_3d(k, b, SmallTopoType::NormalSize);
    let mut scratch = None;
    let mut boxes = Vec::new();
    // the faces with a box each, by group
    let mut boxed: Vec<Vec<(FaceId, Extent3d)>> = Vec::new();
    for faces in groups {
        let mut held = Extent3d::new();
        let mut own = Vec::new();
        let mut proved = true;
        for &f in faces {
            k.check_cancelled(OP)?;
            if let Some(x) = proved_face_box(k, b, f, &mut scratch)? {
                held = held.union(&x);
                own.push((f, x));
                continue;
            }
            proved = false;
            for x in vertex_boxes(b, &[vec![f]])?.unwrap_or_default() {
                own.push((f, x));
            }
        }
        held.expand_absolute(margin);
        boxes.push((proved && !own.is_empty() && !held.has_negative_volume()).then_some(held));
        boxed.push(own);
    }
    let near = |i: usize, j: usize| {
        boxes_meet(
            boxes.get(i).and_then(Option::as_ref),
            boxes.get(j).and_then(Option::as_ref),
        )
    };
    for (i, ours) in boxed.iter().enumerate() {
        k.check_cancelled(OP)?;
        for (j, theirs) in boxed.iter().enumerate().skip(i + 1) {
            if !near(i, j) {
                continue;
            }
            for (f, at) in ours {
                for (g, beside) in theirs {
                    if more_than_a_line(at, beside, margin) && faces_touch(k, b, *f, *g)? {
                        return Ok((boxes, true));
                    }
                }
            }
        }
    }
    Ok((boxes, false))
}

/// Whether the solid `b` lies on itself somewhere: two of its faces hold the same point and face each
/// other there, as the faces of two solids side by side do. A STEP file's solids with common edges
/// can be read as one whose skin runs from the one to the other. The faces that may touch as by
/// [`group_boxes`] are asked at a few points inside each.
///
/// # Errors
/// A cancellation; those of comparing two faces and of the copy the faces are asked on.
pub fn touches_itself(k: &Kernel, b: &Brep) -> Result<bool> {
    let margin = brep_xsect_tol_3d(k, b, SmallTopoType::NormalSize);
    let mut scratch = None;
    let mut boxed: Vec<(FaceId, Extent3d)> = Vec::new();
    for &f in b.face_list() {
        k.check_cancelled(OP)?;
        if let Some(at) = proved_face_box(k, b, f, &mut scratch)? {
            boxed.push((f, at));
        }
    }
    // by least x: only boxes whose x ranges meet are compared
    boxed.sort_by(|p, q| p.1.min().x.total_cmp(&q.1.min().x));
    let mut asked = None;
    for (n, (f, at)) in boxed.iter().enumerate() {
        k.check_cancelled(OP)?;
        for (g, beside) in boxed.iter().skip(n + 1) {
            if beside.min().x > at.max().x + margin {
                break;
            }
            if !more_than_a_line(at, beside, margin) || !faces_touch(k, b, *f, *g)? {
                continue;
            }
            let copy = match &mut asked {
                Some(copy) => copy,
                none => none.insert(b.clone_for_trial()?),
            };
            if faces_meet_inside(k, copy, *f, *g)? || faces_meet_inside(k, copy, *g, *f)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether one of a few points inside `f` lies on `g`, which faces the other way there.
fn faces_meet_inside(k: &Kernel, b: &mut Brep, f: FaceId, g: FaceId) -> Result<bool> {
    // parts of the face's domain off its middle and its quarters, where edges like to be
    const INSIDE: [f64; 4] = [0.13, 0.37, 0.61, 0.87];
    let domain = b.face(f)?.uv_domain;
    let (least, most) = (domain.min(), domain.max());
    for along in INSIDE {
        for across in INSIDE {
            let uv = Point2::new(
                least.x + (most.x - least.x) * along,
                least.y + (most.y - least.y) * across,
            );
            let Some(surface) = b.face(f)?.surface.as_ref() else {
                return Ok(false);
            };
            let Some(p) = probe(surface.evaluate_point(k, uv))? else {
                continue;
            };
            let Some(ours) = normal_at(k, b, f, p)? else {
                continue;
            };
            if normal_at(k, b, g, p)?.is_some_and(|theirs| ours.dot(theirs) < -0.5) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether two groups may touch by their boxes of [`group_boxes`]: one without a box may.
#[must_use]
pub fn boxes_meet(a: Option<&Extent3d>, b: Option<&Extent3d>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => !a.are_disjoint(b, 0.0),
        _ => true,
    }
}

/// How far two volumes of one body, measured in two ways, may differ, relative to the larger.
const SAME_VOLUME: f64 = 1e-5;

/// Whether two volumes of one body, measured in two ways, are the same.
#[must_use]
pub fn same_volume(a: f64, b: f64) -> bool {
    (a - b).abs() <= SAME_VOLUME * a.abs().max(b.abs())
}

/// The volume two solids of volumes `a` and `b` have in common where their union holds `union`,
/// and whether that is all of the smaller. A union that dropped the smaller whole looks the same.
#[must_use]
pub fn in_common(a: f64, b: f64, union: f64) -> (f64, bool) {
    let common = a + b - union;
    (common, common >= a.min(b) * (1.0 - SAME_VOLUME))
}

/// Whether two boxes come within `margin` of each other and have more in common than that along
/// two axes.
fn more_than_a_line(a: &Extent3d, b: &Extent3d, margin: f64) -> bool {
    let (p, q) = (a.min(), a.max());
    let (r, s) = (b.min(), b.max());
    let common = [
        q.x.min(s.x) - p.x.max(r.x),
        q.y.min(s.y) - p.y.max(r.y),
        q.z.min(s.z) - p.z.max(r.z),
    ];
    // the boxes are grown by the faces' tolerances
    common.iter().all(|&c| c > -margin) && common.iter().filter(|&&c| c > 10.0 * margin).count() > 1
}

/// Whether `f` and `g` lie on one plane, cone, sphere or torus and face each other. On a curved one
/// they count as facing each other where the side of one is not known ([`faces_away`]).
fn faces_touch(k: &Kernel, b: &Brep, f: FaceId, g: FaceId) -> Result<bool> {
    use crate::boolean::merge::coincident_edges::{
        faces_back_to_back_coincident, same_analytic_faces_coincide,
    };
    let flat = matches!(
        b.face(f)?.surface.as_ref().map(Surface::kind),
        Some(SurfaceKind::Plane(_))
    );
    if flat {
        return faces_back_to_back_coincident(k, b, f, g);
    }
    if !same_analytic_faces_coincide(k, b, f, b, g)? {
        return Ok(false);
    }
    // two walls of one round: a rod's in a bore faces the bore's, two pieces of one rod do not
    Ok(match (faces_away(k, b, f)?, faces_away(k, b, g)?) {
        (Some(ours), Some(theirs)) => ours != theirs,
        _ => true,
    })
}

/// Whether the outward side of face `f` is away from the axis of its cylinder or cone, the centre
/// of its sphere, or the middle of its ring torus's tube (`false`: towards it). That is the same
/// for every face on one such surface whose material is on the same side, however the surface is
/// parameterised. `None` for another surface, for a face with material on both sides, and where
/// the surface has no normal in the middle of the face's domain.
fn faces_away(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<bool>> {
    let face = b.face(f)?;
    let Some(surface) = face.surface.as_ref() else {
        return Ok(None);
    };
    let uv = face.uv_domain.evaluate(0.5, 0.5);
    let Some(p) = probe(surface.evaluate_point(k, uv))? else {
        return Ok(None);
    };
    let off_axis = |at: &Axis2Placement| {
        let off = p - at.origin();
        off - at.z_axis() * off.dot(at.z_axis())
    };
    let away = match surface.kind() {
        SurfaceKind::Cone(c) => off_axis(&c.rev.position),
        SurfaceKind::Sphere(s) => p - s.base.position.origin(),
        SurfaceKind::Torus(t) if t.minor_radius < t.major_radius => {
            let at = &t.base.position;
            let Some(out) = probe(off_axis(at).unitize())? else {
                return Ok(None);
            };
            p - (at.origin() + out * t.major_radius)
        }
        _ => return Ok(None),
    };
    let at = knots::Side::Right;
    let Some(normal) = probe(surface.evaluate_normal(k, uv, at, at))? else {
        return Ok(None);
    };
    let along = normal.dot(away);
    let outward = match outward_orientation(b, f)? {
        Some(OrientType::Same) => along,
        Some(OrientType::Opposite) => -along,
        _ => return Ok(None),
    };
    Ok((outward != 0.0 && outward.is_finite()).then_some(outward > 0.0))
}

/// Certified union bounding box of closed manifold solid `b` (all solid shells' certified
/// [`proved_face_box`]es united and expanded by `b`'s intersection tolerance), after gluing
/// self-touching edge copies as a boolean union does. Returns `None` when `b` is not a closed
/// manifold solid or when any face has no certified box.
///
/// Two B-reps whose [`certified_union_box`]es are disjoint (`are_disjoint(_, 0.0)`) have every
/// shell box of one farther than `max(xsect_tol(a), xsect_tol(b))` from every shell box of the
/// other, satisfying [`proved_apart`]'s geometric separation proof.
pub(crate) fn certified_union_box(k: &mut Kernel, b: &mut Brep) -> Result<Option<Extent3d>> {
    k.check_cancelled(OP)?;
    glue_self_touching_edges(k, b, Cracks::Left)?;
    if probe(crate::topology::brep::p2::is_manifold_solid(b))? != Some(true) {
        return Ok(None);
    }
    let Some(shells) = solid_shell_faces(k, b)? else {
        return Ok(None);
    };
    let Some(boxes) = shell_boxes(k, b, &shells)? else {
        return Ok(None);
    };
    let mut held = Extent3d::new();
    for x in &boxes {
        held = held.union(x);
    }
    if held.has_negative_volume() || !held.is_defined() || !held.is_bounded() {
        return Ok(None);
    }
    held.expand_absolute(brep_xsect_tol_3d(k, b, SmallTopoType::NormalSize));
    Ok(Some(held))
}

/// `b`'s topology copied into `a` and the union's tail run ([`union_if_apart`]).
///
/// # Errors
/// Those of the merge and the tail.
fn side_by_side(k: &mut Kernel, a: &mut Brep, b: &Brep) -> Result<()> {
    crate::boolean::merge::p3::combine_brep(k, a, b, None, None, true)?;
    finish_side_by_side_tail(k, a)
}

/// Runs the union merge tail once on `a` after one or more disjoint solids have been copied in:
/// solid and void regions set by nesting, outer shells first, slit loops and zero-area two-edge
/// faces removed with attributes preserved, and cached topology refreshed.
pub(crate) fn finish_side_by_side_tail(k: &mut Kernel, a: &mut Brep) -> Result<()> {
    // as a union's merge ends (`put_outer_shells_first`): solid and void regions set again by
    // nesting, each region's outer shell first
    let regions = crate::topology::brep::p1::regions(a, None)?;
    if regions.len() > 2
        && regions.first() == a.infinite_region().as_ref()
        && crate::topology::brep::p2::is_manifold_solid(a)?
    {
        crate::topology::brep::p1::set_region_is_void_flags_for_nested_solids(k, a)?;
    }
    let editing = a.editing_enabled();
    a.set_editing_enabled(true);
    let mut state = crate::topology::brep::p2::ArenaNotifyState::with_attributes_of(a);
    let tail = {
        let mut env = state.env(None);
        crate::topology::brep::p3::remove_slit_loops_where_solids_touch(k, a, &mut env).and_then(
            |_| crate::topology::brep::p3::collapse_zero_area_two_edge_faces(k, a, &mut env),
        )
    };
    let restored = state.restore_attributes(a);
    a.set_editing_enabled(editing);
    tail?;
    restored?;
    a.refresh_cached_topology();
    Ok(())
}
