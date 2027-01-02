//! The folded sheet of a surface model (#6748): its solid, sewn from the pieces of its flat
//! pattern, each carried into space through the sheet's thickness by the model's fold. The flat and the solid
//! are made of the same pieces, so they can't disagree.
//!
//! Each piece gives a face on either side of the sheet (its surface, and the face its thickness
//! away) and a wall along each of its edges that no other piece shares. A flat edge folds to a
//! line or a circular arc where it lies along or across a bend or a roll, and to a chain of
//! Bézier pieces of degree 7 elsewhere, such as a slanted edge across a bend, which folds to a
//! helix.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::sync::Arc;

use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};
use solidcraft_feature_sheet_metal::{Bent, Development, Fold, JointKind, Rigid3, Sheet, Surface};
use solidcraft_geom::LINEAR_TOL;
use solidcraft_kernel::{self as kernel, Body, EdgeSpec, FaceSpec, SurfSpec};

use crate::sheet::FaceRole;

use crate::sheet::FlatWork;
use crate::sheet_surface::{ConvertedEdge, Piece, PieceSource, RegionOrigins, charge_sources, split_sources, union_sources};
use crate::sheet_surface_perforation::ModelledHole;
use crate::{DocError, Result};

/// How many times along a folded edge it is sampled, to tell a line or an arc.
const SAMPLES: usize = 16;
/// How far (mm) a folded edge's points may lie from the line or the arc it is taken for.
const ON_CURVE: f64 = 1e-9;
/// How far an arc of an edge may lie off the plane of the arc a thickness away and the wall
/// between them still be that plane (a bend's or a roll's end). Folding a part 100 mm across
/// leaves its points about 1e-9 off where they would be exactly; a wall taken for a cone that near
/// its plane would be a cone with no height (a half angle of 90°), which no kernel takes.
const IN_PLANE: f64 = 1e-7;
/// How far (mm) a chain of pieces may lie from the folded edge it stands in for.
const CHAIN_TOL: f64 = 1e-7;
/// The degree of a chain's pieces. Fitted pieces of degree 7 follow a helix round a whole bend
/// in one or two pieces, where cubic ones took 32 (the distance falls as the eighth power of a
/// piece's length, not the fourth).
const CHAIN_DEGREE: usize = 7;
/// The most pieces of one chain: the kernel's limit on a chain's control points, as a chain of n
/// pieces of [`CHAIN_DEGREE`] has 7n + 1 of them (3073 points: 438 pieces).
const MAX_CHAIN_PIECES: usize = (kernel::MAX_CHAIN_POINTS - 1) / CHAIN_DEGREE;
/// How many points along each piece it is fitted to; it is checked at the points halfway
/// between them.
const FIT_POINTS: usize = 32;
/// The step (a fraction of a chain's piece) a folded edge's direction is measured over.
const STEP: f64 = 1e-4;
/// How far (rad) a run's way may turn at a joint and still be one curve's way there: the spans of
/// one spline turn by rounding alone, far less, and separate curves that all but line up, as an
/// imported outline's do, by more.
const TURNS: f64 = 1e-8;

/// A run of a cell's loop folded as one edge, and so walled by one face: a line or an arc on its
/// own, or free-form segments that join with no corner, such as a torn end's spline spans.
type Run = Vec<Seg2>;

/// The drawn curves each segment of a run came from.
type Sources = Vec<Option<Vec<ConvertedEdge>>>;

/// A run as the sheet is built with it: the drawn curves it came from, and it folded to the
/// surface and to a thickness into the material.
struct Walled {
    run: Run,
    source: Option<Vec<ConvertedEdge>>,
    edges: [EdgeSpec; 2],
}

/// How far apart (mm) two faces may lie and still be one face to the kernel's booleans (its zone
/// tolerance, 10⁻⁵ mm, and a rounding of the fold): a body sewn with both of them there bounds no
/// material to a boolean where they overlap.
const ONE_FACE: f64 = 1.001e-5;

/// A loop's runs (see [`Run`]), none wrapping round where the loop starts. A loop that is all
/// one smooth curve is two, and so is one with a single corner (a closed spline with a corner where
/// it closes): a sewn edge does not end where it starts.
fn runs(segs: &[Seg2], source: &[Option<Vec<ConvertedEdge>>], work: &mut FlatWork) -> Vec<(Run, Sources)> {
    let source = if charge_sources(work, source, 2, false) { source } else { &[] };
    let free = |s: &Seg2| !matches!(s, Seg2::Line { .. } | Seg2::Arc { .. });
    let smooth = |a: &Seg2, b: &Seg2| free(a) && free(b) && a.end_tangent().dot(b.start_tangent()) > 1.0 - 1e-9;
    let n = segs.len();
    let joins = |i: usize| segs.get((i + n - 1) % n).zip(segs.get(i)).is_some_and(|(a, b)| smooth(a, b));
    let Some(first) = (0..n).find(|i| !joins(*i)) else {
        let (head, tail) = segs.split_at(n / 2);
        return [(head, 0), (tail, n / 2)]
            .into_iter()
            .filter(|(r, _)| !r.is_empty())
            .map(|(r, start)| (r.to_vec(), (start..start + r.len()).map(|k| source.get(k).cloned().flatten()).collect()))
            .collect();
    };
    let mut out: Vec<Run> = Vec::new();
    let mut tags: Vec<Sources> = Vec::new();
    for k in 0..n {
        let i = (first + k) % n;
        let Some(seg) = segs.get(i) else { continue };
        match out.last_mut() {
            Some(run) if k > 0 && joins(i) => {
                run.push(*seg);
                if let Some(row) = tags.last_mut() {
                    row.push(source.get(i).cloned().flatten());
                }
            }
            _ => {
                out.push(vec![*seg]);
                tags.push(vec![source.get(i).cloned().flatten()]);
            }
        }
    }
    if let ([run], [row]) = (out.as_mut_slice(), tags.as_mut_slice())
        && run.len() > 1
    {
        let half = run.len() / 2;
        let (rest, rest_tags) = (run.split_off(half), row.split_off(half));
        out.push(rest);
        tags.push(rest_tags);
    }
    out.into_iter().zip(tags).collect()
}

/// The point of a run `s` along it, from its start (0) to its end (1), each of its segments an
/// equal share.
fn run_at(run: &[Seg2], s: f64) -> Vec2 {
    let n = run.len().max(1);
    let x = (s * n as f64).clamp(0.0, n as f64);
    let i = (x.floor() as usize).min(n - 1);
    run.get(i).map_or(Vec2::ZERO, |seg| seg.point_at(x - i as f64))
}

/// A piece of the flat, its loops' edges split where other pieces' corners touch them.
struct Cell {
    piece: Piece,
    outer: Vec<Seg2>,
    holes: Vec<Vec<Seg2>>,
    /// Loops its faces leave open with no wall: a bead's footprint, closed by the bead's own
    /// faces.
    open: Vec<Vec<Seg2>>,
    origins: RegionOrigins,
    /// The holes of perforations cut into the solid through it (#732), by their place in the
    /// list the solid is built with: each touches nothing else, so it has walls of its own.
    perforations: Vec<usize>,
}

impl Cell {
    fn loops(&self) -> impl Iterator<Item = &Vec<Seg2>> {
        std::iter::once(&self.outer).chain(&self.holes).chain(&self.open)
    }
}

/// How near (mm) the ends of two twin edges lie, and their middles where the fold puts them (see
/// [`Twins::shared`]).
const TWIN_TOL: f64 = 1e-6;
/// The side (mm) of the squares [`Twins`] files the lines' starts by: 2^-10, about a thousand
/// times [`TWIN_TOL`], and a power of two, so dividing by it is exact.
const TWIN_SQUARE: f64 = 1.0 / 1024.0;
/// How far (mm) from the origin [`Twins`] files a point. Past it, or not finite, the lines are
/// gone through one by one.
const TWIN_REACH: f64 = 1e12;

