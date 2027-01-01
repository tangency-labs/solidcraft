//! Convert Mesh's Reconstruct with its face groups: which triangles of the mesh each face was fitted
//! to, and the groups changed by hand before the solid is built (#37829).
//!
//! One pass does it all: [`Regrouped::first`] paints the mesh once with [`untessellator`](crate::untessellator),
//! applies the [`Edit`]s to that painting and builds the faces from it, so the groups it reports are the
//! ones the solid is made of. Without edits it makes what `untessellator::reconstruct_watched` makes. The
//! mirrored fitter is only called, never changed.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use cad_geom::Aabb3;
use cad_geom::near_points::NearPoints;
use cad_geom::triangle_groups::middle;
use cad_values::Vec3;

use crate::untessellator::brep::{self, Brep};
use crate::untessellator::deviation::{self, MAX_TOL, Verdict};
use crate::untessellator::fit::{Fit, classify, fit_region_as};
use crate::untessellator::freeform::FreeformKinds;
use crate::untessellator::grow::crease_component;
use crate::untessellator::mesh::Mesh;
use crate::untessellator::paint::{self, Group, Painted};
use crate::untessellator::refine;
use crate::untessellator::supergroup::{faces_along_coarse, fit_on};
pub use crate::untessellator::surface::{Kind, Surface};
pub use crate::untessellator::watch::{Error, Stage, Watch};

/// What an [`Edit`] makes of its triangles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// One face on the surface that holds them: the one they were on, else the simplest that does.
    Fit,
    /// One face on a surface of this kind.
    On(Kind),
    /// The mesh's own planar facets.
    Facets,
}

/// Triangles put in a group of their own, taken from the groups that held them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    /// Triangle numbers of the mesh given, as runs of [first, last] in any order. They are read one edit
    /// at a time, so many edits of a large mesh take no more memory than one.
    pub runs: Vec<[u32; 2]>,
    pub wanted: Wanted,
}

/// What became of a group in the solid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// A face on its surface.
    Fitted,
    /// Facets, as asked for by an [`Edit`].
    Faceted,
    /// Facets, as no surface holds it, or as its neighbours' surfaces do not meet its own near the mesh.
    Unresolved,
}

/// Where a group touches another one.
#[derive(Clone, Debug, PartialEq)]
pub struct Border {
    /// The other group's number.
    pub group: usize,
    /// Edges of the mesh they share.
    pub edges: usize,
    /// The sharpest angle between two triangles across one of them (degrees).
    pub sharpest: f64,
}

/// The triangles one face, or one patch of facets, was made of.
#[derive(Clone, Debug)]
pub struct FaceGroup {
    /// Triangle numbers of the mesh given, ascending. Groups are in the order of their first one.
    pub members: Vec<u32>,
    /// The surface fitted to them, also where the solid does not keep it.
    pub surface: Option<Surface>,
    pub state: State,
    /// Whether an [`Edit`] made this group.
    pub edited: bool,
    /// mm².
    pub area: f64,
    /// How far the group's corners are from its surface (mm): at most, and the root mean square.
    /// `None` without a surface.
    pub deviation: Option<Deviation>,
    /// The groups beside it, by number.
    pub borders: Vec<Border>,
}

/// How far corners of the mesh are from a surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Deviation {
    pub max: f64,
    pub rms: f64,
    /// The triangle with the farthest corner, and that corner.
    pub triangle: u32,
    pub at: [f64; 3],
    /// How far the surface passes the middles of the triangles' sides, at most: what a coarse mesh of a
    /// round leaves open between its corners.
    pub middles: f64,
}

/// The groups of a mesh's triangles.
#[derive(Clone, Debug, Default)]
pub struct Groups {
    pub groups: Vec<FaceGroup>,
    /// Triangles with no area, which no face is made of.
    pub excluded: Vec<u32>,
    /// Triangles with an area that no group took: each is a facet of the solid.
    pub unassigned: Vec<u32>,
    /// Triangles with an area that became facets though no edit asked for it: the unassigned ones, and
    /// those of each unresolved face.
    pub facets_unasked: usize,
}

