//! Delete Face with healing extends the neighbours of the selected faces to close the gap:
//! `scx_local::delete_faces`, the body less the faces with the gap closed by the neighbours
//! (planes and curved supports extended, a round's chain taken off with its supports' sharp
//! edge restored). Where a deleted round ends in the corner patch of a later round, that round
//! comes off first and goes back on after (`scx_blend::delete_faces_past_later_round`). The
//! history comes from scx's changes over `[body]`.

use std::collections::{BTreeSet, HashMap};

use scx_brep::FaceId;
use scx_local::{DeleteRefusal, LocalError, LocalRefusal};

use crate::body::Body;
use crate::scx::{made, with_cx};
use crate::{KernelError, Result};

fn fail(m: impl Into<String>) -> KernelError {
    KernelError::Invalid(format!("Delete Face: {}", m.into()))
}

/// The refusal of a gap the neighbours do not close.
const OPEN_GAP: &str = "the neighbouring faces do not close the gap";

/// The refusal of a heal that would run into a face of the part that is not beside the gap: a hole
/// from below that ends inside a deleted boss, which would go on through the plate's new top with no
/// opening there (main's `clear_of_the_rest`).
const RUNS_THROUGH_THE_REST: &str = "healing this selection would run its neighbouring faces through the rest of the part";

/// Run `run` (a [`delete_faces`] or [`delete_faces_grown`]) knowing, per face of the body it
/// deletes faces of, the timeline position of the feature that made it and the body before that
/// feature (main's undo of a later feature by the body before it, SolidCraft PR #30837; scx row
/// PF4891). scx's Delete Face takes no earlier bodies: `run` runs as it would without them. A
/// later round is still taken off and put back where scx can do so from the body alone
/// ([`delete_faces`]); any other is refused.
pub fn knowing_earlier_bodies<R>(before: Vec<Option<(usize, Body)>>, run: impl FnOnce() -> R) -> R {
    drop(before);
    run()
}

/// Delete faces (indices in the body's face order, as in its mesh's `tri_face`) and heal the
/// gap by extending the neighbours. A round that ends in a later round's corner patch takes that
/// round off, and it goes back on along the edges it ran along that are still there: its corner is
/// made anew. The result's history is over `[body]`.
pub fn delete_faces(body: &Body, faces: &[usize]) -> Result<Body> {
    healed_or_undersides(body, faces).map_err(|(e, _)| e)
}

/// [`delete_faces`], its refusal with the undersides the selection leaves out ([`Refusal`]).
fn healed_or_undersides(body: &Body, faces: &[usize]) -> std::result::Result<Body, (KernelError, Vec<usize>)> {
    let _span = solidcraft_profile::span("kernel", "delete_faces");
    heal_selection(body, faces).map_err(|Refusal { error, undersides }| {
        let error = match &error {
            KernelError::Invalid(m) if m.contains(OPEN_GAP) => open_gap_with_faces_to_add(body, faces)
                .or_else(|| rim_that_stays_refusal(body, faces))
                .or_else(|| curved_refusal(body, faces, m))
                .unwrap_or(error),
            _ => error,
        };
        (error, undersides)
    })
}

/// What kind of surface face `f` of `body` is, in words.
fn surface_kind(body: &Body, f: usize) -> &'static str {
    use crate::offset::Surf;
    match crate::offset::surf_of(body, f) {
        Some(Surf::Plane { .. }) => "a plane",
        Some(Surf::Cylinder { .. }) => "a cylinder",
        Some(Surf::Sphere { .. }) => "a sphere",
        Some(Surf::Cone { .. }) => "a cone",
        Some(Surf::Torus { .. }) => "a torus (as a fillet or round often is)",
        _ => "a free-form (spline) face",
    }
}

/// The radius a face rounds with: a cylinder's, a ball's, or a torus's tube.
fn round_radius(body: &Body, f: usize) -> Option<f64> {
    use crate::offset::Surf;
    match crate::offset::surf_of(body, f)? {
        Surf::Cylinder { r, .. } | Surf::Sphere { r, .. } | Surf::Torus { r, .. } => Some(r),
        _ => None,
    }
}

fn is_plane(body: &Body, f: usize) -> bool {
    matches!(crate::offset::surf_of(body, f), Some(crate::offset::Surf::Plane { .. }))
}

/// A curved face left out of a picked chain that carries it on: it meets a picked face tangentially
/// along their edge, and is no wider a round than the picked ones (a curved wall a round is
/// tangent to is not one of them). As `(f, by)`, the lowest first.
fn next_in_chain(body: &Body, del: &BTreeSet<usize>) -> Option<(usize, usize)> {
    // A free-form round has no radius to compare by, so the picked ones that have one decide.
    let picked: Vec<f64> = del.iter().filter_map(|&d| round_radius(body, d)).collect();
    let alike = |f: usize| round_radius(body, f).is_none_or(|a| picked.is_empty() || picked.iter().any(|b| (a - b).abs() <= 1e-6 * a.max(1.0)));
    let topology = body.topology();
    let mut found: BTreeSet<(usize, usize, usize)> = BTreeSet::new();
    for &d in del {
        for (e, _) in topology.face_edge_loops(d).unwrap_or_default().into_iter().flatten() {
            let e = e as usize;
            found.extend(topology.edge_faces(e).into_iter().filter(|&f| !del.contains(&f) && !is_plane(body, f) && alike(f)).map(|f| (f, d, e)));
        }
    }
    found.into_iter().find(|&(_, _, e)| crate::blend::smooth_joins(body, &[e]).is_ok_and(|s| s.first() == Some(&true))).map(|(f, d, _)| (f, d))
}

/// A gap the neighbours do not close (`why`, scx's refusal) explained by the lowest curved
/// neighbour `f` of a picked face `by`: a planar pick needs planar neighbours to heal; a curved
/// pick is most likely part of a tangent chain of rounds. Of a chain already picked, the round that
/// carries it on is named, and no other (main #31702). `None` when every neighbour is planar.
fn curved_refusal(body: &Body, faces: &[usize], why: &str) -> Option<KernelError> {
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    let topology = body.topology();
    let mut found: BTreeSet<(usize, usize)> = BTreeSet::new();
    for &d in &del {
        for lp in topology.face_edge_loops(d).unwrap_or_default() {
            for (e, _) in lp {
                for f in topology.edge_faces(e as usize) {
                    if !del.contains(&f) && !matches!(crate::offset::surf_of(body, f), Some(crate::offset::Surf::Plane { .. })) {
                        found.insert((f, d));
                    }
                }
            }
        }
    }
    let first = found.into_iter().next()?;
    // Two or more faces, none planar: a chain of rounds.
    let chain = del.len() >= 2 && !del.iter().any(|&d| is_plane(body, d));
    let next = chain.then(|| next_in_chain(body, &del)).flatten();
    let (f, by) = next.unwrap_or(first);
    let reason = if is_plane(body, by) {
        "healing this selection requires planar neighbours to close the gap. If a feature created the selected face, edit that feature in the timeline".to_owned()
    } else if next.is_some() {
        format!(
            "face {f} may be a round or chamfer of this chain too: include it, or take off the feature that made the selected faces in the timeline"
        )
    } else if chain {
        // Several curved faces are already picked: asking for "all the round faces" would be a
        // guess (they may be all there are), so say what is known: nothing could be removed.
        "no round or chamfer could be taken off with this selection; take off the feature that made the selected faces in the timeline".to_owned()
    } else {
        format!(
            "to remove a tangent chain of rounds, select all the round faces. Include face {f} if it should go too, or take off the feature that made it in the timeline"
        )
    };
    let why = why.strip_prefix("Delete Face: ").unwrap_or(why);
    Some(fail(format!("face {by} ({}), borders face {f}, {}: {reason} ({why})", surface_kind(body, by), surface_kind(body, f))))
}

/// Why [`delete_faces_grown`] deleted faces beyond the pick (main's
/// `solidcraft_kernel_api::op_values::Growth`; the port's kernel API has no `op_values`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Growth {
    /// The other pieces of a picked curved face, which the body holds as several faces on one
    /// surface: a round opened by a later cut and parted along its surface's seam.
    Continued,
    /// Faces whose every edge borders the pick: a blind hole's floor when its wall is picked.
    Enclosed,
    /// Neighbours the heal shrinks to nothing: the rest of a wedge or tetra, the other wall of
    /// a notch.
    Emptied,
    /// Faces the pick leaves standing with at most one other face to meet, along an open row of
    /// edges: the last side of a wall whose top, ends and other side are picked. A face that keeps
    /// a closed rim (a hole's chamfer, a pin's wall) is none of these (decision 245).
    Stranded,
    /// The rest of a boss or pocket that what is left of it cannot close round: a box boss
    /// short of a side or its top.
    Lump,
    /// The underside of a boss or post that hangs over the edge of the face it stands on, its top
    /// and sides picked (scx PF9090).
    Underside,
}

/// A Delete Face that may delete more than the pick: the healed body (history over `[body]`) and
/// the faces of the input deleted beyond the pick, with why. `added` is empty when the pick
/// healed on its own.
#[derive(Clone, Debug)]
pub struct Grown {
    pub body: Body,
    pub added: Vec<usize>,
    pub growth: Option<Growth>,
}

/// [`delete_faces`], and where it refuses, the pick grown by the first rule whose larger
/// selection heals. The plain pick always runs first and its result is the answer, so no
/// selection that heals on its own changes; if no rule heals, the plain refusal stands.
pub fn delete_faces_grown(body: &Body, faces: &[usize]) -> Result<Grown> {
    grown(body, faces, false)
}

/// [`delete_faces_grown`] for the solid that picked faces stand for ([`crate::face_set_tool`]): a
/// face that keeps a closed rim goes too, as nothing is taken off the body there. The chamfer of a
/// hole whose wall is picked is copied with it.
pub(crate) fn delete_faces_grown_whole(body: &Body, faces: &[usize]) -> Result<Grown> {
    grown(body, faces, true)
}

fn grown(body: &Body, faces: &[usize], closed_rims_too: bool) -> Result<Grown> {
    let (refused, undersides) = match healed_or_undersides(body, faces) {
        Ok(body) => return Ok(Grown { body, added: Vec::new(), growth: None }),
        Err(refused) => refused,
    };
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    if body.is_mesh() || del.iter().any(|f| *f >= body.face_count()) {
        return Err(refused);
    }
    // The undersides scx names go first: it has seen that the pick lacks them.
    if let Some((body, added)) = with_undersides(body, &del, undersides) {
        return Ok(Grown { body, added, growth: Some(Growth::Underside) });
    }
    // Each rule gives the larger selections to try, in order; the first that heals wins.
    let continued = || vec![other_pieces(body, &del)];
    let enclosed = || vec![enclosed_faces(body, &del)];
    let emptied = || emptied_rounds(body, &del);
    let stranded = || {
        if !refused.to_string().contains(OPEN_GAP) {
            return Vec::new();
        }
        let LeftOver { open, closed } = left_over_faces(body, &del);
        if closed_rims_too { vec![open.into_iter().chain(closed).collect()] } else { vec![open] }
    };
    // A pin's wall is all that is left of it, and keeps its rim: it stays, as above.
    let lump = || {
        let rest = fallen_lump(body, &del);
        let stays = !closed_rims_too && left_over_faces(body, &del).closed.iter().any(|f| rest.contains(f));
        if stays { Vec::new() } else { vec![rest] }
    };
    // The faces an open-gap refusal names are tried before the corner solve's guess: the
    // refusal has already healed with them.
    let rules: [(Growth, &dyn Fn() -> Vec<Vec<usize>>); 5] = [
        (Growth::Continued, &continued),
        (Growth::Enclosed, &enclosed),
        (Growth::Stranded, &stranded),
        (Growth::Emptied, &emptied),
        (Growth::Lump, &lump),
    ];
    for (growth, sets) in rules {
        for added in sets() {
            if added.is_empty() {
                continue;
            }
            let with: Vec<usize> = del.iter().chain(&added).copied().collect();
            if let Ok(body) = delete_faces(body, &with) {
                return Ok(Grown { body, added, growth: Some(growth) });
            }
        }
    }
    Err(refused)
}

/// The heal of `del` with the `undersides` its refusal names, and the faces added. scx names those
/// round the first gap that fails only, so where several posts lack theirs it is asked again after
/// each, once a post. `None` where the heal is refused for anything else.
fn with_undersides(body: &Body, del: &BTreeSet<usize>, mut undersides: Vec<usize>) -> Option<(Body, Vec<usize>)> {
    let (mut with, mut added) = (del.clone(), Vec::new());
    loop {
        undersides.retain(|&f| with.insert(f));
        // Nothing new to add: the refusal is another. Each turn adds a face, so there is an end.
        if undersides.is_empty() {
            return None;
        }
        added.append(&mut undersides);
        let selection: Vec<usize> = with.iter().copied().collect();
        match heal_selection(body, &selection) {
            Ok(healed) => return Some((healed, added)),
            Err(refusal) => undersides = refusal.undersides,
        }
    }
}

/// The faces [`Growth::Emptied`] adds, round by round: at most 3 rounds, each adding the flat
/// neighbours that closing the gap of the selection so far leaves with fewer than three corners
/// ([`scx_local::emptied_rounds`]). None where that cannot be worked out.
fn emptied_rounds(body: &Body, del: &BTreeSet<usize>) -> Vec<Vec<usize>> {
    let Ok((scx, ids)) = picked_in_scx(body, del) else { return Vec::new() };
    match with_cx(|cx| scx_local::emptied_rounds(scx, &ids, cx)) {
        Ok(rounds) => rounds.iter().map(|added| indices(body, added)).collect(),
        Err(e) => {
            log::debug!("Delete Face grown by Emptied: {e:?} (faces {del:?} of {})", body.face_count());
            Vec::new()
        }
    }
}

/// The rest of the boss or pocket the picks are on, where what is left of it cannot stand
/// ([`Growth::Lump`]): its faces across edges from the picks, bounded by whole inner loops of faces
/// outside it, where they no longer close round ([`scx_local::fallen_lump`]). None otherwise: a face
/// is never deleted that the rule cannot justify.
fn fallen_lump(body: &Body, del: &BTreeSet<usize>) -> Vec<usize> {
    let Ok((scx, ids)) = picked_in_scx(body, del) else { return Vec::new() };
    scx_local::fallen_lump(scx, &ids).map_or_else(Vec::new, |added| indices(body, &added))
}

/// The body and the faces `del` of it as scx holds them.
fn picked_in_scx<'a>(body: &'a Body, del: &BTreeSet<usize>) -> Result<(&'a scx_brep::Brep, Vec<FaceId>)> {
    Ok((body.scx()?, del.iter().map(|&f| body.face_id(f)).collect::<Result<_>>()?))
}

/// The indices of scx's `faces` in `body`; none where one of them is not the body's, as a
/// selection short of a face is not the rule's.
fn indices(body: &Body, faces: &[FaceId]) -> Vec<usize> {
    faces.iter().map(|&f| body.face_index(f)).collect::<Option<_>>().unwrap_or_default()
}

/// The edges (indices) of each face of `body`.
fn all_face_edges(body: &Body) -> Vec<Vec<u32>> {
    (0..body.face_count()).map(|f| crate::offset::face_edges(body, f)).collect()
}

/// The faces [`Growth::Continued`] adds, for a pick of curved faces only: those that run on from
/// a picked one, or from one added, on the same surface with the same side out
/// ([`crate::offset::with_same_surface`]). A line the user split a face along
/// ([`Body::split_keep`]) is not crossed.
fn other_pieces(body: &Body, del: &BTreeSet<usize>) -> Vec<usize> {
    if del.iter().any(|&f| is_plane(body, f)) {
        return Vec::new();
    }
    let picked: Vec<usize> = del.iter().copied().collect();
    let mut added = crate::offset::with_same_surface(body, &picked);
    added.retain(|f| !del.contains(f));
    added.sort_unstable();
    added
}

/// Faces left with no edge on the rest of the body once `del` goes: every edge of theirs is
/// shared with a face of `del`. Only faces with no other neighbour, so it cannot spread.
fn enclosed_faces(body: &Body, del: &BTreeSet<usize>) -> Vec<usize> {
    let face_edges = all_face_edges(body);
    let mut owners: HashMap<u32, Vec<usize>> = HashMap::new();
    for (f, edges) in face_edges.iter().enumerate() {
        for e in edges {
            owners.entry(*e).or_default().push(f);
        }
    }
    (0..face_edges.len())
        .filter(|f| !del.contains(f))
        .filter(|&f| {
            let edges = &face_edges[f];
            !edges.is_empty() && edges.iter().all(|e| owners.get(e).is_some_and(|fs| fs.iter().any(|g| *g != f && del.contains(g))))
        })
        .collect()
}

/// The refusal for an open gap, naming the faces to add where the selection leaves faces
/// standing with at most one other face to meet (the last side of a wall whose top, ends and
/// other side are selected, #23699): nothing can close such a face, but with it in the selection
/// the rest heals. A face is named only once the heal with it has been tried and works;
/// [`delete_faces`] never takes away a face that was not picked ([`delete_faces_grown`] takes
/// these, [`Growth::Stranded`]). `None` keeps the plain refusal.
fn open_gap_with_faces_to_add(body: &Body, faces: &[usize]) -> Option<KernelError> {
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    let stranded = left_over_faces(body, &del).open;
    if stranded.is_empty() {
        return None;
    }
    let with: Vec<usize> = del.iter().chain(&stranded).copied().collect();
    heal_selection(body, &with).ok()?;
    let points =
        stranded.iter().map(|&f| crate::surface_untrim::face_point(body, f).map(crate::text::point_text)).collect::<Result<Vec<_>>>().ok()?;
    let (which, them) = if points.len() == 1 { ("the face at", "it") } else { ("the faces at", "them") };
    Some(fail(format!(
        "{OPEN_GAP}: the selection leaves {which} {} with nothing to close against. Select {them} too, and the rest heals",
        points.join(", ")
    )))
}

/// The refusal of an open gap beside a face that keeps a closed rim ([`LeftOver::closed`]) and that
/// the kernel can't carry on over the gap: the chamfer, round or countersink of a hole whose wall is
/// picked, the wall of a pin whose top is. It names the first such face with its place. Such a face
/// is never taken along (decision 245); it is said to go only where the heal with it works. `None`
/// keeps the plain refusal.
fn rim_that_stays_refusal(body: &Body, faces: &[usize]) -> Option<KernelError> {
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    let LeftOver { open, closed } = left_over_faces(body, &del);
    if closed.is_empty() {
        return None;
    }
    let with: Vec<usize> = del.iter().chain(&open).chain(&closed).copied().collect();
    heal_selection(body, &with).ok()?;
    let (named, places): (Vec<String>, Vec<_>) =
        closed.iter().chain(&open).map(|&f| face_in_words(body, f, crate::surface_untrim::face_point(body, f).ok())).unzip();
    let (which, it, goes) = match named.as_slice() {
        [one] => (one.clone(), "it", "it"),
        [rest @ .., last] => (format!("{} and {last}", rest.join(", ")), "them", "they"),
        [] => return None,
    };
    let refusal = fail(format!("{OPEN_GAP}: {which} can't be carried on to close it. Select {it} too if {goes} should go"));
    Some(match places.into_iter().flatten().next() {
        Some(at) => refusal.at(at),
        None => refusal,
    })
}

/// The faces a selection leaves bordering it with at most one other face to meet, by the edges they
/// keep: those they share with faces that stay.
struct LeftOver {
    /// The edges it keeps are open rows with loose ends, as the foot of a wall's last side: nothing
    /// is left there for the face to close against. Or it keeps none at all.
    open: Vec<usize>,
    /// Some of the edges it keeps close into a loop: the face is a whole chamfer, round, wall, bore
    /// or floor of its own, which may have been meant to stay.
    closed: Vec<usize>,
}

/// The faces `del` leaves bordering it with at most one other face to meet.
fn left_over_faces(body: &Body, del: &BTreeSet<usize>) -> LeftOver {
    let topology = body.topology();
    let mut out = LeftOver { open: Vec::new(), closed: Vec::new() };
    for (f, edges) in all_face_edges(body).into_iter().enumerate().filter(|(f, _)| !del.contains(f)) {
        let across: Vec<(u32, Vec<usize>)> =
            edges.into_iter().map(|e| (e, topology.edge_faces(e as usize).into_iter().filter(|g| *g != f).collect())).collect();
        let met: BTreeSet<usize> = across.iter().flat_map(|(_, on)| on).copied().filter(|g| !del.contains(g)).collect();
        if met.len() > 1 || !across.iter().any(|(_, on)| on.iter().any(|g| del.contains(g))) {
            continue;
        }
        let kept: Option<Vec<[u32; 2]>> =
            across.iter().filter(|(_, on)| on.iter().any(|g| met.contains(g))).map(|(e, _)| topology.edge_vertices(*e as usize)).collect();
        // An edge whose ends can't be read proves nothing open, so the face stays.
        if kept.is_some_and(|kept| all_open_rows(&kept)) { out.open.push(f) } else { out.closed.push(f) }
    }
    out
}

/// Whether every connected row of these edges, each by its two end vertices, has loose ends: a
/// vertex met an odd number of times. An edge that ends where it starts is a loop by itself. True for
/// no edges.
fn all_open_rows(edges: &[[u32; 2]]) -> bool {
    let mut left: Vec<[u32; 2]> = edges.to_vec();
    while let Some(first) = left.pop() {
        let mut met: HashMap<u32, usize> = HashMap::new();
        let mut row = vec![first];
        while let Some(edge) = row.pop() {
            for v in edge {
                *met.entry(v).or_default() += 1;
                let (on, rest) = left.into_iter().partition::<Vec<_>, _>(|e| e.contains(&v));
                row.extend(on);
                left = rest;
            }
        }
        if met.values().all(|n| n % 2 == 0) {
            return false;
        }
    }
    true
}

/// A length or coordinate for a message: to a thousandth, without trailing zeros or `-0`.
fn number_in_words(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { "0".to_string() } else { format!("{r}") }
}

/// Face `f` as a user finds it in the view: the kind of surface, which way a flat face looks,
/// and `point`, a point inside its edges, in millimetres, where the body could give one; with
/// that point as the place of the refusal that says it.
fn face_in_words(body: &Body, f: usize, point: Option<solidcraft_values::Vec3>) -> (String, Option<crate::failure::location::Placed>) {
    use crate::FaceSurface as Surf;
    let kind = match crate::face_surface(body, f) {
        Some(Surf::Plane { normal: n, .. }) => {
            let axis = [(n.x, "X", "", ""), (n.y, "Y", "", ""), (n.z, "Z", " (up)", " (down)")]
                .into_iter()
                .find(|(c, ..)| c.abs() > 1.0 - 1e-9)
                .map(|(c, name, up, down)| if c > 0.0 { format!("+{name}{up}") } else { format!("-{name}{down}") });
            let facing = axis.unwrap_or_else(|| format!("({}, {}, {})", number_in_words(n.x), number_in_words(n.y), number_in_words(n.z)));
            format!("the flat face facing {facing}")
        }
        Some(Surf::Cylinder { .. }) => "the cylindrical face".to_string(),
        Some(Surf::Sphere { .. }) => "the spherical face".to_string(),
        Some(Surf::Cone { .. }) => "the conical face".to_string(),
        Some(Surf::Torus { .. }) => "the round (torus) face".to_string(),
        None => "the free-form face".to_string(),
    };
    match point {
        Some(p) => {
            let (words, at) = crate::failure::location::place(
                format!("{kind} at ({}, {}, {})", number_in_words(p.x), number_in_words(p.y), number_in_words(p.z)),
                crate::failure::location::Site::point(p),
            );
            (words, Some(at))
        }
        None => (kind, None),
    }
}

/// The faces a delete of `del` leaves with no edges, which it does not take: every edge of each is
/// shared with deleted faces only.
fn left_with_no_edges(body: &Body, del: &BTreeSet<usize>) -> Vec<usize> {
    let around: Vec<Vec<usize>> = (0..body.face_count()).map(|f| crate::face_edge_indices(body, f)).collect();
    let mut faces_of: std::collections::BTreeMap<usize, BTreeSet<usize>> = std::collections::BTreeMap::new();
    for (f, edges) in around.iter().enumerate() {
        for &e in edges {
            faces_of.entry(e).or_default().insert(f);
        }
    }
    let taken = |f: usize, e: &usize| faces_of.get(e).is_some_and(|on| on.iter().any(|g| *g != f) && on.iter().all(|g| *g == f || del.contains(g)));
    around
        .iter()
        .enumerate()
        .filter(|(f, edges)| !del.contains(f) && !edges.is_empty() && edges.iter().all(|e| taken(*f, e)))
        .map(|(f, _)| f)
        .collect()
}

/// The refusal of a selection that would leave the faces `stranded`, which it does not take, with
/// no edges: names each in words ([`face_in_words`]) and says what to pick instead (#34320). Its place
/// is the first of them.
fn loses_its_boundary(body: &Body, stranded: &[usize]) -> KernelError {
    let (faces, places): (Vec<String>, Vec<_>) =
        stranded.iter().map(|&f| face_in_words(body, f, crate::surface_untrim::face_point(body, f).ok())).unzip();
    let (named, them, it, it_is) = match faces.as_slice() {
        [one] => (one.clone(), "that face", "it", "it is"),
        [rest @ .., last] => (format!("{} and {last}", rest.join(", ")), "those faces", "them", "they are"),
        [] => (String::new(), "that face", "it", "it is"),
    };
    let refusal = fail(format!(
        "{named} would be left with no edges, because every face around {it} is deleted and {it_is} not. \
         Add {them} to the selection, keep a face next to {it}, or delete the whole body instead"
    ));
    match places.into_iter().flatten().next() {
        Some(at) => refusal.at(at),
        None => refusal,
    }
}