#[cfg(test)]
thread_local! {
    /// How many pairs of edges [`Twins::shared`] has tested on this thread.
    static TWIN_PAIRS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The square of side [`TWIN_SQUARE`] that `p` lies in, by its place along x and y; `None` past
/// [`TWIN_REACH`] or not finite.
fn twin_square(p: Vec2) -> Option<(i64, i64)> {
    let within = |v: f64| v.abs() <= TWIN_REACH;
    // Exact: a division by a power of two, under 2^50 in size, so a whole number once floored.
    (within(p.x) && within(p.y)).then(|| ((p.x / TWIN_SQUARE).floor() as i64, (p.y / TWIN_SQUARE).floor() as i64))
}

/// The cells' straight edges, each filed by the square its start lies in, so that
/// [`Twins::shared`] goes through the few that start where an edge ends, not through every edge
/// of every cell.
struct Twins<'a> {
    /// Each straight edge with its cell's place and piece, in the order of the cells and their
    /// loops.
    lines: Vec<(usize, Piece, &'a Seg2)>,
    /// The places in `lines` by the square of their start (see [`twin_square`]), each square's in
    /// order; `None` where a start lies past [`TWIN_REACH`] or is not finite.
    starts: Option<std::collections::HashMap<(i64, i64), Vec<usize>>>,
}

impl<'a> Twins<'a> {
    fn new(cells: &'a [Cell]) -> Self {
        let lines: Vec<(usize, Piece, &Seg2)> = cells
            .iter()
            .enumerate()
            .flat_map(|(cj, c)| c.loops().flatten().filter(|g| matches!(g, Seg2::Line { .. })).map(move |g| (cj, c.piece, g)))
            .collect();
        let starts = lines.iter().enumerate().try_fold(std::collections::HashMap::<(i64, i64), Vec<usize>>::new(), |mut starts, (k, (_, _, g))| {
            starts.entry(twin_square(g.start())?).or_default().push(k);
            Some(starts)
        });
        Self { lines, starts }
    }

    /// Whether the edge `e` of the cell `ci` (`me`) is shared with a neighbor: the same flat line
    /// the other way, landing in the same place where `at` puts each piece's points (flat
    /// neighbors from two pieces laid side by side do not).
    ///
    /// It answers as going through every edge of every other cell in their order did, bit for
    /// bit: the same answer, the same calls of `at` in the same order, the same error. Only two
    /// straight edges are twins, so no other edge is gone through. A twin starts nearer `e`'s end
    /// than [`TWIN_TOL`]: the `hypot` of the two rounded differences of their coordinates is under
    /// 1e-6, so each rounded difference is too. Each exact difference is then under
    /// [`TWIN_SQUARE`]: were it that or more, its rounding would be too (rounding keeps order,
    /// and [`TWIN_SQUARE`] is a double), and the `hypot` about that, a thousand times 1e-6.
    /// Divided by [`TWIN_SQUARE`] (exactly), the two differ by less than 1 along each axis, so
    /// their squares are the same or side by side: the nine squares round the one of `e`'s end
    /// hold every twin. Their lines go through the same test as before, in the order of `lines`.
    fn shared(&self, at: impl Fn(Piece, Vec2) -> Result<Vec3>, ci: usize, me: &Cell, e: &Seg2) -> Result<bool> {
        let here = at(me.piece, e.point_at(0.5))?;
        if !matches!(e, Seg2::Line { .. }) {
            return Ok(false);
        }
        let near = |p: Vec2, q: Vec2| p.dist(q) < TWIN_TOL;
        let candidates: Vec<usize> = match (&self.starts, twin_square(e.end())) {
            (Some(starts), Some((x, y))) => {
                let mut found: Vec<usize> =
                    (x - 1..=x + 1).flat_map(|i| (y - 1..=y + 1).map(move |j| (i, j))).filter_map(|s| starts.get(&s)).flatten().copied().collect();
                found.sort_unstable();
                found
            }
            // A start or this end past the squares' reach, or not finite: every line, in order.
            _ => (0..self.lines.len()).collect(),
        };
        for k in candidates {
            let Some(&(cj, piece, g)) = self.lines.get(k) else { continue };
            if cj == ci {
                continue;
            }
            #[cfg(test)]
            TWIN_PAIRS.set(TWIN_PAIRS.get() + 1);
            if near(g.start(), e.end()) && near(g.end(), e.start()) && at(piece, g.point_at(0.5))?.dist(here) < TWIN_TOL {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// A development `t` thick, folded by `fold`, or laid flat in the plane of the frame `flat` (the
/// flat's: each piece at its own flat coordinates).
struct Folded<'a> {
    dev: &'a Development,
    fold: Option<&'a Fold>,
    flat: Option<Rigid3>,
    t: f64,
}

/// The folded solid of a developed sheet `t` thick: each of its flat's `pieces` (see
/// [`crate::sheet_surface::pieces`]), carried into space by `fold`, with its `forms` (beads):
/// each one's footprint left open in its panel's cell and its own faces sewn in; with the holes
/// of its perforations cut into the solid (`perforations`, #732) through their panels; and the
/// name `name` gives each face of it, by the piece and the part of it the face was made for.
#[allow(clippy::too_many_arguments)]
pub(crate) fn solid(
    dev: &Development,
    fold: &Fold,
    t: f64,
    pieces: PieceSource<'_>,
    forms: &[crate::sheet_surface_bead::Form],
    perforations: &[ModelledHole],
    work: &mut FlatWork,
    name: &dyn Fn(Piece, FaceRole) -> Option<String>,
) -> Result<(Body, Vec<Option<String>>)> {
    solid_of(&Folded { dev, fold: Some(fold), flat: None, t }, pieces, forms, perforations, work, name)
}

/// The pairs of `sheet`'s flat panels that lie face to face where `fold` puts them, as a lap's tab
/// on its wall: the two panels, and how deep the second's two faces lie from the first's surface.
pub(crate) fn face_to_face(
    sheet: &Sheet,
    fold: &Fold,
    dev: &Development,
    pieces: &[(Piece, Region2)],
    t: f64,
    work: &mut FlatWork,
) -> Result<Vec<(usize, usize, [f64; 2])>> {
    // Each flat panel's material, in its own chart, and where the fold puts that chart.
    let mut flat: Vec<(usize, Rigid3, Region2)> = Vec::new();
    for (piece, region) in pieces {
        let Piece::Panel(i) = *piece else { continue };
        if !sheet.panels.get(i).is_some_and(|p| matches!(p.surface, Surface::Plane)) {
            continue;
        }
        let (Some(Some(place)), Some(Some(at))) = (fold.places.get(i), dev.placements.get(i)) else { continue };
        flat.push((i, *place, at.inverse().region(region)));
    }
    work.charge(flat.len().saturating_mul(flat.len()))?;
    let mut lying = Vec::new();
    for (k, (i, a, own)) in flat.iter().enumerate() {
        for (j, b, other) in flat.iter().skip(k + 1) {
            if i == j {
                continue;
            }
            // The other panel's two faces, as depths from this one's surface.
            let Some([s0, s1]) = cad_geom::plane_geom::slab_depths((a.shift, a.z), (b.shift, b.z), t) else { continue };
            if (s0.min(s1) - t).abs() > ONE_FACE && s0.max(s1).abs() > ONE_FACE {
                continue;
            }
            let inverse = a.inverse();
            let onto = crate::sheet_surface_convert::rigid_region(other, |q| {
                let w = inverse.point(b.point(Vec3::new(q.x, q.y, 0.0)));
                Vec2::new(w.x, w.y)
            });
            let shared = kernel::planar_regions_boolean(std::slice::from_ref(own), std::slice::from_ref(&onto), kernel::BoolOp::Intersect, 1e-7);
            if shared.is_ok_and(|r| r.iter().map(Region2::area).sum::<f64>() > 1e-6) {
                // The depths are from the surface of the pair's first panel here, `i`.
                lying.push((*i, *j, [s0, s1]));
            }
        }
    }
    Ok(lying)
}

/// How the panels of `sheet` part into pieces to sew, each on its own, so that no sewn body has
/// one of its flat panels' faces on another's: the group of each panel and of each of the fold's
/// zones, or `None` where no two panels lie face to face (the sheet is sewn as one).
///
/// Of two such panels the later one is parted from the earlier, with all that hangs from it, at
/// the first bend or seam on the way from it to the earlier one.
fn lying_apart(sheet: &Sheet, f: &Folded<'_>, pieces: &[(Piece, Region2)], work: &mut FlatWork) -> Result<Option<(Vec<usize>, Vec<usize>)>> {
    let Some(fold) = f.fold else { return Ok(None) };
    let lying = face_to_face(sheet, fold, f.dev, pieces, f.t, work)?;
    if lying.is_empty() {
        return Ok(None);
    }
    let mut group = vec![0usize; sheet.panels.len()];
    let mut cut = vec![false; sheet.joints.len()];
    let mut groups = 0usize;
    for (i, j, _) in lying {
        let (earlier, later) = (i.min(j), i.max(j));
        // Each round cuts one more joint, so a ring of them ends too.
        while group.get(earlier) == group.get(later) {
            work.charge(sheet.joints.len().saturating_mul(sheet.panels.len()))?;
            let reached = reach(sheet, &cut, later);
            // Back from the earlier panel to the joint that leaves the later one.
            let mut at = earlier;
            let mut first = None;
            while let Some(Some((from, joint))) = reached.get(at) {
                first = Some(*joint);
                at = *from;
            }
            // Not held together by any joint: two loose sheets, which are apart already.
            let Some(first) = first else { break };
            if let Some(c) = cut.get_mut(first) {
                *c = true;
            }
            let reached = reach(sheet, &cut, later);
            if reached.get(earlier).is_some_and(Option::is_some) {
                continue;
            }
            groups += 1;
            for (panel, g) in group.iter_mut().enumerate() {
                if panel == later || reached.get(panel).is_some_and(Option::is_some) {
                    *g = groups;
                }
            }
        }
    }
    if groups == 0 {
        return Ok(None);
    }
    // A zone goes with its bend's panel; a parted bend's, with the side parted off.
    let zones = f.dev.zones.iter().map(|z| z.panels.iter().filter_map(|&p| group.get(p).copied()).max().unwrap_or(0)).collect();
    Ok(Some((group, zones)))
}

/// The panels the bends and seams of `sheet` not yet `cut` hold to `start`: for each, the panel
/// and the joint it was reached by (`None` for `start` and for a panel not reached).
fn reach(sheet: &Sheet, cut: &[bool], start: usize) -> Vec<Option<(usize, usize)>> {
    let mut held = vec![Vec::new(); sheet.panels.len()];
    for (k, joint) in sheet.joints.iter().enumerate() {
        if matches!(joint.kind, JointKind::Rip(_)) || cut.get(k) != Some(&false) {
            continue;
        }
        let (a, b) = (joint.a.panel, joint.b.panel);
        if let Some(v) = held.get_mut(a) {
            v.push((b, k));
        }
        if let Some(v) = held.get_mut(b) {
            v.push((a, k));
        }
    }
    let mut reached: Vec<Option<(usize, usize)>> = vec![None; sheet.panels.len()];
    let mut next = vec![start];
    while let Some(panel) = next.pop() {
        for &(other, joint) in held.get(panel).into_iter().flatten() {
            if other != start && reached.get(other).is_some_and(Option::is_none) {
                if let Some(r) = reached.get_mut(other) {
                    *r = Some((panel, joint));
                }
                next.push(other);
            }
        }
    }
    reached
}

/// [`solid`] of a whole `sheet`, as its body. Where one flat panel lies face to face on another,
/// as a lap's tab on its wall, the two are sewn apart and joined by the boolean that joins two
/// bodies, which merges the faces they share (see [`lying_apart`]). Where that boolean refuses them
/// or its result fails its check or has no volume that can be measured, as a hem closed to a few
/// millionths of a millimetre, the sheet is sewn whole, as one with no panel on another.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lapped_solid(
    sheet: &Sheet,
    dev: &Development,
    fold: &Fold,
    t: f64,
    pieces: PieceSource<'_>,
    forms: &[crate::sheet_surface_bead::Form],
    perforations: &[ModelledHole],
    work: &mut FlatWork,
    name: &dyn Fn(Piece, FaceRole) -> Option<String>,
) -> Result<(Body, Vec<Option<String>>)> {
    let folded = Folded { dev, fold: Some(fold), flat: None, t };
    let Some((panel_of, zone_of)) = lying_apart(sheet, &folded, pieces.geometry, work)? else {
        return solid_of(&folded, pieces, forms, perforations, work, name);
    };
    let group_of = |piece: Piece| match piece {
        Piece::Panel(i) | Piece::Tab(_, i) => panel_of.get(i).copied(),
        Piece::Zone(z) => zone_of.get(z).copied(),
    };
    let mut joined: Option<(Body, Vec<Option<String>>)> = None;
    for group in 0..=panel_of.iter().copied().max().unwrap_or(0) {
        let mut geometry = Vec::new();
        let mut origins = Vec::new();
        for (k, (piece, region)) in pieces.geometry.iter().enumerate() {
            if group_of(*piece) == Some(group) {
                geometry.push((*piece, region.clone()));
                origins.push(pieces.origins.get(k).cloned().unwrap_or_else(|| RegionOrigins::unknown(region)));
            }
        }
        if geometry.is_empty() {
            continue;
        }
        let mine = |panel: usize| panel_of.get(panel) == Some(&group);
        let pressed: Vec<_> = forms.iter().filter(|f| mine(f.panel)).cloned().collect();
        let holes: Vec<_> = perforations.iter().filter(|h| mine(h.panel)).cloned().collect();
        let (body, names) = solid_of(&folded, PieceSource { geometry: &geometry, origins: &origins }, &pressed, &holes, work, name)?;
        joined = Some(match joined {
            None => (body, names),
            Some((before, had)) => {
                // Checked at once: a check left for the end of the feature would be made on the
                // sheet sewn whole too, after a union that was refused.
                let union = kernel::validating(kernel::Validation::EachStep, || kernel::boolean(&before, &body, kernel::BoolOp::Union)).0;
                // The check can pass a body whose volume can't be measured, which nothing after it can use.
                let Some(one) = union.ok().flatten().filter(|one| one.volume_at(0.0).is_some()) else {
                    return solid_of(&folded, pieces, forms, perforations, work, name);
                };
                let names = crate::sheet::carried_joined(&had, &names, &one);
                (one, names)
            }
        });
    }
    joined.ok_or_else(|| DocError::Invalid("the sheet has no material".into()))
}

/// [`solid`] laid flat in the plane of the frame `flat` (the flat's): each piece a face of its own
/// on either side and its walls, as the folded solid has them, so the flat's faces are the folded
/// sheet's faces laid flat and keep what they were made for (#7990: an unfold merges no faces, and
/// a refold finds each face as it was). Pieces meet along the lines where bends start, coplanar.
/// The blank stays flat: no form is pressed into it.
pub(crate) fn solid_flat(
    dev: &Development,
    flat: Rigid3,
    t: f64,
    pieces: PieceSource<'_>,
    perforations: &[ModelledHole],
    work: &mut FlatWork,
    name: &dyn Fn(Piece, FaceRole) -> Option<String>,
) -> Result<(Body, Vec<Option<String>>)> {
    solid_of(&Folded { dev, fold: None, flat: Some(flat), t }, pieces, &[], perforations, work, name)
}

/// The solid of `pieces` where `f` carries them, with `forms` and `perforations` (see [`solid`]).
fn solid_of(
    f: &Folded<'_>,
    pieces: PieceSource<'_>,
    forms: &[crate::sheet_surface_bead::Form],
    perforations: &[ModelledHole],
    work: &mut FlatWork,
    name: &dyn Fn(Piece, FaceRole) -> Option<String>,
) -> Result<(Body, Vec<Option<String>>)> {
    let t = f.t;
    let mut cells = cells(f, pieces.geometry.to_vec(), pieces.origins, work)?;
    for form in forms {
        let centre = form.centre;
        let mine = |c: &Cell| {
            c.piece == Piece::Panel(form.panel)
                && Loop2 { segs: c.outer.clone() }.contains(centre)
                && !c.holes.iter().any(|h| Loop2 { segs: h.clone() }.contains(centre))
        };
        let cell = cells.iter_mut().find(|c| mine(c)).ok_or_else(|| DocError::Invalid("a bead lies on no panel of its sheet".into()))?;
        cell.open.push(form.open.clone());
    }
    attach_perforations(&mut cells, perforations, work)?;
    for c in &mut cells {
        (c.outer, c.origins.outer) = f.split_wide_roll_segs(c.piece, &c.outer, &c.origins.outer, work);
        for (hi, h) in c.holes.iter_mut().enumerate() {
            let tags = c.origins.holes.get(hi).cloned().unwrap_or_default();
            let (geometry, tags) = f.split_wide_roll_segs(c.piece, h, &tags, work);
            *h = geometry;
            if let Some(slot) = c.origins.holes.get_mut(hi) {
                *slot = tags;
            }
        }
        for o in &mut c.open {
            *o = f.split_wide_roll_segs(c.piece, o, &[], work).0;
        }
    }
    let twins = Twins::new(&cells);
    let mut faces = Vec::new();
    let mut names = Vec::new();
    for (ci, c) in cells.iter().enumerate() {
        // Each run at both depths, once.
        let runs: Vec<Vec<Walled>> =
            c.loops().enumerate().map(|(li, l)| f.walled(c.piece, l, c.origins.loop_at(li).unwrap_or(&[]), work)).collect::<Result<_>>()?;
        let samples: Vec<Vec2> = c.loops().flatten().flat_map(|e| (0..SAMPLES).map(|k| e.point_at(k as f64 / SAMPLES as f64))).collect();
        let curved = c.loops().flatten().any(|e| !matches!(e, Seg2::Line { .. }));
        let center = c.outer.iter().map(Seg2::start).fold(Vec2::ZERO, |a, b| a + b) * (1.0 / c.outer.len().max(1) as f64);
        // The holes of perforations cut into the solid: their runs and edges at both depths.
        let holes: Vec<&ModelledHole> = c.perforations.iter().filter_map(|&k| perforations.get(k)).collect();
        let hole_runs: Vec<Vec<Walled>> = holes.iter().map(|h| f.walled(c.piece, &h.outline.segs, &[], work)).collect::<Result<_>>()?;
        // The face a thickness into the material (its loops as the flat's, about the normal
        // toward the material), and the surface (the other way round).
        for (side, depth, inside) in [(1, t, t * (1.0 - 1e-3)), (0, 0.0, t * 1e-3)] {
            let loops: Vec<Vec<EdgeSpec>> = runs
                .iter()
                .chain(&hole_runs)
                .map(|l| -> Vec<EdgeSpec> {
                    let v = l.iter().filter_map(|w| w.edges.get(side).cloned());
                    if side == 0 { v.rev().map(|e| e.reversed()).collect() } else { v.collect() }
                })
                .collect();
            let p = f.at(c.piece, center, depth)?;
            let surface = f.surface(c.piece, &samples, depth, curved)?;
            faces.push(FaceSpec { loops, surface, probe: Some((p, p - f.at(c.piece, center, inside)?)) });
            names.push(name(c.piece, FaceRole::Cap { surface: side == 0, at: center }));
        }
        // Walls along runs no other cell shares; none round an open loop.
        let walled = 1 + c.holes.len();
        for Walled { run, source, edges: [bottom, top] } in runs.iter().take(walled).flatten() {
            if let [e] = run.as_slice()
                && twins.shared(|piece, p| f.at(piece, p, 0.0), ci, c, e)?
            {
                continue;
            }
            let (a, b) = (run_at(run, 0.0), run_at(run, 1.0));
            let up_b = EdgeSpec::Line { a: f.at(c.piece, b, 0.0)?, b: f.at(c.piece, b, t)? };
            let down_a = EdgeSpec::Line { a: f.at(c.piece, a, t)?, b: f.at(c.piece, a, 0.0)? };
            let surface = wall(bottom, top)?;
            let mid = run_at(run, 0.5);
            let along = run_at(run, 0.51) - run_at(run, 0.49);
            let pm = f.at(c.piece, mid, t / 2.0)?;
            // The way out of the piece, taken from a point a hair inside it.
            let within = mid - Vec2::new(along.y, -along.x).normalized().unwrap_or_default() * 1e-3;
            let outward = pm - f.at(c.piece, within, t / 2.0)?;
            faces.push(FaceSpec { loops: vec![vec![bottom.clone(), up_b, top.reversed(), down_a]], surface, probe: Some((pm, outward)) });
            names.push(name(c.piece, FaceRole::Wall { a, b, mid, source: source.clone() }));
        }
        // A perforation's hole touches nothing else: each of its runs has a wall.
        for (hole, runs) in holes.iter().zip(&hole_runs) {
            for (k, Walled { run, edges: [bottom, top], .. }) in runs.iter().enumerate() {
                let (a, b) = (run_at(run, 0.0), run_at(run, 1.0));
                let up_b = EdgeSpec::Line { a: f.at(c.piece, b, 0.0)?, b: f.at(c.piece, b, t)? };
                let down_a = EdgeSpec::Line { a: f.at(c.piece, a, t)?, b: f.at(c.piece, a, 0.0)? };
                let pm = f.at(c.piece, run_at(run, 0.5), t / 2.0)?;
                // Out of the material is into the hole, toward its centre.
                let outward = f.at(c.piece, hole.centre, t / 2.0)? - pm;
                faces.push(FaceSpec {
                    loops: vec![vec![bottom.clone(), up_b, top.reversed(), down_a]],
                    surface: wall(bottom, top)?,
                    probe: Some((pm, outward)),
                });
                names.push(name(c.piece, FaceRole::Perforation { feature: hole.feature, hole: hole.index, wall: k }));
            }
        }
    }
    for form in forms {
        for (face, made) in &form.faces {
            faces.push(face.clone());
            names.push(name(Piece::Panel(form.panel), FaceRole::Bead { bead: form.bead, face: *made }));
        }
    }
    // Until the kernel sews faces that touch along an edge face to face (#1597): two walls on one
    // edge are refused as "ambiguous edge contact", so no edge may get a wall from both sides.
    let (body, from) = kernel::sew_touching_traced(&faces)?;
    let names = match from {
        Some(from) => from.iter().map(|&k| names.get(k).cloned().flatten()).collect(),
        None => vec![None; body.face_count()],
    };
    Ok((body, names))
}

/// Each hole of a perforation cut into the solid (#732) into the cell of its panel that holds its
/// centre, by its place in `holes`. The field keeps its holes clear of the flat's edges, cut-outs
/// and bends, and solidcore keeps them clear of the beads' footprints, so a hole touches nothing
/// else of its cell. Work linear in the holes' edges.
fn attach_perforations(cells: &mut [Cell], holes: &[ModelledHole], work: &mut FlatWork) -> Result<()> {
    if holes.is_empty() {
        return Ok(());
    }
    work.charge(holes.iter().map(|h| h.outline.segs.len()).sum::<usize>().saturating_mul(64))?;
    // Each cell's outline and cut-outs once.
    let outers: Vec<Loop2> = cells.iter().map(|c| Loop2 { segs: c.outer.clone() }).collect();
    let cuts: Vec<Vec<Loop2>> = cells.iter().map(|c| c.holes.iter().map(|h| Loop2 { segs: h.clone() }).collect()).collect();
    for (k, h) in holes.iter().enumerate() {
        let on = |i: usize| cells.get(i).is_some_and(|c| c.piece == Piece::Panel(h.panel)) && outers.get(i).is_some_and(|o| o.contains(h.centre));
        let found: Vec<usize> = (0..cells.len()).filter(|&i| on(i)).collect();
        // Two cells of one panel: the one whose cut-outs leave the centre in its material.
        let at = match found.as_slice() {
            [i] => Some(*i),
            _ => found.iter().copied().find(|&i| cuts.get(i).is_some_and(|g| !g.iter().any(|g| g.contains(h.centre)))),
        };
        let cell = at.and_then(|i| cells.get_mut(i)).ok_or_else(|| DocError::Invalid("a perforation hole lies on no panel of its sheet".into()))?;
        cell.perforations.push(k);
    }
    Ok(())
}

/// The pieces as cells: edges shorter than the model's tolerance dropped (the sew welds their
/// ends), and straight edges split where other cells' corners touch them, so that neighbors share
/// whole edges. An arc of more than three quarters of a turn comes halved in the pieces
/// themselves (see `sheet_surface::pieces`), so that its ends stay well apart, as the kernel's
/// own profiles keep them, and the flat has the solid's two edges there.
///
/// Until the kernel (solidcore, #1597) sews edges that share only part of their length: keep
/// every edge whole. That split is the kernel's limit, not the sheet's: it makes one edge of the
/// flat two edges of the solid.
fn cells(f: &Folded<'_>, pieces: Vec<(Piece, Region2)>, origins: &[RegionOrigins], work: &mut FlatWork) -> Result<Vec<Cell>> {
    let origins =
        if charge_sources(work, origins.iter().flat_map(|r| r.outer.iter().chain(r.holes.iter().flatten())), 3, false) { origins } else { &[] };
    let clean = |l: Loop2, tags: &[Option<Vec<ConvertedEdge>>]| {
        let mut source = Vec::new();
        let geometry = l
            .segs
            .into_iter()
            .enumerate()
            .filter(|(_, e)| e.length() >= LINEAR_TOL)
            .map(|(k, e)| {
                source.push(tags.get(k).cloned().flatten());
                e
            })
            .collect::<Vec<_>>();
        (geometry, source)
    };
    let raw: Vec<Cell> = pieces
        .into_iter()
        .enumerate()
        .filter_map(|(ri, (piece, r))| {
            let source = origins.get(ri).cloned().unwrap_or_else(|| RegionOrigins::unknown(&r));
            let (outer, outer_tags) = clean(r.outer, &source.outer);
            (!outer.is_empty())
                .then(|| Cell {
                    piece,
                    outer,
                    holes: Vec::new(),
                    open: Vec::new(),
                    origins: RegionOrigins { outer: outer_tags, holes: Vec::new() },
                    perforations: Vec::new(),
                })
                .map(|mut cell| {
                    for (hi, h) in r.holes.into_iter().enumerate() {
                        let (h, tags) = clean(h, source.holes.get(hi).map(Vec::as_slice).unwrap_or(&[]));
                        if !h.is_empty() {
                            cell.holes.push(h);
                            cell.origins.holes.push(tags);
                        }
                    }
                    cell
                })
        })
        .collect();
    let edges = raw.iter().map(|c| c.loops().map(Vec::len).sum::<usize>()).sum::<usize>();
    work.charge(edges.saturating_mul(edges).saturating_mul(4))?;
    let corners: Vec<Vec2> = raw.iter().flat_map(|c| c.loops().flatten().map(Seg2::start)).collect();
    // Match each surviving zone edge to the tangent line on the panel it joins. A panel may
    // run past the zone end, with its edge rounded away from the tangent line by less than
    // the model's resolution. Split that panel at the bend's endpoints to expose the seam.
    let mut bend_seams = std::collections::HashMap::<usize, Vec<(usize, [Vec2; 2])>>::new();
    if let Some(fold) = f.fold {
        for cell in &raw {
            let Piece::Zone(z) = cell.piece else { continue };
            let Some(zone) = f.dev.zones.get(z) else { continue };
            for (panel, tangent) in zone.panels.into_iter().zip([zone.near, zone.far]) {
                for edge in cell.loops().flatten() {
                    let Seg2::Line { a, b } = *edge else { continue };
                    if fold.panel_bend_tangent_contains(panel, tangent, [a, b], LINEAR_TOL) {
                        bend_seams.entry(panel).or_default().push((zone.joint, [a, b]));
                    }
                }
            }
        }
    }
    let mut split = |piece: Piece, segs: &[Seg2], source: &[Option<Vec<ConvertedEdge>>]| {
        let mut v = Vec::with_capacity(segs.len());
        let mut tags = Vec::new();
        for (k, e) in segs.iter().enumerate() {
            let mut tag = source.get(k).cloned().flatten();
            let Seg2::Line { a, b } = *e else {
                v.push(*e);
                tags.push(tag);
                continue;
            };
            let d = b - a;
            let (l2, l) = (d.len2(), d.len());
            // Not within the model's tolerance of an end or of each other.
            let inside = |t: f64| t * l > LINEAR_TOL && (1.0 - t) * l > LINEAR_TOL;
            let mut ts: Vec<f64> = corners
                .iter()
                .filter_map(|p| {
                    let t = (*p - a).dot(d) / l2.max(1e-30);
                    (inside(t) && (a + d * t).dist(*p) < 1e-7).then_some(t)
                })
                .collect();
            if let Piece::Panel(panel) = piece
                && let Some(fold) = f.fold
                && let Some(seams) = bend_seams.get(&panel)
            {
                for &(joint, bend_edge) in seams {
                    if let Some(params) = fold.panel_bend_seam_splits((panel, [a, b]), (joint, bend_edge), &ts, f.t, LINEAR_TOL) {
                        ts.extend(params.into_iter().flatten());
                    }
                }
            }
            ts.sort_by(|x, y| x.total_cmp(y));
            ts.dedup_by(|x, y| (*x - *y).abs() * l < LINEAR_TOL);
            if !ts.is_empty() {
                tag = split_sources(&tag);
            }
            let mut prev = a;
            for t in ts {
                let q = a + d * t;
                v.push(Seg2::Line { a: prev, b: q });
                tags.push(if charge_sources(work, std::iter::once(&tag), 1, false) { tag.clone() } else { None });
                prev = q;
            }
            v.push(Seg2::Line { a: prev, b });
            tags.push(tag);
        }
        (v, tags)
    };
    Ok(raw
        .iter()
        .map(|c| {
            let (outer, outer_tags) = split(c.piece, &c.outer, &c.origins.outer);
            let (holes, hole_tags) =
                c.holes.iter().enumerate().map(|(hi, h)| split(c.piece, h, c.origins.holes.get(hi).map(Vec::as_slice).unwrap_or(&[]))).unzip();
            Cell {
                piece: c.piece,
                outer,
                holes,
                open: Vec::new(),
                origins: RegionOrigins { outer: outer_tags, holes: hole_tags },
                perforations: Vec::new(),
            }
        })
        .collect())
}

impl Folded<'_> {
    /// Splits any line or arc on a rolled panel whose 3D angular sweep exceeds three quarters of a
    /// turn (`3π/2`) in half, so that its folded 3D arc keeps its ends well apart for three-point
    /// circle fitting (#21829; on a cone a 360° rim unfolds to less than 270° in the flat and is
    /// not caught by `sheet_surface::halved`).
    fn split_wide_roll_segs(
        &self,
        piece: Piece,
        segs: &[Seg2],
        source: &[Option<Vec<ConvertedEdge>>],
        work: &mut FlatWork,
    ) -> (Vec<Seg2>, Vec<Option<Vec<ConvertedEdge>>>) {
        let source = if charge_sources(work, source, 3, false) { source } else { &[] };
        let Some(fold) = self.fold.filter(|_| self.flat.is_none()) else {
            return (segs.to_vec(), (0..segs.len()).map(|k| source.get(k).cloned().flatten()).collect());
        };
        let (Piece::Panel(i) | Piece::Tab(_, i)) = piece else {
            return (segs.to_vec(), (0..segs.len()).map(|k| source.get(k).cloned().flatten()).collect());
        };
        if fold.axis(i).is_none() {
            return (segs.to_vec(), (0..segs.len()).map(|k| source.get(k).cloned().flatten()).collect());
        }
        let wide = |seg: &Seg2| -> bool {
            let mut prev: Option<f64> = None;
            let mut total = 0.0;
            for k in 0..=4 {
                let Some(q) = fold.param(i, seg.point_at(k as f64 / 4.0)) else { return false };
                if let Some(p) = prev {
                    let mut dy = q.y - p;
                    dy -= (dy / std::f64::consts::TAU).round() * std::f64::consts::TAU;
                    total += dy;
                }
                prev = Some(q.y);
            }
            total.abs() > 1.5 * std::f64::consts::PI + 1e-6
        };
        let mut out = Vec::with_capacity(segs.len());
        let mut tags = Vec::new();
        for (k, &seg) in segs.iter().enumerate() {
            let tag = source.get(k).cloned().flatten();
            if wide(&seg) {
                match seg {
                    Seg2::Arc { center, radius, start, sweep } => {
                        let half = sweep / 2.0;
                        out.push(Seg2::Arc { center, radius, start, sweep: half });
                        out.push(Seg2::Arc { center, radius, start: start + half, sweep: half });
                        let tag = split_sources(&tag);
                        tags.extend([tag.clone(), tag]);
                        continue;
                    }
                    Seg2::Line { a, b } => {
                        let mid = a.lerp(b, 0.5);
                        out.push(Seg2::Line { a, b: mid });
                        out.push(Seg2::Line { a: mid, b });
                        let tag = split_sources(&tag);
                        tags.extend([tag.clone(), tag]);
                        continue;
                    }
                    _ => {}
                }
            }
            out.push(seg);
            tags.push(tag);
        }
        (out, tags)
    }

    fn bent(&self, zone: usize) -> Option<&Bent> {
        self.dev.zones.get(zone).and_then(|z| self.fold?.bends.get(z.joint)).and_then(Option::as_ref)
    }

    /// Where a point of a piece goes, `depth` into the material: a tab's where its panel puts it,
    /// carried on flat past the panel's edge (along the roll's surface, on a roll). Laid flat,
    /// every piece's point where the flat has it.
    fn at(&self, piece: Piece, p: Vec2, depth: f64) -> Result<Vec3> {
        let got = match (self.flat, piece) {
            (Some(flat), _) => Some(flat.point(Vec3::new(p.x, p.y, depth))),
            (None, Piece::Panel(i) | Piece::Tab(_, i)) => self.fold.and_then(|f| f.panel_point(i, p, depth)),
            (None, Piece::Zone(z)) => self.bent(z).map(|b| b.point(p, depth)),
        };
        got.filter(|q| q.is_finite()).ok_or_else(|| DocError::Invalid("a piece of the flat pattern has no place on the folded sheet".into()))
    }

    /// The runs of one loop of a piece, folded.
    fn walled(&self, piece: Piece, segs: &[Seg2], source: &[Option<Vec<ConvertedEdge>>], work: &mut FlatWork) -> Result<Vec<Walled>> {
        let mut out = Vec::new();
        for (run, source) in runs(segs, source, work) {
            self.follow(piece, &run, &source, work, &mut out)?;
        }
        Ok(out)
    }

    /// Folds a run into `out`: as one edge where one can follow it, else as one for each part of
    /// it that turns nowhere, and where that can't be followed either, for each of its segments.
    /// An edge turns no corner, however small, so no number of pieces brings it near a run that
    /// does; and a run may have more segments than an edge may have pieces.
    fn follow(&self, piece: Piece, run: &[Seg2], source: &[Option<Vec<ConvertedEdge>>], work: &mut FlatWork, out: &mut Vec<Walled>) -> Result<()> {
        match self.edges(piece, run) {
            Ok(edges) => {
                out.push(Walled { run: run.to_vec(), source: union_sources(source, work), edges });
                return Ok(());
            }
            Err(e) if run.len() < 2 => return Err(e),
            Err(_) => {}
        }
        let turns = |a: &Seg2, b: &Seg2| a.end_tangent().dist(b.start_tangent()) > TURNS;
        let mut corners: Vec<usize> = (1..run.len()).filter(|&i| run.get(i - 1).zip(run.get(i)).is_some_and(|(a, b)| turns(a, b))).collect();
        if corners.is_empty() {
            corners.extend(1..run.len());
        }
        corners.push(run.len());
        let mut from = 0;
        for to in corners {
            self.follow(piece, run.get(from..to).unwrap_or_default(), source.get(from..to).unwrap_or_default(), work, out)?;
            from = to;
        }
        Ok(())
    }

    /// A run of a piece's flat edges folded to the surface and to a thickness into the material: a
    /// line or an arc at both where it folds to one, else chains of pieces of [`CHAIN_DEGREE`]
    /// split alike, so that a ruled wall joins them piece by piece.
    fn edges(&self, piece: Piece, run: &[Seg2]) -> Result<[EdgeSpec; 2]> {
        let sampled = |depth: f64| (0..=SAMPLES).map(|k| self.at(piece, run_at(run, k as f64 / SAMPLES as f64), depth)).collect::<Result<Vec<_>>>();
        // A run's samples on one circle make it an arc, but in a bend's zone a short piece of a
        // helix (a cut across a zone's curved end near a joint of its spans) passes for one too,
        // whose wall would be a cone the rulings at its ends don't lie on: there only a line
        // straight across the bend folds to an arc (round the bend's axis).
        let across = |bent: &Bent| run.iter().all(|s| matches!(*s, Seg2::Line { a, b } if bent.straight_across(a, b)));
        if let (Some(surface), Some(deep)) = (simple(&sampled(0.0)?), simple(&sampled(self.t)?)) {
            let arc = matches!(surface, EdgeSpec::Arc { .. }) || matches!(deep, EdgeSpec::Arc { .. });
            let held = match piece {
                Piece::Zone(z) if arc => self.bent(z).is_some_and(across),
                _ => true,
            };
            if held {
                return Ok([surface, deep]);
            }
        }
        // Equal pieces of each of the run's segments, as few as keep within the tolerance at
        // both depths; each joint of the run starts a piece.
        let segs = run.len().max(1);
        let mut each = 1;
        let too_bent = || DocError::Invalid("an edge of the folded sheet bends too much to follow".into());
        loop {
            let n = segs * each;
            // More pieces than a chain may have are never built, at either depth.
            if n > MAX_CHAIN_PIECES {
                return Err(too_bent());
            }
            let off = match (self.chain(piece, run, 0.0, n)?, self.chain(piece, run, self.t, n)?) {
                (Some((surface, a)), Some((deep, b))) if a.max(b) <= CHAIN_TOL => return Ok([surface, deep]),
                (Some((_, a)), Some((_, b))) => a.max(b),
                _ => f64::INFINITY,
            };
            if n >= MAX_CHAIN_PIECES {
                return Err(too_bent());
            }
            // The distance falls as the eighth power of the pieces' length.
            let guess = if off.is_finite() { (each as f64 * (off / CHAIN_TOL).det_powf(1.0 / 8.0)).ceil() as usize } else { each * 2 };
            each = guess.clamp(each + 1, (MAX_CHAIN_PIECES / segs).max(each + 1));
        }
    }

    /// A folded run `depth` into the material as a chain of `n` equal pieces of [`CHAIN_DEGREE`],
    /// and the farthest it lies from the run between the points it was fitted to; `None` where a
    /// piece could not be fitted. Each piece passes through the run's points at its ends, leaves
    /// and meets them the way the run does there, and lies as near the run as it can (least
    /// squares) at [`FIT_POINTS`] points along it. Neighbours share the way at their joint, so the
    /// chain turns no corner.
    fn chain(&self, piece: Piece, run: &[Seg2], depth: f64, n: usize) -> Result<Option<(EdgeSpec, f64)>> {
        let at = |s: f64| self.at(piece, run_at(run, s), depth);
        let h = STEP / n as f64;
        // The way the run goes at `s` measured from one side (`h` > 0 ahead, < 0 behind), so that
        // none is measured across a corner of the run.
        let rate = |s: f64, h: f64| -> Result<Vec3> { Ok((at(s)? * -3.0 + at(s + h)? * 4.0 - at(s + 2.0 * h)?) * (1.0 / (2.0 * h))) };
        let mut ways = Vec::with_capacity(n + 1);
        for i in 0..=n {
            let s = i as f64 / n as f64;
            let way = match i {
                0 => rate(s, h)?.normalized(),
                _ if i == n => rate(s, -h)?.normalized(),
                // Inside the run it is smooth: both sides agree, but for the run's own speed.
                _ => rate(s, h)?.normalized().zip(rate(s, -h)?.normalized()).and_then(|(a, b)| (a + b).normalized()),
            };
            ways.push(way);
        }
        let d = CHAIN_DEGREE;
        let mut ctrl = Vec::with_capacity(d * n + 1);
        let mut worst = 0.0f64;
        for k in 0..n {
            let (s0, s1) = (k as f64 / n as f64, (k + 1) as f64 / n as f64);
            let (p0, p1) = (at(s0)?, at(s1)?);
            let (Some(Some(w0)), Some(Some(w1))) = (ways.get(k).copied(), ways.get(k + 1).copied()) else {
                return Err(DocError::Invalid("an edge of the folded sheet has no direction".into()));
            };
            let mut fitted = Vec::with_capacity(FIT_POINTS);
            for j in 1..FIT_POINTS {
                let u = j as f64 / FIT_POINTS as f64;
                fitted.push((u, at(s0 + (s1 - s0) * u)?));
            }
            let Some(c) = fit_piece((p0, w0), (p1, w1), &fitted) else { return Ok(None) };
            for j in 0..FIT_POINTS {
                let u = (j as f64 + 0.5) / FIT_POINTS as f64;
                worst = worst.max(bezier(&c, u).dist(at(s0 + (s1 - s0) * u)?));
            }
            ctrl.extend_from_slice(if k == 0 { &c[..] } else { &c[1..] });
        }
        Ok(Some((EdgeSpec::Chain { degree: d, ctrl: Arc::from(ctrl) }, worst)))
    }

    /// The surface of a piece's face `depth` into the material, holding the flat points
    /// `samples` of its boundary: a plane, or the line across a bend or a roll swept round its
    /// axis.
    fn surface(&self, piece: Piece, samples: &[Vec2], depth: f64, curved: bool) -> Result<SurfSpec> {
        let range = |v: &mut dyn Iterator<Item = f64>| v.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)));
        let lost = || DocError::Invalid("a piece of the flat pattern has no place on the folded sheet".into());
        if self.flat.is_some() {
            return Ok(SurfSpec::Plane);
        }
        match piece {
            Piece::Zone(z) => {
                let b = self.bent(z).ok_or_else(lost)?;
                let w: Vec<(f64, f64)> = samples.iter().map(|p| b.wrapped(*p)).collect();
                let ((mut l0, mut l1), (mut p0, mut p1)) = (range(&mut w.iter().map(|x| x.0)), range(&mut w.iter().map(|x| x.1)));
                // The surface must hold the whole boundary: a curved edge (a torn end, a corner's
                // round) may bulge past its samples, so the surface reaches a little further,
                // never past the bend's own turn.
                if curved {
                    (l0, l1, p0, p1) = (l0 - 1e-3, l1 + 1e-3, (p0 - 1e-4).max(0.0), (p1 + 1e-4).min(b.angle()));
                }
                let (axis_origin, axis) = b.axis();
                Ok(SurfSpec::Revolved { a: b.at(l0, p0, depth), b: b.at(l1, p0, depth), axis_origin, axis, angle: p1 - p0 })
            }
            Piece::Panel(i) | Piece::Tab(_, i) => {
                let fold = self.fold.ok_or_else(lost)?;
                let Some((axis_origin, axis)) = fold.axis(i) else { return Ok(SurfSpec::Plane) };
                let q: Vec<Vec2> = samples.iter().map(|p| fold.param(i, *p)).collect::<Option<_>>().ok_or_else(lost)?;
                let ((u0, u1), (v0, v1)) = (range(&mut q.iter().map(|q| q.x)), range(&mut q.iter().map(|q| q.y)));
                let at = |u: f64| fold.surface_point(i, Vec2::new(u, v0), depth).ok_or_else(lost);
                Ok(SurfSpec::Revolved { a: at(u0)?, b: at(u1)?, axis_origin, axis, angle: v1 - v0 })
            }
        }
    }
}