impl Groups {
    /// The number of the group with the farthest corner from its surface.
    #[must_use]
    pub fn worst(&self) -> Option<usize> {
        let off = |g: &FaceGroup| g.deviation.map_or(f64::NEG_INFINITY, |d| d.max);
        let at = self.groups.iter().enumerate().max_by(|(i, a), (j, b)| off(a).total_cmp(&off(b)).then(j.cmp(i)))?;
        at.1.deviation.map(|_| at.0)
    }
}

/// A mesh read as faces, with the triangles behind each.
pub struct Regrouped {
    pub brep: Brep,
    /// The tolerance the surfaces were fitted to (mm), after the fitter's limits.
    pub tolerance: f64,
    /// As `untessellator::Reconstruction`'s fields of these names.
    pub also_round: usize,
    pub also_bands: usize,
    pub also_bands_off: f64,
    pub groups: Groups,
    mesh: Arc<Mesh>,
    edits: Vec<Edit>,
    or_else: Option<Box<Painted>>,
}

impl Regrouped {
    /// `triangles` over `positions` (mm) painted into groups within `tolerance`, regrouped by `edits`
    /// in order, and described as one closed solid.
    ///
    /// # Errors
    /// As `untessellator::reconstruct_watched`, and an edit that names no triangle, one the mesh does
    /// not have, or one twice; or asks for one face of triangles that no surface holds, with how far
    /// off the nearest is.
    pub fn first(positions: &[[f64; 3]], triangles: &[[u32; 3]], tolerance: f64, edits: &[Edit], watch: &Watch) -> Result<Self, Error> {
        for edit in edits {
            named(edit, triangles.len())?;
        }
        let mesh = Arc::new(source(positions, triangles, tolerance)?);
        let painted = paint::auto_paint_watched(&mesh, watch)?;
        joined(mesh, painted, edits.to_vec(), watch)
    }

    /// The same mesh and edits in the fitter's next choice of faces, for a caller whose kernel does not
    /// build this one (`untessellator::Reconstruction::or_else`). `None` when there is no other.
    ///
    /// # Errors
    /// As [`Regrouped::first`].
    pub fn next(&mut self, watch: &Watch) -> Result<Option<Self>, Error> {
        let gap = self.brep.volume_gap;
        let Some(painted) = self.or_else.take() else { return Ok(None) };
        let mut next = joined(self.mesh.clone(), *painted, self.edits.clone(), watch)?;
        next.brep.volume_gap = next.brep.volume_gap.min(gap);
        Ok(Some(next))
    }

    /// The triangles joined to `seed` as `by` says, ascending; none for a triangle the mesh does not have.
    #[must_use]
    pub fn grown(&self, seed: u32, by: Grow) -> Vec<u32> {
        grown(&self.mesh, &self.groups, seed, by)
    }

    /// Puts the triangles a stroke over the mesh left alone with those around them: the `chosen` ones
    /// with no chosen neighbour, and those with no other of their group left out beside them. A stroke
    /// takes triangles by their middles, so it can miss or catch a long one at its border, and that one
    /// would be a piece of its own. A triangle the stroke took by itself stays as it is, and so does one the
    /// stroke did not take and could not have taken, such as one that does not show (`reached` is false).
    pub fn without_strays(&self, chosen: &mut BTreeSet<u32>, stroke: &[u32], reached: impl Fn(u32) -> bool) {
        let drawn: BTreeSet<usize> = stroke.iter().filter_map(|t| usize::try_from(*t).ok()).filter(|t| *t < self.mesh.count).collect();
        let beside = |t: usize| self.mesh.adjacency.get(t).into_iter().flatten().map(|e| e.neighbor);
        let group: HashMap<u32, usize> = self.groups.groups.iter().enumerate().flat_map(|(at, g)| g.members.iter().map(move |t| (*t, at))).collect();
        let near: BTreeSet<usize> = drawn.iter().flat_map(|&t| beside(t).chain([t])).collect();
        let strays: Vec<u32> = near
            .into_iter()
            .filter(|&t| {
                let Ok(own) = u32::try_from(t) else { return false };
                let taken = chosen.contains(&own);
                let Some(of) = group.get(&own) else { return false };
                let mut others = beside(t).filter_map(|n| u32::try_from(n).ok()).filter(|n| group.get(n) == Some(of)).peekable();
                others.peek().is_some()
                    && others.all(|n| chosen.contains(&n) != taken)
                    && beside(t).any(|n| drawn.contains(&n) || beside(n).any(|m| m != t && drawn.contains(&m)))
                    && (drawn.contains(&t) || reached(own))
            })
            .filter_map(|t| u32::try_from(t).ok())
            .collect();
        for t in strays {
            if !chosen.remove(&t) {
                chosen.insert(t);
            }
        }
    }
}