/// Why a selection does not heal, and the faces scx names as the undersides it leaves out
/// ([`DeleteRefusal::LeavesUnderside`]; none for any other refusal).
struct Refusal {
    error: KernelError,
    undersides: Vec<usize>,
}

impl From<KernelError> for Refusal {
    fn from(error: KernelError) -> Self {
        Self { error, undersides: Vec::new() }
    }
}

fn heal_selection(body: &Body, faces: &[usize]) -> std::result::Result<Body, Refusal> {
    body.require_brep("Delete Face")?;
    let n = body.face_count();
    if faces.is_empty() {
        return Err(Refusal::from(fail("no faces given")));
    }
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    if let Some(bad) = del.iter().find(|f| **f >= n) {
        return Err(Refusal::from(fail(format!("there is no face {bad} (the body has {n})"))));
    }
    if del.len() >= n {
        return Err(Refusal::from(fail(
            "that would delete every face of the body: to remove the body, select the body itself (not its faces) and delete it",
        )));
    }
    let ids: Vec<FaceId> = del.iter().map(|&f| body.face_id(f)).collect::<Result<_>>()?;
    let done = with_cx(|cx| {
        scx_blend::delete_faces_past_later_round(body.scx()?, &ids, cx).map_err(|e| {
            // A stop is a stop; any refusal of a selection that strands a face is that face's.
            let stranded = if matches!(e, LocalError::Stopped) { Vec::new() } else { left_with_no_edges(body, &del) };
            let undersides = match &e {
                LocalError::Refused(LocalRefusal::Delete(DeleteRefusal::LeavesUnderside { faces })) if stranded.is_empty() => {
                    faces.iter().filter_map(|f| body.face_index(*f)).collect()
                }
                _ => Vec::new(),
            };
            let error = if stranded.is_empty() { refused(body, e) } else { loses_its_boundary(body, &stranded) };
            Refusal { error, undersides }
        })
    })?;
    crate::scx::warned::say_all("Delete Face", Some(body), &done.report.warnings);
    let healed = Body::held(made(done.body, &done.changes, &[body.scx_held()?]).map_err(KernelError::from)?);
    Ok(healed.inherit_split_lines(&[body]).inherit_regularization_protection(body))
}

/// scx's refusal of a delete of `body`'s faces in Delete Face's words, naming the faces whose
/// gap does not close by their numbers, counted from 1 (behaviour decision 98).
fn refused(body: &Body, e: LocalError) -> KernelError {
    match e {
        LocalError::Refused(LocalRefusal::Delete(DeleteRefusal::GapDoesNotClose { why, faces })) => {
            let named: Vec<String> =
                faces.iter().filter_map(|f| body.face_index(*f)).map(|i| solidcraft_values::numbering::shown(i).to_string()).collect();
            let left = match named.len() {
                0 => String::new(),
                1 => format!(" (the gap left by face {} cannot close)", named[0]),
                _ => format!(" (the gap left by faces {} cannot close)", named.join(", ")),
            };
            fail(format!("{why:?}: {OPEN_GAP}{left}"))
        }
        LocalError::Refused(LocalRefusal::Delete(DeleteRefusal::PatchIntersectsFace { face })) => {
            let named = body.face_index(face).map(|i| format!(" (face {})", solidcraft_values::numbering::shown(i))).unwrap_or_default();
            fail(format!("{RUNS_THROUGH_THE_REST}{named}"))
        }
        LocalError::Refused(LocalRefusal::Delete(DeleteRefusal::LeavesUnderside { faces })) => {
            leaves_underside(body, &faces.iter().filter_map(|f| body.face_index(*f)).collect::<Vec<_>>())
        }
        // [`curved_refusal`] names the round that carries the chain on.
        LocalError::Refused(LocalRefusal::Delete(DeleteRefusal::IncompleteChain { .. })) => {
            fail(format!("{OPEN_GAP}: the selected rounds run on into a round that is not selected"))
        }
        LocalError::Refused(LocalRefusal::Delete(DeleteRefusal::LaterRoundCorner { face, by })) => corner_patch_refusal(body, by, face),
        LocalError::Refused(why) => fail(format!("{why:?}")),
        LocalError::Stopped => KernelError::Failed("Delete Face: cancelled".into()),
        // scx PF9761: a chamfer across a round's end takes its flat end with it only where both faces
        // beside the flat cover it.
        LocalError::Unsupported(scx_local::LocalCause::Delete(scx_local::DeleteUnsupported::BevelEndStays { face, by })) => {
            let named =
                |f: FaceId| body.face_index(f).map_or_else(|| "a face".to_owned(), |f| format!("face {}", solidcraft_values::numbering::shown(f)));
            fail(format!(
                "{} is the flat end of the chamfer {}, and the faces beside it don't reach over it once the chamfer is gone. Pick the flat too, or take the chamfer off in the timeline",
                named(face),
                named(by)
            ))
        }
        // The new edges beside the gap run into one another at a corner in a way scx does not close.
        LocalError::Unsupported(scx_local::LocalCause::Delete(
            scx_local::DeleteUnsupported::Junction { vertex } | scx_local::DeleteUnsupported::Pinched { vertex },
        )) => {
            const HOW: &str =
                "in a way that can't be closed yet. Try picking the other faces at that corner too, or take the feature off in the timeline";
            match body.scx().ok().and_then(|b| b.vertex(vertex).map(|v| v.point())) {
                Some(p) => KernelError::Failed(format!("Delete Face: the faces beside the gap meet at ({:.3}, {:.3}, {:.3}) {HOW}", p.x, p.y, p.z))
                    .at(crate::failure::location::Site::at([p.x, p.y, p.z])),
                None => KernelError::Failed(format!("Delete Face: the faces beside the gap meet {HOW}")),
            }
        }
        LocalError::Unsupported(why) => KernelError::Failed(format!("Delete Face: not supported yet: {why:?}")),
        e => KernelError::Failed(format!("Delete Face: {e}")),
    }
}

/// The refusal of a selection that hangs over the edge of the face it stands on and lacks its
/// `undersides`: names each in words, its place the first of them.
fn leaves_underside(body: &Body, undersides: &[usize]) -> KernelError {
    let (faces, places): (Vec<String>, Vec<_>) =
        undersides.iter().map(|&f| face_in_words(body, f, crate::surface_untrim::face_point(body, f).ok())).unzip();
    let (named, it) = match faces.as_slice() {
        [] => return fail("the selected faces hang over the edge of the face they stand on, and their underside is not selected. Select it too"),
        [one] => (one.clone(), "it"),
        [rest @ .., last] => (format!("{} and {last}", rest.join(", ")), "them"),
    };
    let refusal = fail(format!(
        "the selected faces hang over the edge of the face they stand on, and their underside is not selected: {named}. Select {it} too"
    ));
    match places.into_iter().flatten().next() {
        Some(at) => refusal.at(at),
        None => refusal,
    }
}

/// The refusal for a round `by` that ends in face `patch`, the corner patch of a later round,
/// which could not be taken off and put back for the round's sharp edge.
fn corner_patch_refusal(body: &Body, by: FaceId, patch: FaceId) -> KernelError {
    let (at, patch) = (body.face_index(by), body.face_index(patch));
    let named = |f: Option<usize>| f.map_or_else(|| "a face".to_owned(), |f| format!("face {}", solidcraft_values::numbering::shown(f)));
    let kind = at.map(|f| format!(" ({})", surface_kind(body, f))).unwrap_or_default();
    let by = named(at);
    fail(format!(
        "{by}{kind} ends in {}, the corner of a round made after it, and Delete Face could not rebuild that corner for a sharp edge. Take off the later round in the timeline first, or the feature that made {by}",
        named(patch)
    ))
}

#[cfg(test)]
mod tests {
    use solidcraft_geom::prelude::*;
    use solidcraft_math::det::DetMath as _;
    use solidcraft_values::Vec3;

    use super::delete_faces;
    use crate::{BoolOp, HalfSpace, boolean, box_solid, chamfer, convex_polyhedron, cylinder, fillet};

    fn volume(b: &crate::Body) -> f64 {
        b.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().volume
    }

    /// The faces of `b` with every triangle corner passing `keep`.
    fn faces_where(b: &crate::Body, keep: impl Fn(Vec3) -> bool) -> Vec<usize> {
        let m = b.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap();
        let n = m.tri_face.iter().max().map(|x| *x as usize + 1).unwrap_or(0);
        (0..n)
            .filter(|f| {
                m.triangles.iter().zip(&m.tri_face).filter(|(_, x)| **x as usize == *f).all(|(t, _)| {
                    // The centre too: a planar face meshed from its boundary points alone has
                    // every corner on its rim.
                    let tri = m.tri(t).unwrap();
                    let centre = (tri[0] + tri[1] + tri[2]) / 3.0;
                    tri.iter().all(|p| keep(*p)) && keep(centre)
                })
            })
            .collect()
    }

    /// The flat end of a chamfer that has to stay (scx PF9761) is named with its chamfer, by the numbers the user
    /// sees, and what to do is said.
    #[test]
    fn a_flat_end_that_stays_is_named_with_its_chamfer() {
        let b = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let (face, by) = (b.face_id(1).unwrap(), b.face_id(4).unwrap());
        let said = super::refused(&b, scx_local::DeleteUnsupported::BevelEndStays { face, by }.into()).to_string();
        assert!(said.contains("face 2 is the flat end of the chamfer face 5, and the faces beside it don't reach over it"), "{said}");
        assert!(said.contains("Pick the flat too, or take the chamfer off in the timeline"), "{said}");
    }

    #[test]
    fn delete_split_rim_keeps_both_supports_and_records_their_sharp_meeting() {
        use crate::history::{Change, EdgeOrigin, FaceOrigin};
        use std::collections::BTreeSet;

        let ball = crate::sphere(Vec3::ZERO, 5.0).unwrap();
        let upper = box_solid(Vec3::new(-6.0, -6.0, 0.0), Vec3::new(6.0, 6.0, 6.0)).unwrap();
        let half = boolean(&ball, &upper, BoolOp::Intersect).unwrap().unwrap();
        let rim = crate::tangent_chain(&half, &[Vec3::new(0.0, 5.0, 0.0)]).unwrap();
        let rounded = fillet(&half, &rim, 1.0).unwrap();
        let names = &rounded.history().unwrap().faces;
        let rounds: Vec<_> =
            names.iter().enumerate().filter(|(_, f)| f.origins.iter().any(|o| matches!(o, FaceOrigin::Edge { .. }))).map(|(i, _)| i).collect();
        // solidcore split the rim in two at the sphere's seam; scx's rim is one closed edge, so
        // its round may be one face.
        assert!(matches!(rounds.len(), 1 | 2), "{rounds:?}");
        // A body imported without a feature tree still carries both original support faces.
        let input = rounded.clone().without_history();
        let supports: BTreeSet<_> = (0..input.face_count()).filter(|i| !rounds.contains(i)).collect();
        // Every round picked, one of them twice.
        let picks: Vec<usize> = rounds.iter().rev().copied().chain(rounds.last().copied()).collect();
        let healed = delete_faces(&input, &picks).unwrap();
        let history = healed.history().unwrap();
        let kept: BTreeSet<_> = history
            .faces
            .iter()
            .map(|f| {
                assert_eq!(f.change, Change::Modified);
                let [FaceOrigin::Face { operand: 0, face }] = f.origins[..] else { panic!("lost a rim support: {f:?}") };
                face
            })
            .collect();
        assert_eq!(kept, supports);
        assert!(history.edges.iter().any(|e| matches!(e.origins.as_slice(), [EdgeOrigin::Meet { .. }])));
    }

    /// A stopped removal of a round beside a curved face returns its own "cancelled" failure,
    /// not the planar healer's refusal.
    #[test]
    fn a_stopped_round_removal_beside_a_cylinder_keeps_its_own_error() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let boss = cylinder(Vec3::new(20.0, 15.0, 5.0), Vec3::Z, 5.0, 8.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let rounded = fillet(&bossed, &[Vec3::new(25.0, 15.0, 5.0)], 1.0).unwrap();
        let record = rounded.clone();
        let round: Vec<usize> = (0..record.face_count())
            .filter(|&f| {
                !matches!(crate::offset::surf_of(&record, f), Some(crate::offset::Surf::Plane { .. } | crate::offset::Surf::Cylinder { .. }))
            })
            .collect();
        assert_eq!(round.len(), 1, "{round:?}");
        let stop = crate::Stop::new();
        stop.stop();
        let err = stop.within(|| delete_faces(&rounded, &round)).unwrap_err();
        assert!(matches!(&err, crate::KernelError::Failed(why) if why.contains("cancelled")), "{err}");
    }

    fn step_roundtrip(body: &crate::Body) -> crate::Body {
        let step = crate::step_export(&[body], "SolidCraft").unwrap();
        crate::step_import(&step).unwrap().bodies.remove(0).body
    }

    fn picked_faces(body: &crate::Body, samples: &[Vec3]) -> Vec<usize> {
        body.classify_points_with_normals(samples, None)
            .unwrap()
            .into_iter()
            .map(|hit| match hit {
                crate::points::ClassifiedPoint::On { face, .. } => face,
                other => panic!("expected a point on the face, got {other:?}"),
            })
            .collect()
    }

    #[test]
    fn delete_one_round_or_its_ball_corner_on_a_rounded_housing() {
        use solidcraft_geom::Vec3Geom;

        let origin = Vec3::new(11.0, -7.0, 4.0);
        let size = Vec3::new(36.0, 29.0, 24.0);
        let radius = 3.0;
        let block = box_solid(origin, origin + size).unwrap();
        let edges: Vec<_> = block.edges(0.001).unwrap().into_iter().map(|edge| edge.mid).collect();
        let rounded = fillet(&block, &edges, radius).unwrap();
        let input = rounded.clone().without_history();
        let strip_at = origin + Vec3::new(0.0, size.y / 2.0, 0.0);
        let remaining: Vec<_> = edges.into_iter().filter(|p| p.dist(strip_at) > 0.001).collect();
        assert_eq!(remaining.len(), 11);
        let control = fillet(&block, &remaining, radius).unwrap();

        let d = radius * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let strip = picked_faces(&input, &[strip_at + Vec3::new(d, 0.0, d)]);
        let healed = delete_faces(&input, &strip).unwrap();
        assert_eq!(healed.face_count(), control.face_count());
        assert!((healed.volume_at(1e-8).unwrap() - control.volume_at(1e-8).unwrap()).abs() < 1e-4);
        assert!(healed.edges(0.001).unwrap().iter().any(|edge| edge.mid.dist(strip_at) < 0.001));

        let d = radius * (1.0 - 1.0 / 3.0_f64.sqrt());
        let ball = picked_faces(&input, &[origin + Vec3::new(d, d, d)]);
        let healed = delete_faces(&input, &ball).unwrap();
        assert_eq!(healed.face_count() + 1, input.face_count());
        // The corner gains an octant of three intersecting cylinders less the ball octant.
        let gained = radius.det_powi(3) * (2.0 - 2.0_f64.sqrt() - std::f64::consts::PI / 6.0);
        assert!((healed.volume_at(1e-8).unwrap() - input.volume_at(1e-8).unwrap() - gained).abs() < 1e-4);
    }

    #[test]
    fn deleting_a_planar_cylinder_cap_explains_the_healing_limit() {
        let body = step_roundtrip(&cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap());
        let cap = picked_faces(&body, &[Vec3::new(0.0, 0.0, 20.0)])[0];
        let wall = picked_faces(&body, &[Vec3::new(6.0, 8.0, 10.0)])[0];

        let Err(crate::KernelError::Invalid(why)) = delete_faces(&body, &[cap]) else {
            panic!("expected Delete Face to refuse healing a planar cylinder cap");
        };
        assert!(why.contains(&format!("face {cap} (a plane), borders face {wall}, a cylinder")), "{why}");
        assert!(why.contains("healing this selection requires planar neighbours"), "{why}");
        assert!(!why.contains("tangent chain"), "{why}");
    }

    #[test]
    fn delete_step_ball_root_grows_its_spherical_support_back_to_the_plate() {
        let plate = cylinder(Vec3::new(0.0, 0.0, -2.0), Vec3::Z, 8.0, 2.0).unwrap();
        let ball = crate::sphere(Vec3::new(0.0, 0.0, 1.0), 3.0).unwrap();
        let sharp = boolean(&plate, &ball, BoolOp::Union).unwrap().unwrap();
        let rim = crate::tangent_chain(&sharp, &[Vec3::new(0.0, 8.0_f64.sqrt(), 0.0)]).unwrap();
        let input = step_roundtrip(&fillet(&sharp, &rim, 1.0).unwrap());

        // The R1 round is centred at radius 4, height 1. At half height it covers this sphere point.
        let xy = (4.0 - 3.0_f64.sqrt() / 2.0) * std::f64::consts::FRAC_1_SQRT_2;
        // solidcore's round was two faces (the rim split at the seam); scx's rim is one closed
        // edge, its round one face: both picks may land on it.
        let mut rounds = picked_faces(&input, &[Vec3::new(xy, xy, 0.5), Vec3::new(-xy, -xy, 0.5)]);
        rounds.dedup();
        let sphere_point = Vec3::new(0.0, 35.0_f64.sqrt() / 2.0, 0.5);
        assert_eq!(input.classify_point(sphere_point).unwrap(), crate::PointClass::Inside);
        let healed = delete_faces(&input, &rounds).unwrap();
        assert_eq!(healed.classify_point(sphere_point).unwrap(), crate::PointClass::OnBoundary);

        // The plate contributes 128π volume and 152π exposed area. Its R3 spherical cap
        // stands 4 high, adding 80π/3 volume and 24π area.
        let measure = crate::measure(&healed).unwrap();
        let volume = 464.0 * std::f64::consts::PI / 3.0;
        let area = 176.0 * std::f64::consts::PI;
        assert!((measure.volume - volume).abs() <= 1e-8 * volume, "{}", measure.volume);
        assert!((measure.area - area).abs() <= 1e-8 * area, "{}", measure.area);
    }

    #[test]
    fn delete_open_rim_of_step_block_keeps_the_unselected_bore() {
        use crate::history::{Change, FaceOrigin};

        let block = box_solid(Vec3::ZERO, Vec3::new(20.0, 12.0, 8.0)).unwrap();
        let corners = fillet(&block, &[Vec3::new(20.0, 0.0, 4.0), Vec3::new(20.0, 12.0, 4.0)], 3.0).unwrap();
        let drill = cylinder(Vec3::new(10.0, 6.0, -1.0), Vec3::Z, 1.25, 10.0).unwrap();
        let drilled = boolean(&corners, &drill, BoolOp::Cut).unwrap().unwrap();
        let rim = crate::tangent_chain(&drilled, &[Vec3::new(10.0, 0.0, 8.0)]).unwrap();
        let rounded = fillet(&drilled, &rim, 1.0).unwrap();
        let input = step_roundtrip(&rounded);

        // Halfway around the R1 section, on each straight and around each R3 corner.
        // The turning section's centre is at radius 3 - 1 = 2 from the corner axis.
        let d = std::f64::consts::FRAC_1_SQRT_2;
        let turn = d * (2.0 + d);
        let top = 7.0 + d;
        let samples = [
            Vec3::new(10.0, 1.0 - d, top),
            Vec3::new(17.0 + turn, 3.0 - turn, top),
            Vec3::new(19.0 + d, 6.0, top),
            Vec3::new(17.0 + turn, 9.0 + turn, top),
            Vec3::new(10.0, 11.0 + d, top),
        ];
        let rounded_faces = picked_faces(&input, &samples);
        assert_eq!(rounded_faces.iter().collect::<std::collections::BTreeSet<_>>().len(), 5);
        let bore = [Vec3::new(10.0 + d * 1.25, 6.0 + d * 1.25, 4.0)];
        let bore_input = picked_faces(&input, &bore)[0];
        let healed = delete_faces(&input, &rounded_faces).unwrap();
        let bore_output = picked_faces(&healed, &bore)[0];
        let source = &healed.history().unwrap().faces[bore_output];
        assert_eq!(source.origins, [FaceOrigin::Face { operand: 0, face: bore_input }]);
        assert_eq!(source.change, Change::Kept);
        assert_eq!(healed.classify_point(Vec3::new(10.0, 6.0, 4.0)).unwrap(), crate::PointClass::Outside);
        assert_eq!(healed.classify_point(Vec3::new(10.0, 0.12, 7.88)).unwrap(), crate::PointClass::Inside);
    }

    #[test]
    fn deleting_ring_groove_faces_restores_the_shaft_and_tracks_both_supports() {
        use crate::history::{Change, FaceOrigin};

        let core = cylinder(Vec3::ZERO, Vec3::Z, 4.0, 20.0).unwrap();
        let collar = |z| cylinder(Vec3::new(0.0, 0.0, z), Vec3::Z, 5.0, 8.0).unwrap();
        let lower = boolean(&core, &collar(0.0), BoolOp::Union).unwrap().unwrap();
        let shaft = boolean(&lower, &collar(12.0), BoolOp::Union).unwrap().unwrap();
        let face_at = |r, z| shaft.nearest_face(Vec3::new(0.0, r, z)).unwrap().1;
        let selected = [face_at(4.5, 8.0), face_at(4.0, 10.0), face_at(4.5, 12.0)];
        let supports = [face_at(5.0, 4.0), face_at(5.0, 16.0)];

        let closed = delete_faces(&shaft, &selected).unwrap();
        assert_eq!(closed.face_count(), 3);
        assert!((closed.volume_at(1e-8).unwrap() - 500.0 * std::f64::consts::PI).abs() < 1e-6);
        let hist = closed.history().unwrap();
        let wall = closed.nearest_face(Vec3::new(0.0, 5.0, 10.0)).unwrap().1;
        assert_eq!(hist.faces[wall].change, Change::Merged);
        for support in supports {
            assert!(hist.faces[wall].origins.contains(&FaceOrigin::Face { operand: 0, face: support }));
        }
        for z in [0.0, 20.0] {
            let cap = closed.nearest_face(Vec3::new(0.0, 0.0, z)).unwrap().1;
            assert_eq!(hist.faces[cap].change, Change::Kept);
            assert_eq!(hist.faces[cap].origins, [FaceOrigin::Face { operand: 0, face: face_at(0.0, z) }]);
        }
    }

    /// A post of radius 4 under a cap of a ball of radius 5, the rim between them rounded 1. Taking
    /// the round away gives the sharp rim back, the circle of radius 4 at z = 6, and the volume.
    ///
    /// Test change: the round is one face. Only the walls' seams cross it, and scx no longer splits
    /// a round where its neighbour merely closes on itself (decision 144, PF7072, PF7158); main
    /// makes two of it here.
    #[test]
    fn deleting_a_round_between_curved_supports_restores_the_sharp_rim() {
        use crate::history::{EdgeOrigin, FaceOrigin};

        let post = cylinder(Vec3::ZERO, Vec3::Z, 4.0, 6.0).unwrap();
        let ball = crate::sphere(Vec3::new(0.0, 0.0, 3.0), 5.0).unwrap();
        let upper = box_solid(Vec3::new(-6.0, -6.0, 6.0), Vec3::new(6.0, 6.0, 12.0)).unwrap();
        let cap = boolean(&ball, &upper, BoolOp::Intersect).unwrap().unwrap();
        // Rotating the spherical cap splits its common rim with the post at the two seams.
        let cap = crate::transform(&cap, Vec3::ZERO, Vec3::ZERO, Vec3::Z, 1.5).unwrap();
        let sharp = boolean(&post, &cap, BoolOp::Union).unwrap().unwrap();
        let rim = crate::tangent_chain(&sharp, &[Vec3::new(0.0, 4.0, 6.0)]).unwrap();
        let rounded = fillet(&sharp, &rim, 1.0).unwrap();
        let rounds: Vec<_> = rounded
            .history()
            .unwrap()
            .faces
            .iter()
            .enumerate()
            .filter(|(_, f)| f.origins.iter().any(|o| matches!(o, FaceOrigin::Edge { .. })))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(rounds.len(), 1);

        let input = rounded.clone().without_history();
        let healed = delete_faces(&input, &rounds).unwrap();
        // A fillet-chain removal records a new sharp edge between the two surviving supports.
        let edges = &healed.history().unwrap().edges;
        assert!(edges.iter().any(|e| matches!(e.origins.as_slice(), [EdgeOrigin::Meet { .. }])));
        assert_eq!(healed.face_count(), sharp.face_count());
        // The R4 by 6 post contributes 96π and the R5 cap of height 2 contributes 52π/3.
        let expected = 340.0 * std::f64::consts::PI / 3.0;
        let actual = crate::measure_mass(&healed).unwrap().volume;
        assert!((actual - expected).abs() < 1e-7, "restored volume {actual}, expected {expected}");
        let all: Vec<usize> = (0..healed.edge_count()).collect();
        for (x, y) in [(4.0, 0.0), (2.4, 3.2), (0.0, 4.0), (-3.2, 2.4), (-4.0, 0.0), (-2.4, -3.2), (0.0, -4.0), (3.2, -2.4)] {
            let rim = crate::point_closest(Vec3::new(x, y, 6.0), &healed, crate::Members::Edges(&all)).unwrap().unwrap();
            assert!(rim.distance < 1e-9, "the sharp rim at ({x}, {y}): {}", rim.distance);
        }
    }