/// The line or the circular arc through a folded edge's samples, where they lie on one.
fn simple(pts: &[Vec3]) -> Option<EdgeSpec> {
    let (&a, &b) = (pts.first()?, pts.last()?);
    if pts.iter().all(|p| p.dist_to_segment(a, b) <= ON_CURVE) {
        return Some(EdgeSpec::Line { a, b });
    }
    let mid = *pts.get(pts.len() / 2)?;
    let (c, n) = circle(a, mid, b)?;
    let r = a.dist(c);
    pts.iter().all(|p| (p.dist(c) - r).abs() <= ON_CURVE && (*p - c).dot(n).abs() <= ON_CURVE).then_some(EdgeSpec::Arc { a, b, mid })
}

/// The circle through `a`, `m` and `b`: its center, and the normal about which `a`, `m`, `b`
/// run counter-clockwise.
fn circle(a: Vec3, m: Vec3, b: Vec3) -> Option<(Vec3, Vec3)> {
    let (u, v) = (m - a, b - a);
    let w = u.cross(v);
    let w2 = w.len2();
    if !(w2 > 1e-24) {
        return None;
    }
    Some((a + (v.cross(w) * u.len2() + w.cross(u) * v.len2()) * (1.0 / (2.0 * w2)), w.normalized()?))
}