/// How far a selection grows from a triangle ([`Regrouped::grown`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grow {
    /// Over every edge.
    Connected,
    /// Over edges where the triangles turn by less than this (degrees).
    Angle(f64),
    /// Over triangles whose corners are within this distance (mm) of the surface of the seed's group.
    Tolerance(f64),
    /// The seed's group.
    Group,
}

/// The fitter's mesh of `triangles`, as `untessellator::reconstruct_watched` makes it.
fn source(positions: &[[f64; 3]], triangles: &[[u32; 3]], tolerance: f64) -> Result<Mesh, Error> {
    if triangles.is_empty() {
        return Err(String::from("the mesh has no triangles").into());
    }
    if !tolerance.is_finite() || tolerance <= 0.0 {
        return Err(String::from("the tolerance must be a positive length").into());
    }
    let mut flat = Vec::with_capacity(triangles.len().saturating_mul(9));
    for &i in triangles.iter().flatten() {
        let p = usize::try_from(i)
            .ok()
            .and_then(|i| positions.get(i))
            .ok_or_else(|| format!("a triangle names vertex {i}, past the mesh's {}", positions.len()))?;
        if !p.iter().all(|c| c.is_finite()) {
            return Err(String::from("the mesh has a vertex that is not a finite point").into());
        }
        flat.extend(p);
    }
    let mut mesh = Mesh::new(flat)?;
    if !(mesh.diagonal.is_finite() && mesh.diagonal > 0.0) {
        return Err(String::from("the mesh has no extent").into());
    }
    mesh.set_tolerance(tolerance.min(MAX_TOL * mesh.diagonal))?;
    mesh.freeform = FreeformKinds::NONE;
    Ok(mesh)
}

/// `painted`, regrouped by `edits`, as one closed solid.
fn joined(mesh: Arc<Mesh>, mut painted: Painted, edits: Vec<Edit>, watch: &Watch) -> Result<Regrouped, Error> {
    for edit in &edits {
        watch.check()?;
        apply(&mesh, &mut painted, edit)?;
    }
    let brep = brep::build_watched(&mesh, &painted, watch)?;
    if brep.bodies != 1 {
        return Err(format!("the mesh is {} separate bodies: reconstruct rebuilds one", brep.bodies).into());
    }
    let typed = |by: &str| painted.groups.iter().filter(|g| g.typed_by == by).count();
    let also_round = typed(refine::ALSO_ROUND) / 2 + typed(refine::ALSO_ONE_ROUND);
    let bands = painted.groups.iter().filter(|g| g.typed_by == refine::ALSO_BANDS);
    let also_bands: Vec<f64> = bands.filter_map(|g| g.fit.map(|f| refine::middle_off(&g.tris, &mesh, &f.surface))).collect();
    let groups = report(&mesh, &painted, &brep);
    Ok(Regrouped {
        brep,
        tolerance: mesh.exact(),
        also_round,
        also_bands: also_bands.len(),
        also_bands_off: also_bands.into_iter().fold(0.0, f64::max),
        groups,
        or_else: painted.or_else.take(),
        mesh,
        edits,
    })
}

/// How a group an edit made was typed (`Group::typed_by`).
const BY_HAND: &str = "by hand";
const FACETS_BY_HAND: &str = "by hand: facets";

/// Refuses an edit of triangles a mesh of `count` does not have, or of one twice. It reads the runs alone.
fn named(edit: &Edit, count: usize) -> Result<(), Error> {
    let mut runs = edit.runs.clone();
    runs.sort_unstable();
    let mut before = None;
    for [first, last] in runs {
        if first > last || usize::try_from(last).map_or(true, |last| last >= count) {
            return Err(format!("a group names triangles {first} to {last}, and the mesh has {count}").into());
        }
        if before.is_some_and(|before| first <= before) {
            return Err(format!("a group names triangle {first} twice").into());
        }
        before = Some(last);
    }
    Ok(())
}