    #[test]
    fn issue1557_delete_closed_fillet_ring_keeps_the_floor() {
        let b = box_solid(Vec3::ZERO, Vec3::new(25.0, 25.0, 10.0)).unwrap();
        let picks = [Vec3::new(12.5, 0.0, 0.0), Vec3::new(25.0, 12.5, 0.0), Vec3::new(12.5, 25.0, 0.0), Vec3::new(0.0, 12.5, 0.0)];
        let rounded = fillet(&b, &picks, 2.0).unwrap();
        let record = rounded.clone();
        let rounds: Vec<usize> =
            (0..record.face_count()).filter(|i| !matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { .. }))).collect();
        assert_eq!(rounds.len(), 4);
        let restored = delete_faces(&rounded, &rounds).unwrap();
        assert_eq!(restored.face_count(), 6);
        assert_eq!(restored.unmeshed_faces(), 0);
        assert!((volume(&restored) - 6250.0).abs() < 1e-6);
        assert_eq!(restored.classify_point(Vec3::new(0.1, 0.1, 0.1)).unwrap(), crate::PointClass::Inside);
    }

    /// Test change (port, behaviour decision 98, APP-1): the refusal names the deleted face by its
    /// number counted from 1 ("face {f + 1}" for index f, the top or the bottom); main gave the
    /// index from 0.
    #[test]
    fn delete_fillet_chamfer_hole_and_boss_faces() {
        let sharp = 24000.0;
        let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
        // A fillet on a box edge: deleting it gives the sharp box back, exactly.
        let f = fillet(&b, &[Vec3::new(20.0, 30.0, 20.0)], 5.0).unwrap();
        assert!(volume(&f) < sharp - 1.0);
        let fi = faces_where(&f, |p| p.y > 25.0 - 1e-6 && p.z > 15.0 - 1e-6 && (p.y < 30.0 - 1e-9 || p.z < 20.0 - 1e-9));
        assert_eq!(fi.len(), 1, "{fi:?}");
        let back = delete_faces(&f, &fi).unwrap();
        assert!((volume(&back) - sharp).abs() < 1e-9 * sharp, "{}", volume(&back));
        assert_eq!(back.face_count(), 6);
        // A chamfer likewise.
        let c = chamfer(&b, &[Vec3::new(20.0, 30.0, 20.0)], 4.0).unwrap();
        let ci = faces_where(&c, |p| p.y > 26.0 - 1e-6 && p.z > 16.0 - 1e-6 && (p.y < 30.0 - 1e-9 || p.z < 20.0 - 1e-9));
        let back = delete_faces(&c, &ci).unwrap();
        assert!((volume(&back) - sharp).abs() < 1e-9 * sharp, "{}", volume(&back));
        // A through hole: deleting its wall fills it.
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 4.0, 12.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let wall = faces_where(&holed, |p| ((p.x - 20.0).det_hypot(p.y - 15.0) - 4.0).abs() < 1e-2);
        assert!(!wall.is_empty());
        let filled = delete_faces(&holed, &wall).unwrap();
        assert!((volume(&filled) - 12000.0).abs() < 1e-9 * 12000.0, "{}", volume(&filled));
        // A blind hole: its wall and floor.
        let drill = cylinder(Vec3::new(20.0, 15.0, 4.0), Vec3::Z, 3.0, 7.0).unwrap();
        let blind = boolean(&plate, &drill, BoolOp::Cut).unwrap().unwrap();
        let hole = faces_where(&blind, |p| (p.x - 20.0).det_hypot(p.y - 15.0) < 3.0 + 1e-3 && p.z > 4.0 - 1e-6);
        let filled = delete_faces(&blind, &hole).unwrap();
        assert!((volume(&filled) - 12000.0).abs() < 1e-9 * 12000.0, "{}", volume(&filled));
        // A boss on the plate: deleting its wall and top takes it off.
        let boss = cylinder(Vec3::new(10.0, 10.0, 10.0), Vec3::Z, 3.0, 5.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let bf = faces_where(&bossed, |p| p.z > 10.0 - 1e-9 && (p.x - 10.0).det_hypot(p.y - 10.0) < 3.0 + 1e-6);
        let off = delete_faces(&bossed, &bf).unwrap();
        assert!((volume(&off) - 12000.0).abs() < 1e-9 * 12000.0, "{}", volume(&off));
        // The top beside a round: the sides and the round run on upwards and never enclose the
        // gap, refused as an open gap (solidcore's words named the curved neighbour instead).
        let rounded = fillet(&b, &[Vec3::new(20.0, 30.0, 20.0)], 5.0).unwrap();
        let top = faces_where(&rounded, |p| (p.z - 20.0).abs() < 1e-9 && (p.y - 30.0).det_hypot(p.x - 20.0) > 5.0 + 1e-6);
        let top = top.first().copied().unwrap();
        let why = delete_faces(&rounded, &[top]).unwrap_err().to_string();
        assert!(why.contains(super::OPEN_GAP), "{why}");

        // Errors name what is wrong.
        assert!(delete_faces(&plate, &[99]).is_err());
        assert!(delete_faces(&plate, &[0, 1, 2, 3, 4, 5]).is_err());
        // One face of a box: the sides cannot close it.
        let top = faces_where(&plate, |p| (p.z - 10.0).abs() < 1e-9);
        let refused = delete_faces(&plate, &top).unwrap_err().to_string();
        assert!(refused.contains(super::OPEN_GAP), "{refused}");
        // The refusal names the face deleted (the top, the bottom), not some other.
        let bottom = faces_where(&plate, |p| p.z.abs() < 1e-9);
        assert_eq!(bottom.len(), 1);
        for f in [top[0], bottom[0]] {
            let refused = delete_faces(&plate, &[f]).unwrap_err().to_string();
            assert!(refused.contains(&format!("the gap left by face {} cannot close", f + 1)), "{refused}");
        }

        // A selection that leaves an unpicked face with no edges names that face in words (its
        // kind, the way it faces and a point on it) and says what to pick instead, not only
        // `face 0 would lose its boundary` (#34320).
        let point_after = |msg: &str, key: &str| -> Vec<f64> {
            let at = msg.find(key).map(|i| i + key.len()).unwrap_or(msg.len());
            let inner = msg.get(at..).and_then(|rest| rest.split(')').next()).unwrap_or("");
            inner.split(", ").filter_map(|v| v.parse().ok()).collect()
        };
        let cube = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let sides: Vec<usize> = [
            faces_where(&cube, |p| p.x.abs() < 1e-9),
            faces_where(&cube, |p| (p.x - 20.0).abs() < 1e-9),
            faces_where(&cube, |p| p.y.abs() < 1e-9),
            faces_where(&cube, |p| (p.y - 20.0).abs() < 1e-9),
        ]
        .concat();
        assert_eq!(sides.len(), 4);
        let why = delete_faces(&cube, &sides).unwrap_err().to_string();
        assert!(!why.contains("lose its boundary"), "{why}");
        assert!(why.contains("would be left with no edges") && why.contains("they are not"), "{why}");
        assert!(why.contains("Add those faces to the selection") && why.contains("delete the whole body"), "{why}");
        let top = point_after(&why, "the flat face facing +Z (up) at (");
        let bottom = point_after(&why, "the flat face facing -Z (down) at (");
        assert!(top.len() == 3 && top[2] == 20.0 && (0.0..=20.0).contains(&top[0]) && (0.0..=20.0).contains(&top[1]), "{why}");
        assert!(bottom.len() == 3 && bottom[2] == 0.0, "{why}");
        // A cylinder's round side alone strands both its ends.
        let can = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 10.0).unwrap();
        let ends = [faces_where(&can, |p| p.z.abs() < 1e-9), faces_where(&can, |p| (p.z - 10.0).abs() < 1e-9)].concat();
        let wall: Vec<usize> = (0..can.face_count()).filter(|f| !ends.contains(f)).collect();
        assert_eq!(wall.len(), 1);
        let why = delete_faces(&can, &wall).unwrap_err().to_string();
        assert!(why.contains("would be left with no edges") && why.contains("Add those faces to the selection"), "{why}");
        let top = point_after(&why, "the flat face facing +Z (up) at (");
        let bottom = point_after(&why, "the flat face facing -Z (down) at (");
        assert!(top.len() == 3 && top[2] == 10.0, "{why}");
        assert!(bottom.len() == 3 && bottom[2] == 0.0, "{why}");
    }

    #[test]
    fn deleting_a_bevel_keeps_the_ball_and_plate_face_origins() {
        use crate::history::{Change, FaceOrigin};
        let plate = cylinder(Vec3::new(0.0, 0.0, -2.0), Vec3::Z, 8.0, 2.0).unwrap();
        let ball = crate::sphere(Vec3::new(0.0, 0.0, 1.0), 3.0).unwrap();
        // A cone frustum from radius 4 at z = 0 to radius 1 at z = 3.
        let bevel = crate::revolve_about_axis(Vec3::ZERO, -Vec3::Z, &[[0.0, 0.0], [4.0, 0.0], [1.0, 3.0], [0.0, 3.0]]).pop().unwrap();
        let sharp = boolean(&plate, &ball, BoolOp::Union).unwrap().unwrap();
        let part = boolean(&sharp, &bevel, BoolOp::Union).unwrap().unwrap();
        let offset = Vec3::new(11.0, -6.0, 9.0);
        let original = crate::transform(&part, offset, Vec3::ZERO, Vec3::Y, std::f64::consts::FRAC_PI_2).unwrap();
        let placed = |p: Vec3| offset + Vec3::new(p.z, p.y, -p.x);
        let (_, picked) = original.nearest_face(placed(Vec3::new(0.0, 3.5, 0.5))).unwrap();
        let healed = delete_faces(&original, &[picked]).unwrap();
        let history = healed.history().unwrap();
        assert_eq!(healed.face_count(), 4);
        for (point, change) in [
            (Vec3::new(6.0, 0.0, 0.0), Change::Modified),
            (Vec3::new(0.0, 5.0_f64.sqrt(), 3.0), Change::Modified),
            (Vec3::new(1.0, 0.0, -2.0), Change::Kept),
            (Vec3::new(8.0, 0.0, -1.0), Change::Kept),
        ] {
            let (_, parent) = original.nearest_face(placed(point)).unwrap();
            let (_, face) = healed.nearest_face(placed(point)).unwrap();
            assert_eq!(history.faces[face].origins, [FaceOrigin::Face { operand: 0, face: parent }]);
            assert_eq!(history.faces[face].change, change);
        }
    }

    /// A half-space `n · x <= d` with `n` made unit.
    fn half(n: Vec3, d: f64) -> crate::HalfSpace {
        let len = (n.x * n.x + n.y * n.y + n.z * n.z).sqrt();
        crate::HalfSpace { n: n / len, d: d / len }
    }

    /// #14257, #15775: two faces of a V notch or groove whose neighbours across the gap lie on
    /// one plane (the wall either side of the notch, the top either side of the groove) left an
    /// open shell. That plane now extends across the gap and the faces on it become one.
    #[test]
    fn deleting_a_v_notch_or_groove_extends_the_plane_across_it() {
        let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 10.0)).unwrap();
        // A V notch through the front wall: mouth x 15..25 at y = 0, apex at (20, 5).
        let wedge = crate::convex_polyhedron(&[
            half(Vec3::new(0.0, 0.0, -1.0), 1.0),
            half(Vec3::new(0.0, 0.0, 1.0), 11.0),
            half(Vec3::new(0.0, -1.0, 0.0), 1.0),
            half(Vec3::new(-1.0, 1.0, 0.0), -15.0),
            half(Vec3::new(1.0, 1.0, 0.0), 25.0),
        ])
        .unwrap();
        let notched = boolean(&block, &wedge, BoolOp::Cut).unwrap().unwrap();
        assert!((volume(&notched) - 7750.0).abs() < 1e-6);
        let sides = faces_where(&notched, |p| ((p.x - 20.0).abs() + p.y - 5.0).abs() < 1e-3);
        assert_eq!(sides.len(), 2, "{sides:?}");
        let back = delete_faces(&notched, &sides).unwrap();
        assert!((volume(&back) - 8000.0).abs() < 1e-6, "{}", volume(&back));
        assert_eq!(back.face_count(), 6);
        assert_eq!(back.unmeshed_faces(), 0);
        assert_eq!(back.classify_point(Vec3::new(20.0, 1.0, 5.0)).unwrap(), crate::PointClass::Inside);
        // A V groove along x across the top: mouth y 5..15 at z = 10, apex at z = 5.
        let cutter = crate::convex_polyhedron(&[
            half(Vec3::new(-1.0, 0.0, 0.0), 1.0),
            half(Vec3::new(1.0, 0.0, 0.0), 41.0),
            half(Vec3::new(0.0, 0.0, 1.0), 11.0),
            half(Vec3::new(0.0, -1.0, -1.0), -15.0),
            half(Vec3::new(0.0, 1.0, -1.0), 5.0),
        ])
        .unwrap();
        let grooved = boolean(&block, &cutter, BoolOp::Cut).unwrap().unwrap();
        assert!((volume(&grooved) - 7000.0).abs() < 1e-6);
        let walls = faces_where(&grooved, |p| (p.y + p.z - 15.0).abs() < 1e-3 || (p.y - p.z - 5.0).abs() < 1e-3);
        assert_eq!(walls.len(), 2, "{walls:?}");
        let back = delete_faces(&grooved, &walls).unwrap();
        assert!((volume(&back) - 8000.0).abs() < 1e-6, "{}", volume(&back));
        assert_eq!(back.face_count(), 6);
        assert_eq!(back.classify_point(Vec3::new(20.0, 10.0, 9.0)).unwrap(), crate::PointClass::Inside);
    }

    /// #16864 review: faces merged into the filled face keep no pcurves from their own surface
    /// frames. Two notched halves, the right one turned half a turn about y: their front faces
    /// lie on one plane, either side of the notch, with opposite u axes.
    #[test]
    fn filling_across_faces_on_two_surfaces_remakes_their_pcurves() {
        let wedge = crate::convex_polyhedron(&[
            half(Vec3::new(0.0, 0.0, -1.0), 1.0),
            half(Vec3::new(0.0, 0.0, 1.0), 11.0),
            half(Vec3::new(0.0, -1.0, 0.0), 1.0),
            half(Vec3::new(-1.0, 1.0, 0.0), -15.0),
            half(Vec3::new(1.0, 1.0, 0.0), 25.0),
        ])
        .unwrap();
        let left = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let right = box_solid(Vec3::new(20.0, 0.0, 0.0), Vec3::new(40.0, 20.0, 10.0)).unwrap();
        let right = crate::transform(&right, Vec3::ZERO, Vec3::new(30.0, 10.0, 5.0), Vec3::new(0.0, 1.0, 0.0), std::f64::consts::PI).unwrap();
        let left = boolean(&left, &wedge, BoolOp::Cut).unwrap().unwrap();
        let right = boolean(&right, &wedge, BoolOp::Cut).unwrap().unwrap();
        let notched = boolean(&left, &right, BoolOp::Union).unwrap().unwrap();
        let fronts = faces_where(&notched, |p| p.y.abs() < 1e-9);
        let surfaces: Vec<_> = fronts.iter().map(|f| notched.scx().unwrap().face(notched.face_id(*f).unwrap()).unwrap().surface().clone()).collect();
        assert_eq!(fronts.len(), 2, "{fronts:?}");
        assert_ne!(surfaces[0], surfaces[1], "the fronts must be on two surfaces for this test");
        let sides = faces_where(&notched, |p| ((p.x - 20.0).abs() + p.y - 5.0).abs() < 1e-3);
        assert_eq!(sides.len(), 2, "{sides:?}");
        let back = delete_faces(&notched, &sides).unwrap();
        assert!((volume(&back) - 8000.0).abs() < 1e-6, "{}", volume(&back));
        assert_eq!(faces_where(&back, |p| p.y.abs() < 1e-9).len(), 1);
        sound(&back);
    }

    /// #16864 review: a sheet's own free boundary is not part of the gap. An open box (no top)
    /// with a chamfered bottom edge: deleting the chamfer heals the corner and leaves the rim open.
    #[test]
    fn deleting_on_a_sheet_leaves_its_free_boundary_open() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 10.0)).unwrap();
        let cham = chamfer(&plate, &[Vec3::new(20.0, 0.0, 0.0)], 2.0).unwrap();
        let top = faces_where(&cham, |p| (p.z - 10.0).abs() < 1e-9);
        assert_eq!(top.len(), 1);
        let open_box = crate::remove_faces(&cham, &top).unwrap();
        let bevel = faces_where(&open_box, |p| (p.y + p.z - 2.0).abs() < 1e-3);
        assert_eq!(bevel.len(), 1, "{bevel:?}");
        let healed = delete_faces(&open_box, &bevel).unwrap();
        assert_eq!(healed.face_count(), 5);
        assert!(faces_where(&healed, |p| (p.z - 10.0).abs() < 1e-9).is_empty());
        assert_eq!(faces_where(&healed, |p| p.y.abs() < 1e-9).len(), 1);
    }

    /// #16864 review: two V grooves either side of one strip of the top. The first fill merges
    /// the strip into a face; the second must find that face, not the strip's old slot.
    #[test]
    fn two_grooves_beside_one_strip_both_fill() {
        let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let groove = |left: f64, right: f64| {
            crate::convex_polyhedron(&[
                half(Vec3::new(-1.0, 0.0, 0.0), 1.0),
                half(Vec3::new(1.0, 0.0, 0.0), 41.0),
                half(Vec3::new(0.0, 0.0, 1.0), 11.0),
                half(Vec3::new(0.0, -1.0, -1.0), -left),
                half(Vec3::new(0.0, 1.0, -1.0), right),
            ])
            .unwrap()
        };
        let one = boolean(&block, &groove(14.0, 2.0), BoolOp::Cut).unwrap().unwrap();
        let two = boolean(&one, &groove(28.0, 16.0), BoolOp::Cut).unwrap().unwrap();
        assert!((volume(&two) - 10720.0).abs() < 1e-6, "{}", volume(&two));
        // Each wall by its own plane: a top strip has every corner on one wall plane or another.
        let walls: Vec<usize> = [(1.0, 14.0), (-1.0, 2.0), (1.0, 28.0), (-1.0, 16.0)]
            .iter()
            .flat_map(|(s, d)| faces_where(&two, |p| (p.y + s * p.z - d).abs() < 1e-3))
            .collect();
        assert_eq!(walls.len(), 4, "{walls:?}");
        let back = delete_faces(&two, &walls).unwrap();
        assert!((volume(&back) - 12000.0).abs() < 1e-6, "{}", volume(&back));
        assert_eq!(back.face_count(), 6);
        assert_eq!(back.classify_point(Vec3::new(20.0, 8.0, 9.0)).unwrap(), crate::PointClass::Inside);
        assert_eq!(back.classify_point(Vec3::new(20.0, 22.0, 9.0)).unwrap(), crate::PointClass::Inside);
    }

    /// A round whose end lies on a ridge (T-219): a wedge, its top sloping down from the ridge
    /// x = 0, z = 26 to x = -37, with a rib on its wall x = 0 (x 0..20, y -22.5..-17.5, up to the
    /// ridge's height), the inside corner between the wall and the rib rounded r2. The round's
    /// top end on the wall, (0, -24.5, 26), lies on the rib's top, the wall and the wedge's
    /// slope, three planes through the ridge: it slides along the ridge to the sharp corner at
    /// y = -22.5 with the slope's edges. It stayed, and the rib's top came back with an edge
    /// along the ridge out to -24.5 and back (SmFace test #34).
    ///
    /// Closed form: the wedge 37 x 26 / 2 over y -40..10 (24050) and the rib 20 x 5 x 26 (2600).
    #[test]
    fn delete_a_round_ending_on_a_ridge() {
        let slope = Vec3::new(-26.0, 0.0, 37.0);
        let wedge = convex_polyhedron(&[
            HalfSpace { n: Vec3::new(1.0, 0.0, 0.0), d: 0.0 },
            HalfSpace { n: Vec3::new(0.0, 0.0, -1.0), d: 0.0 },
            HalfSpace { n: Vec3::new(0.0, -1.0, 0.0), d: 40.0 },
            HalfSpace { n: Vec3::new(0.0, 1.0, 0.0), d: 10.0 },
            HalfSpace { n: slope, d: 37.0 * 26.0 },
        ])
        .unwrap();
        let rib = box_solid(Vec3::new(0.0, -22.5, 0.0), Vec3::new(20.0, -17.5, 26.0)).unwrap();
        let ribbed = boolean(&wedge, &rib, BoolOp::Union).unwrap().unwrap();
        let rounded = fillet(&ribbed, &[Vec3::new(0.0, -22.5, 13.0)], 2.0).unwrap();
        let round = faces_where(&rounded, |p| ((p.x - 2.0).det_hypot(p.y + 24.5) - 2.0).abs() < 1e-2);
        assert_eq!(round.len(), 1, "{round:?}");
        let back = delete_faces(&rounded, &round).unwrap();
        assert!(crate::failing_check(&back).unwrap().passed(), "{:?}", crate::failing_check(&back));
        let want = 37.0 * 26.0 / 2.0 * 50.0 + 20.0 * 5.0 * 26.0;
        assert!((volume(&back) - want).abs() < 1e-9 * want, "{} against {want}", volume(&back));
    }

    /// #20671: deleting an unsupported face (e.g. one face of a box or tube wall whose neighbours
    /// can't close the gap) reports a usable error without dumping raw internal B-rep rebuild text.
    #[test]
    fn unclosable_gap_refusal_omits_internal_brep_text() {
        let outer = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let inner = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 6.0, 22.0).unwrap();
        let tube = boolean(&outer, &inner, BoolOp::Cut).unwrap().unwrap();
        let wall = faces_where(&tube, |p| (p.x.det_hypot(p.y) - 10.0).abs() < 1e-2);
        let err = delete_faces(&tube, &wall).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("the neighbouring faces do not close the gap"), "{msg}");
        assert!(!msg.contains("rebuilding the B-rep"), "{msg}");
        assert!(!msg.contains("outer loop"), "{msg}");
    }

    /// #23699: deleting the top, both ends and one side of a wall standing on a plate leaves the
    /// wall's other side standing on the plate with nothing to close against. The refusal names
    /// that face by a point on it, and with it in the selection the wall goes, leaving the plate.
    #[test]
    fn a_wall_side_left_standing_is_named_in_the_refusal() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(400.0, 200.0, 40.0)).unwrap();
        let wall = box_solid(Vec3::new(180.0, 40.0, 40.0), Vec3::new(220.0, 160.0, 120.0)).unwrap();
        let body = boolean(&plate, &wall, BoolOp::Union).unwrap().unwrap();
        let top_ends_and_side =
            [Vec3::new(200.0, 100.0, 120.0), Vec3::new(220.0, 100.0, 80.0), Vec3::new(200.0, 40.0, 80.0), Vec3::new(200.0, 160.0, 80.0)];
        let picked = picked_faces(&body, &top_ends_and_side);
        let msg = delete_faces(&body, &picked).unwrap_err().to_string();
        assert!(msg.contains("the neighbouring faces do not close the gap"), "{msg}");
        let other_side = picked_faces(&body, &[Vec3::new(180.0, 100.0, 80.0)]);
        let named = crate::surface_untrim::face_point(&body, other_side[0]).unwrap();
        assert!((named.x - 180.0).abs() < 1e-6, "{named:?}");
        assert!(msg.contains(&crate::text::point_text(named)), "{msg}");
        let all: Vec<usize> = picked.iter().chain(&other_side).copied().collect();
        let plate_left = delete_faces(&body, &all).unwrap();
        assert!((volume(&plate_left) - 3_200_000.0).abs() < 1e-6 * 3_200_000.0, "{}", volume(&plate_left));
    }

    /// A plate 40 x 20 x 4 with its corner at (0, 20) rounded r5 (centre (5, 15)), and a pocket
    /// x 1..30, y 1..19, 1 deep from the top, its corners rounded r2.
    fn plate_with_a_pocket() -> crate::Body {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 4.0)).unwrap();
        let plate = fillet(&plate, &[Vec3::new(0.0, 20.0, 2.0)], 5.0).unwrap();
        let pocket = box_solid(Vec3::new(1.0, 1.0, 3.0), Vec3::new(30.0, 19.0, 5.0)).unwrap();
        let corners = [Vec3::new(1.0, 1.0, 4.0), Vec3::new(30.0, 1.0, 4.0), Vec3::new(30.0, 19.0, 4.0), Vec3::new(1.0, 19.0, 4.0)];
        let pocket = fillet(&pocket, &corners, 2.0).unwrap();
        boolean(&plate, &pocket, BoolOp::Cut).unwrap().unwrap()
    }

    /// The pocket's r2 round about the vertical axis at (`cx`, `cy`).
    fn pocket_round(b: &crate::Body, cx: f64, cy: f64) -> Vec<usize> {
        let round = faces_where(b, |p| ((p.x - cx).det_hypot(p.y - cy) - 2.0).abs() < 1e-2 && p.z > 3.0 - 1e-6);
        assert_eq!(round.len(), 1, "{round:?}");
        round
    }

    /// The plate of [`plate_with_a_pocket`] in closed form: the block, less the round's corner
    /// (5² - π 5²/4 over 4 high) and the pocket 29 x 18 x 1, its four rounds giving back 2² - π 2²/4
    /// each over 1 high.
    fn pocket_plate_volume() -> f64 {
        use std::f64::consts::PI;
        3200.0 - (25.0 - 25.0 * PI / 4.0) * 4.0 - 29.0 * 18.0 + 4.0 * (4.0 - PI)
    }

    /// T-2531 (#22905): the pocket's corner at (1, 19) made sharp lies outside the plate, past its
    /// r5 round: the pocket breaks through the plate's side there. Delete Face moved the
    /// pocket's walls out to that corner and kept the plate's side, so the pocket's rim crossed
    /// the top face's outer boundary (SmFace test #38) and the walls ran through the round,
    /// a body every feature after it built on. It now takes the corner's wedge away from the
    /// plate where the plate has material, and the plate keeps the rest of its side.
    ///
    /// Closed form: the wedge between the pocket's walls x = 1, y = 19 and the round about
    /// (3, 17) is 1 deep; at each x in 1..3 it runs in y from the round, 17 + √(4 - (x-3)²), up
    /// to the pocket's wall y = 19 or the plate's round about (5, 15), 15 + √(25 - (x-5)²), the
    /// lower. The plate loses that area times 1, integrated here by Simpson's rule.
    #[test]
    fn deleting_a_pocket_round_whose_sharp_corner_breaks_through_the_side() {
        let pocketed = plate_with_a_pocket();
        assert!((pocketed.volume_at(1e-8).unwrap() - pocket_plate_volume()).abs() < 1e-6, "{}", pocketed.volume_at(1e-8).unwrap());
        let round = pocket_round(&pocketed, 3.0, 17.0);
        let healed = delete_faces(&pocketed, &round).unwrap();
        assert!(crate::failing_check(&healed).unwrap().passed(), "{:?}", crate::failing_check(&healed));

        let width = |x: f64| {
            let top = (15.0 + (25.0 - (x - 5.0).det_powi(2)).max(0.0).sqrt()).min(19.0);
            (top - 17.0 - (4.0 - (x - 3.0).det_powi(2)).max(0.0).sqrt()).max(0.0)
        };
        let n = 1_000_000;
        let h = 2.0 / f64::from(n);
        let lost: f64 = (0..=n)
            .map(|i| {
                let w = if i == 0 || i == n {
                    1.0
                } else if i % 2 == 1 {
                    4.0
                } else {
                    2.0
                };
                w * width(1.0 + f64::from(i) * h)
            })
            .sum::<f64>()
            * h
            / 3.0;
        let want = pocket_plate_volume() - lost;
        assert!((healed.volume_at(1e-8).unwrap() - want).abs() < 1e-6, "{} against {want}", healed.volume_at(1e-8).unwrap());
        // The wedge is gone where the plate had it, and the plate's side past the pocket stays.
        assert_eq!(healed.classify_point(Vec3::new(1.2, 18.0, 3.5)).unwrap(), crate::PointClass::Outside);
        assert_eq!(healed.classify_point(Vec3::new(0.5, 17.0, 3.5)).unwrap(), crate::PointClass::Inside);
        assert_eq!(healed.classify_point(Vec3::new(1.2, 18.0, 2.5)).unwrap(), crate::PointClass::Inside);
    }

    /// The pocket's corner at (1, 1) made sharp stays inside the plate: the neighbouring walls
    /// extend to it as before, and the plate gains nothing but loses the wedge, 2² - π 2²/4 over
    /// 1 deep.
    #[test]
    fn deleting_a_pocket_round_inside_the_plate_extends_its_walls() {
        let pocketed = plate_with_a_pocket();
        let round = pocket_round(&pocketed, 3.0, 3.0);
        let healed = delete_faces(&pocketed, &round).unwrap();
        assert!(crate::failing_check(&healed).unwrap().passed(), "{:?}", crate::failing_check(&healed));
        assert_eq!(healed.face_count() + 1, pocketed.face_count());
        let want = pocket_plate_volume() - (4.0 - std::f64::consts::PI);
        assert!((healed.volume_at(1e-8).unwrap() - want).abs() < 1e-6, "{} against {want}", healed.volume_at(1e-8).unwrap());
    }

    /// Both rounds at the pocket's end x = 1 taken off at once: the planar heal makes the corner
    /// at (1, 19) sharp past the plate's side as before, and the wedge closes one face only.
    /// The result is never the body whose faces cross (SmFace test #38).
    #[test]
    fn deleting_two_pocket_rounds_when_one_breaks_through_is_never_a_crossed_body() {
        let pocketed = plate_with_a_pocket();
        let mut rounds = pocket_round(&pocketed, 3.0, 17.0);
        rounds.extend(pocket_round(&pocketed, 3.0, 3.0));
        match delete_faces(&pocketed, &rounds) {
            Err(e) => {
                let why = e.to_string();
                assert!(why.contains("would run its neighbouring faces through the rest of the part"), "{why}");
            }
            Ok(b) => panic!("the heal was accepted: check {:?}, volume {:?}", crate::failing_check(&b), b.volume_at(1e-8)),
        }
    }

    /// An L bracket 40 wide with 4 thick legs 60 long (the base y -30..30, z 0..4, the upright
    /// y -30..-26, z 0..60), its inner corner rounded r5 (about y = -21, z = 9) and its outer
    /// corner by `outer` (about y = -30 + outer, z = outer).
    fn rounded_bracket(outer: f64) -> crate::Body {
        let base = box_solid(Vec3::new(-20.0, -30.0, 0.0), Vec3::new(20.0, 30.0, 4.0)).unwrap();
        let upright = box_solid(Vec3::new(-20.0, -30.0, 4.0), Vec3::new(20.0, -26.0, 60.0)).unwrap();
        let l = boolean(&base, &upright, BoolOp::Union).unwrap().unwrap();
        let inner = fillet(&l, &[Vec3::new(0.0, -26.0, 4.0)], 5.0).unwrap();
        fillet(&inner, &[Vec3::new(0.0, -30.0, 0.0)], outer).unwrap()
    }

    /// The bracket's inner r5 round.
    fn inner_round(b: &crate::Body) -> Vec<usize> {
        let round = faces_where(b, |p| ((p.y + 21.0).det_hypot(p.z - 9.0) - 5.0).abs() < 1e-2);
        assert_eq!(round.len(), 1, "{round:?}");
        round
    }

    /// The inner round of a bracket whose outer round is r10 (about y = -20, z = 10) comes off
    /// with the inner corner made sharp again: the corner (-26, 4) is 6√2 < 10 from the outer
    /// round's axis, inside the wall. The bracket is then the L, 40 × (60·4 + 56·4) = 18560, less
    /// the outer round's corner, 40 × (10² - π 10²/4).
    #[test]
    fn deleting_an_inner_round_of_a_bracket_restores_its_sharp_corner() {
        let bracket = rounded_bracket(10.0);
        let healed = delete_faces(&bracket, &inner_round(&bracket)).unwrap();
        assert!(crate::failing_check(&healed).unwrap().passed(), "{:?}", crate::failing_check(&healed));
        let want = 18560.0 - 40.0 * (100.0 - 25.0 * std::f64::consts::PI);
        assert!((healed.volume_at(1e-8).unwrap() - want).abs() < 1e-6, "{} against {want}", healed.volume_at(1e-8).unwrap());
    }

    /// T-3331: with the outer corner rounded r18 (about y = -12, z = 18), the inner corner
    /// (-26, 4) is √(14² + 14²) ≈ 19.8 from the outer round's axis, past the round: the r18 round
    /// leaves the corner 0.27 thick only because the r5 round fills it. Delete Face grew the
    /// inner walls out to the sharp corner and kept the r18 round, so each end face's loop ran
    /// across itself where the walls passed the round: a bow tie with the triangle beyond the
    /// round turned inside out, shown with its normals flipped. The old kernel's check compared two loops
    /// of a face (test #38), never one loop with itself, so that body passed it. Now the fold is
    /// found and the round's wedge is taken away instead, trimmed against every face: with the
    /// r5 round gone nothing joins the legs past the r18 round, and the bracket is its two legs.
    ///
    /// Closed form: the L's section, 60·4 + 56·4 = 464, less the outer round's corner,
    /// 18² - π 18²/4, gives back the part of that corner outside the L, the lobe past the inner
    /// walls: with u = y + 12, ∫ (14 - √(18² - u²)) du from u = -14 to -√128 (where the round
    /// meets z = 4), all over 40 wide.
    #[test]
    fn deleting_an_inner_round_whose_sharp_corner_lies_past_the_outer_round_leaves_the_two_legs() {
        let bracket = rounded_bracket(18.0);
        let healed = delete_faces(&bracket, &inner_round(&bracket)).unwrap();
        assert!(crate::failing_check(&healed).unwrap().passed(), "{:?}", crate::failing_check(&healed));
        let edge = |u: f64| (u * (324.0 - u * u).sqrt() + 324.0 * (u / 18.0).det_asin()) / 2.0;
        let meet = -(128.0f64.sqrt());
        let lobe = 14.0 * (meet + 14.0) - (edge(meet) - edge(-14.0));
        let want = 40.0 * (464.0 - (324.0 - 81.0 * std::f64::consts::PI) + lobe);
        assert!((healed.volume_at(1e-8).unwrap() - want).abs() < 1e-6, "{} against {want}", healed.volume_at(1e-8).unwrap());
        assert_eq!(healed.lumps().unwrap().len(), 2);
        // No inside-out triangle past the round: the old sharp corner is outside the part.
        assert_eq!(healed.classify_point(Vec3::new(0.0, -25.5, 4.5)).unwrap(), crate::PointClass::Outside);
        assert_eq!(healed.classify_point(Vec3::new(0.0, -28.0, 40.0)).unwrap(), crate::PointClass::Inside);
        assert_eq!(healed.classify_point(Vec3::new(0.0, 0.0, 2.0)).unwrap(), crate::PointClass::Inside);
    }

    /// A round beside a curved neighbour goes to fillet removal: the sharp boss comes back.
    #[test]
    fn deleting_a_round_beside_a_cylinder_gives_the_sharp_boss() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let boss = cylinder(Vec3::new(20.0, 15.0, 5.0), Vec3::Z, 5.0, 8.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let sharp = 6000.0 + 200.0 * std::f64::consts::PI;
        let round_at = |b: &crate::Body| {
            let record = (b).clone();
            (0..record.face_count())
                .filter(|i| {
                    !matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { .. } | crate::offset::Surf::Cylinder { .. }))
                })
                .collect::<Vec<usize>>()
        };
        for edge in [Vec3::new(25.0, 15.0, 5.0), Vec3::new(25.0, 15.0, 13.0)] {
            let rounded = fillet(&bossed, &[edge], 1.0).unwrap();
            let round = round_at(&rounded);
            assert_eq!(round.len(), 1, "{edge:?}: {round:?}");
            let back = delete_faces(&rounded, &round).unwrap();
            let v = back.volume_at(1e-3).unwrap();
            assert!((v - sharp).abs() < 1e-6 * sharp, "{edge:?}: {v}");
            assert_eq!(back.face_count(), 8, "{edge:?}");
            assert_eq!(back.unmeshed_faces(), 0);
        }
    }

    #[test]
    fn deleting_a_round_on_a_small_boss_gives_the_sharp_boss() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(0.4, 0.3, 0.05)).unwrap();
        let boss = cylinder(Vec3::new(0.2, 0.15, 0.05), Vec3::Z, 0.05, 0.08).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let sharp = 0.006 + 0.0002 * std::f64::consts::PI;
        let rounded = fillet(&bossed, &[Vec3::new(0.25, 0.15, 0.05)], 0.01).unwrap();
        let record = rounded.clone();
        let round: Vec<usize> = (0..record.face_count())
            .filter(|i| {
                !matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { .. } | crate::offset::Surf::Cylinder { .. }))
            })
            .collect();
        assert_eq!(round.len(), 1, "{round:?}");
        let back = delete_faces(&rounded, &round).unwrap();
        let v = back.volume_at(1e-9).unwrap();
        assert!((v - sharp).abs() < 1e-6 * sharp, "{v}");
        // The plate's faces 2·(0.4·0.3) + 2·(0.4·0.05) + 2·(0.3·0.05) = 0.31, and the boss's
        // lateral 2π·0.05·0.08 = 0.008π.
        let area = crate::measure(&back).unwrap().area;
        let whole_area = 0.31 + 0.008 * std::f64::consts::PI;
        assert!((area - whole_area).abs() < 1e-6 * whole_area, "{area} vs {whole_area}");
        assert_eq!(back.face_count(), 8);
    }

    /// A hole's chamfer (a cone between the top and the wall) is removed: the plain hole returns.
    #[test]
    fn deleting_a_hole_chamfer_gives_the_plain_hole() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 3.0, 7.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let plain = holed.volume_at(1e-3).unwrap();
        let chamfered = chamfer(&holed, &[Vec3::new(23.0, 15.0, 5.0)], 1.0).unwrap();
        let record = chamfered.clone();
        let cone: Vec<usize> =
            (0..record.face_count()).filter(|i| matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Cone { .. }))).collect();
        assert_eq!(cone.len(), 1, "{cone:?}");
        let back = delete_faces(&chamfered, &cone).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - plain).abs() < 1e-6 * plain, "{v} vs {plain}");
        assert_eq!(back.face_count(), holed.face_count());
        assert_eq!(back.unmeshed_faces(), 0);
        assert!(widest_edge_tolerance(&back) <= widest_edge_tolerance(&chamfered), "{}", widest_edge_tolerance(&back));
    }

    fn cylinder_faces(body: &crate::Body) -> Vec<usize> {
        let record = (body).clone();
        (0..record.face_count()).filter(|i| matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Cylinder { .. }))).collect()
    }

    /// The wall under a hole's chamfer deleted: the chamfer's cone runs on to its apex inside the
    /// plate, so the hole becomes a cone to a point, 4 deep (main's #25777).
    #[test]
    fn deleting_the_wall_under_a_hole_chamfer_runs_the_chamfer_to_a_point() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 3.0, 7.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let chamfered = chamfer(&holed, &[Vec3::new(23.0, 15.0, 5.0)], 1.0).unwrap();
        let wall = cylinder_faces(&chamfered);
        assert_eq!(wall.len(), 1, "{wall:?}");
        let pointed = delete_faces(&chamfered, &wall).unwrap();
        cone_hole(&pointed, 6000.0 - 64.0 * std::f64::consts::PI / 3.0, &chamfered);
    }

    /// Checks a hole whose chamfer ran on as a cone (main's): `volume`, the plate's six faces and
    /// the cone, and no edge wider than in `was`.
    fn cone_hole(b: &crate::Body, volume: f64, was: &crate::Body) {
        let v = b.volume_at(1e-3).unwrap();
        assert!((v - volume).abs() < 1e-6 * volume, "{v} vs {volume}");
        assert_eq!(b.face_count(), 7);
        assert_eq!(cone_faces(b, false).len(), 1);
        assert!(cylinder_faces(b).is_empty());
        assert_eq!(b.unmeshed_faces(), 0);
        assert!(widest_edge_tolerance(b) <= widest_edge_tolerance(was), "{}", widest_edge_tolerance(b));
    }

    /// A hole of radius 10 with its rim chamfered by 1 (main's #25777): its wall alone in a 20 mm
    /// plate leaves the plate less an 11 mm deep cone, in a 10 mm plate a conical through hole (r 1
    /// at the bottom); deleting that cone then gives the plain plate.
    #[test]
    fn deleting_a_chamfered_holes_wall_runs_the_cone_to_its_apex_and_the_cone_then_goes() {
        use std::f64::consts::PI;
        for (thick, volume) in [(20.0, 24000.0 - 121.0 * 11.0 * PI / 3.0), (10.0, 12000.0 - 1330.0 * PI / 3.0)] {
            let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, thick)).unwrap();
            let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 10.0, thick + 2.0).unwrap();
            let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
            let chamfered = chamfer(&holed, &[Vec3::new(30.0, 15.0, thick)], 1.0).unwrap();
            let pointed = delete_faces(&chamfered, &cylinder_faces(&chamfered)).unwrap();
            cone_hole(&pointed, volume, &chamfered);
            let plain = delete_faces(&pointed, &cone_faces(&pointed, false)).unwrap();
            let v = plain.volume_at(1e-3).unwrap();
            assert!((v - 1200.0 * thick).abs() < 1e-6 * 1200.0 * thick, "{thick}: {v}");
            assert_eq!(plain.face_count(), 6, "{thick}");
        }
    }

    /// The wall of a boss under its top chamfer: the chamfer's cone (r 4 at z 13) runs down to
    /// the plate (r 12 at z 5), a frustum on the plate. solidcore refused; scx heals it.
    #[test]
    fn deleting_the_wall_under_a_boss_chamfer_is_still_refused() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let boss = cylinder(Vec3::new(20.0, 15.0, 5.0), Vec3::Z, 5.0, 8.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let chamfered = chamfer(&bossed, &[Vec3::new(25.0, 15.0, 13.0)], 1.0).unwrap();
        let wall = cylinder_faces(&chamfered);
        assert_eq!(wall.len(), 1, "{wall:?}");
        heals_to(&chamfered, &wall, 6000.0 + frustum(8.0, 12.0, 4.0));
    }

    /// The wall of a wide hole under its chamfer: the chamfer's cone reaches the bottom (at r 6),
    /// a tapered hole from r 6 to r 11. solidcore refused; scx heals it.
    #[test]
    fn deleting_the_wall_under_a_wide_hole_chamfer_is_still_refused() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 10.0, 7.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let chamfered = chamfer(&holed, &[Vec3::new(30.0, 15.0, 5.0)], 1.0).unwrap();
        let wall = cylinder_faces(&chamfered);
        assert_eq!(wall.len(), 1, "{wall:?}");
        heals_to(&chamfered, &wall, 6000.0 - frustum(5.0, 6.0, 11.0));
    }

    /// #39189: a hole from below ends inside the boss (radius 16, 4 high) taken off a 100 x 100 x 8
    /// plate, above the plate's top or level with it, or a ball does: the plate's top would close
    /// over it, so the pick is refused and the hole's face named, also where the pick may grow.
    /// The hole's faces picked too, the plain plate comes back, 80000. One that ends in the plate,
    /// 5 deep and of radius 2, stays as it is: 80000 less 20 pi.
    #[test]
    fn a_hole_from_below_that_ends_in_a_deleted_boss_is_refused() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(100.0, 100.0, 8.0)).unwrap();
        let boss = cylinder(Vec3::new(50.0, 50.0, 8.0), Vec3::Z, 16.0, 4.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let hole =
            |top: f64| boolean(&bossed, &cylinder(Vec3::new(57.0, 50.0, -1.0), Vec3::Z, 2.0, top + 1.0).unwrap(), BoolOp::Cut).unwrap().unwrap();
        let picks = [Vec3::new(34.0, 50.0, 10.0), Vec3::new(50.0, 65.5, 12.0)];
        // the refusal's words, with the number of the face the heal would run into
        let named = |e: &str| e.contains(&format!("{} (face ", super::RUNS_THROUGH_THE_REST));
        for top in [10.0, 8.0] {
            let body = hole(top);
            let mut faces = picked_faces(&body, &picks);
            for refused in [delete_faces(&body, &faces).map(|_| ()), super::delete_faces_grown(&body, &faces).map(|_| ())] {
                let e = refused.unwrap_err().to_string();
                assert!(named(&e), "{top}: {e}");
            }
            faces.extend(picked_faces(&body, &[Vec3::new(55.0, 50.0, 4.0), Vec3::new(57.0, 50.0, top)]));
            let whole = delete_faces(&body, &faces).unwrap();
            assert!((whole.volume_at(1e-8).unwrap() - 80000.0).abs() < 1e-3, "{top}");
        }
        let short = hole(5.0);
        let v = delete_faces(&short, &picked_faces(&short, &picks)).unwrap().volume_at(1e-8).unwrap();
        assert!((v - (80000.0 - 20.0 * std::f64::consts::PI)).abs() < 1e-3, "{v}");
        // a ball-shaped cavity across the plate's top, which no edge runs over
        let ball = boolean(&bossed, &crate::sphere(Vec3::new(57.0, 50.0, 8.5), 2.0).unwrap(), BoolOp::Cut).unwrap().unwrap();
        let e = delete_faces(&ball, &picked_faces(&ball, &picks)).map(|_| ()).unwrap_err().to_string();
        assert!(named(&e), "{e}");
    }

    /// A hole of radius 2.5 all the way across a 60 x 40 x 10 plate, under a boss (radius 9, 6 high)
    /// that is taken off. With its axis at 7.5 the hole's highest line lies in the plate's top, which
    /// closes the gap and only touches it: the boss goes, as where the hole runs lower. What is left
    /// is the plate less the hole, 24000 - 60 (6.25 pi).
    #[test]
    fn a_boss_over_a_hole_that_only_touches_the_plates_top_is_deleted() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let boss = cylinder(Vec3::new(30.0, 20.0, 10.0), Vec3::Z, 9.0, 6.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        for z in [7.0, 7.49, 7.5] {
            let hole = cylinder(Vec3::new(-5.0, 20.0, z), Vec3::X, 2.5, 80.0).unwrap();
            let body = boolean(&bossed, &hole, BoolOp::Cut).unwrap().unwrap();
            let faces = picked_faces(&body, &[Vec3::new(39.0, 20.0, 13.0), Vec3::new(30.0, 20.0, 16.0)]);
            let v = delete_faces(&body, &faces).unwrap_or_else(|e| panic!("{z}: {e}")).volume_at(1e-8).unwrap();
            assert!((v - (24000.0 - 375.0 * std::f64::consts::PI)).abs() < 1e-3, "{z}: {v}");
        }
    }

    /// Both chamfers of a tube picked (every blend face there is): the refusal does not ask for
    /// "all the round faces" (#31702).
    #[test]
    fn deleting_every_chamfer_of_a_tube_does_not_ask_for_more_round_faces() {
        let tube = turned(&[(14.0, 0.0), (20.0, 0.0), (20.0, 60.0), (14.0, 60.0)]);
        let chamfered = chamfer(&tube, &[Vec3::new(14.0, 0.0, 60.0), Vec3::new(20.0, 0.0, 60.0)], 2.0).unwrap();
        let cones = cone_faces(&chamfered, false);
        assert_eq!(cones.len(), 2, "{cones:?}");
        let e = delete_faces(&chamfered, &cones).unwrap_err().to_string();
        assert!(!e.contains("select all the round faces"), "{e}");
        assert!(e.contains("no round or chamfer could be taken off"), "{e}");
        // The issue's second row: both chamfers and the bore wall (radius 14). Neither wall is a
        // round, so no face is offered as one worth adding.
        let bore = (0..chamfered.face_count())
            .find(|&i| matches!(crate::offset::surf_of(&chamfered, i), Some(crate::offset::Surf::Cylinder { r, .. }) if (r - 14.0).abs() < 1e-6))
            .expect("the bore wall");
        let picked: Vec<usize> = cones.iter().copied().chain([bore]).collect();
        let e = delete_faces(&chamfered, &picked).unwrap_err().to_string();
        assert!(e.contains("no round or chamfer could be taken off"), "{e}");
        assert!(!e.contains("worth adding") && !e.contains("select all the round faces"), "{e}");
        assert!(!e.contains("is only") && !e.contains("Include face"), "no face is offered as a round: {e}");
    }

    /// Two of the three tangent rounds round a corner picked: the refusal names the third.
    #[test]
    fn deleting_two_of_three_tangent_rounds_names_the_third() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let cornered = fillet(&plate, &[Vec3::new(40.0, 0.0, 5.0)], 8.0).unwrap();
        let top = [Vec3::new(20.0, 0.0, 10.0), Vec3::new(37.657, 2.343, 10.0), Vec3::new(40.0, 20.0, 10.0)];
        let rounded = fillet(&cornered, &top, 2.0).unwrap();
        // Test change: the corner's round is a free-form face in main (no `Surf`) and here the
        // torus it is, so the straight ones are told by what they are: the cylinders of radius 2
        // about the lines 2 mm in from the plate's sides y = 0 and x = 40 and 2 mm under its top.
        let straight = |f: usize| match crate::offset::surf_of(&rounded, f) {
            Some(crate::offset::Surf::Cylinder { o, a, r, .. }) => {
                let near = |v: f64, w: f64| (v - w).abs() < 1e-9;
                let along_x = near(a.x.abs(), 1.0) && near(o.y, 2.0);
                let along_y = near(a.y.abs(), 1.0) && near(o.x, 38.0);
                near(r, 2.0) && near(o.z, 8.0) && (along_x || along_y)
            }
            _ => false,
        };
        let rounds: Vec<usize> = (0..rounded.face_count())
            .filter(|&i| crate::offset::surf_of(&rounded, i).is_none() || super::round_radius(&rounded, i).is_some_and(|r| (r - 2.0).abs() < 1e-6))
            .collect();
        assert_eq!(rounds.len(), 3, "{rounds:?}");
        assert_eq!(rounds.iter().filter(|f| straight(**f)).count(), 2, "{rounds:?}");
        for left_out in &rounds {
            let picked: Vec<usize> = rounds.iter().copied().filter(|f| f != left_out).collect();
            let result = delete_faces(&rounded, &picked);
            // Only the corner round in the middle of the chain holds the others: with a straight
            // end left out, the other two come off and the gap closes.
            if straight(*left_out) {
                let body = result.unwrap();
                sound(&body);
                continue;
            }
            let e = result.unwrap_err().to_string();
            assert!(e.contains(&format!("face {left_out} may be a round or chamfer of this chain too")), "{picked:?}: {e}");
        }
    }

    /// The body of the profile `(r, z)` turned about the z axis.
    fn turned(profile: &[(f64, f64)]) -> crate::Body {
        use solidcraft_geom::PlaneGeom;
        use solidcraft_values::{Loop2, Plane, Region2, Vec2};
        let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let pts: Vec<Vec2> = profile.iter().map(|&(r, z)| Vec2::new(r, z)).collect();
        let region = Region2 { outer: Loop2::polygon(&pts), holes: vec![] };
        crate::revolve(&plane, &[region], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().pop().unwrap()
    }

    /// The cone faces of `body` leaning less (`drafted`) or more than 5 degrees from their axis.
    fn cone_faces(body: &crate::Body, drafted: bool) -> Vec<usize> {
        let record = (body).clone();
        (0..record.face_count())
            .filter(|i| matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Cone { half, .. }) if (half < 5f64.to_radians()) == drafted))
            .collect()
    }

    /// A removal leaves no edge wider than the widest before it.
    fn widest_edge_tolerance(body: &crate::Body) -> f64 {
        // scx holds one tolerance for the whole body.
        body.tolerance()
    }

    /// `faces` of `body` deleted, the neighbours extended over the gap (scx's Delete Face takes
    /// a curved neighbour that solidcore refused), giving the closed-form volume `expect`.
    fn heals_to(body: &crate::Body, faces: &[usize], expect: f64) {
        let healed = delete_faces(body, faces).unwrap();
        let v = healed.volume_at(1e-3).unwrap();
        assert!((v - expect).abs() < 1e-6 * expect, "{v} vs {expect}");
        sound(&healed);
    }

    /// The volume of a frustum `h` high between radii `r0` and `r1`.
    fn frustum(h: f64, r0: f64, r1: f64) -> f64 {
        std::f64::consts::PI * h / 3.0 * (r0 * r0 + r0 * r1 + r1 * r1)
    }

    /// A drafted post's wall (9 long) under its top chamfer (1.4): the chamfer's cone runs down
    /// to the bottom (r 13.8 at z 0), the post a frustum. solidcore refused; scx heals it.
    #[test]
    fn deleting_a_drafted_post_wall_under_its_chamfer_is_still_refused() {
        let post = turned(&[(0.0, 0.0), (5.0, 0.0), (4.8, 9.0), (3.8, 10.0), (0.0, 10.0)]);
        let wall = cone_faces(&post, true);
        assert_eq!(wall.len(), 1, "{wall:?}");
        heals_to(&post, &wall, frustum(10.0, 13.8, 3.8));
    }

    /// A drafted wide hole's wall (4 long) under its chamfer (1.4): the chamfer's cone r = z + 6
    /// runs down to the bottom, a hole tapered from r 6 to r 11. solidcore refused; scx heals it.
    #[test]
    fn deleting_a_drafted_wide_hole_wall_under_its_chamfer_is_still_refused() {
        let plate = box_solid(Vec3::new(-20.0, -15.0, 0.0), Vec3::new(20.0, 15.0, 5.0)).unwrap();
        let pin = turned(&[(0.0, -1.0), (9.9, -1.0), (10.0, 4.0), (12.0, 6.0), (0.0, 6.0)]);
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let wall = cone_faces(&holed, true);
        assert_eq!(wall.len(), 1, "{wall:?}");
        heals_to(&holed, &wall, 6000.0 - frustum(5.0, 6.0, 11.0));
    }

    /// A drafted boss's short wall (0.5) under its chamfer (4.2): the chamfer's cone r = 10.48 - z
    /// runs down to the plate's top (r 5.48 at z 5). solidcore refused; scx heals it.
    #[test]
    fn deleting_a_short_drafted_boss_wall_under_its_chamfer_is_still_refused() {
        let bossed = turned(&[(0.0, 0.0), (20.0, 0.0), (20.0, 5.0), (5.0, 5.0), (4.98, 5.5), (2.0, 8.48), (0.0, 8.48)]);
        let wall = cone_faces(&bossed, true);
        assert_eq!(wall.len(), 1, "{wall:?}");
        heals_to(&bossed, &wall, 2000.0 * std::f64::consts::PI + frustum(3.48, 5.48, 2.0));
    }

    /// A 3 mm chamfer (4.2 wide) of a hole in a 5 mm plate leaves 2 mm of wall; deleting the
    /// chamfer runs the wall up to the top, the plain hole. solidcore refused; scx heals it.
    #[test]
    fn deleting_a_hole_chamfer_wider_than_the_wall_left_gives_the_plain_hole() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 3.0, 7.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let chamfered = chamfer(&holed, &[Vec3::new(23.0, 15.0, 5.0)], 3.0).unwrap();
        let cone = cone_faces(&chamfered, false);
        assert_eq!(cone.len(), 1, "{cone:?}");
        heals_to(&chamfered, &cone, 6000.0 - 45.0 * std::f64::consts::PI);
    }

    /// A ridge between the cones `r = 10 - |z|`, chamfered to a cylinder (r 9.5): the bevel is
    /// removed and the sharp ridge returns. The ring-groove heal takes it, between two turned
    /// faces, before any round removal is asked; as a ring chamfer it would be refused.
    #[test]
    fn deleting_a_ridge_chamfer_that_is_a_cylinder_gives_the_sharp_ridge() {
        let ridge = turned(&[(0.0, -5.0), (5.0, -5.0), (9.5, -0.5), (9.5, 0.5), (5.0, 5.0), (0.0, 5.0)]);
        let bevel = cylinder_faces(&ridge);
        assert_eq!(bevel.len(), 1, "{bevel:?}");
        let back = delete_faces(&ridge, &bevel).unwrap();
        let sharp = 1750.0 * std::f64::consts::PI / 3.0;
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - sharp).abs() < 1e-6 * sharp, "{v} vs {sharp}");
        assert_eq!(back.face_count(), ridge.face_count() - 1);
        assert_eq!(back.unmeshed_faces(), 0);
        assert!(widest_edge_tolerance(&back) <= widest_edge_tolerance(&ridge), "{}", widest_edge_tolerance(&back));
    }

    /// A dovetail post (r 4 at its foot, leaning out to r 6 at z 4) whose top edge is cut back
    /// to a cylinder (r 5.5). The cone and the cylinder are each chamfer-like and their kinds
    /// say wall and bevel the wrong way round for their widths. solidcore removed neither; scx heals each.
    #[test]
    fn deleting_a_cone_wall_or_the_cylinder_bevel_on_it_heals() {
        let flared = turned(&[(0.0, 0.0), (4.0, 0.0), (8.0, 8.0), (0.0, 8.0)]);
        let lid = turned(&[(0.0, 4.0), (9.0, 4.0), (9.0, 9.0), (0.0, 9.0)]);
        let tube = turned(&[(5.5, 2.0), (7.0, 2.0), (7.0, 5.0), (5.5, 5.0)]);
        let post = boolean(&flared, &lid, BoolOp::Cut).unwrap().unwrap();
        let dovetail = boolean(&post, &tube, BoolOp::Cut).unwrap().unwrap();
        // solidcore refused both; scx takes the cylinder bevel off back to the post (its
        // volume exactly, a body the check passes).
        let bevel = cylinder_faces(&dovetail);
        assert_eq!(bevel.len(), 1, "{bevel:?}");
        let healed = delete_faces(&dovetail, &bevel).unwrap();
        assert!(crate::failing_check(&healed).unwrap().passed(), "{:?}", crate::failing_check(&healed));
        let (v, w) = (healed.volume_at(1e-8).unwrap(), post.volume_at(1e-8).unwrap());
        assert!((v - w).abs() < 1e-9 * w, "{v} vs {w}");
        let wall = cone_faces(&dovetail, false);
        assert_eq!(wall.len(), 1, "{wall:?}");
        // The cone wall taken off, the bevel's cylinder (r 5.5) carries down to the floor: a
        // cylinder 4 high, π·5.5²·4 (solidcore refused this too).
        let healed = delete_faces(&dovetail, &wall).unwrap();
        assert!(crate::failing_check(&healed).unwrap().passed(), "{:?}", crate::failing_check(&healed));
        assert_eq!(healed.face_count(), 3);
        let want = std::f64::consts::PI * 5.5 * 5.5 * 4.0;
        let v = healed.volume_at(1e-8).unwrap();
        assert!((v - want).abs() < 1e-9 * want, "{v} vs {want}");
    }

    /// A post (r 10, 30 high) with a 2 mm top chamfer: the chamfer (a cone, the narrower) is
    /// removed, the wall under it (a cylinder) is not.
    #[test]
    fn deleting_a_post_chamfer_gives_the_plain_post_and_its_wall_is_refused() {
        let post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 30.0).unwrap();
        let chamfered = chamfer(&post, &[Vec3::new(10.0, 0.0, 30.0)], 2.0).unwrap();
        let back = delete_faces(&chamfered, &cone_faces(&chamfered, false)).unwrap();
        let plain = 3000.0 * std::f64::consts::PI;
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - plain).abs() < 1e-6 * plain, "{v} vs {plain}");
        assert_eq!(back.face_count(), 3);
        assert!(widest_edge_tolerance(&back) <= widest_edge_tolerance(&chamfered), "{}", widest_edge_tolerance(&back));
        // The wall deleted, the chamfer's cone r = 38 - z runs down to the bottom (r 38).
        // solidcore refused; scx heals it.
        heals_to(&chamfered, &cylinder_faces(&chamfered), frustum(30.0, 38.0, 8.0));
    }

    /// A puck (r 10, 3 high) with a 2 mm top chamfer (2.8 wide) over 1 mm of wall: either face
    /// is deleted, the other extended: the plain puck, or the cone r = 11 - z down to the bottom.
    /// solidcore refused both; scx heals both.
    #[test]
    fn deleting_a_puck_chamfer_wider_than_its_wall_or_that_wall_is_refused() {
        let puck = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 3.0).unwrap();
        let chamfered = chamfer(&puck, &[Vec3::new(10.0, 0.0, 3.0)], 2.0).unwrap();
        let cone = cone_faces(&chamfered, false);
        assert_eq!(cone.len(), 1, "{cone:?}");
        heals_to(&chamfered, &cone, 300.0 * std::f64::consts::PI);
        let wall = cylinder_faces(&chamfered);
        assert_eq!(wall.len(), 1, "{wall:?}");
        heals_to(&chamfered, &wall, frustum(3.0, 11.0, 8.0));
    }

    /// `b` is sound, of `volume` and `faces` faces.
    fn gives(b: &crate::Body, volume: f64, faces: usize) {
        let v = b.volume_at(1e-6).unwrap();
        assert!((v - volume).abs() < 1e-7 * volume, "{v} vs {volume}");
        assert_eq!(b.face_count(), faces);
        assert_eq!(b.unmeshed_faces(), 0);
        sound(b);
    }

    /// The faces of `b` at `points`.
    fn faces_at(b: &crate::Body, points: &[Vec3]) -> Vec<usize> {
        points.iter().map(|&p| b.nearest_face(p).unwrap().1).collect()
    }

    /// #41754: a shaft (r 7) with a 2 mm shoulder up to r 5, its edge chamfered by up to almost
    /// the whole shoulder. The chamfer comes off at every size: π·(49·30 + 25·10).
    #[test]
    fn deleting_a_chamfer_as_wide_as_the_shoulder_left_gives_the_sharp_shoulder() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 7.0, 30.0).unwrap();
        let end = cylinder(Vec3::new(0.0, 0.0, 30.0), Vec3::Z, 5.0, 10.0).unwrap();
        let stepped = boolean(&shaft, &end, BoolOp::Union).unwrap().unwrap();
        for c in [0.8, 0.9, 1.0, 1.9] {
            let chamfered = chamfer(&stepped, &[Vec3::new(7.0, 0.0, 30.0)], c).unwrap();
            let cone = cone_faces(&chamfered, false);
            assert_eq!(cone.len(), 1, "{cone:?}");
            gives(&delete_faces(&chamfered, &cone).unwrap(), 1720.0 * std::f64::consts::PI, stepped.face_count());
        }
    }

    /// #41754: a rounded rectangular hole (6.625 × 12, corners r 3) through a 5 mm plate with a
    /// 0.4 mm chamfer round one end, four cones and four flat faces. All eight picked, they come
    /// off: 4500 - 5·(6.625·12 - (4 - π)·9). Seven of them are refused.
    #[test]
    fn deleting_every_chamfer_face_of_a_rounded_hole_gives_the_plain_hole() {
        let (x, y) = (3.3125, 6.0);
        let pin = box_solid(Vec3::new(-x, -y, -1.0), Vec3::new(x, y, 6.0)).unwrap();
        let corners = [(x, y), (-x, y), (x, -y), (-x, -y)].map(|(x, y)| Vec3::new(x, y, 2.0));
        let pin = fillet(&pin, &corners, 3.0).unwrap();
        let plate = box_solid(Vec3::new(-15.0, -15.0, 0.0), Vec3::new(15.0, 15.0, 5.0)).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        // the middles of the eight sides `off` outside the hole's edge, at `z`
        let sides = |off: f64, z: f64| {
            let q = (3.0 + off) * std::f64::consts::FRAC_1_SQRT_2;
            let mut at = vec![Vec3::new(x + off, 0.0, z), Vec3::new(-x - off, 0.0, z), Vec3::new(0.0, y + off, z), Vec3::new(0.0, -y - off, z)];
            for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                at.push(Vec3::new(sx * (x - 3.0 + q), sy * (y - 3.0 + q), z));
            }
            at
        };
        let chamfered = chamfer(&holed, &sides(0.0, 0.0), 0.4).unwrap();
        let picked = faces_at(&chamfered, &sides(0.2, 0.2));
        let plain = 4500.0 - 5.0 * (6.625 * 12.0 - (4.0 - std::f64::consts::PI) * 9.0);
        gives(&delete_faces(&chamfered, &picked).unwrap(), plain, holed.face_count());
        assert!(delete_faces(&chamfered, &picked[..7]).is_err());
    }

    /// An L of a 40 × 30 × 8 floor and an 8 × 30 × 32 wall, a 4.5 mm round in its inner corner:
    /// the block and its volume.
    fn rounded_angle() -> (crate::Body, f64) {
        let floor = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 8.0)).unwrap();
        let wall = box_solid(Vec3::new(0.0, 0.0, 8.0), Vec3::new(8.0, 30.0, 40.0)).unwrap();
        let angle = boolean(&floor, &wall, BoolOp::Union).unwrap().unwrap();
        let volume = 9600.0 + 7680.0 + (1.0 - std::f64::consts::FRAC_PI_4) * 4.5 * 4.5 * 30.0;
        (fillet(&angle, &[Vec3::new(8.0, 1.0, 8.0)], 4.5).unwrap(), volume)
    }

    /// #41749: a hole (r 1.75) through the wall of [`rounded_angle`], its mouth in the round, in
    /// the round and the wall, or in the wall, and one leaning through both. Each closes, and the
    /// block is the one the hole was cut from.
    #[test]
    fn deleting_a_hole_across_the_line_where_a_round_meets_a_wall_closes_it() {
        let (angle, volume) = rounded_angle();
        let level = [2.0, 3.0, 4.5, 6.0, 17.0].map(|up| (Vec3::new(0.0, 15.0, 8.0 + up), Vec3::X));
        let leaning = (Vec3::new(-4.0, 15.0, 9.0), Vec3::new(1.0, 0.2, 0.25));
        for (base, axis) in level.into_iter().chain([leaning]) {
            let drill = cylinder(base, axis, 1.75, 30.0).unwrap();
            let holed = boolean(&angle, &drill, BoolOp::Cut).unwrap().unwrap();
            assert_eq!(holed.face_count(), angle.face_count() + 1);
            let drilled = |f: &usize| matches!(crate::face_surface(&holed, *f), Some(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 1.75).abs() < 1e-9);
            let wall: Vec<usize> = (0..holed.face_count()).filter(drilled).collect();
            gives(&delete_faces(&holed, &wall).unwrap(), volume, angle.face_count());
        }
    }

    /// A separate box in the hole a selection would close: closed, the plate would hold the box
    /// inside it, its 1 mm³ counted twice. In the middle of the hole and at its mouth it is refused, in
    /// the plate and where the hole crosses the line between a round and a wall.
    #[test]
    fn a_hole_with_a_separate_box_in_it_is_not_closed_over_the_box() {
        let boxed = |at: [f64; 3], size: [f64; 3]| {
            let [x, y, z] = at;
            let [a, b, c] = size;
            box_solid(Vec3::new(x, y, z), Vec3::new(x + a, y + b, z + c)).unwrap()
        };
        let joined = |a: &crate::Body, b: &crate::Body, op| boolean(a, b, op).unwrap().unwrap();
        let plate = boxed([0.0; 3], [30.0, 30.0, 10.0]);
        let drill = cylinder(Vec3::new(15.0, 15.0, -1.0), Vec3::Z, 3.0, 20.0).unwrap();
        let holed = joined(&plate, &drill, BoolOp::Cut);
        let on_wall = Vec3::new(18.0, 15.0, 5.0);
        heals_to(&holed, &faces_at(&holed, &[on_wall]), 9000.0);
        for z in [4.0, 9.5] {
            let with_box = joined(&holed, &boxed([14.5, 14.5, z], [1.0; 3]), BoolOp::Union);
            assert!(delete_faces(&with_box, &faces_at(&with_box, &[on_wall])).is_err(), "box at z {z}");
        }
        let foot = joined(&boxed([0.0; 3], [40.0, 30.0, 10.0]), &boxed([0.0, 0.0, 10.0], [8.0, 30.0, 30.0]), BoolOp::Union);
        let foot = fillet(&foot, &[Vec3::new(8.0, 1.0, 10.0)], 4.0).unwrap();
        let drill = cylinder(Vec3::new(-1.0, 15.0, 14.0), Vec3::X, 2.0, 60.0).unwrap();
        let holed = joined(&foot, &drill, BoolOp::Cut);
        for x in [3.0, 7.5] {
            let with_box = joined(&holed, &boxed([x, 14.5, 13.5], [1.0; 3]), BoolOp::Union);
            let wall = faces_at(&with_box, &[Vec3::new(4.0, 15.0, 16.0)]);
            assert!(delete_faces(&with_box, &wall).is_err(), "box at x {x}");
        }
    }

    /// A wide hole (r 10) in a 5 mm plate with a 1 mm chamfer: the chamfer is removed.
    #[test]
    fn deleting_a_wide_hole_chamfer_gives_the_plain_hole() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 10.0, 7.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let chamfered = chamfer(&holed, &[Vec3::new(30.0, 15.0, 5.0)], 1.0).unwrap();
        let back = delete_faces(&chamfered, &cone_faces(&chamfered, false)).unwrap();
        let plain = 6000.0 - 500.0 * std::f64::consts::PI;
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - plain).abs() < 1e-6 * plain, "{v} vs {plain}");
        assert_eq!(back.face_count(), holed.face_count());
        assert!(widest_edge_tolerance(&back) <= widest_edge_tolerance(&chamfered), "{}", widest_edge_tolerance(&back));
    }

    /// A thin sheet's countersink: the wall left (2 mm) deleted, the chamfer's cone r = z + 1
    /// runs down to the bottom, a hole tapered from r 1 to r 6. solidcore refused; scx heals it.
    #[test]
    fn deleting_the_wall_left_under_a_wider_hole_chamfer_is_refused() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 3.0, 7.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let chamfered = chamfer(&holed, &[Vec3::new(23.0, 15.0, 5.0)], 3.0).unwrap();
        let wall = cylinder_faces(&chamfered);
        assert_eq!(wall.len(), 1, "{wall:?}");
        heals_to(&chamfered, &wall, 6000.0 - frustum(5.0, 1.0, 6.0));
    }

    /// A drafted post's chamfer over its drafted wall: the chamfer deleted, the wall's cone
    /// r = 5 - z / 45 runs up to the top (r 4.777…). solidcore refused; scx heals it.
    #[test]
    fn deleting_a_drafted_chamfer_over_a_drafted_wall_is_refused() {
        let post = turned(&[(0.0, 0.0), (5.0, 0.0), (4.8, 9.0), (3.8, 10.0), (0.0, 10.0)]);
        let chamfer = cone_faces(&post, false);
        assert_eq!(chamfer.len(), 1, "{chamfer:?}");
        heals_to(&post, &chamfer, frustum(10.0, 5.0, 5.0 - 10.0 / 45.0));
    }

    /// A post (r 5) cut from taller and wider stock with a round (r 1) cut on its top edge, so
    /// the wall and the top stop at the round: the round is removed, and the sharp edge lies on
    /// both.
    #[test]
    fn deleting_a_round_cut_on_a_post_gives_the_sharp_post() {
        let (rounded, round) = post_with_a_round_cut();
        let back = delete_faces(&rounded, &round).unwrap();
        let sharp = 250.0 * std::f64::consts::PI;
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - sharp).abs() < 1e-6 * sharp, "{v} vs {sharp}");
        assert_eq!(back.face_count(), 3);
        assert!(widest_edge_tolerance(&back) <= widest_edge_tolerance(&rounded), "{}", widest_edge_tolerance(&back));
    }

    /// A r5 post 10 high whose top edge is a r1 round cut by a turned cutter, with the round's face.
    fn post_with_a_round_cut() -> (crate::Body, Vec<usize>) {
        use solidcraft_geom::PlaneGeom;
        use solidcraft_values::{Loop2, Region2, Seg2, Vec2};
        let stock = turned(&[(0.0, 0.0), (5.0, 0.0), (5.0, 12.0), (0.0, 12.0)]);
        let lid = turned(&[(0.0, 10.0), (9.0, 10.0), (9.0, 13.0), (0.0, 13.0)]);
        let post = boolean(&stock, &lid, BoolOp::Cut).unwrap().unwrap();
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let arc = Seg2::Arc { center: Vec2::new(4.0, 9.0), radius: 1.0, start: std::f64::consts::FRAC_PI_2, sweep: -std::f64::consts::FRAC_PI_2 };
        let outline = Loop2 {
            segs: vec![
                line((5.0, 9.0), (6.0, 9.0)),
                line((6.0, 9.0), (6.0, 11.0)),
                line((6.0, 11.0), (4.0, 11.0)),
                line((4.0, 11.0), (4.0, 10.0)),
                arc,
            ],
        };
        let plane = solidcraft_values::Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let cutter =
            crate::revolve(&plane, &[Region2 { outer: outline, holes: vec![] }], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().pop().unwrap();
        let rounded = boolean(&post, &cutter, BoolOp::Cut).unwrap().unwrap();
        let record = rounded.clone();
        let round: Vec<usize> =
            (0..record.face_count()).filter(|i| matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Torus { .. }))).collect();
        assert_eq!(round.len(), 1, "{round:?}");
        (rounded, round)
    }

    /// A flat face beside curved faces is no round: the planar healer's refusal stands, and
    /// fillet removal is not asked.
    #[test]
    fn a_flat_side_of_an_obround_boss_keeps_the_planar_refusal() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let mut part = boolean(&plate, &box_solid(Vec3::new(10.0, 10.0, 5.0), Vec3::new(30.0, 20.0, 10.0)).unwrap(), BoolOp::Union).unwrap().unwrap();
        for x in [10.0, 30.0] {
            let end = cylinder(Vec3::new(x, 15.0, 5.0), Vec3::Z, 5.0, 5.0).unwrap();
            part = boolean(&part, &end, BoolOp::Union).unwrap().unwrap();
        }
        let record = part.clone();
        let side: Vec<usize> = (0..record.face_count())
            .filter(|&f| matches!(crate::offset::surf_of(&record, f), Some(crate::offset::Surf::Plane { n, d }) if n.y.abs() > 0.99 && (d.abs() - 10.0).abs() < 1e-9))
            .collect();
        assert_eq!(side.len(), 1, "{side:?}");
        let e = delete_faces(&part, &side).unwrap_err().to_string();
        assert!(e.contains("healing this selection requires planar neighbours"), "{e}");
    }

    /// A cross hole's wall in a rod gives the whole rod back, 4000π.
    #[test]
    fn deleting_a_cross_hole_wall_gives_the_whole_rod() {
        let rod = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let pin = cylinder(Vec3::new(-11.0, 0.0, 20.0), Vec3::X, 2.0, 22.0).unwrap();
        let holed = boolean(&rod, &pin, BoolOp::Cut).unwrap().unwrap();
        let wall = faces_where(&holed, |p| (p.y.det_hypot(p.z - 20.0) - 2.0).abs() < 1e-2);
        assert!(!wall.is_empty());
        let whole = 4000.0 * std::f64::consts::PI;
        let back = delete_faces(&holed, &wall).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        assert_eq!(back.face_count(), 3);
    }

    /// A flat on a shaft gives the round shaft back, 4000π.
    #[test]
    fn deleting_a_flat_on_a_shaft_gives_the_round_shaft() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let cut = box_solid(Vec3::new(8.0, -11.0, -1.0), Vec3::new(13.0, 11.0, 41.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let flat = faces_where(&flatted, |p| (p.x - 8.0).abs() < 1e-6);
        assert_eq!(flat.len(), 1, "{flat:?}");
        let whole = 4000.0 * std::f64::consts::PI;
        let back = delete_faces(&flatted, &flat).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        // Lateral 2π·10·40 and two caps 2π·10²: 800π + 200π.
        let area = crate::measure(&back).unwrap().area;
        let whole_area = 1000.0 * std::f64::consts::PI;
        assert!((area - whole_area).abs() < 1e-6 * whole_area, "{area} vs {whole_area}");
        assert_eq!(back.face_count(), 3);
        sound(&back);
    }

    /// A flat on a boss gives the round boss back, 6000 + 200π (the plate's top closes over its foot).
    #[test]
    fn deleting_a_flat_on_a_boss_gives_the_round_boss() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let boss = cylinder(Vec3::new(20.0, 15.0, 5.0), Vec3::Z, 5.0, 8.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let cut = box_solid(Vec3::new(23.0, 9.0, 5.0), Vec3::new(26.0, 21.0, 14.0)).unwrap();
        let flatted = boolean(&bossed, &cut, BoolOp::Cut).unwrap().unwrap();
        let flat = faces_where(&flatted, |p| (p.x - 23.0).abs() < 1e-6);
        assert_eq!(flat.len(), 1, "{flat:?}");
        let whole = 6000.0 + 200.0 * std::f64::consts::PI;
        let back = delete_faces(&flatted, &flat).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        // The plate's faces 2·(40·30) + 2·(40·5) + 2·(30·5) = 3100 (its top keeps the boss's
        // footprint as the boss's top), and the boss's lateral 2π·5·8 = 80π.
        let area = crate::measure(&back).unwrap().area;
        let whole_area = 3100.0 + 80.0 * std::f64::consts::PI;
        assert!((area - whole_area).abs() < 1e-6 * whole_area, "{area} vs {whole_area}");
        assert_eq!(back.face_count(), 8);
        assert_eq!(back.unmeshed_faces(), 0);
        sound(&back);
    }

    /// A cross hole's rim chamfer on a rod is refused: it lies between two cylinders, and its curve is no circle.
    #[test]
    fn deleting_a_cross_hole_chamfer_is_refused() {
        let rod = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let pin = cylinder(Vec3::new(-11.0, 0.0, 20.0), Vec3::X, 2.0, 22.0).unwrap();
        let holed = boolean(&rod, &pin, BoolOp::Cut).unwrap().unwrap();
        let x = (100.0f64 - 4.0).sqrt();
        let chamfered = chamfer(&holed, &[Vec3::new(x, 2.0, 20.0)], 0.5).unwrap();
        let record = chamfered.clone();
        let new: Vec<usize> = (0..chamfered.face_count())
            .filter(|i| {
                !matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { .. } | crate::offset::Surf::Cylinder { .. }))
            })
            .collect();
        assert_eq!(new.len(), 1, "{new:?}");
        // The chamfer deleted, the rod and the cross hole meet sharp again: the holed rod.
        // solidcore refused it; scx heals it.
        heals_to(&chamfered, &new, holed.volume_at(1e-3).unwrap());
    }

    /// The body checks clean.
    fn sound(b: &crate::Body) {
        let problems = b.validity();
        assert!(problems.is_empty(), "{problems:?}");
    }

    /// A flat past the axis (x = −3 on a shaft Ø20) gives the round shaft back, 4000π.
    #[test]
    fn deleting_a_flat_past_the_axis_gives_the_round_shaft() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let cut = box_solid(Vec3::new(-3.0, -11.0, -1.0), Vec3::new(11.0, 11.0, 41.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let flat = faces_where(&flatted, |p| (p.x + 3.0).abs() < 1e-6);
        assert_eq!(flat.len(), 1, "{flat:?}");
        let whole = 4000.0 * std::f64::consts::PI;
        let back = delete_faces(&flatted, &flat).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        // The same round shaft as the flat on it: 800π lateral + 200π caps.
        let area = crate::measure(&back).unwrap().area;
        let whole_area = 1000.0 * std::f64::consts::PI;
        assert!((area - whole_area).abs() < 1e-6 * whole_area, "{area} vs {whole_area}");
        assert_eq!(back.face_count(), 3);
        sound(&back);
    }

    /// A pocket flat (z 10 to 30, with end walls) alone is refused: its end walls would close inside the solid.
    ///
    /// Test change: main says only that the neighbours must be planar. Here the refusal names the two
    /// end walls and says that with them the rest heals. It does: the shaft is whole again, a cylinder
    /// of radius 10 and height 40, 4000 pi, in three faces.
    #[test]
    fn deleting_a_pocket_flat_alone_is_refused() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let cut = box_solid(Vec3::new(8.0, -11.0, 10.0), Vec3::new(11.0, 11.0, 30.0)).unwrap();
        let pocketed = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let flat = faces_where(&pocketed, |p| (p.x - 8.0).abs() < 1e-6);
        assert_eq!(flat.len(), 1, "{flat:?}");
        let Err(crate::KernelError::Invalid(why)) = delete_faces(&pocketed, &flat) else {
            panic!("expected a refusal");
        };
        assert!(why.contains("Select them too, and the rest heals"), "{why}");
        // The two points it names lie on the end walls, inside the pocket (x 8 to the round).
        let ends = faces_where(&pocketed, |p| p.x > 8.0 - 1e-6 && ((p.z - 10.0).abs() < 1e-6 || (p.z - 30.0).abs() < 1e-6));
        assert_eq!(ends.len(), 2, "{ends:?}");
        for &end in &ends {
            let at = crate::surface_untrim::face_point(&pocketed, end).unwrap();
            assert!(why.contains(&crate::text::point_text(at)), "{at:?}: {why}");
        }
        let whole = delete_faces(&pocketed, &[flat, ends].concat()).unwrap();
        let m = crate::measure(&whole).unwrap();
        let pi = std::f64::consts::PI;
        // Within 1e-6 mm over the shaft's area, 1000 pi.
        assert!((m.volume - 4000.0 * pi).abs() < 1e-6 * 1000.0 * pi, "{}", m.volume);
        assert_eq!(whole.face_count(), 3);
        sound(&whole);
    }

    #[test]
    fn deleting_a_flat_away_from_the_seam_gives_the_round_shaft() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let cut = box_solid(Vec3::new(-11.0, -11.0, -1.0), Vec3::new(-8.0, 11.0, 41.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let flat = faces_where(&flatted, |p| (p.x + 8.0).abs() < 1e-6);
        assert_eq!(flat.len(), 1, "{flat:?}");
        let whole = 4000.0 * std::f64::consts::PI;
        let back = delete_faces(&flatted, &flat).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        assert_eq!(back.face_count(), 3);
        sound(&back);
    }

    #[test]
    fn deleting_a_shallow_flat_on_a_large_shaft_gives_the_round_shaft() {
        let r = 1.0e5;
        let x = r * 0.01f64.det_cos();
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, r, r).unwrap();
        let cut = box_solid(Vec3::new(x, -1.1 * r, -1.0), Vec3::new(1.1 * r, 1.1 * r, r + 1.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let record = flatted.clone();
        let flat: Vec<usize> = (0..record.face_count())
            .filter(|i| matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { n, .. }) if n.x.abs() > 0.5))
            .collect();
        assert_eq!(flat.len(), 1, "{flat:?}");
        let whole = std::f64::consts::PI * r * r * r;
        let back = delete_faces(&flatted, &flat).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        assert_eq!(back.face_count(), 3);
    }

    #[test]
    fn deleting_a_chamfer_on_a_shaft_flat_gives_the_flatted_shaft() {
        // At radius 9.8 the top rim's form runs on another parameter than its circle: the circle
        // at the form's middle parameter lies over the flat, on the wrong side of the chord.
        for r in [10.0, 9.8] {
            let d = 0.8 * r;
            let shaft = cylinder(Vec3::ZERO, Vec3::Z, r, 40.0).unwrap();
            let cut = box_solid(Vec3::new(d, -r - 1.0, -1.0), Vec3::new(r + 3.0, r + 1.0, 41.0)).unwrap();
            let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
            let sharp = flatted.volume_at(1e-3).unwrap();
            let chamfered = chamfer(&flatted, &[Vec3::new(d, 0.0, 40.0)], 1.0).unwrap();
            assert_eq!(chamfered.face_count(), flatted.face_count() + 1);
            let bevel = faces_where(&chamfered, |p| (p.x + p.z - (d + 39.0)).abs() < 1e-4);
            assert_eq!(bevel.len(), 1, "{r}: {bevel:?}");
            let case = format!("delete_faces_shaft_flat_chamfer_r{r}");
            crate::test_repro::dump(&case, &[("chamfered", &chamfered)]);
            crate::test_repro::note(&case, &format!("delete face index {bevel:?}: {:?}", delete_faces(&chamfered, &bevel).map(|b| b.face_count())));
            let back = delete_faces(&chamfered, &bevel).unwrap();
            // The shaft's top edge closes the long way round, past the flat's corners: its middle
            // lies on the material's side of the flat, however the edge is parameterised.
            let brep = back.scx().unwrap();
            let top: Vec<_> = brep
                .edges()
                .filter_map(|e| match e.shape() {
                    scx_brep::EdgeShape::Curve { curve: curve @ scx_curve::Curve::Circle(c), interval, .. }
                        if (c.radius().mm() - r).abs() < 1e-6 && (c.frame().origin().z - 40.0).abs() < 1e-6 =>
                    {
                        Some((curve.clone(), *interval))
                    }
                    _ => None,
                })
                .collect();
            assert!(!top.is_empty());
            for (curve, interval) in top {
                let mid = curve.point(0.5 * (interval.min() + interval.max()));
                assert!(mid.x < d - 1e-6, "{r}: {mid:?}");
            }
            let v = back.volume_at(1e-3).unwrap();
            assert!((v - sharp).abs() < 1e-6 * sharp, "{r}: {v} vs {sharp}");
            assert_eq!(back.face_count(), flatted.face_count());
            sound(&back);
        }
    }

    #[test]
    fn a_split_on_the_shaft_stays_through_deleting_its_flat() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let cut = box_solid(Vec3::new(8.0, -11.0, -1.0), Vec3::new(13.0, 11.0, 41.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        // Within the mesh's chord of the round: a triangle's centre lies inside it by its sag.
        let round = |p: Vec3| (p.x.det_hypot(p.y) - 10.0).abs() < 1e-2;
        let side = faces_where(&flatted, round);
        assert_eq!(side.len(), 1, "{side:?}");
        let plane = solidcraft_values::Plane { origin: Vec3::new(0.0, 0.0, 20.0), ..solidcraft_values::Plane::XY };
        let split = crate::split_faces(&flatted, &side, &crate::SplitTool::Plane(plane)).unwrap();
        assert_eq!(faces_where(&split, round).len(), 2);
        let flat = faces_where(&split, |p| (p.x - 8.0).abs() < 1e-6);
        assert_eq!(flat.len(), 1, "{flat:?}");
        let whole = 4000.0 * std::f64::consts::PI;
        let back = delete_faces(&split, &flat).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        assert_eq!(back.face_count(), 4);
        assert_eq!(faces_where(&back, round).len(), 2);
        sound(&back);
    }

    /// Two flats at different depths on the two halves of one split shaft, their rulings at
    /// different angles: each half closes round over its own flat, but the second half cannot
    /// keep the first half's seam, so it is refused.
    #[test]
    fn two_flats_at_different_angles_on_one_cylinder_are_refused() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        // The flat at x = 8 runs the whole height, so neither half of the split shaft goes all
        // the way round: a half that did would have a seam of its own and be two faces.
        let cut = box_solid(Vec3::new(8.0, -11.0, -1.0), Vec3::new(13.0, 11.0, 41.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let side = faces_where(&flatted, |p| (p.x.det_hypot(p.y) - 10.0).abs() < 1e-2);
        assert_eq!(side.len(), 1, "{side:?}");
        let plane = solidcraft_values::Plane { origin: Vec3::new(0.0, 0.0, 20.0), ..solidcraft_values::Plane::XY };
        let split = crate::split_faces(&flatted, &side, &crate::SplitTool::Plane(plane)).unwrap();
        // The upper half's flat goes deeper, to x = 6: its rulings stand at (6, ±8), the lower's at (8, ±6).
        let high = box_solid(Vec3::new(6.0, -11.0, 20.0), Vec3::new(13.0, 11.0, 41.0)).unwrap();
        let both = boolean(&split, &high, BoolOp::Cut).unwrap().unwrap();
        let record = both.clone();
        let surf = |i: usize| crate::offset::surf_of(&record, i);
        let halves = (0..record.face_count()).filter(|i| matches!(surf(*i), Some(crate::offset::Surf::Cylinder { .. }))).count();
        assert_eq!(halves, 2, "one face for each half of the shaft");
        let flats: Vec<usize> =
            (0..record.face_count()).filter(|i| matches!(surf(*i), Some(crate::offset::Surf::Plane { n, .. }) if n.x.abs() > 0.5)).collect();
        assert_eq!(flats.len(), 2, "{flats:?}");
        crate::test_repro::dump("delete_two_flats_split_shaft", &[("both", &both)]);
        crate::test_repro::note("delete_two_flats_split_shaft", &format!("scx_local::delete_faces of faces {flats:?} (the two flats)"));
        let err = delete_faces(&both, &flats).expect_err("refused");
        // scx refuses the junction itself as unsupported, and the pin refuses this input too
        // (scx reply 1207b, PF1366): a typed refusal either way, never a body.
        let said = err.to_string();
        assert!(said.contains("the faces beside the gap meet at (") && said.contains("in a way that can't be closed yet"), "{said}");
    }

    /// A cut across a shaft's sloping notch: the shaft's corners would move to the notch wall's
    /// two ends, and no ruling joins them (the wall meets the shaft in an ellipse). The shaft is
    /// not taken, so the refusal is the curved neighbour's.
    #[test]
    fn a_moving_shaft_that_would_close_off_a_ruling_is_refused_as_a_curved_neighbour() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        // The notch: above z = 30, beyond a wall from x = 5 at the floor to x = 8 at the top.
        let notch = crate::convex_polyhedron(&[
            half(Vec3::new(-1.0, 0.0, 0.3), 4.0),
            half(Vec3::new(0.0, 0.0, -1.0), -30.0),
            half(Vec3::new(0.0, 0.0, 1.0), 41.0),
            half(Vec3::new(1.0, 0.0, 0.0), 13.0),
            half(Vec3::new(0.0, 1.0, 0.0), 11.0),
            half(Vec3::new(0.0, -1.0, 0.0), 11.0),
        ])
        .unwrap();
        let notched = boolean(&shaft, &notch, BoolOp::Cut).unwrap().unwrap();
        // The cut y + z/2 >= 22 crosses the top, the wall, the floor and the shaft below it.
        let chunk = crate::convex_polyhedron(&[
            half(Vec3::new(0.0, -1.0, -0.5), -22.0),
            half(Vec3::new(0.0, 1.0, 0.0), 11.0),
            half(Vec3::new(0.0, 0.0, 1.0), 41.0),
            half(Vec3::new(1.0, 0.0, 0.0), 11.0),
            half(Vec3::new(-1.0, 0.0, 0.0), 11.0),
        ])
        .unwrap();
        let cut = boolean(&notched, &chunk, BoolOp::Cut).unwrap().unwrap();
        let record = cut.clone();
        let across: Vec<usize> = (0..record.face_count())
            .filter(|i| matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { n, .. }) if n.y.abs() > 0.5))
            .collect();
        assert_eq!(across.len(), 1, "{across:?}");
        // solidcore refused this; scx extends the shaft, the notch's top, wall and floor back
        // over the gap: the notched shaft again, exactly (its volume, a body the check passes).
        let healed = delete_faces(&cut, &across).unwrap();
        assert!(crate::failing_check(&healed).unwrap().passed(), "{:?}", crate::failing_check(&healed));
        let (v, w) = (healed.volume_at(1e-8).unwrap(), notched.volume_at(1e-8).unwrap());
        assert!((v - w).abs() < 1e-9 * w, "{v} vs {w}");
        assert!(v > cut.volume_at(1e-8).unwrap() + 1.0);
    }

    /// The faces a round or chamfer on the x = 8 shaft flat adds: not the lateral (radius 10), the caps or the flat.
    fn shaft_rims(b: &crate::Body) -> Vec<usize> {
        let record = (b).clone();
        (0..record.face_count())
            .filter(|i| match crate::offset::surf_of(&record, *i) {
                Some(crate::offset::Surf::Plane { n, .. }) => n.x.abs() < 1.0 - 1e-9 && n.z.abs() < 1.0 - 1e-9,
                Some(crate::offset::Surf::Cylinder { r, .. }) => (r - 10.0).abs() > 1e-9,
                _ => true,
            })
            .collect()
    }

    #[test]
    fn deleting_two_rounds_on_a_shaft_flat_gives_the_flatted_shaft() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let cut = box_solid(Vec3::new(8.0, -11.0, -1.0), Vec3::new(13.0, 11.0, 41.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let rounded = fillet(&flatted, &[Vec3::new(8.0, 6.0, 20.0), Vec3::new(8.0, -6.0, 20.0)], 1.0).unwrap();
        let rounds = shaft_rims(&rounded);
        assert_eq!(rounds.len(), 2, "{rounds:?}");
        let back = delete_faces(&rounded, &rounds).unwrap();
        assert_eq!(back.face_count(), flatted.face_count());
        let (v, w) = (back.volume_at(1e-3).unwrap(), flatted.volume_at(1e-3).unwrap());
        assert!((v - w).abs() < 1e-6 * w, "{v} vs {w}");
        sound(&back);
    }

    #[test]
    fn deleting_two_chamfers_on_a_shaft_flat_gives_the_flatted_shaft() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let cut = box_solid(Vec3::new(8.0, -11.0, -1.0), Vec3::new(13.0, 11.0, 41.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let chamfered = chamfer(&flatted, &[Vec3::new(8.0, 6.0, 20.0), Vec3::new(8.0, -6.0, 20.0)], 0.5).unwrap();
        let chamfers = shaft_rims(&chamfered);
        assert_eq!(chamfers.len(), 2, "{chamfers:?}");
        let back = delete_faces(&chamfered, &chamfers).unwrap();
        assert_eq!(back.face_count(), flatted.face_count());
        let (v, w) = (back.volume_at(1e-3).unwrap(), flatted.volume_at(1e-3).unwrap());
        assert!((v - w).abs() < 1e-6 * w, "{v} vs {w}");
        sound(&back);
    }

    /// A 160 x 100 x 10 plate whose back right corner is a round of radius 32.5 about (130, 67.5),
    /// tangent to the back at (130, 100) and meeting the right side at (160, 80) at a sharp
    /// edge. With `bevel`, a sketched chamfer cuts that edge instead: the right side stops at
    /// (160, `bevel`) and a line runs from there to the round at 40 degrees.
    fn arc_corner_plate(bevel: Option<f64>) -> crate::Body {
        use solidcraft_geom::PlaneGeom;
        use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2};
        let (center, radius) = (Vec2::new(130.0, 67.5), 32.5);
        let at = |t: f64| Vec2::new(center.x + radius * t.det_cos(), center.y + radius * t.det_sin());
        let meet = 12.5f64.det_atan2(30.0);
        let (side_top, from) = match bevel {
            Some(y) => (y, 40f64.to_radians()),
            None => (80.0, meet),
        };
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let mut segs = vec![line(Vec2::new(0.0, 0.0), Vec2::new(160.0, 0.0)), line(Vec2::new(160.0, 0.0), Vec2::new(160.0, side_top))];
        if bevel.is_some() {
            segs.push(line(Vec2::new(160.0, side_top), at(from)));
        }
        let quarter = std::f64::consts::FRAC_PI_2;
        segs.push(Seg2::Arc { center, radius, start: from, sweep: quarter - from });
        segs.push(line(at(quarter), Vec2::new(0.0, 100.0)));
        segs.push(line(Vec2::new(0.0, 100.0), Vec2::new(0.0, 0.0)));
        let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
        let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
        crate::extrude(&plane, &[region], 0.0, 10.0).unwrap().pop().unwrap()
    }

    #[test]
    fn deleting_a_sketched_chamfer_beside_a_round_corner_gives_the_sharp_corner() {
        let plain = arc_corner_plate(None);
        // At 65 the side's end lies nearer (160, 55), where the side's line meets the round's
        // circle on the far side, off the round, than (160, 80), where the corner closes.
        for side_top in [70.0, 65.0] {
            let bevelled = arc_corner_plate(Some(side_top));
            let bevel = faces_where(&bevelled, |p| p.x > 154.0 && p.y > side_top - 1.0 && p.y < 89.0);
            assert_eq!(bevel.len(), 1, "{side_top}: {bevel:?}");
            let case = format!("delete_faces_sketched_bevel_y{side_top}");
            crate::test_repro::dump(&case, &[("bevelled", &bevelled)]);
            crate::test_repro::note(&case, &format!("delete face index {bevel:?}: {:?}", delete_faces(&bevelled, &bevel).map(|b| b.face_count())));
            // The right side runs up to the round and the round back down to it: the gap's
            // corner moves along the cylinder, from the chamfer's end to (160, 80).
            let back = delete_faces(&bevelled, &bevel).unwrap_or_else(|e| panic!("{side_top}: {e}"));
            let (v, w) = (back.volume_at(1e-3).unwrap(), plain.volume_at(1e-3).unwrap());
            assert!((v - w).abs() < 1e-6 * w, "{side_top}: {v} vs {w}");
            assert_eq!(back.face_count(), plain.face_count(), "{side_top}");
            sound(&back);
        }
    }

    #[test]
    fn deleting_a_chamfer_on_the_edge_where_a_round_corner_meets_a_side_gives_the_sharp_edge() {
        let plain = arc_corner_plate(None);
        let chamfered = chamfer(&plain, &[Vec3::new(160.0, 80.0, 5.0)], 2.0).unwrap();
        assert_eq!(chamfered.face_count(), plain.face_count() + 1);
        let bevel = faces_where(&chamfered, |p| p.x > 155.0 && p.y > 75.0);
        assert_eq!(bevel.len(), 1, "{bevel:?}");
        let back = delete_faces(&chamfered, &bevel).unwrap();
        let (v, w) = (back.volume_at(1e-3).unwrap(), plain.volume_at(1e-3).unwrap());
        assert!((v - w).abs() < 1e-6 * w, "{v} vs {w}");
        assert_eq!(back.face_count(), plain.face_count());
        sound(&back);
    }

    /// An upright round whose foot a later round runs round (from the side across the bottom
    /// round and up over the upright's end) ends in that round's free-form corner patch, which
    /// no extension of the neighbours closes. The later round comes off, then the upright, and
    /// the later round goes back on along the side's bottom edges: its corner is made anew
    /// against the sharp upright edge, as if the upright round had never been there.
    #[test]
    fn deleting_a_round_that_ends_in_a_later_rounds_corner_patch_rebuilds_that_corner() {
        let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 30.0)).unwrap();
        let bottom = fillet(&block, &[Vec3::new(20.0, 0.0, 0.0)], 5.0).unwrap();
        let upright = fillet(&bottom, &[Vec3::new(0.0, 0.0, 15.0)], 3.0).unwrap();
        let chain = crate::tangent_chain(&upright, &[Vec3::new(0.0, 4.0, 0.101)]).unwrap();
        let input = fillet(&upright, &chain, 1.0).unwrap();
        let round = input.nearest_face(Vec3::new(0.879, 0.879, 15.0)).unwrap().1;
        // The later round along the side's bottom edge, whose name the healed face keeps.
        let side_round = Vec3::new(0.293, 12.5, 0.293);
        let side_face = input.nearest_face(side_round).unwrap().1;
        let corner = Vec3::new(0.05, 0.05, 18.0);
        assert!(!input.contains(corner), "the round is there before");

        let healed = delete_faces(&input, &[round]).unwrap();
        assert!(crate::validation::failing_check(&healed).unwrap().passed());
        assert_eq!(healed.unmeshed_display_faces(), 0);
        assert!(healed.volume_at(1e-8).unwrap() > input.volume_at(1e-8).unwrap());
        assert!(healed.contains(corner), "the upright edge is sharp");
        // Just above the bottom round the corner is sharp too; just below, the later round
        // rounds the side's bottom edge right up to it.
        assert!(healed.contains(Vec3::new(0.05, 0.05, 5.05)));
        assert!(!healed.contains(Vec3::new(0.1, 0.1, 4.98)));
        // As if the upright had never been rounded: the same as the later round put on the
        // side's two bottom edges of the block with only the bottom round.
        let never = fillet(&bottom, &[Vec3::new(0.0, 4.0, 0.101), Vec3::new(0.0, 12.5, 0.0)], 1.0).unwrap();
        assert_eq!(healed.face_count(), never.face_count());
        let (got, want) = (healed.volume_at(1e-8).unwrap(), never.volume_at(1e-8).unwrap());
        assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
        // The later round's face along the side keeps its name.
        let history = healed.history().unwrap();
        let kept = healed.nearest_face(side_round).unwrap().1;
        assert_eq!(history.faces[kept].origins, vec![crate::history::FaceOrigin::Face { operand: 0, face: side_face }]);
    }

    /// The same in a pocket's corner, where every round is concave (it fills the corner, so the
    /// round's corner patch runs out to a point where the upright and bottom rounds touch). The
    /// later round comes off by its neighbours' extensions; the upright comes off its bottom
    /// round, whose arc on the wall runs on round its own circle to the sharp corner; and the
    /// later round goes back on.
    #[test]
    fn deleting_a_pocket_corners_round_that_ends_in_a_later_rounds_corner_patch_rebuilds_that_corner() {
        let outer = box_solid(Vec3::new(-10.0, -10.0, -10.0), Vec3::new(50.0, 30.0, 30.0)).unwrap();
        let hole = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 40.0)).unwrap();
        let pocket = boolean(&outer, &hole, BoolOp::Cut).unwrap().unwrap();
        let bottom = fillet(&pocket, &[Vec3::new(20.0, 0.0, 0.0)], 5.0).unwrap();
        let upright = fillet(&bottom, &[Vec3::new(0.0, 0.0, 15.0)], 3.0).unwrap();
        let chain = crate::tangent_chain(&upright, &[Vec3::new(0.0, 12.0, 0.0)]).unwrap();
        let input = fillet(&upright, &chain, 1.0).unwrap();
        let round = input.nearest_face(Vec3::new(0.879, 0.879, 15.0)).unwrap().1;
        let side_round = Vec3::new(0.293, 12.5, 0.293);
        let side_face = input.nearest_face(side_round).unwrap().1;
        let corner = Vec3::new(0.05, 0.05, 18.0);
        assert!(input.contains(corner), "the round fills the corner before");

        let healed = delete_faces(&input, &[round]).unwrap();
        assert!(crate::validation::failing_check(&healed).unwrap().passed());
        assert_eq!(healed.unmeshed_display_faces(), 0);
        assert!(healed.volume_at(1e-8).unwrap() < input.volume_at(1e-8).unwrap());
        assert!(!healed.contains(corner), "the upright corner is sharp");
        // As if the upright had never been rounded: the later round on the wall's two bottom
        // edges of the pocket with only the bottom round.
        let never = fillet(&bottom, &[Vec3::new(0.0, 4.0, 0.101), Vec3::new(0.0, 12.5, 0.0)], 1.0).unwrap();
        assert_eq!(healed.face_count(), never.face_count());
        let (got, want) = (healed.volume_at(1e-8).unwrap(), never.volume_at(1e-8).unwrap());
        assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
        let history = healed.history().unwrap();
        let kept = healed.nearest_face(side_round).unwrap().1;
        assert_eq!(history.faces[kept].origins, vec![crate::history::FaceOrigin::Face { operand: 0, face: side_face }]);
    }

    /// A pocket's upright round (r3) whose foot ends on the bottom round (r5) along the wall it
    /// is tangent to: the bottom round's arc on the other wall stops short of the sharp corner
    /// and runs on round its own circle to it.
    #[test]
    fn deleting_a_pocket_corners_upright_round_runs_the_bottom_rounds_arc_on_to_the_corner() {
        let outer = box_solid(Vec3::new(-10.0, -10.0, -10.0), Vec3::new(50.0, 30.0, 30.0)).unwrap();
        let hole = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 40.0)).unwrap();
        let pocket = boolean(&outer, &hole, BoolOp::Cut).unwrap().unwrap();
        let bottom = fillet(&pocket, &[Vec3::new(20.0, 0.0, 0.0)], 5.0).unwrap();
        let input = fillet(&bottom, &[Vec3::new(0.0, 0.0, 15.0)], 3.0).unwrap();
        let round = input.nearest_face(Vec3::new(0.879, 0.879, 15.0)).unwrap().1;
        let healed = delete_faces(&input, &[round]).unwrap();
        assert!(crate::validation::failing_check(&healed).unwrap().passed());
        assert_eq!(healed.face_count(), bottom.face_count());
        let (got, want) = (healed.volume_at(1e-8).unwrap(), bottom.volume_at(1e-8).unwrap());
        assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
        assert!(!healed.contains(Vec3::new(0.05, 0.05, 18.0)));
    }

    /// A blind hole's wall picked alone: its floor has no edge left on the rest of the body, so
    /// the plain pick is refused and the grown entry takes the floor along and closes the hole,
    /// in a plain plate and where the floor lies on a plate under a pin.
    #[test]
    fn deleting_a_blind_holes_wall_alone_closes_the_hole() {
        use super::{Growth, delete_faces_grown};

        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let drill = cylinder(Vec3::new(30.0, 20.0, 5.0), Vec3::Z, 3.0, 6.0).unwrap();
        let holed = boolean(&plate, &drill, BoolOp::Cut).unwrap().unwrap();
        let wall = holed.nearest_face(Vec3::new(33.0, 20.0, 7.0)).unwrap().1;
        let floor = holed.nearest_face(Vec3::new(30.0, 20.0, 5.0)).unwrap().1;
        assert!(delete_faces(&holed, &[wall]).is_err(), "the plain pick stays refused");
        let grown = delete_faces_grown(&holed, &[wall]).unwrap();
        assert_eq!((grown.added.clone(), grown.growth), (vec![floor], Some(Growth::Enclosed)));
        assert!((grown.body.volume_at(1e-8).unwrap() - 24000.0).abs() < 1e-6);
        assert_eq!(grown.body.face_count(), 6);
        sound(&grown.body);

        let plate = box_solid(Vec3::ZERO, Vec3::new(160.0, 100.0, 10.0)).unwrap();
        let pin = cylinder(Vec3::new(80.0, 30.0, 10.0), Vec3::Y, 2.5, 40.0).unwrap();
        let pinned = boolean(&plate, &pin, BoolOp::Union).unwrap().unwrap();
        let want = pinned.volume_at(1e-8).unwrap();
        let drill = cylinder(Vec3::new(80.0, 50.0, 10.0), Vec3::Z, 1.0, 4.0).unwrap();
        let holed = boolean(&pinned, &drill, BoolOp::Cut).unwrap().unwrap();
        let wall = holed.nearest_face(Vec3::new(81.0, 50.0, 11.0)).unwrap().1;
        let grown = delete_faces_grown(&holed, &[wall]).unwrap();
        assert_eq!(grown.added.len(), 1);
        let v = grown.body.volume_at(1e-8).unwrap();
        assert!((v - want).abs() < 1e-6 * want, "{v} against {want}");
        assert_eq!(grown.body.face_count(), pinned.face_count());
    }

    /// Only a face whose every edge borders the chosen faces goes along: a blind hole's floor
    /// does when its wall is chosen, a notch's floor does not when its three walls are (one of
    /// its edges is on the plate's side).
    #[test]
    fn only_a_face_with_no_free_edge_goes_with_the_chosen_faces() {
        use std::collections::BTreeSet;

        use super::enclosed_faces;

        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let drill = cylinder(Vec3::new(30.0, 20.0, 5.0), Vec3::Z, 3.0, 6.0).unwrap();
        let holed = boolean(&plate, &drill, BoolOp::Cut).unwrap().unwrap();
        let rec = holed.clone();
        let wall = holed.nearest_face(Vec3::new(33.0, 20.0, 7.0)).unwrap().1;
        let floor = holed.nearest_face(Vec3::new(30.0, 20.0, 5.0)).unwrap().1;
        assert_eq!(enclosed_faces(&rec, &BTreeSet::from([wall])), vec![floor]);

        let notch = box_solid(Vec3::new(50.0, 15.0, 5.0), Vec3::new(61.0, 25.0, 11.0)).unwrap();
        let notched = boolean(&plate, &notch, BoolOp::Cut).unwrap().unwrap();
        let rec = notched.clone();
        let walls: BTreeSet<usize> = [Vec3::new(55.0, 15.0, 7.0), Vec3::new(55.0, 25.0, 7.0), Vec3::new(50.0, 20.0, 7.0)]
            .iter()
            .map(|p| notched.nearest_face(*p).unwrap().1)
            .collect();
        assert_eq!(walls.len(), 3);
        assert!(enclosed_faces(&rec, &walls).is_empty());
    }

    /// The plain pick runs first: a pick that heals on its own grows nothing and gives the plain
    /// result (a boss top inside its deleted round has the topology of a hole's floor, yet must
    /// stay), and a refusal with nothing to grow keeps its words.
    #[test]
    fn a_pick_that_heals_on_its_own_grows_nothing() {
        use super::delete_faces_grown;

        let same = |body: &crate::Body, picks: &[usize]| {
            let plain = delete_faces(body, picks).unwrap();
            let grown = delete_faces_grown(body, picks).unwrap();
            assert!(grown.added.is_empty() && grown.growth.is_none(), "{picks:?}: {:?}", grown.added);
            assert_eq!(grown.body.face_count(), plain.face_count());
            let (v, w) = (grown.body.volume_at(1e-3).unwrap(), plain.volume_at(1e-3).unwrap());
            assert!((v - w).abs() < 1e-9 * w.abs().max(1.0), "{picks:?}: {v} vs {w}");
        };
        let post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 30.0).unwrap();
        let chamfered = chamfer(&post, &[Vec3::new(10.0, 0.0, 30.0)], 2.0).unwrap();
        same(&chamfered, &cone_faces(&chamfered, false));
        // solidcore refused the wall under the chamfer; scx heals it (to the frustum
        // `deleting_a_post_chamfer_gives_the_plain_post_and_its_wall_is_refused` checks), so it
        // too grows nothing.
        same(&chamfered, &cylinder_faces(&chamfered));

        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let boss = cylinder(Vec3::new(20.0, 15.0, 5.0), Vec3::Z, 5.0, 8.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        for edge in [Vec3::new(25.0, 15.0, 5.0), Vec3::new(25.0, 15.0, 13.0)] {
            let rounded = fillet(&bossed, &[edge], 1.0).unwrap();
            let record = rounded.clone();
            let round: Vec<usize> = (0..record.face_count())
                .filter(|i| {
                    !matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { .. } | crate::offset::Surf::Cylinder { .. }))
                })
                .collect();
            assert_eq!(round.len(), 1, "{edge:?}");
            same(&rounded, &round);
        }

        let b = box_solid(Vec3::ZERO, Vec3::new(25.0, 25.0, 10.0)).unwrap();
        let picks = [Vec3::new(12.5, 0.0, 0.0), Vec3::new(25.0, 12.5, 0.0), Vec3::new(12.5, 25.0, 0.0), Vec3::new(0.0, 12.5, 0.0)];
        let rounded = fillet(&b, &picks, 2.0).unwrap();
        let record = rounded.clone();
        let rounds: Vec<usize> =
            (0..record.face_count()).filter(|i| !matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { .. }))).collect();
        same(&rounded, &rounds);

        let (post, round) = post_with_a_round_cut();
        same(&post, &round);

        let ball = crate::sphere(Vec3::ZERO, 5.0).unwrap();
        let upper = box_solid(Vec3::new(-6.0, -6.0, 0.0), Vec3::new(6.0, 6.0, 6.0)).unwrap();
        let half = boolean(&ball, &upper, BoolOp::Intersect).unwrap().unwrap();
        let rim = crate::tangent_chain(&half, &[Vec3::new(0.0, 5.0, 0.0)]).unwrap();
        let rounded = fillet(&half, &rim, 1.0).unwrap();
        let names = &rounded.history().unwrap().faces;
        let rounds: Vec<usize> = names
            .iter()
            .enumerate()
            .filter(|(_, f)| f.origins.iter().any(|o| matches!(o, crate::history::FaceOrigin::Edge { .. })))
            .map(|(i, _)| i)
            .collect();
        // One face on scx's closed rim edge, two on solidcore's split rim.
        assert!(matches!(rounds.len(), 1 | 2), "{rounds:?}");
        let input = rounded.clone().without_history();
        let picks: Vec<usize> = rounds.iter().rev().copied().chain(rounds.last().copied()).collect();
        same(&input, &picks);
    }

    /// The grown entry takes the face the refusal of
    /// `a_wall_side_left_standing_is_named_in_the_refusal` names, and the wall goes.
    #[test]
    fn the_grown_entry_takes_the_wall_side_left_standing() {
        use super::{Growth, delete_faces_grown};

        let plate = box_solid(Vec3::ZERO, Vec3::new(400.0, 200.0, 40.0)).unwrap();
        let wall = box_solid(Vec3::new(180.0, 40.0, 40.0), Vec3::new(220.0, 160.0, 120.0)).unwrap();
        let body = boolean(&plate, &wall, BoolOp::Union).unwrap().unwrap();
        let top_ends_and_side =
            [Vec3::new(200.0, 100.0, 120.0), Vec3::new(220.0, 100.0, 80.0), Vec3::new(200.0, 40.0, 80.0), Vec3::new(200.0, 160.0, 80.0)];
        let picked = picked_faces(&body, &top_ends_and_side);
        let other_side = picked_faces(&body, &[Vec3::new(180.0, 100.0, 80.0)]);
        let grown = delete_faces_grown(&body, &picked).unwrap();
        assert_eq!((grown.added, grown.growth), (other_side, Some(Growth::Stranded)));
        assert!((volume(&grown.body) - 3_200_000.0).abs() < 1e-6 * 3_200_000.0, "{}", volume(&grown.body));
        assert_eq!(grown.body.face_count(), 6);
    }

    /// Decision 245: rows of edges by their end vertices. One edge between two vertices, and two in a
    /// row, are open; an edge that ends where it starts, a rim in two halves and a triangle are closed,
    /// also beside an open row.
    #[test]
    fn a_row_of_edges_is_open_only_where_it_has_loose_ends() {
        use super::all_open_rows;

        assert!(all_open_rows(&[]));
        assert!(all_open_rows(&[[1, 2]]));
        assert!(all_open_rows(&[[1, 2], [5, 6], [3, 2]]));
        for closed in [&[[4, 4]][..], &[[1, 2], [2, 1]], &[[1, 2], [3, 1], [2, 3]], &[[7, 8], [4, 4]], &[[1, 2], [7, 8], [2, 1]]] {
            assert!(!all_open_rows(closed), "{closed:?}");
        }
    }

    /// Decision 245: the face left over keeps its closed rim, so it is not taken along; the refusal
    /// names it, and picked too it goes. A 40 x 30 x 20 plate with a hole of radius 10 through it,
    /// its rim chamfered 1 or rounded 2, the wall picked: 24000 with the chamfer or round picked too.
    /// And a 40 x 30 x 5 plate with a pin of radius 8 on it, only the pin's top picked: 6000 with
    /// its wall. The chamfer's cone runs on to its point instead, with nothing added: the plate less a
    /// cone 11 deep (24000 - 1331 pi / 3). So does a countersink's, from radius 4 to 9: a cone 9 deep
    /// (24000 - 243 pi).
    #[test]
    fn a_face_that_keeps_a_closed_rim_is_named_and_never_taken_along() {
        use super::delete_faces_grown;
        use crate::offset::{Surf, surf_of};

        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 10.0, 22.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let rim = [Vec3::new(30.0, 15.0, 20.0)];
        let thin = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let post = cylinder(Vec3::new(20.0, 15.0, 5.0), Vec3::Z, 8.0, 10.0).unwrap();
        let bossed = boolean(&thin, &post, BoolOp::Union).unwrap().unwrap();
        let of = |b: &crate::Body, keep: &dyn Fn(&Surf) -> bool| -> Vec<usize> {
            (0..b.face_count()).filter(|&f| surf_of(b, f).is_some_and(|s| keep(&s))).collect()
        };
        let (chamfered, rounded) = (chamfer(&holed, &rim, 1.0).unwrap(), fillet(&holed, &rim, 2.0).unwrap());
        let narrow = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 4.0, 22.0).unwrap();
        let sunk = chamfer(&boolean(&plate, &narrow, BoolOp::Cut).unwrap().unwrap(), &[Vec3::new(24.0, 15.0, 20.0)], 5.0).unwrap();
        let [cone, sink] = [&chamfered, &sunk].map(|b| of(b, &|s| matches!(s, Surf::Cone { .. })));
        let torus = of(&rounded, &|s| matches!(s, Surf::Torus { .. }));
        let pit = 24000.0 - 1331.0 * std::f64::consts::PI / 3.0;
        for (what, body, pick, left, whole, alone) in [
            ("chamfer", &chamfered, cylinder_faces(&chamfered), cone, 24000.0, Some(pit)),
            ("countersink", &sunk, cylinder_faces(&sunk), sink, 24000.0, Some(24000.0 - 243.0 * std::f64::consts::PI)),
            ("round", &rounded, cylinder_faces(&rounded), torus, 24000.0, None),
            ("pin", &bossed, picked_faces(&bossed, &[Vec3::new(20.0, 15.0, 15.0)]), cylinder_faces(&bossed), 6000.0, None),
        ] {
            assert_eq!((pick.len(), left.len()), (1, 1), "{what}");
            match delete_faces_grown(body, &pick) {
                Ok(grown) => {
                    assert!(grown.added.is_empty(), "{what}: {:?}", grown.added);
                    // Test change: scx 0.5.0 carries the cone on to its point, so this case is measured now, on the
                    // exact faces: a mesh of the cone is 0.14 mm3 off (decision 245, scx PF11984).
                    let (v, want) = (grown.body.volume_at(1e-9).unwrap(), alone.unwrap_or(f64::NAN));
                    assert!((v - want).abs() < 1e-6 * want, "{what}: {v} against {want}");
                }
                Err(e) => {
                    assert!(alone.is_none(), "{what}: the cone runs on to its point: {e}");
                    let (e, at) = (e.to_string(), crate::surface_untrim::face_point(body, left[0]).unwrap());
                    let (named, _) = super::face_in_words(body, left[0], Some(at));
                    assert!(e.contains(&named) && e.contains("Select it too if it should go"), "{what}: {e}");
                }
            }
            let both = delete_faces(body, &[pick[0], left[0]]).unwrap();
            assert!((volume(&both) - whole).abs() < 1e-6 * whole, "{what}: {}", volume(&both));
        }
    }

    /// A plate 40 x 40 x 10, its top at z 10, and posts of `side` mm square and 5 high on its top
    /// that hang 2 over its side x = 40, one round each y of `ys`.
    fn posts_over_the_edge(side: f64, ys: &[f64]) -> crate::Body {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 10.0)).unwrap();
        ys.iter().fold(plate, |body, y| {
            let low = Vec3::new(42.0 - side, y - side / 2.0, 10.0);
            boolean(&body, &box_solid(low, low + Vec3::new(side, side, 5.0)).unwrap(), BoolOp::Union).unwrap().unwrap()
        })
    }

    /// A post on a plate that hangs over its edge, its top and four sides picked: the refusal names
    /// the underside it lacks, with its place, and the grown entry takes it: the plate is whole again,
    /// 40 * 40 * 10 mm3 and six faces.
    #[test]
    fn a_post_over_the_edge_names_its_underside_and_the_grown_entry_takes_it() {
        use super::{Growth, delete_faces_grown};

        let body = posts_over_the_edge(6.0, &[20.0]);
        let at = [[39.0, 20.0, 15.0], [36.0, 20.0, 12.0], [42.0, 20.0, 12.0], [39.0, 17.0, 12.0], [39.0, 23.0, 12.0]];
        let picked = picked_faces(&body, &at.map(|[x, y, z]| Vec3::new(x, y, z)));
        let under = picked_faces(&body, &[Vec3::new(41.0, 20.0, 10.0)]);
        let why = delete_faces(&body, &picked).unwrap_err().to_string();
        assert!(why.contains("their underside is not selected: the flat face facing -Z (down) at (41, 20, 10). Select it too"), "{why}");
        let grown = delete_faces_grown(&body, &picked).unwrap();
        assert_eq!((grown.added, grown.growth), (under, Some(Growth::Underside)));
        assert!((volume(&grown.body) - 16000.0).abs() < 1e-6, "{}", volume(&grown.body));
        assert_eq!(grown.body.face_count(), 6);
    }

    /// Three such posts picked together, each without its underside: scx names one post's at a time, and
    /// the grown entry asks again after each, until the plate is whole.
    #[test]
    fn several_posts_over_the_edge_get_their_undersides_one_by_one() {
        use super::{Growth, delete_faces_grown};

        let ys = [8.0, 20.0, 32.0];
        let body = posts_over_the_edge(6.0, &ys);
        let sides = |y: f64| {
            [[39.0, y, 15.0], [36.0, y, 12.0], [42.0, y, 12.0], [39.0, y - 3.0, 12.0], [39.0, y + 3.0, 12.0]].map(|[x, y, z]| Vec3::new(x, y, z))
        };
        let picked = picked_faces(&body, &ys.iter().flat_map(|&y| sides(y)).collect::<Vec<_>>());
        let mut under = picked_faces(&body, &ys.map(|y| Vec3::new(41.0, y, 10.0)));
        let grown = delete_faces_grown(&body, &picked).unwrap();
        let mut added = grown.added;
        added.sort_unstable();
        under.sort_unstable();
        assert_eq!((added, grown.growth), (under, Some(Growth::Underside)));
        assert!((volume(&grown.body) - 16000.0).abs() < 1e-6, "{}", volume(&grown.body));
        assert_eq!(grown.body.face_count(), 6);
    }

    /// A tetra on a 60 x 40 x 10 plate: base (20, 10), (40, 10), (30, 30) on the plate's top and
    /// apex (30, 17, 20), with the points on its three sloped faces.
    fn tetra_on_a_plate() -> (crate::Body, [Vec3; 3]) {
        use solidcraft_geom::Vec3Geom;

        let (a, b, c, apex) = (Vec3::new(20.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 10.0), Vec3::new(30.0, 30.0, 10.0), Vec3::new(30.0, 17.0, 20.0));
        let middle = (a + b + c + apex) / 4.0;
        let side = |p: Vec3, q: Vec3| {
            let n = (q - p).cross(apex - p);
            let n = if n.dot(middle - p) > 0.0 { -n } else { n };
            half(n, n.dot(p))
        };
        let tetra = convex_polyhedron(&[half(-Vec3::Z, -9.0), side(a, b), side(b, c), side(c, a)]).unwrap();
        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        (boolean(&plate, &tetra, BoolOp::Union).unwrap().unwrap(), [(a + b + apex) / 3.0, (b + c + apex) / 3.0, (c + a + apex) / 3.0])
    }

    /// `delete_faces_grown` of `face` on `body`: where the plain pick is refused (as the old
    /// kernel refused each of these), grown by `growth` with `added` faces, giving the plate
    /// (`whole` mm3, 6 faces, sound) back; where scx heals the plain pick, that heal is the
    /// answer and nothing grows (the plain pick always runs first). Main asserted the plain
    /// refusal itself, the old kernel's; the port pins no refusal.
    fn grows_to_the_plate(name: &str, body: &crate::Body, face: usize, added: usize, growth: super::Growth, whole: f64) {
        let grown = super::delete_faces_grown(body, &[face]).unwrap_or_else(|e| panic!("{name}: {e}"));
        match delete_faces(body, &[face]) {
            Ok(plain) => {
                assert!(grown.added.is_empty() && grown.growth.is_none(), "{name}: {:?}", grown.added);
                assert_eq!(grown.body.face_count(), plain.face_count(), "{name}");
            }
            Err(_) => {
                assert_eq!((grown.added.len(), grown.growth), (added, Some(growth)), "{name}");
                let v = grown.body.volume_at(1e-8).unwrap();
                assert!((v - whole).abs() < 1e-6 * whole, "{name}: {v}");
                assert_eq!(grown.body.face_count(), 6, "{name}");
                sound(&grown.body);
            }
        }
    }

    /// A lump the corner solve shrinks to nothing goes with the pick: any one face of a tetra on
    /// a plate, or a ramp wedge's slope, gives the plate back.
    #[test]
    fn one_face_of_a_tetra_or_a_ramp_takes_the_faces_the_heal_empties() {
        use super::Growth;

        let (tetra, sides) = tetra_on_a_plate();
        for p in sides {
            let face = tetra.nearest_face(p).unwrap().1;
            grows_to_the_plate(&format!("tetra {p:?}"), &tetra, face, 2, Growth::Emptied, 24000.0);
        }

        let ramp = convex_polyhedron(&[
            half(-Vec3::Z, -9.0),
            half(Vec3::X, 40.0),
            half(-Vec3::Y, -10.0),
            half(Vec3::Y, 30.0),
            half(Vec3::new(-1.0, 0.0, 2.0), 0.0),
        ])
        .unwrap();
        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let ramped = boolean(&plate, &ramp, BoolOp::Union).unwrap().unwrap();
        let slope = ramped.nearest_face(Vec3::new(30.0, 20.0, 15.0)).unwrap().1;
        grows_to_the_plate("ramp slope", &ramped, slope, 3, Growth::Emptied, 24000.0);
    }

    /// One wall of a notch is both: the other wall shrinks to its own mouth edge and goes along,
    /// for the V notch through a block's front and a flat arrow notched in its back edge.
    #[test]
    fn one_wall_of_a_notch_takes_the_other_wall_along() {
        use super::Growth;

        let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 10.0)).unwrap();
        let wedge = convex_polyhedron(&[
            half(-Vec3::Z, 1.0),
            half(Vec3::Z, 11.0),
            half(-Vec3::Y, 1.0),
            half(Vec3::new(-1.0, 1.0, 0.0), -15.0),
            half(Vec3::new(1.0, 1.0, 0.0), 25.0),
        ])
        .unwrap();
        let notched = boolean(&block, &wedge, BoolOp::Cut).unwrap().unwrap();
        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let arrow = convex_polyhedron(&[
            half(-Vec3::Z, 1.0),
            half(Vec3::Z, 11.0),
            half(Vec3::Y, 41.0),
            half(Vec3::new(-1.0, -1.0, 0.0), -65.0),
            half(Vec3::new(1.0, -1.0, 0.0), -5.0),
        ])
        .unwrap();
        let arrowed = boolean(&plate, &arrow, BoolOp::Cut).unwrap().unwrap();
        for (body, wall, whole) in [(&notched, Vec3::new(17.5, 2.5, 5.0), 8000.0), (&arrowed, Vec3::new(27.5, 37.5, 5.0), 24000.0)] {
            let face = body.nearest_face(wall).unwrap().1;
            grows_to_the_plate(&format!("{wall:?}"), body, face, 1, Growth::Emptied, whole);
        }
    }

    /// What is left of a boss or pocket that no longer closes round goes whole: a box boss short
    /// of a side or its top, a ramp short of a side, a truncated pyramid short of a side, a pocket
    /// short of a wall or its floor. Each gives the plate back.
    ///
    /// Test change: a pin short of its top is no such case here. Its wall keeps its closed rim and is
    /// never taken along (decision 245, `a_face_that_keeps_a_closed_rim_is_named_and_never_taken_along`).
    /// The solid its top stands for takes it.
    #[test]
    fn a_boss_or_pocket_that_cannot_stand_goes_whole() {
        use super::Growth;

        let plate = || box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let join = |b: &crate::Body| boolean(&plate(), b, BoolOp::Union).unwrap().unwrap();
        let boss = join(&box_solid(Vec3::new(20.0, 10.0, 10.0), Vec3::new(40.0, 30.0, 20.0)).unwrap());
        let ramp = join(
            &convex_polyhedron(&[
                half(-Vec3::Z, -9.0),
                half(Vec3::X, 40.0),
                half(-Vec3::Y, -10.0),
                half(Vec3::Y, 30.0),
                half(Vec3::new(-1.0, 0.0, 2.0), 0.0),
            ])
            .unwrap(),
        );
        let frustum = join(
            &convex_polyhedron(&[
                half(-Vec3::Z, -9.0),
                half(Vec3::Z, 15.0),
                half(Vec3::new(-1.0, 0.0, 1.0), -10.0),
                half(Vec3::new(1.0, 0.0, 1.0), 50.0),
                half(Vec3::new(0.0, -1.0, 1.0), 0.0),
                half(Vec3::new(0.0, 1.0, 1.0), 40.0),
            ])
            .unwrap(),
        );
        let pin = join(&cylinder(Vec3::new(30.0, 20.0, 10.0), Vec3::Z, 5.0, 10.0).unwrap());
        let pocket = boolean(&plate(), &box_solid(Vec3::new(20.0, 10.0, 5.0), Vec3::new(40.0, 30.0, 11.0)).unwrap(), BoolOp::Cut).unwrap().unwrap();
        let cases = [
            ("box boss side", &boss, Vec3::new(20.0, 20.0, 15.0), 4),
            ("box boss top", &boss, Vec3::new(30.0, 20.0, 20.0), 4),
            ("ramp side", &ramp, Vec3::new(35.0, 10.0, 12.0), 3),
            ("truncated pyramid side", &frustum, Vec3::new(22.5, 20.0, 12.5), 4),
            ("pocket wall", &pocket, Vec3::new(20.0, 20.0, 7.0), 4),
            ("pocket floor", &pocket, Vec3::new(30.0, 20.0, 5.0), 4),
        ];
        for (name, body, at, added) in cases {
            let face = body.nearest_face(at).unwrap().1;
            grows_to_the_plate(name, body, face, added, Growth::Lump, 24000.0);
        }
        let top = pin.nearest_face(Vec3::new(30.0, 20.0, 20.0)).unwrap().1;
        assert!(super::delete_faces_grown(&pin, &[top]).map_or(true, |g| g.added.is_empty()));
        let whole = super::delete_faces_grown_whole(&pin, &[top]).unwrap();
        assert_eq!(whole.added.len(), 1);
        assert!((volume(&whole.body) - 24000.0).abs() < 1e-6 * 24000.0);
    }

    /// A lump that still closes round, or is not a lump on a base, keeps the plain refusal word
    /// for word: a boss flush with the plate's edge (no footprint loop), and a boss or a low wide
    /// disc over half the body's size. A truncated pyramid's top and a hex boss's side heal plain
    /// and grow nothing. Where scx heals one of the first plainly (the old kernel refused each),
    /// that heal is the answer and nothing grows.
    #[test]
    fn a_lump_past_the_bounds_keeps_the_plain_refusal() {
        use super::delete_faces_grown;

        let plate = || box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let join = |b: &crate::Body| boolean(&plate(), b, BoolOp::Union).unwrap().unwrap();
        let flush = join(&box_solid(Vec3::new(0.0, 10.0, 10.0), Vec3::new(20.0, 30.0, 20.0)).unwrap());
        let big = join(&box_solid(Vec3::new(5.0, 5.0, 10.0), Vec3::new(55.0, 35.0, 40.0)).unwrap());
        let disc = join(&cylinder(Vec3::new(30.0, 20.0, 10.0), Vec3::Z, 19.0, 5.0).unwrap());
        for (name, body, at) in [
            ("flush side", &flush, Vec3::new(20.0, 20.0, 15.0)),
            ("flush top", &flush, Vec3::new(10.0, 20.0, 20.0)),
            ("big side", &big, Vec3::new(5.0, 20.0, 25.0)),
            ("wide disc top", &disc, Vec3::new(30.0, 20.0, 15.0)),
        ] {
            let face = body.nearest_face(at).unwrap().1;
            match (delete_faces(body, &[face]), delete_faces_grown(body, &[face])) {
                (Err(plain), Err(grown)) => assert_eq!(grown.to_string(), plain.to_string(), "{name}"),
                (Err(plain), Ok(grown)) => panic!("{name}: {plain} grew by {:?}: {:?}", grown.growth, grown.added),
                (Ok(plain), Ok(grown)) => {
                    assert!(grown.added.is_empty(), "{name}");
                    assert_eq!(grown.body.face_count(), plain.face_count(), "{name}");
                }
                (Ok(_), Err(e)) => panic!("{name}: {e}"),
            }
        }

        let frustum = join(
            &convex_polyhedron(&[
                half(-Vec3::Z, -9.0),
                half(Vec3::Z, 15.0),
                half(Vec3::new(-1.0, 0.0, 1.0), -10.0),
                half(Vec3::new(1.0, 0.0, 1.0), 50.0),
                half(Vec3::new(0.0, -1.0, 1.0), 0.0),
                half(Vec3::new(0.0, 1.0, 1.0), 40.0),
            ])
            .unwrap(),
        );
        let hex: Vec<HalfSpace> = (0..6)
            .map(|k| f64::from(k) * std::f64::consts::FRAC_PI_3)
            .map(|t| half(Vec3::new(t.det_cos(), t.det_sin(), 0.0), 30.0 * t.det_cos() + 20.0 * t.det_sin() + 8.0))
            .chain([half(-Vec3::Z, -9.0), half(Vec3::Z, 20.0)])
            .collect();
        let hex = join(&convex_polyhedron(&hex).unwrap());
        for (name, body, at) in [("frustum top", &frustum, Vec3::new(30.0, 20.0, 15.0)), ("hex side", &hex, Vec3::new(38.0, 20.0, 15.0))] {
            let face = body.nearest_face(at).unwrap().1;
            let plain = delete_faces(body, &[face]).unwrap_or_else(|e| panic!("{name}: {e}"));
            let grown = delete_faces_grown(body, &[face]).unwrap();
            assert!(grown.added.is_empty(), "{name}");
            assert_eq!(grown.body.face_count(), plain.face_count(), "{name}");
        }
    }

    /// #36310: a blind hole (r 10, 4 deep) under a 1 mm chamfer, its wall and floor deleted, or its
    /// wall alone, which grows to take the floor. The chamfer's cone is `z = t - 11 + r` for a plate `t` thick, so in 5 mm it
    /// comes out through the underside with radius 6: `6000 - 5 pi (11² + 11 6 + 6²) / 3`, where
    /// the plain heal gave the whole cone's 6000 - 1331 pi / 3 with its tip 6 below the plate.
    /// In 10.95 mm only the last 0.05 comes out. In 20 mm the tip is inside and the plain heal
    /// is right, so it is kept as it was.
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form volumes, not geometry
    fn deleting_a_blind_chamfered_holes_wall_trims_the_cone_by_the_underside() {
        use std::f64::consts::PI;
        for thick in [5.0, 7.0, 10.95, 20.0] {
            let blind = blind_chamfered_hole(thick, None);
            let out = (11.0_f64 - thick).max(0.0);
            let expected = 1200.0 * thick - PI * (1331.0 - out.powi(3)) / 3.0;
            let wall = cylinder_faces(&blind);
            let floor = faces_where(&blind, |p| (p.z - (thick - 4.0)).abs() < 1e-9 && (p.x - 20.0).hypot(p.y - 15.0) < 10.1);
            assert_eq!((wall.len(), floor.len()), (1, 1), "{thick}");
            let picks = [wall[0], floor[0]];
            let grown = super::delete_faces_grown(&blind, &wall).unwrap();
            assert_eq!(grown.added, floor, "{thick}");
            for healed in [delete_faces(&blind, &picks).unwrap(), grown.body] {
                let v = healed.volume_at(1e-6).unwrap();
                assert!((v - expected).abs() < 1e-7 * expected, "{thick} {picks:?}: {v} vs {expected}");
                assert_eq!(healed.face_count(), 7, "{thick} {picks:?}");
                assert_eq!(cone_faces(&healed, false).len(), 1, "{thick} {picks:?}");
                assert_eq!(crate::validity::crossing(&healed).unwrap(), None, "{thick} {picks:?}");
                // the cone is still the chamfer's face, and every other face its own
                let history = healed.history().unwrap();
                let from: std::collections::BTreeSet<_> = history.faces.iter().flat_map(|f| f.origins.iter().copied()).collect();
                let kept: std::collections::BTreeSet<_> = (0..blind.face_count())
                    .filter(|f| *f != wall[0] && *f != floor[0])
                    .map(|face| crate::history::FaceOrigin::Face { operand: 0, face })
                    .collect();
                assert_eq!(from, kept, "{thick} {picks:?}");
            }
        }
    }

    /// #36310 review: a floor thinner than a fiftieth of the hole's radius (0.15 of 10) lets the
    /// cone through the underside too, with radius 6.85 there; a bore along either axis whose top
    /// is 0.1 under the floor is crossed by the cone the same either way.
    #[test]
    fn a_thin_floor_over_air_does_not_hide_that_the_cone_needs_trimming() {
        use std::f64::consts::PI;
        let picks = |b: &crate::Body, thick: f64| {
            faces_where(b, |p| {
                let rho = Vec3::new(p.x, p.y, 0.0).distance(Vec3::new(20.0, 15.0, 0.0));
                p.z > thick - 4.0 - 1e-9 && p.z < thick - 1.0 + 1e-9 && rho < 10.0 + 1e-3
            })
        };
        let thin = blind_chamfered_hole(4.15, None);
        let expected = 1200.0 * 4.15 - PI * (1331.0 - 6.85 * 6.85 * 6.85) / 3.0;
        let v = delete_faces(&thin, &picks(&thin, 4.15)).unwrap().volume_at(1e-6).unwrap();
        assert!((v - expected).abs() < 1e-6 * expected, "{v} vs {expected}");
        // The bores: each is the plate less the bore and the cone, as cuts make it.
        let volumes = [(Vec3::new(-1.0, 15.0, 14.9), Vec3::X), (Vec3::new(20.0, -1.0, 14.9), Vec3::Y)].map(|(from, along)| {
            let bore = cylinder(from, along, 1.0, 42.0).unwrap();
            let blind = blind_chamfered_hole(20.0, Some(&bore));
            let v = delete_faces(&blind, &picks(&blind, 20.0)).unwrap().volume_at(1e-6).unwrap();
            let whole = blind_chamfered_hole(20.0, None);
            let pit = delete_faces(&whole, &picks(&whole, 20.0)).unwrap();
            assert!((pit.volume_at(1e-6).unwrap() - (24000.0 - 1331.0 * PI / 3.0)).abs() < 1e-3);
            let expected = boolean(&pit, &bore, BoolOp::Cut).unwrap().unwrap().volume_at(1e-6).unwrap();
            assert!((v - expected).abs() < 1e-6 * expected, "{along:?}: {v} vs {expected}");
            v
        });
        assert!(volumes[1] > volumes[0], "the bore along Y is the shorter one: {volumes:?}");
    }

    /// #36310 review: a boss (r 2, 8 long) under the 5 mm plate at the hole's middle would be cut
    /// off it by the cone, its end left loose, so the edit is refused in words. A second plate
    /// 2 mm under the first, joined to it by a post at the corner, is past the underside: the cone
    /// stops at the first, as a through hole's does.
    #[test]
    fn the_cone_leaves_no_loose_piece_and_does_not_cross_a_gap() {
        use std::f64::consts::PI;
        let union = |a: &crate::Body, b: &crate::Body| boolean(a, b, BoolOp::Union).unwrap().unwrap();
        let thin = blind_chamfered_hole(5.0, None);
        let picks = |b: &crate::Body| {
            faces_where(b, |p| p.z > 1.0 - 1e-9 && p.z < 4.0 + 1e-9 && Vec3::new(p.x, p.y, 0.0).distance(Vec3::new(20.0, 15.0, 0.0)) < 10.0 + 1e-3)
        };
        let bossed = union(&thin, &cylinder(Vec3::new(20.0, 15.0, -8.0), Vec3::Z, 2.0, 8.0).unwrap());
        let err = delete_faces(&bossed, &picks(&bossed)).map(|b| b.volume_at(1e-3)).unwrap_err().to_string();
        assert!(err.contains("could not be trimmed"), "{err}");
        let post = box_solid(Vec3::new(0.0, 0.0, -2.0), Vec3::new(5.0, 5.0, 0.0)).unwrap();
        let lower = box_solid(Vec3::new(0.0, 0.0, -7.0), Vec3::new(40.0, 30.0, -2.0)).unwrap();
        let double = union(&union(&thin, &post), &lower);
        let healed = delete_faces(&double, &picks(&double)).unwrap();
        let expected = 6000.0 - 5.0 * PI * 223.0 / 3.0 + 50.0 + 6000.0;
        let v = healed.volume_at(1e-6).unwrap();
        assert!((v - expected).abs() < 1e-7 * expected, "{v} vs {expected}");
        assert_eq!(cone_faces(&healed, false).len(), 1);
        crate::history::BodyHistory::check(healed.history().unwrap(), &healed, &[&double]).unwrap();
    }

    /// The same in a 20 mm plate with a hole r 1 bored across it, its axis 2 above the cone's
    /// apex: the plain heal left the bore whole inside the cone. The bore's 40 pi less what it
    /// shares with the cone, both all air: in the slice at height `h` over the apex the cone is a
    /// disc of radius `h` and the bore a strip of half-width `√(1 - (h - 2)²)`.
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form volumes, not geometry
    fn deleting_a_blind_chamfered_holes_wall_trims_the_cone_by_a_hole_across_it() {
        use std::f64::consts::PI;
        let bore = cylinder(Vec3::new(-1.0, 15.0, 11.0), Vec3::X, 1.0, 42.0).unwrap();
        let blind = blind_chamfered_hole(20.0, Some(&bore));
        let n = 200_000;
        let slice = |i: i32| {
            // h = 2 - cos(a), so that the strip's half-width is sin(a)
            let a = PI * (f64::from(i) + 0.5) / f64::from(n);
            let (h, w) = (2.0 - a.cos(), a.sin().min(2.0 - a.cos()));
            2.0 * (w * (h * h - w * w).max(0.0).sqrt() + h * h * (w / h).asin()) * a.sin() * PI / f64::from(n)
        };
        let shared: f64 = (0..n).map(slice).sum();
        let expected = 24000.0 - 1331.0 * PI / 3.0 - (40.0 * PI - shared);
        let wall: Vec<usize> = cylinder_faces(&blind).into_iter().filter(|f| faces_where(&blind, |p| p.z > 15.9).contains(f)).collect();
        assert_eq!(wall.len(), 1, "{wall:?}");
        let healed = super::delete_faces_grown(&blind, &wall).unwrap().body;
        let v = healed.volume_at(1e-6).unwrap();
        assert!((v - expected).abs() < 1e-7 * expected, "{v} vs {expected}");
        assert_eq!(crate::validity::crossing(&healed).unwrap(), None);
    }

    /// A plate 40 x 30 x `thick` less `bore`, with a hole r 10 and 4 deep at its middle, its rim
    /// chamfered 1.
    fn blind_chamfered_hole(thick: f64, bore: Option<&crate::Body>) -> crate::Body {
        let cut = |a: &crate::Body, b: &crate::Body| boolean(a, b, BoolOp::Cut).unwrap().unwrap();
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, thick)).unwrap();
        let plate = bore.map_or(plate.clone(), |b| cut(&plate, b));
        let holed = cut(&plate, &cylinder(Vec3::new(20.0, 15.0, thick - 4.0), Vec3::Z, 10.0, 6.0).unwrap());
        chamfer(&holed, &[Vec3::new(30.0, 15.0, thick)], 1.0).unwrap()
    }

    /// A countersunk screw hole cut by booleans (block 40 x 30 x 16, hole r 2, well r 4 up to
    /// z = 1.5, a 45 degree seat between): the seat's axis and the hole's are one line only
    /// within rounding, as each boolean computes its own. The seat moved `d` off the material
    /// is `r + z = 5.5 - d√2`, so both its circles drop `d√2` and the ring r 2 to 4 gains
    /// `12 pi d√2`. Past `d = √2` its apex is below the hole's edge, where the two were met on
    /// the cone's other nappe and the offset refused. At 3.5 the seat passes the well's foot
    /// (z = -3) and meets the underside at `R = 8.5 - 3.5√2`: the block less the hole and a
    /// frustum from R to 2 over `R - 2`.
    #[test]
    fn a_countersinks_seat_moves_past_its_apex_after_booleans() {
        use std::f64::consts::{PI, SQRT_2};
        let cut = |a: &crate::Body, b: &crate::Body| boolean(a, b, BoolOp::Cut).unwrap().unwrap();
        let countersink = |at: Vec3| {
            use solidcraft_values::{Loop2, Plane, Region2, Vec2};
            let plane = Plane::new(at, Vec3::X, Vec3::Z).unwrap();
            let profile = [(0.0, 1.5), (4.0, 1.5), (2.0, 3.5), (0.0, 3.5)].map(|(r, z)| Vec2::new(r, z));
            let region = Region2 { outer: Loop2::polygon(&profile), holes: vec![] };
            crate::revolve(&plane, &[region], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().pop().unwrap()
        };
        let whole = 19200.0 - 64.0 * PI;
        let seat = |r: f64| PI * (r - 2.0) / 3.0 * (r * r + 2.0 * r + 4.0) - 4.0 * PI * (r - 2.0);
        let before = whole - 12.0 * PI * 4.5 - seat(4.0);
        // at the origin, and far enough from it that the axes' directions differ by more
        // than a unit vector's rounding
        for at in [Vec3::ZERO, Vec3::new(123.4, -57.3, 0.0)] {
            let block = box_solid(at + Vec3::new(-20.0, -15.0, -3.0), at + Vec3::new(20.0, 15.0, 13.0)).unwrap();
            let block = cut(&block, &cylinder(at + Vec3::new(0.0, 0.0, -5.0), Vec3::Z, 2.0, 20.0).unwrap());
            let block = cut(&block, &cylinder(at + Vec3::new(0.0, 0.0, -3.0), Vec3::Z, 4.0, 4.5).unwrap());
            let block = cut(&block, &countersink(at));
            for d in [1.0, 1.4, 1.5, 2.0, 3.0, 3.5] {
                let moved = crate::offset_faces(&block, &[at + Vec3::new(0.0, 3.0, 2.5)], d).unwrap_or_else(|e| panic!("{at:?} {d}: {e}"));
                let expected = if d < 3.18 { before + 12.0 * PI * d * SQRT_2 } else { whole - seat(8.5 - d * SQRT_2) };
                let v = moved.volume_at(1e-6).unwrap();
                assert!((v - expected).abs() < 1e-8 * expected, "{at:?} {d}: {v} vs {expected}");
            }
        }
    }

    /// Rounds the edges at `corner` of `part` by `radius` and deletes what the fillet made there, the
    /// three rounds and the face between them: the part as it was.
    fn a_rounded_corner_comes_off(part: &crate::Body, corner: &[Vec3; 3], radius: f64, what: &str) {
        use crate::history::FaceOrigin;
        let rounded = fillet(part, corner, radius).unwrap();
        let history = rounded.history().unwrap();
        let copied = |f: usize| history.faces[f].origins.iter().any(|o| matches!(o, FaceOrigin::Face { .. }));
        let made: Vec<usize> = (0..rounded.face_count()).filter(|&f| !copied(f)).collect();
        assert_eq!(made.len(), 4, "{what}: three rounds and the face between them");
        let sharp = delete_faces(&rounded, &made).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(sharp.face_count(), part.face_count(), "{what}");
        let (got, want) = (sharp.volume_at(1e-8).unwrap(), part.volume_at(1e-8).unwrap());
        assert!((got - want).abs() < 1e-6 * want, "{what}: {got} for {want}");
    }

    /// The three rounds of one inside corner with the ball between them (#41735): only flat faces
    /// are left round the gap. In a tray open on two sides, a pocket closed all round, and a pocket
    /// whose walls meet at 45 degrees. The volumes before the rounds are worked out by hand.
    #[test]
    fn the_rounds_of_one_inside_corner_come_off_with_their_ball() {
        use solidcraft_values::{Loop2, Plane, Region2, Vec2};
        let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 60.0, 40.0)).unwrap();
        let cut = |x: f64, slant: f64| {
            let ring = [Vec2::new(4.0, 4.0), Vec2::new(x, 4.0), Vec2::new(x + slant, x), Vec2::new(4.0 + slant, x)];
            let region = Region2 { outer: Loop2::polygon(&ring), holes: Vec::new() };
            let plane = Plane { origin: Vec3::new(0.0, 0.0, 4.0), ..Plane::XY };
            let tool = crate::extrude(&plane, &[region], 0.0, 40.0).unwrap().remove(0);
            boolean(&block, &tool, BoolOp::Cut).unwrap().unwrap()
        };
        let floor = Vec3::new(4.0, 4.0, 4.0);
        let square = [floor + Vec3::Z * 16.0, floor + Vec3::X * 20.0, floor + Vec3::Y * 20.0];
        // up the 45 degree wall, 28 mm along each way
        let slanted = [floor + Vec3::Z * 16.0, floor + Vec3::X * 14.0, floor + Vec3::new(14.0, 14.0, 0.0)];
        let cases = [
            ("a tray", cut(64.0, 0.0), square, 144_000.0 - 56.0 * 56.0 * 36.0),
            ("a pocket", cut(54.0, 0.0), square, 144_000.0 - 50.0 * 50.0 * 36.0),
            ("a slanted pocket", cut(32.0, 28.0), slanted, 144_000.0 - 28.0 * 28.0 * 36.0),
        ];
        for (what, part, corner, by_hand) in cases {
            assert!((part.volume_at(1e-8).unwrap() - by_hand).abs() < 1e-6 * by_hand, "{what}");
            for radius in [1.0, 3.0] {
                a_rounded_corner_comes_off(&part, &corner, radius, &format!("{what}, {radius} mm"));
            }
        }
    }

    /// The same between two walls that cross on a plate with an arched top (#41744): the upright
    /// sharp edge ends where it crosses the arch, and the arch's own edge at the plate's side runs on
    /// round its circle to the sharp corner there.
    #[test]
    fn the_rounds_of_a_corner_on_an_arched_top_come_off() {
        use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2};
        // the arch through (0, 4), (45, 4 + rise) and (90, 4)
        let rise = 5.128_247_301_f64;
        let radius = (45.0 * 45.0 + rise * rise) / (2.0 * rise);
        let centre = Vec2::new(45.0, 4.0 + rise - radius);
        let start = (4.0 - centre.y).det_atan2(45.0);
        let outline = vec![
            Seg2::Line { a: Vec2::new(0.0, 4.0), b: Vec2::ZERO },
            Seg2::Line { a: Vec2::ZERO, b: Vec2::new(90.0, 0.0) },
            Seg2::Line { a: Vec2::new(90.0, 0.0), b: Vec2::new(90.0, 4.0) },
            Seg2::Arc { center: centre, radius, start, sweep: std::f64::consts::PI - 2.0 * start },
        ];
        let plane = Plane { origin: Vec3::new(0.0, 90.0, 0.0), x: Vec3::X, y: Vec3::Z };
        let region = Region2 { outer: Loop2 { segs: outline }, holes: Vec::new() };
        let mut part = crate::extrude(&plane, &[region], 0.0, 90.0).unwrap().remove(0);
        for (from, to) in [([0.0, 43.0], [90.0, 47.0]), ([43.0, 0.0], [47.0, 90.0])] {
            let wall = box_solid(Vec3::new(from[0], from[1], 1.0), Vec3::new(to[0], to[1], 30.0)).unwrap();
            part = boolean(&part, &wall, BoolOp::Union).unwrap().unwrap();
        }
        let top = |x: f64| centre.y + (radius * radius - (x - 45.0) * (x - 45.0)).sqrt();
        let corner = [Vec3::new(43.0, 43.0, 20.0), Vec3::new(20.0, 43.0, top(20.0)), Vec3::new(43.0, 20.0, top(43.0))];
        for size in [1.0, 3.0, 8.0] {
            a_rounded_corner_comes_off(&part, &corner, size, &format!("{size} mm"));
        }
    }
}