/// The point at `u` of the Bézier over `c` (de Casteljau).
fn bezier(c: &[Vec3], u: f64) -> Vec3 {
    let mut w = c.to_vec();
    while w.len() > 1 {
        w = w.windows(2).map(|p| p[0] * (1.0 - u) + p[1] * u).collect();
    }
    w.first().copied().unwrap_or(Vec3::ZERO)
}

/// The Bézier piece of [`CHAIN_DEGREE`] from `p0` to `p1` that leaves `p0` along `w0` and meets
/// `p1` along `w1` (unit ways, its speed there free) and lies nearest the `points` (each with its
/// parameter along the piece) by least squares. `None` where none does, or where the best runs
/// back against either way.
fn fit_piece((p0, w0): (Vec3, Vec3), (p1, w1): (Vec3, Vec3), points: &[(f64, Vec3)]) -> Option<[Vec3; CHAIN_DEGREE + 1]> {
    const D: usize = CHAIN_DEGREE;
    // The unknowns: the speeds at both ends, then the inner control points 2 ..= D - 2, each
    // measured from `p0` so that the sums stay small beside the piece's own size.
    const N: usize = 2 + 3 * (D - 3);
    let axis = |v: Vec3, c: usize| [v.x, v.y, v.z].get(c).copied().unwrap_or(0.0);
    let binomial = |k: usize| (0..k).fold(1.0, |b, i| b * (D - i) as f64 / (i + 1) as f64);
    let (mut m, mut rhs) = ([[0.0f64; N]; N], [0.0f64; N]);
    let end = p1 - p0;
    for &(u, q) in points {
        let b: Vec<f64> = (0..=D).map(|k| binomial(k) * u.det_powi(k as i32) * (1.0 - u).det_powi((D - k) as i32)).collect();
        let (b1, b6, b7) = (b.get(1).copied()?, b.get(D - 1).copied()?, b.get(D).copied()?);
        let target = (q - p0) - end * (b6 + b7);
        for c in 0..3 {
            let mut row = [0.0f64; N];
            row[0] = b1 * axis(w0, c);
            row[1] = -b6 * axis(w1, c);
            for i in 2..=D - 2 {
                row[2 + 3 * (i - 2) + c] = b.get(i).copied()?;
            }
            let r = axis(target, c);
            for (x, rx) in row.iter().enumerate() {
                rhs[x] += rx * r;
                for (y, ry) in row.iter().enumerate() {
                    m[x][y] += rx * ry;
                }
            }
        }
    }
    let x = solve(m, rhs)?;
    let (a, b) = (x[0], x[1]);
    if !(a > 0.0 && b > 0.0) {
        return None;
    }
    let mut c = [p0; D + 1];
    c[1] = p0 + w0 * a;
    for (i, ci) in c.iter_mut().enumerate().take(D - 1).skip(2) {
        let k = 2 + 3 * (i - 2);
        *ci = p0 + Vec3::new(x[k], x[k + 1], x[k + 2]);
    }
    c[D - 1] = p1 - w1 * b;
    c[D] = p1;
    Some(c)
}