/// Puts the triangles of `edit` in a group of their own.
fn apply(mesh: &Mesh, painted: &mut Painted, edit: &Edit) -> Result<(), Error> {
    let mut chosen = vec![false; mesh.count];
    for [first, last] in &edit.runs {
        if let (Ok(first), Ok(last)) = (usize::try_from(*first), usize::try_from(*last))
            && let Some(run) = chosen.get_mut(first..=last)
        {
            run.fill(true);
        }
    }
    let chosen = |t: usize| chosen.get(t) == Some(&true);
    // A triangle with no area is in no face.
    let tris: Vec<usize> = (0..mesh.count).filter(|&t| chosen(t) && mesh.degenerate.get(t) == Some(&false)).collect();
    if tris.is_empty() {
        return Err(String::from("a group needs at least one triangle with an area").into());
    }
    let from: Vec<usize> = (0..painted.groups.len()).filter(|&g| painted.groups.get(g).is_some_and(|g| g.tris.iter().any(|&t| chosen(t)))).collect();
    let mut made = Group {
        id: 0,
        tris,
        painted: None,
        kind: None,
        fit: None,
        max_deviation: f64::NAN,
        typed_by: FACETS_BY_HAND,
        supergroup: None,
        freeform: None,
    };
    if edit.wanted != Wanted::Facets {
        let held: Vec<Surface> = from.iter().filter_map(|&g| painted.groups.get(g)?.fit.map(|f| f.surface)).collect();
        let (fit, max_deviation) = one_surface(mesh, &made.tris, &held, edit.wanted)?;
        (made.painted, made.kind, made.fit) = (Some(fit.kind()), Some(fit.kind()), Some(fit));
        (made.max_deviation, made.typed_by) = (max_deviation, BY_HAND);
    }
    let mut groups = Vec::with_capacity(painted.groups.len() + 1);
    for (at, mut g) in std::mem::take(&mut painted.groups).into_iter().enumerate() {
        g.supergroup = None;
        if !from.contains(&at) {
            groups.push(g);
            continue;
        }
        // What is left keeps its surface, each piece a group.
        g.tris.retain(|&t| !chosen(t));
        for part in mesh.parts(&g.tris) {
            let mut left = g.clone();
            left.max_deviation = left.fit.map_or(f64::NAN, |f| fit_on(&part, mesh, &f.surface).1);
            left.tris = part;
            groups.push(left);
        }
    }
    groups.push(made);
    painted.owner = vec![-1; mesh.count];
    for (id, g) in groups.iter_mut().enumerate() {
        g.id = id;
        for &t in &g.tris {
            if let Some(owner) = painted.owner.get_mut(t) {
                *owner = i64::try_from(id).unwrap_or(-1);
            }
        }
    }
    painted.unpainted = painted.owner.iter().filter(|o| **o < 0).count();
    painted.supergroups = Vec::new();
    painted.groups = groups;
    Ok(())
}

/// The one surface that holds `tris` within the mesh's tolerance, facing as they do: one of `held`, the
/// surfaces they were on, else the simplest there is, or one of the kind `wanted`.
fn one_surface(mesh: &Mesh, tris: &[usize], held: &[Surface], wanted: Wanted) -> Result<(Fit, f64), Error> {
    let parts = mesh.parts(tris).len();
    if parts > 1 {
        return Err(format!("the chosen triangles are {parts} pieces that do not share an edge: one face needs one piece").into());
    }
    let tolerance = mesh.exact();
    let asked = |k: Kind| wanted == Wanted::Fit || wanted == Wanted::On(k);
    let stays = held.iter().filter(|s| asked(s.kind())).map(|s| (fit_on(tris, mesh, s), true));
    let classified = (wanted == Wanted::Fit).then(|| classify(tris, mesh)).flatten();
    let kinds = Kind::ALL.into_iter().filter(|k| asked(*k)).filter_map(|k| fit_region_as(k, tris, mesh));
    let fresh = classified.into_iter().chain(kinds).map(|f| (fit_on(tris, mesh, &f.surface), false));
    // The nearest of the surfaces they were on, so that a face cut in two stays on one surface; else
    // the first new one that holds.
    let mut on_theirs: Option<(Fit, f64)> = None;
    let mut nearest: Option<(Fit, f64, bool)> = None;
    // A round through the corners of a shoulder, which cuts it off between them.
    let mut through: Option<(Kind, f64)> = None;
    for ((fit, off), theirs) in stays.chain(fresh) {
        if !off.is_finite() {
            continue;
        }
        let along = faces_along_coarse(tris, mesh, &fit.surface);
        if off <= tolerance && along {
            if !theirs {
                let middles = refine::middle_off(tris, mesh, &fit.surface);
                if on_theirs.is_some() || wanted != Wanted::Fit || middles <= tolerance {
                    return Ok(on_theirs.unwrap_or((fit, off)));
                }
                if through.is_none_or(|(_, best)| middles < best) {
                    through = Some((fit.kind(), middles));
                }
                continue;
            }
            if on_theirs.is_none_or(|(_, best)| off < best) {
                on_theirs = Some((fit, off));
            }
        }
        if nearest.is_none_or(|(_, best, _)| off < best) {
            nearest = Some((fit, off, along));
        }
    }
    if let Some(found) = on_theirs {
        return Ok(found);
    }
    let what = match wanted {
        Wanted::On(k) => format!("on one {}", k.name()),
        _ => String::from("on one plane, cylinder, cone, sphere or torus"),
    };
    let sharpest = sharpest_within(mesh, tris);
    if let Some((kind, middles)) = through {
        let kind = kind.name();
        return Err(format!(
            "the chosen triangles are not {what} within {tolerance:.4} mm: a {kind} runs through their corners and is up to {middles:.4} mm off between them (the sharpest edge between them turns by {sharpest:.1}°); to take it, choose that kind"
        )
        .into());
    }
    Err(match nearest {
        Some((fit, off, false)) if off <= tolerance => format!(
            "the chosen triangles are not {what}: their corners are within {tolerance:.4} mm of a {}, but they do not lie along it (the sharpest edge between them turns by {sharpest:.1}°)",
            fit.kind().name()
        ),
        Some((fit, off, _)) => format!(
            "the chosen triangles are not {what} within {tolerance:.4} mm: the nearest, a {}, is up to {off:.4} mm off (the sharpest edge between them turns by {sharpest:.1}°)",
            fit.kind().name()
        ),
        None => format!("the chosen triangles are not {what}"),
    }
    .into())
}

/// The sharpest angle (degrees) over an edge between two of `tris`.
fn sharpest_within(mesh: &Mesh, tris: &[usize]) -> f64 {
    let set: BTreeSet<usize> = tris.iter().copied().collect();
    let edges = tris.iter().filter_map(|&t| mesh.adjacency.get(t)).flatten();
    edges.filter(|e| set.contains(&e.neighbor)).map(|e| e.angle).fold(0.0, f64::max)
}

/// The triangle numbers `tris` as they are given out.
fn numbers(tris: impl IntoIterator<Item = usize>) -> Vec<u32> {
    let mut out: Vec<u32> = tris.into_iter().filter_map(|t| u32::try_from(t).ok()).collect();
    out.sort_unstable();
    out
}