/// The solution of `m x = rhs` (Gaussian elimination with partial pivoting); `None` where `m` is
/// singular.
fn solve<const N: usize>(mut m: [[f64; N]; N], mut rhs: [f64; N]) -> Option<[f64; N]> {
    for col in 0..N {
        let pivot = (col..N).max_by(|&i, &j| m[i][col].abs().total_cmp(&m[j][col].abs()))?;
        if !(m[pivot][col].abs() > 1e-300) {
            return None;
        }
        m.swap(col, pivot);
        rhs.swap(col, pivot);
        for row in col + 1..N {
            let f = m[row][col] / m[col][col];
            let (above, below) = m.split_at_mut(row);
            for (a, p) in below[0][col..].iter_mut().zip(&above[col][col..]) {
                *a -= f * p;
            }
            rhs[row] -= f * rhs[col];
        }
    }
    let mut x = [0.0f64; N];
    for row in (0..N).rev() {
        let tail: f64 = (row + 1..N).map(|k| m[row][k] * x[k]).sum();
        x[row] = (rhs[row] - tail) / m[row][row];
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

/// The surface of the wall between an edge's folds on the surface (`bottom`) and a thickness in
/// (`top`), both running the same way.
fn wall(bottom: &EdgeSpec, top: &EdgeSpec) -> Result<SurfSpec> {
    match (bottom, top) {
        (EdgeSpec::Line { .. }, EdgeSpec::Line { .. }) => Ok(SurfSpec::Plane),
        (&EdgeSpec::Arc { a, b, mid }, &EdgeSpec::Arc { a: ta, b: tb, mid: tm }) => {
            let (c, n) = circle(a, mid, b).ok_or_else(|| DocError::Invalid("an arc of the folded sheet has no circle".into()))?;
            // In one plane: a bend's or a roll's end.
            if [ta, tb, tm].iter().all(|p| (*p - c).dot(n).abs() <= IN_PLANE) {
                return Ok(SurfSpec::Plane);
            }
            // Moved square off its panel: a round edge of a planar panel.
            let d = ta - a;
            if (tb - b - d).len() <= ON_CURVE && (tm - mid - d).len() <= ON_CURVE {
                return Ok(SurfSpec::Extruded { a, b, mid, dir: d });
            }
            // Round the same axis: a circle round a cone, its wall a cone of its own.
            let (e1, e2) = ((a - c).normalized().unwrap_or(Vec3::X), n.cross((a - c).normalized().unwrap_or(Vec3::X)));
            let angle = (b - c).dot(e2).det_atan2((b - c).dot(e1)).rem_euclid(std::f64::consts::TAU);
            Ok(SurfSpec::Revolved { a, b: ta, axis_origin: c, axis: n, angle })
        }
        (EdgeSpec::Chain { .. }, EdgeSpec::Chain { .. }) => Ok(SurfSpec::Ruled { a: bottom.clone(), b: top.clone() }),
        _ => Err(DocError::Invalid("not supported yet: an edge that folds to a line on one side of the sheet and a curve on the other".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_feature_sheet_metal::{Anchor, Bend, Datum, Joint, JointKind, Panel, Relief, Rigid3, Sheet, Tail, ZoneEnds, develop, fold};
    use std::cell::RefCell;
    use std::time::Instant;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Region2 {
        let pts = [Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)];
        Region2 { outer: Loop2::polygon(&pts).ccw(), holes: Vec::new() }
    }

    /// A 100 × 60 base and a 20 mm flange, joined along x by a 90° bend (2 mm sheet, inside radius
    /// 2, K 0.5) toward the material.
    fn bracket() -> Sheet {
        let bend = Bend {
            angle: std::f64::consts::FRAC_PI_2,
            radius: 2.0,
            toward_material: true,
            datum: Datum::Sharp,
            length: 100.0,
            ends: ZoneEnds { near: (0.0, 100.0), far: (0.0, 100.0) },
            tails: (Tail::Keep, Tail::Trim),
            relief: (Relief::None, Relief::None),
            k_factor: None,
            keeps_overhang: [[false; 2]; 2],
        };
        Sheet {
            thickness: 2.0,
            k_factor: 0.5,
            panels: vec![
                Panel { name: "base".into(), region: rect(0.0, 0.0, 100.0, 60.0), ..Panel::default() },
                Panel { name: "flange".into(), region: rect(0.0, -20.0, 100.0, 0.0), ..Panel::default() },
            ],
            joints: vec![Joint {
                a: Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X },
                b: Anchor { panel: 1, origin: Vec2::ZERO, dir: Vec2::X },
                kind: JointKind::Bend(bend),
            }],
            corners: Vec::new(),
            cuts: Vec::new(),
        }
    }

    /// A flat line slanted across the whole zone of the bracket's bend folds to a helix on either
    /// face of the sheet: round the bend's axis at 4 mm on its surface and 2 mm a thickness in.
    /// Two pieces of degree 7 follow each within the tolerance (cubic ones took 32), and they join
    /// without a turn.
    #[test]
    fn a_slanted_edge_across_a_bend_folds_to_two_pieces_of_its_helix() {
        let sheet = bracket();
        let dev = develop(&sheet, &[(0, solidcraft_feature_sheet_metal::Rigid2::IDENTITY)]).expect("the bracket develops");
        let folded = fold(&sheet, &dev, &[Rigid3::IDENTITY]).expect("the bracket folds");
        let [zone] = dev.zones.as_slice() else { panic!("one zone: {:?}", dev.zones) };
        let line = Seg2::Line { a: zone.near[0] + (zone.near[1] - zone.near[0]) * 0.2, b: zone.far[0] + (zone.far[1] - zone.far[0]) * 0.35 };
        let f = Folded { dev: &dev, fold: Some(&folded), flat: None, t: 2.0 };
        let (o, w) = f.bent(0).expect("the zone is bent").axis();
        let edges = f.edges(Piece::Zone(0), &[line]).expect("the line folds");
        for (edge, (depth, radius)) in edges.iter().zip([(0.0, 4.0), (2.0, 2.0)]) {
            let EdgeSpec::Chain { degree: 7, ctrl } = edge else { panic!("a slanted edge folds to a chain of degree 7: {edge:?}") };
            let n = (ctrl.len() - 1) / 7;
            assert!(n <= 2, "depth {depth}: {n} pieces");
            for k in 0..n {
                for i in 0..=40 {
                    let x = i as f64 / 40.0;
                    let p = bezier(&ctrl[7 * k..=7 * k + 7], x);
                    let exact = f.at(Piece::Zone(0), line.point_at((k as f64 + x) / n as f64), depth).expect("on the bend");
                    assert!(p.dist(exact) < CHAIN_TOL, "depth {depth}, piece {k}, {x}: {}", p.dist(exact));
                    let off_axis = (p - o) - w * (p - o).dot(w);
                    assert!((off_axis.len() - radius).abs() < CHAIN_TOL, "depth {depth}: radius {}", off_axis.len());
                }
            }
            for k in 1..n {
                let (before, after) = ((ctrl[7 * k] - ctrl[7 * k - 1]).normalized(), (ctrl[7 * k + 1] - ctrl[7 * k]).normalized());
                let turn = before.zip(after).map_or(0.0, |(b, a)| b.dot(a));
                assert!(turn > 1.0 - 1e-12, "depth {depth}: the pieces turn at joint {k}: {turn}");
            }
        }
    }

    /// Each segment of a run starts a piece of its chain, so a run of more segments than a chain
    /// may have pieces is refused before any chain is built. The slanted line across the bracket's
    /// zone, cut into 500 equal lines, folds to the same helix, which no line or arc follows. Its
    /// chains would start at 500 pieces of degree 7, 7 x 500 + 1 = 3,501 control points at each
    /// depth, past the kernel's 3,073 (438 pieces, 7 x 438 + 1 = 3,067 points): none is built.
    #[test]
    fn a_run_of_more_segments_than_a_chain_has_pieces_is_refused() {
        let sheet = bracket();
        let dev = develop(&sheet, &[(0, solidcraft_feature_sheet_metal::Rigid2::IDENTITY)]).expect("the bracket develops");
        let folded = fold(&sheet, &dev, &[Rigid3::IDENTITY]).expect("the bracket folds");
        let [zone] = dev.zones.as_slice() else { panic!("one zone: {:?}", dev.zones) };
        let (a, b) = (zone.near[0] + (zone.near[1] - zone.near[0]) * 0.2, zone.far[0] + (zone.far[1] - zone.far[0]) * 0.35);
        let run: Vec<Seg2> = (0..500).map(|k| Seg2::Line { a: a.lerp(b, k as f64 / 500.0), b: a.lerp(b, (k + 1) as f64 / 500.0) }).collect();
        let f = Folded { dev: &dev, fold: Some(&folded), flat: None, t: 2.0 };
        let e = f.edges(Piece::Zone(0), &run).err().map(|e| e.to_string()).unwrap_or_default();
        assert_eq!(e, "an edge of the folded sheet bends too much to follow");
    }

    /// Such a run is folded segment by segment instead, each to an edge of its own, end to end.
    #[test]
    fn a_run_too_long_for_one_chain_folds_segment_by_segment() {
        let sheet = bracket();
        let dev = develop(&sheet, &[(0, solidcraft_feature_sheet_metal::Rigid2::IDENTITY)]).expect("the bracket develops");
        let folded = fold(&sheet, &dev, &[Rigid3::IDENTITY]).expect("the bracket folds");
        let [zone] = dev.zones.as_slice() else { panic!("one zone: {:?}", dev.zones) };
        let (a, b) = (zone.near[0] + (zone.near[1] - zone.near[0]) * 0.2, zone.far[0] + (zone.far[1] - zone.far[0]) * 0.35);
        let run: Vec<Seg2> = (0..500).map(|k| Seg2::Line { a: a.lerp(b, k as f64 / 500.0), b: a.lerp(b, (k + 1) as f64 / 500.0) }).collect();
        let f = Folded { dev: &dev, fold: Some(&folded), flat: None, t: 2.0 };
        let mut out = Vec::new();
        f.follow(Piece::Zone(0), &run, &vec![None; run.len()], &mut FlatWork::new(), &mut out).expect("each segment folds");
        assert_eq!(out.len(), 500);
        for (k, w) in out.iter().enumerate() {
            assert_eq!(w.run, run[k..=k]);
        }
    }

    // Finding a cell edge's twin (#28138): [`Twins::shared`] goes through the lines that start in
    // the nine squares round the edge's end, where `solid_of` went through every edge of every
    // other cell. The old closure is kept here as the reference: both give the same answers, ask
    // `at` for the same points in the same order and fail alike, on random flats, on edges at the
    // tolerance, across the squares' sides, past their reach and not finite, and on a folded
    // bracket.

    thread_local! {
        /// How many pairs of edges [`shared_before`] has tested on this thread.
        static PAIRS_BEFORE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// The `shared` closure of `solid_of` before #28138, as it was, with `f.at(piece, p, 0.0)` as
    /// `at`, counting the pairs of edges it tests.
    fn shared_before(cells: &[Cell], at: impl Fn(Piece, Vec2) -> Result<Vec3>, ci: usize, me: &Cell, e: &Seg2) -> Result<bool> {
        let near = |p: Vec2, q: Vec2| p.dist(q) < 1e-6;
        let here = at(me.piece, e.point_at(0.5))?;
        for (cj, c) in cells.iter().enumerate() {
            if cj == ci {
                continue;
            }
            for g in c.loops().flatten() {
                PAIRS_BEFORE.set(PAIRS_BEFORE.get() + 1);
                let twin = near(g.start(), e.end()) && near(g.end(), e.start()) && matches!((g, e), (Seg2::Line { .. }, Seg2::Line { .. }));
                if twin && at(c.piece, g.point_at(0.5))?.dist(here) < 1e-6 {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// For every edge of every cell, in order: the answer (an error by its message) and the points
    /// `at` was asked for, by their bits.
    type Answers = Vec<(std::result::Result<bool, String>, Vec<(Piece, [u64; 2])>)>;

    /// The answers of the reference (`after` false) or of [`Twins::shared`] (`after` true).
    fn answers(cells: &[Cell], at: &dyn Fn(Piece, Vec2) -> Result<Vec3>, after: bool) -> Answers {
        let twins = Twins::new(cells);
        let mut out = Vec::new();
        for (ci, me) in cells.iter().enumerate() {
            for e in me.loops().flatten() {
                let asked = RefCell::new(Vec::new());
                let logged = |piece: Piece, p: Vec2| {
                    asked.borrow_mut().push((piece, [p.x.to_bits(), p.y.to_bits()]));
                    at(piece, p)
                };
                let got = if after { twins.shared(logged, ci, me, e) } else { shared_before(cells, logged, ci, me, e) };
                out.push((got.map_err(|e| e.to_string()), asked.into_inner()));
            }
        }
        out
    }

    /// Both ways' answers, checked equal; the first edge's answer.
    fn first(cells: &[Cell]) -> std::result::Result<bool, String> {
        let (before, after) = (answers(cells, &place, false), answers(cells, &place, true));
        assert_eq!(before, after);
        after.first().map(|(got, _)| got.clone()).expect("an edge")
    }

    /// Where the test flats' pieces land: a panel and zone 0 where the flat has them, a tab 1 mm
    /// along x per its panel, zone 1 exactly [`TWIN_TOL`] above the flat (its twins with a panel land
    /// just too far apart), and the other zones nowhere.
    fn place(piece: Piece, p: Vec2) -> Result<Vec3> {
        match piece {
            Piece::Panel(_) | Piece::Zone(0) => Ok(Vec3::new(p.x, p.y, 0.0)),
            Piece::Zone(1) => Ok(Vec3::new(p.x, p.y, 1e-6)),
            Piece::Tab(_, i) => Ok(Vec3::new(p.x + i as f64, p.y, 0.0)),
            Piece::Zone(_) => Err(DocError::Invalid("a piece of the flat pattern has no place on the folded sheet".into())),
        }
    }

    fn cell(piece: Piece, outer: Vec<Seg2>, holes: Vec<Vec<Seg2>>, open: Vec<Vec<Seg2>>) -> Cell {
        Cell { piece, outer, holes, open, origins: RegionOrigins { outer: Vec::new(), holes: Vec::new() }, perforations: Vec::new() }
    }

    fn line(a: [f64; 2], b: [f64; 2]) -> Seg2 {
        Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) }
    }

    /// Cells of one line each: the first `e`, on panel 0, then each of `others` on its piece.
    fn flat(e: Seg2, others: &[(Piece, Seg2)]) -> Vec<Cell> {
        std::iter::once(cell(Piece::Panel(0), vec![e], Vec::new(), Vec::new()))
            .chain(others.iter().map(|&(piece, g)| cell(piece, vec![g], Vec::new(), Vec::new())))
            .collect()
    }

    /// An `n` × `n` grid of 1 mm square panels, each its own cell, its outline counter-clockwise from
    /// its lower left corner: each inner side is two twins.
    fn squares(n: usize) -> Vec<Cell> {
        (0..n * n)
            .map(|k| {
                let (x, y) = ((k % n) as f64, (k / n) as f64);
                let pts = [[x, y], [x + 1.0, y], [x + 1.0, y + 1.0], [x, y + 1.0]];
                let outer = (0..4).map(|i| line(pts[i], pts[(i + 1) % 4])).collect();
                cell(Piece::Panel(k), outer, Vec::new(), Vec::new())
            })
            .collect()
    }

    /// SplitMix64: random flats from a fixed seed, with no dependency.
    struct Rng(u64);

    impl Rng {
        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next_u64() % n.max(1) as u64) as usize
        }

        fn pick(&mut self, from: &[f64]) -> f64 {
            from[self.below(from.len())]
        }
    }

    /// A point of a 4 × 4 lattice 0.5 mm apart (its points on the squares' sides), moved by up to
    /// about the tolerance, either way; `wild`, one coordinate in six far off or not finite.
    fn point(rng: &mut Rng, wild: bool) -> Vec2 {
        fn coord(rng: &mut Rng, wild: bool) -> f64 {
            const MOVES: [f64; 9] = [0.0, 0.0, 0.0, 1e-6, -1e-6, 9.99e-7, -5e-7, -1e-7, 1.0 / 1024.0];
            const WILD: [f64; 8] = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, 1e12, -1e12, 2e12];
            if wild && rng.below(6) == 0 { rng.pick(&WILD) } else { rng.below(4) as f64 * 0.5 + rng.pick(&MOVES) }
        }
        let x = coord(rng, wild);
        Vec2::new(x, coord(rng, wild))
    }

    /// A line (mostly), an arc or a cubic, its start or its end `wild` (see [`point`]).
    fn seg(rng: &mut Rng, wild_start: bool, wild_end: bool) -> Seg2 {
        match rng.below(10) {
            0 | 1 => Seg2::Arc { center: point(rng, false), radius: 0.5, start: rng.pick(&[0.0, 1.0, 3.0]), sweep: rng.pick(&[1.5, -1.5]) },
            2 => Seg2::Cubic { p0: point(rng, wild_start), p1: point(rng, false), p2: point(rng, false), p3: point(rng, wild_end) },
            _ => Seg2::Line { a: point(rng, wild_start), b: point(rng, wild_end) },
        }
    }

    /// Up to eight cells of random pieces and loops, some of their lines other cells' lines the other
    /// way, their start moved by up to about the tolerance. One flat in four has far or not finite
    /// starts (the lines are gone through one by one), one in four far or not finite ends only.
    fn random_flat(seed: u64) -> Vec<Cell> {
        const JITTER: [f64; 6] = [0.0, 0.0, 5e-7, 7e-7, -7.1e-7, 1e-6];
        let mut rng = Rng(seed);
        let (wild_start, wild_end) = (seed.is_multiple_of(4), seed % 4 == 1);
        let mut cells: Vec<Cell> = Vec::new();
        for _ in 0..1 + rng.below(8) {
            let piece = match rng.below(4) {
                0 | 1 => Piece::Panel(rng.below(2)),
                2 => Piece::Zone(rng.below(3)),
                _ => Piece::Tab(0, rng.below(2)),
            };
            let mut loops: Vec<Vec<Seg2>> = Vec::new();
            for _ in 0..1 + rng.below(4) {
                let mut l = Vec::new();
                for _ in 0..1 + rng.below(4) {
                    l.push(seg(&mut rng, wild_start, wild_end));
                }
                loops.push(l);
            }
            let earlier: Vec<Seg2> = cells.iter().flat_map(|c| c.loops().flatten().copied()).filter(|g| matches!(g, Seg2::Line { .. })).collect();
            for _ in 0..rng.below(4) {
                if let Some(&Seg2::Line { a, b }) = earlier.get(rng.below(earlier.len())) {
                    let d = rng.pick(&JITTER);
                    let k = rng.below(loops.len());
                    loops[k].push(Seg2::Line { a: b + Vec2::new(d, -d), b: a });
                }
            }
            let outer = loops.remove(0);
            let open = if rng.below(2) == 0 { loops.pop().into_iter().collect() } else { Vec::new() };
            cells.push(cell(piece, outer, loops, open));
        }
        cells
    }

    #[test]
    fn random_flats_find_the_same_twins_with_the_same_calls() {
        let (mut twins, mut refused, mut scanned, mut filed) = (0, 0, 0, 0);
        for seed in 0..400u64 {
            let cells = random_flat(seed);
            let (before, after) = (answers(&cells, &place, false), answers(&cells, &place, true));
            assert_eq!(before, after, "seed {seed}");
            twins += after.iter().filter(|(got, _)| *got == Ok(true)).count();
            refused += after.iter().filter(|(got, _)| got.is_err()).count();
            if Twins::new(&cells).starts.is_some() {
                filed += 1;
            } else {
                scanned += 1;
            }
        }
        // The flats reach every way through: twins found and refused, squares and the plain scan.
        assert!(twins > 50 && refused > 50 && scanned > 10 && filed >= 200, "{twins} twins, {refused} refused, {scanned} scanned, {filed} filed");
    }

    #[test]
    fn ends_at_the_tolerance_are_twins_only_under_it() {
        let e = line([0.0, 0.0], [1.0, 0.0]);
        assert_eq!(first(&flat(e, &[(Piece::Panel(1), line([1.0, 1e-6], [0.0, 0.0]))])), Ok(false));
        assert_eq!(first(&flat(e, &[(Piece::Panel(1), line([1.0, 0.0], [0.0, -1e-6]))])), Ok(false));
        assert_eq!(first(&flat(e, &[(Piece::Panel(1), line([1.0, 9.99e-7], [0.0, 0.0]))])), Ok(true));
        assert_eq!(first(&flat(e, &[(Piece::Panel(1), line([1.0, 0.0], [0.0, 0.0]))])), Ok(true));
        // Landing exactly the tolerance apart (zone 1), or 1 mm (a tab), is not landing together.
        assert_eq!(first(&flat(e, &[(Piece::Zone(1), line([1.0, 0.0], [0.0, 0.0]))])), Ok(false));
        assert_eq!(first(&flat(e, &[(Piece::Tab(0, 1), line([1.0, 0.0], [0.0, 0.0]))])), Ok(false));
        // A twin of its own cell does not count, nor a curve with the same ends.
        let own = [cell(Piece::Panel(0), vec![e, line([1.0, 0.0], [0.0, 0.0])], Vec::new(), Vec::new())];
        assert_eq!(first(&own), Ok(false));
        let cubic = Seg2::Cubic { p0: Vec2::new(1.0, 0.0), p1: Vec2::new(0.6, 0.0), p2: Vec2::new(0.3, 0.0), p3: Vec2::ZERO };
        assert_eq!(first(&flat(e, &[(Piece::Panel(1), cubic)])), Ok(false));
        // Lines of no length at one point are twins.
        assert_eq!(first(&flat(line([1.0, 1.0], [1.0, 1.0]), &[(Piece::Panel(1), line([1.0, 1.0], [1.0, 1.0]))])), Ok(true));
    }

    #[test]
    fn twins_across_the_side_or_the_corner_of_a_square_are_found() {
        let side = 3.0 / 1024.0;
        let e = line([0.0, 0.0], [side, 0.0]);
        for start in [[side - 5e-7, 0.0], [side, -5e-7], [side - 5e-7, -5e-7], [side + 7e-7, 7e-7]] {
            assert!(twin_square(Vec2::new(start[0], start[1])).is_some());
            assert_eq!(first(&flat(e, &[(Piece::Panel(1), line(start, [0.0, 0.0]))])), Ok(true), "{start:?}");
        }
        assert_eq!(twin_square(Vec2::new(side - 5e-7, -5e-7)), Some((2, -1)));
        assert_eq!(twin_square(Vec2::new(side, 0.0)), Some((3, 0)));
    }

    #[test]
    fn the_first_twin_in_the_cells_order_answers_even_from_another_square() {
        let side = 3.0 / 1024.0;
        let e = line([0.0, 0.0], [side, 0.0]);
        // The square of the second cell's twin comes first, but its cell does not.
        let (later, sooner) = (line([side + 5e-7, 0.0], [0.0, 0.0]), line([side - 5e-7, 0.0], [0.0, 0.0]));
        let refused = "a piece of the flat pattern has no place on the folded sheet".to_string();
        assert_eq!(first(&flat(e, &[(Piece::Zone(2), later), (Piece::Panel(1), sooner)])), Err(refused.clone()));
        assert_eq!(first(&flat(e, &[(Piece::Panel(1), later), (Piece::Zone(2), sooner)])), Ok(true));
        assert_eq!(first(&flat(e, &[(Piece::Tab(0, 1), later), (Piece::Panel(1), sooner)])), Ok(true));
        // Where the edge itself has no place it is refused first, line or not.
        let nowhere = [cell(Piece::Zone(2), vec![e], Vec::new(), Vec::new()), cell(Piece::Panel(1), vec![later], Vec::new(), Vec::new())];
        assert_eq!(first(&nowhere), Err(refused.clone()));
        let arc = Seg2::Arc { center: Vec2::ZERO, radius: 1.0, start: 0.0, sweep: 1.0 };
        let nowhere = [cell(Piece::Zone(2), vec![arc], Vec::new(), Vec::new())];
        assert_eq!(first(&nowhere), Err(refused));
    }

    #[test]
    fn far_and_not_finite_ends_are_gone_through_one_by_one() {
        let e = line([0.0, 0.0], [1.0, 0.0]);
        for wild in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, 2e12] {
            // A start out of reach: no squares at all.
            let cells = flat(e, &[(Piece::Panel(1), line([wild, 0.0], [5.0, 5.0])), (Piece::Panel(2), line([1.0, 0.0], [0.0, 0.0]))]);
            assert!(Twins::new(&cells).starts.is_none(), "{wild}");
            assert_eq!(first(&cells), Ok(true), "{wild}");
            // Only an end out of reach: the squares, and that end's edge gone through one by one.
            let ends_only = flat(line([0.0, 0.0], [wild, 1.0]), &[(Piece::Panel(1), line([3.0, 3.0], [wild, 0.0]))]);
            assert!(Twins::new(&ends_only).starts.is_some(), "{wild}");
            assert_eq!(first(&ends_only), Ok(false), "{wild}");
            // A twin out of reach is found where its ends are equal and finite.
            let cells = flat(line([0.0, 0.0], [wild, 1.0]), &[(Piece::Panel(1), line([wild, 1.0], [0.0, 0.0]))]);
            assert!(Twins::new(&cells).starts.is_none(), "{wild}");
            assert_eq!(first(&cells), Ok(wild.is_finite()), "{wild}");
        }
        // The reach itself is still filed.
        assert_eq!(twin_square(Vec2::new(1e12, -1e12)), Some((1_024_000_000_000_000, -1_024_000_000_000_000)));
        assert_eq!(twin_square(Vec2::new(2e12, 0.0)), None);
        assert!(Twins::new(&[]).lines.is_empty());
    }

    #[test]
    fn a_grid_of_panels_tests_a_few_pairs_per_edge_instead_of_every_edge() {
        let cells = squares(12);
        PAIRS_BEFORE.set(0);
        TWIN_PAIRS.set(0);
        let (before, after) = (answers(&cells, &place, false), answers(&cells, &place, true));
        assert_eq!(before, after);
        // Each of the 2 x 12 x 11 inner sides is two twins.
        assert_eq!(after.iter().filter(|(got, _)| *got == Ok(true)).count(), 528);
        assert_eq!((PAIRS_BEFORE.get(), TWIN_PAIRS.get()), (178_728, 1_056));
    }

    #[test]
    fn the_folded_brackets_cells_share_the_same_edges() {
        let sheet = bracket();
        let dev = develop(&sheet, &[(0, solidcraft_feature_sheet_metal::Rigid2::IDENTITY)]).expect("the bracket develops");
        let folded = fold(&sheet, &dev, &[Rigid3::IDENTITY]).expect("the bracket folds");
        let pieces = crate::sheet_surface::pieces(&dev, &[], &[], &mut FlatWork::new()).expect("the bracket's flat has pieces");
        for f in
            [Folded { dev: &dev, fold: Some(&folded), flat: None, t: 2.0 }, Folded { dev: &dev, fold: None, flat: Some(Rigid3::IDENTITY), t: 2.0 }]
        {
            let cells = cells(&f, pieces.geometry.clone(), &pieces.origins, &mut FlatWork::new()).expect("the bracket's cells");
            let at = |piece: Piece, p: Vec2| f.at(piece, p, 0.0);
            let (before, after) = (answers(&cells, &at, false), answers(&cells, &at, true));
            assert_eq!(before, after);
            // The zone's sides along the base and the flange, each from both sides.
            let shared = after.iter().filter(|(got, _)| *got == Ok(true)).count();
            assert!(shared >= 4, "{shared} shared edges");
        }
    }

    #[test]
    #[ignore = "bench: prints the pairs of edges tested before and after #28138"]
    fn bench_twins_pairs_tested() {
        println!("| Scenario | Before | After | Speedup |");
        println!("|---|---|---|---|");
        for n in [10, 20, 40] {
            let cells = squares(n);
            PAIRS_BEFORE.set(0);
            TWIN_PAIRS.set(0);
            let start = Instant::now();
            let before = answers(&cells, &place, false);
            let slow = start.elapsed();
            let start = Instant::now();
            let after = answers(&cells, &place, true);
            let quick = start.elapsed();
            assert_eq!(before, after);
            let (b, a) = (PAIRS_BEFORE.get(), TWIN_PAIRS.get());
            println!("| {n} x {n} panels, pairs of edges tested | {b} | {a} | {:.1}x |", b as f64 / a.max(1) as f64);
            println!("| {n} x {n} panels, time (indicative) | {slow:?} | {quick:?} | {:.1}x |", slow.as_secs_f64() / quick.as_secs_f64().max(1e-9));
        }
    }
}