/// What `brep` made of the groups of `painted`.
fn report(mesh: &Mesh, painted: &Painted, brep: &Brep) -> Groups {
    let (kept, mut facets_unasked) = kept_surfaces(mesh, painted, brep);
    let off = deviation::measure(mesh, painted);
    let mut order: Vec<usize> = (0..painted.groups.len()).filter(|&g| painted.groups.get(g).is_some_and(|g| !g.tris.is_empty())).collect();
    order.sort_by_key(|&g| painted.groups.get(g).and_then(|g| g.tris.iter().min().copied()));
    let mut number = vec![usize::MAX; painted.groups.len()];
    for (new, &old) in order.iter().enumerate() {
        if let Some(n) = number.get_mut(old) {
            *n = new;
        }
    }
    let owner = |t: usize| painted.owner.get(t).and_then(|&o| usize::try_from(o).ok()).and_then(|o| number.get(o)).copied();
    let groups = order
        .iter()
        .filter_map(|&at| {
            let g = painted.groups.get(at)?;
            let surface = g.fit.filter(|_| g.kind.is_some()).map(|f| f.surface);
            let measured = off.groups.get(at).zip(surface).and_then(|(d, s)| {
                let far = |t: usize| off.triangle.get(t).copied().unwrap_or(f64::NAN);
                let worst = g.tris.iter().copied().max_by(|&a, &b| far(a).total_cmp(&far(b)).then(b.cmp(&a)))?;
                let (at, _) = s.analytic().farthest((0..3).map(|k| mesh.corner(worst, k)))?;
                let middles = refine::middle_off(&g.tris, mesh, &s);
                Some(Deviation { max: d.max, rms: d.rms, triangle: u32::try_from(worst).ok()?, at, middles })
            });
            let mut borders: BTreeMap<usize, Border> = BTreeMap::new();
            for &t in &g.tris {
                for e in mesh.adjacency.get(t).into_iter().flatten() {
                    let Some(group) = owner(e.neighbor).filter(|o| Some(*o) != owner(t)) else { continue };
                    let b = borders.entry(group).or_insert(Border { group, edges: 0, sharpest: 0.0 });
                    (b.edges, b.sharpest) = (b.edges + 1, b.sharpest.max(e.angle));
                }
            }
            let state = match (g.typed_by == FACETS_BY_HAND, kept.get(at)) {
                (true, _) => State::Faceted,
                (false, Some(true)) => State::Fitted,
                (false, _) => State::Unresolved,
            };
            Some(FaceGroup {
                members: numbers(g.tris.iter().copied()),
                surface,
                state,
                edited: g.typed_by == BY_HAND || g.typed_by == FACETS_BY_HAND,
                area: g.tris.iter().filter_map(|&t| mesh.areas.get(t)).sum(),
                deviation: measured,
                borders: borders.into_values().collect(),
            })
        })
        .collect();
    let (excluded, unassigned): (Vec<usize>, Vec<usize>) =
        (0..mesh.count).filter(|&t| owner(t).is_none()).partition(|&t| mesh.degenerate.get(t) == Some(&true));
    facets_unasked += unassigned.len();
    Groups { groups, excluded: numbers(excluded), unassigned: numbers(unassigned), facets_unasked }
}

/// Which groups of `painted` the solid has as faces on their surfaces, every piece of them, and how many
/// triangles it has as facets that no edit asked for. The builder tries a face for each piece of each group
/// in turn and leaves out those that do not meet their neighbours, so its faces are the pieces in order with
/// some missing: the ones missing are those that leave the most faces on the very surface they were fitted
/// (a face may be fitted once more alone). Of several pieces of one surface, those whose triangles are
/// facets of the solid are missing.
fn kept_surfaces(mesh: &Mesh, painted: &Painted, brep: &Brep) -> (Vec<bool>, usize) {
    let solid = |t: &usize| mesh.degenerate.get(*t) == Some(&false);
    let mut kept = vec![false; painted.groups.len()];
    let mut unasked = 0;
    let mut tried: Vec<(usize, Surface, Vec<usize>)> = Vec::new();
    for (at, g) in painted.groups.iter().enumerate() {
        let on = g.fit.filter(|_| g.kind.is_some() && Verdict::of(g.max_deviation / mesh.diagonal, mesh.on_rel) != Verdict::Off);
        let Some(fit) = on else {
            if g.typed_by != FACETS_BY_HAND {
                unasked += g.tris.iter().filter(|t| solid(t)).count();
            }
            continue;
        };
        if let Some(k) = kept.get_mut(at) {
            *k = true;
        }
        let pieces = mesh.parts(&g.tris).into_iter().map(|p| p.into_iter().filter(|t| solid(t)).collect::<Vec<_>>());
        tried.extend(pieces.filter(|p| !p.is_empty()).map(|p| (at, fit.surface, p)));
    }
    let faces: Vec<Surface> = brep.faces.iter().filter_map(|f| f.fit).collect();
    let missing = tried.len().saturating_sub(faces.len());
    if missing == 0 {
        return (kept, unasked);
    }
    let facets = Facets::of(brep);
    let several = |s: &Surface| tried.iter().filter(|(_, other, _)| other == s).count() > 1;
    // best[m]: the most faces on their own surface over the pieces so far with m of them missing, then the
    // most triangles of those found among the facets, and for each piece whether it was the one missing there.
    let mut best: Vec<Option<(usize, usize)>> = vec![None; missing + 1];
    if let Some(start) = best.first_mut() {
        *start = Some((0, 0));
    }
    let mut left_out: Vec<Vec<bool>> = Vec::with_capacity(tried.len());
    for (i, (_, surface, piece)) in tried.iter().enumerate() {
        let found = if several(surface) { facets.hold(mesh, piece, brep.tolerance) } else { 0 };
        let mut next = vec![None; missing + 1];
        let mut out = vec![false; missing + 1];
        for m in 0..=missing {
            let stays = best.get(m).copied().flatten().and_then(|(n, seen)| {
                let face = faces.get(i.checked_sub(m)?)?;
                (face.kind() == surface.kind()).then(|| (n + usize::from(face == surface), seen))
            });
            let goes = m.checked_sub(1).and_then(|m| best.get(m).copied().flatten()).map(|(n, seen)| (n, seen + found));
            if let (Some(n), Some(o)) = (next.get_mut(m), out.get_mut(m)) {
                *o = goes > stays;
                *n = stays.max(goes);
            }
        }
        best = next;
        left_out.push(out);
    }
    let mut m = missing;
    for ((at, _, piece), out) in tried.iter().zip(&left_out).rev() {
        if out.get(m) == Some(&true) {
            m = m.saturating_sub(1);
            unasked += piece.len();
            if let Some(k) = kept.get_mut(*at) {
                *k = false;
            }
        }
    }
    (kept, unasked)
}

/// The middles of a solid's facets.
struct Facets(NearPoints);

impl Facets {
    /// Most triangles of a piece looked for among the facets.
    const ASKED: usize = 64;

    fn of(brep: &Brep) -> Self {
        let corner = |&(edge, forward): &(usize, bool)| {
            let edge = brep.edges.get(edge)?;
            brep.vertices.get(if forward { edge.start } else { edge.end }).map(|&p| Vec3::from(p))
        };
        let facets = brep.faces.iter().filter(|f| f.fit.is_none());
        let corners = facets.filter_map(|f| f.loops.first()?.iter().map(corner).collect::<Option<Vec<_>>>());
        let middles = corners.filter_map(|c| <[Vec3; 3]>::try_from(c).ok()).map(middle);
        Self(NearPoints::new(&middles.collect::<Vec<_>>()))
    }

    /// How many of `piece`'s triangles, or of some spread over it, are facets here, their corners moved by
    /// no more than `reach`.
    fn hold(&self, mesh: &Mesh, piece: &[usize], reach: f64) -> usize {
        let step = piece.len().div_ceil(Self::ASKED).max(1);
        let asked = piece.iter().step_by(step).map(|&t| middle([0, 1, 2].map(|k| Vec3::from(mesh.corner(t, k)))));
        asked.filter(|&p| !self.0.near(&Aabb3 { min: p, max: p }, reach).is_empty()).count()
    }
}

/// [`Regrouped::grown`].
fn grown(mesh: &Mesh, groups: &Groups, seed: u32, by: Grow) -> Vec<u32> {
    let Some(at) = usize::try_from(seed).ok().filter(|t| *t < mesh.count) else { return Vec::new() };
    let whole = |crease: f64, allowed: &mut dyn FnMut(usize) -> bool| {
        let allowed = (0..mesh.count).filter(|&t| t == at || allowed(t)).collect();
        numbers(crease_component(at, &allowed, mesh, crease))
    };
    // Past the widest angle two triangles can turn by.
    const ANY: f64 = 181.0;
    let own = groups.groups.iter().find(|g| g.members.binary_search(&seed).is_ok());
    let limit = if let Grow::Tolerance(limit) = by { limit } else { 0.0 };
    let holds = |t: usize, s: &Surface| s.analytic().farthest((0..3).map(|k| mesh.corner(t, k))).is_some_and(|(_, off)| off.abs() <= limit);
    match by {
        Grow::Connected => whole(ANY, &mut |_| true),
        Grow::Angle(limit) if limit.is_finite() => whole(limit, &mut |_| true),
        Grow::Angle(_) => vec![seed],
        Grow::Tolerance(_) => match own.and_then(|g| g.surface) {
            Some(s) => whole(ANY, &mut |t| holds(t, &s) && faces_along_coarse(&[t], mesh, &s)),
            None => vec![seed],
        },
        Grow::Group => own.map_or_else(|| vec![seed], |g| g.members.clone()),
    }
}

#[cfg(test)]
#[path = "groups_tests.rs"]
mod tests;
