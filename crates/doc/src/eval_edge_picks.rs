//! The edges a surface feature picks, found again after a change before it, and whether each is
//! certainly the edge that was picked (#37158).
//!
//! A pick keeps the name of its edge ([`Feature::edge_names`]). The free edges of one sheet face
//! share a name and differ only by a number, counted along the axis their middles spread widest
//! on, so a change of the sheet's proportions or of its outline can give an edge another's number.
//! The number alone can't tell. An edge of a sheet built from a sketch is named by its place around
//! the sheet's rim instead (#40131), which no change of proportions moves. Either way a pick also keeps where it was ([`Feature::edge_refs`]): the
//! way its edge ran and its body's box. Name and place agreeing is an edge found again; where they
//! disagree the edge the name gives is used, as it always was, and the feature says it may be
//! another edge.
//!
//! A wall Thicken makes on a free edge is named after it, number and all (`F6:blend(F2:face:0~2)`), so a
//! round or chamfer on such a wall can move to another side with it ([`moved_walls`], #46034).

use std::cell::OnceCell;

use solidcraft_geom::Aabb3;

use super::surface::seam_point;
use super::*;
use crate::name_lookup::{EdgeHit, clear_of_ends, locate_edge, lookup_stopped, off_corners, pick_reach, without_wall_numbers};
use crate::naming::{edge_name_index, edge_names_at, legacy_rim_edge};
use crate::piece_names::{strip_edge_number, strip_edge_place};
use crate::{BodyName, Position};

/// How many picks a warning names; the rest are counted.
const NAMED_PICKS: usize = 4;

/// What a feature keeps of some of its edge picks, one slot a pick: empty for a design saved
/// before it was kept.
#[derive(Clone, Copy)]
pub(super) struct Held<'a> {
    names: &'a [String],
    refs: &'a [EdgeRef],
    /// Whether the feature takes edges between two faces, not only a sheet's free edges.
    between_faces: bool,
}

impl<'a> Held<'a> {
    /// What `f` keeps of the `count` picks from its pick `first` on.
    pub(super) fn of(f: &'a Feature, first: usize, count: usize) -> Self {
        Held { names: slots(&f.edge_names, first, count), refs: slots(f.edge_places(), first, count), between_faces: true }
    }

    /// The same for a feature that takes only a sheet's free edges: a pick where one of them meets an
    /// edge between two faces stands for the free one.
    pub(super) fn of_free_edges(self) -> Self {
        Held { between_faces: false, ..self }
    }
}

fn slots<T>(list: &[T], first: usize, count: usize) -> &[T] {
    let from = list.get(first..).unwrap_or_default();
    from.get(..count.min(from.len())).unwrap_or_default()
}

impl Feature {
    /// The places kept of the picks `edge_names` names. Places that aren't one a name were kept for
    /// other picks: releases that keep none for this kind change only the names.
    fn edge_places(&self) -> &[EdgeRef] {
        if self.edge_refs.len() == self.edge_names.len() { &self.edge_refs } else { &[] }
    }

    /// Where the edge of pick `i` was when it was named ([`EdgeRef::NONE`] if that isn't kept), and
    /// its name. `None` for a pick with no name.
    pub fn edge_pick(&self, i: usize) -> Option<(EdgeRef, String)> {
        let name = self.edge_names.get(i).filter(|n| !n.is_empty())?;
        Some((self.edge_places().get(i).cloned().unwrap_or(EdgeRef::NONE), name.clone()))
    }
}

/// `picks` as a feature saves them ([`Feature::edge_refs`], [`Feature::edge_names`]): nothing where no
/// pick has a name, and no places where none is kept, as in a design saved before they were.
pub fn picks_to_keep(picks: Vec<(EdgeRef, String)>) -> (Vec<EdgeRef>, Vec<String>) {
    let (refs, names): (Vec<EdgeRef>, Vec<String>) = picks.into_iter().unzip();
    if names.iter().all(String::is_empty) {
        return Default::default();
    }
    (if refs.iter().any(EdgeRef::is_kept) { refs } else { Vec::new() }, names)
}

/// The picks a feature can't be sure of, to be said in its result.
#[derive(Default)]
pub(super) struct Doubts {
    /// Where the edge was picked, and a point on the edge its name gives now when the pick is not
    /// on that one.
    another: Vec<(Vec3, Option<Vec3>)>,
    /// Where the edge was picked, when its name gives no edge now.
    lost: Vec<Vec3>,
}

impl Doubts {
    /// `hit` may not be the edge picked at `p`. An edge picked twice is said once.
    fn may_be_another(&mut self, p: Vec3, hit: &EdgeHit) {
        if !self.another.iter().any(|(was, _)| *was == p) {
            self.another.push((p, (!hit.on_point).then_some(hit.point)));
        }
    }

    /// The name of the edge picked at `p` gives none.
    fn is_lost(&mut self, p: Vec3) {
        if !self.lost.contains(&p) {
            self.lost.push(p);
        }
    }

    /// Refuses an extension of `sheet` that has a pick whose edge its name no longer finds and that
    /// lies beside every edge the sheet has now, by more than the reach the extension itself looks for
    /// its edges in, a twentieth of the sheet's size: the outline changed and that side is gone.
    ///
    /// # Errors
    /// Naming every such pick.
    pub(super) fn refuse_gone(&self, sheet: &ModelBody) -> Result<()> {
        // (a hair more, so that no pick the extension still takes is refused by a rounding)
        let reach = (sheet.body.size() * 0.05 + 1e-6) * (1.0 + 1e-6);
        let beside = |p: &&Vec3| kernel::comb_edge_near(&sheet.body, **p).ok().flatten().is_some_and(|(d, _)| d > reach);
        let gone: Vec<String> = self.lost.iter().filter(beside).map(|p| seam_point(*p)).collect();
        let said = match gone.len() {
            0 => return Ok(()),
            1 => "the edge picked at {} no longer exists, because the sheet's outline changed; pick the edge again in Surface Extend",
            _ => "the edges picked at {} no longer exist, because the sheet's outline changed; pick the edges again in Surface Extend",
        };
        Err(DocError::Invalid(said.replace("{}", &listed(gone))))
    }

    /// Adds what there is to say to the feature's `warning`.
    pub(super) fn say(self, warning: &mut Option<String>) {
        if !self.another.is_empty() {
            let each = self.another.iter().map(|(was, now)| match now {
                Some(now) => format!("{} (now the edge through {})", seam_point(*was), seam_point(*now)),
                None => seam_point(*was),
            });
            append_warning(warning, format!("may be on a different edge than was picked: {}; check it, or pick it again", listed(each.collect())));
        }
        if !self.lost.is_empty() {
            let each = self.lost.iter().map(|was| seam_point(*was)).collect();
            append_warning(
                warning,
                format!(
                    "the edge picked is no longer found by its name, so the edge at the point is used: {}; check it, or pick it again",
                    listed(each)
                ),
            );
        }
    }
}

/// The first few of `items`, and how many more there are.
fn listed(mut items: Vec<String>) -> String {
    let more = items.len().saturating_sub(NAMED_PICKS);
    items.truncate(NAMED_PICKS);
    let said = items.join(", ");
    if more > 0 { format!("{said} and {more} more") } else { said }
}

/// What the place of an edge says of whether it is the one picked.
enum ByPlace {
    Picked,
    Another,
    /// It runs as the picked one did, `off` from `carried`, where the change of the body's box
    /// puts the pick.
    Beside {
        carried: Vec3,
        off: f64,
    },
}

/// A body picks are looked for on, its exact box measured once, when a pick first needs it.
struct PickBody<'a> {
    b: &'a ModelBody,
    bounds: OnceCell<Option<Aabb3>>,
}

impl<'a> PickBody<'a> {
    fn all(bodies: &[&'a ModelBody]) -> Vec<Self> {
        bodies.iter().map(|b| PickBody { b, bounds: OnceCell::new() }).collect()
    }

    fn bounds(&self) -> Option<Aabb3> {
        *self.bounds.get_or_init(|| self.b.body.exact_bounds().ok())
    }

    /// The way edge `edge` runs and the body's box, to know the edge by later.
    fn held(&self, edge: usize) -> EdgeRef {
        let dir = self.b.body.edge_line(edge).map_or(Vec3::ZERO, |line| line.direction);
        self.bounds().map_or(EdgeRef::NONE, |now| EdgeRef { dir, min: now.min, max: now.max })
    }

    /// Whether the edge `hit`, found by its name `name`, is by its place too the edge picked at `p`, which
    /// ran and lay as `held` says. An edge known by its faces' exact history alone needs no place,
    /// and a pick that keeps none (a design saved before) has nothing to be judged by. Nor has one
    /// outside the box it keeps: 0.75.0 names an edge picked again and leaves the old place.
    fn is_the_picked(&self, name: &str, hit: &EdgeHit, p: Vec3, held: Option<&EdgeRef>) -> bool {
        if hit.verified {
            return true;
        }
        let Some(held) = held.filter(|r| r.is_kept() && in_ref_box(r, p)) else { return true };
        // The edges that share the name: only they can have taken the picked one's number.
        let all = edge_name_index(self.b);
        let Some(numbered) = all.names.get(hit.edge) else { return true };
        let shared = strip_edge_number(numbered);
        let counted = || all.names.iter().enumerate().filter(move |(_, n)| strip_edge_number(n) == shared).map(|(edge, _)| edge);
        let like = self.like(held, &counted);
        let (carried, off) = match self.by_place(hit, p, held, &counted, &like) {
            ByPlace::Picked => return true,
            ByPlace::Another => return false,
            ByPlace::Beside { carried, off } => (carried, off),
        };
        let nearer = counted().any(|edge| edge != hit.edge && like(edge) && self.distance(edge, carried).is_some_and(|d| d < off));
        // Found by its place around the rim, no number has moved to it. But one side gone and another
        // added keep the count of sides, and then an edge like it may lie nearer.
        if all.rim_name(hit.edge).is_some_and(|rim| rim == name) {
            return !nearer;
        }
        // The number is the picked edge's while no edge like it lies nearer and it counts along the
        // same axis. Edges that all run one way are counted across it, whatever the body's box.
        let same_axis = || self.bounds().is_none_or(|now| widest(held.max - held.min) == widest(now.size()));
        shared.len() != numbered.len() && !nearer && (same_axis() || counted().all(like))
    }

    /// Which of the edges `counted`, those that share a name, run as the one picked did (`held`).
    /// Where none does the face was turned, and the way they run tells nothing: then all do.
    fn like<I: Iterator<Item = usize>>(&self, held: &EdgeRef, counted: &impl Fn() -> I) -> impl Fn(usize) -> bool {
        let runs = move |edge: usize| runs_like(&self.b.body, edge, held);
        let turned = OnceCell::new();
        move |edge: usize| runs(edge) || *turned.get_or_init(|| !counted().any(runs))
    }

    fn distance(&self, edge: usize, p: Vec3) -> Option<f64> {
        kernel::edge_distance(&self.b.body, edge, p).ok().flatten()
    }

    /// What the place alone says of `hit`, one of the edges `counted` that share the name of the edge
    /// picked at `p`. `held` is that edge's place and `like` tells the edges that run as it did.
    fn by_place<I: Iterator<Item = usize>>(
        &self,
        hit: &EdgeHit,
        p: Vec3,
        held: &EdgeRef,
        counted: &impl Fn() -> I,
        like: &impl Fn(usize) -> bool,
    ) -> ByPlace {
        if !like(hit.edge) {
            return ByPlace::Another;
        }
        // Away from its ends, the pick is on this edge and no other.
        if hit.on_point && away_from_ends(self.b, hit.edge, p) {
            return ByPlace::Picked;
        }
        // A body moved or stretched as a whole carries the pick with it, onto its edge. What can't
        // be measured raises no doubt.
        let Some(now) = self.bounds() else { return ByPlace::Picked };
        let carried = carried_in_box(held, &now, p);
        let Some(off) = self.distance(hit.edge, carried) else { return ByPlace::Picked };
        if off <= pick_reach(self.b) {
            return ByPlace::Picked;
        }
        // Else its outline changed. The pick may still lie where it was, on another of them.
        if edge_through(self.b, p).is_some_and(|there| there != hit.edge && counted().any(|edge| edge == there) && like(there)) {
            return ByPlace::Another;
        }
        ByPlace::Beside { carried, off }
    }

    /// Whether the body's box is the one it had when an edge was picked, as `held` says.
    fn in_its_box(&self, held: &EdgeRef) -> bool {
        let reach = pick_reach(self.b);
        held.is_kept() && self.bounds().is_some_and(|now| now.min.dist(held.min) <= reach && now.max.dist(held.max) <= reach)
    }

    /// Whether the body is as it was when an edge was picked at `p`, and an edge there still runs
    /// as `held` says.
    fn unchanged_at(&self, p: Vec3, held: &EdgeRef) -> bool {
        self.in_its_box(held) && edge_through(self.b, p).is_some_and(|edge| runs_as_held(&self.b.body, edge, held))
    }

    /// Whether the edge at `p` has the name `name` but for its number or place around the rim, and runs as the picked one did
    /// (`held`, where that is kept): a piece of that edge, cut in two since, or that edge numbered
    /// otherwise.
    fn has_piece_at(&self, p: Vec3, name: &str, held: Option<&EdgeRef>) -> bool {
        edge_through(self.b, p).is_some_and(|edge| {
            let now = edge_name_index(self.b);
            now.names.get(edge).is_some_and(|now| strip_edge_place(now) == strip_edge_place(name))
                && held.is_none_or(|r| !r.is_kept() || runs_like(&self.b.body, edge, r))
        })
    }
}

/// Whether a pick at `p`, on edge `edge` of `b`, is on no other edge that meets it: clear of its
/// ends, or anywhere on an edge that closes on itself (a hole's rim), whose one vertex, often just
/// where a rim is picked, is no corner.
fn away_from_ends(b: &ModelBody, edge: usize, p: Vec3) -> bool {
    clear_of_ends(b, edge, p) || b.body.topology().edge_vertices(edge).is_some_and(|[start, end]| start == end)
}

/// The edge of `b` that `p` lies on, and no other that meets it there. `None` for a mesh body.
fn edge_through(b: &ModelBody, p: Vec3) -> Option<usize> {
    let (d, edge) = kernel::comb_edge_near(&b.body, p).ok().flatten()?;
    (d <= pick_reach(b) && away_from_ends(b, edge, p)).then_some(edge)
}

/// The axis (0 to 2) a box of size `size` is widest along, the first of equal ones. The edges of one
/// name are numbered along the axis their middles spread widest on ([`crate::naming`]): for a face
/// alone in its body mostly this one, for one face of several maybe another. How the middles
/// spread when the edge was picked isn't kept.
fn widest(size: Vec3) -> usize {
    if size.x >= size.y && size.x >= size.z {
        0
    } else if size.y >= size.z {
        1
    } else {
        2
    }
}

/// Points on the edges picked at `picks`, where the edges are now (#33103). A pick whose edge
/// was named when it was picked is that edge wherever a change before the feature has moved it:
/// the pick itself while it still lies on the edge and off its corners, else the edge's middle
/// ([`off_corners`]). A pick with no name, or whose name finds no edge of `bodies` now, is the point it was, and the edge nearest that, as
/// before names were kept. Every named pick that may not be the edge it was goes into `doubts`,
/// and changes no point.
///
/// # Errors
/// A lookup that was stopped: what it didn't find is no doubt.
pub(super) fn followed(bodies: &[&ModelBody], held: Held, picks: &[Position], doubts: &mut Doubts) -> Result<Vec<Vec3>> {
    let on = PickBody::all(bodies);
    let mut out = Vec::with_capacity(picks.len());
    for (i, p) in picks.iter().map(|p| p.0).enumerate() {
        let Some(name) = held.names.get(i).filter(|n| !n.is_empty()) else {
            out.push(p);
            continue;
        };
        let place = held.refs.get(i);
        let found = on.iter().find_map(|b| locate_edge(b.b, name, p).ok().map(|hit| (b, hit)));
        out.push(match found {
            Some((b, hit)) => {
                if !b.is_the_picked(name, &hit, p, place) {
                    go_on()?;
                    doubts.may_be_another(p, &hit);
                }
                // In a body that has not changed, a pick on a corner was made there. Where two edges
                // meet, its name can be the one's and the edge built on the other: it stays so.
                let made_there = || !clear_of_ends(b.b, hit.edge, p) && place.is_some_and(|r| b.in_its_box(r));
                off_corners(b.b, &hit, p, held.between_faces && !made_there())
            }
            None => {
                let still_there = |b: &PickBody| place.is_some_and(|r| b.unchanged_at(p, r)) || b.has_piece_at(p, name, place);
                if !on.iter().any(still_there) {
                    go_on()?;
                    doubts.is_lost(p);
                }
                p
            }
        });
    }
    Ok(out)
}

/// The picks of an extension of `sheet`, the model before it, where their edges are now
/// (`names`, its [`Feature::edge_names`]), as evaluating it finds them ([`followed`]): what its Edit
/// window shows. The picks as they are when the lookup was stopped.
pub fn extend_picks_now(sheet: &ModelBody, names: &[String], picks: &[Position]) -> Vec<Position> {
    // The places only tell what to warn of, which the feature's result says.
    let found = followed(&[sheet], Held { names, refs: &[], between_faces: false }, picks, &mut Doubts::default());
    found.map_or_else(|_| picks.to_vec(), |now| now.into_iter().map(Position).collect())
}

/// The picks of a blend on `b` whose saved name may give another edge than the one picked, because the
/// name of a wall Thicken made on a sheet's free edge holds that edge's number (#46034): said in the
/// blend's result, which keeps the edge its name gives. Each of `picks` is where the edge was picked,
/// what its name finds and the place kept of it. Less is said than of a pick on the sheet itself: only
/// where the edge runs another way than the picked one did, or the pick still lies on another of those
/// edges. `in_order`: each pick has something of its own, such as a radius. Else a blend of all the
/// edges that can trade their numbers is the same whichever has which; `by_face` says of an edge that
/// the blend takes it with a face picked whole.
///
/// # Errors
/// A lookup that was stopped.
pub(super) fn moved_walls(
    b: &ModelBody,
    picks: &[(Vec3, EdgeHit, Option<&EdgeRef>)],
    in_order: bool,
    by_face: &dyn Fn(usize) -> bool,
) -> Result<Doubts> {
    let mut doubts = Doubts::default();
    if b.body.is_mesh() {
        return Ok(doubts);
    }
    let on = PickBody { b, bounds: OnceCell::new() };
    let all = edge_name_index(b);
    for (p, hit, held) in picks {
        let Some(held) = held.filter(|r| r.is_kept() && in_ref_box(r, *p)) else { continue };
        let Some(shared) = all.names.get(hit.edge).and_then(|n| without_wall_numbers(n)) else { continue };
        let counted = || {
            let shared = &shared;
            all.names.iter().enumerate().filter(move |(_, n)| without_wall_numbers(n).as_ref() == Some(shared)).map(|(edge, _)| edge)
        };
        if !matches!(on.by_place(hit, *p, held, &counted, &on.like(held, &counted)), ByPlace::Another) {
            continue;
        }
        if in_order || !counted().all(|edge| picks.iter().any(|(_, taken, _)| taken.edge == edge) || by_face(edge)) {
            go_on()?;
            doubts.may_be_another(*p, hit);
        }
    }
    Ok(doubts)
}

/// `Err` when the evaluation is being stopped.
fn go_on() -> Result<()> {
    if lookup_stopped() { Err(kernel::KernelError::Stopped("edge lookup cancelled".into()).into()) } else { Ok(()) }
}

/// What is kept of each of the edges of `bodies` picked at `picks`: its name and where it is.
/// Nothing ([`EdgeRef::NONE`], an empty name) for a pick that lies on no edge with a name that
/// finds it again.
pub(super) fn kept_at(bodies: &[&ModelBody], picks: &[Position]) -> Vec<(EdgeRef, String)> {
    let on = PickBody::all(bodies);
    let kept = |b: &PickBody, at: Vec3| {
        let name = edge_names_at(b.b, &[at]).pop().filter(|n| !n.is_empty())?;
        let hit = locate_edge(b.b, &name, at).ok().filter(|hit| hit.on_point)?;
        let rim = edge_name_index(b.b).rim_name(hit.edge).cloned();
        Some((b.held(hit.edge), rim.unwrap_or(name)))
    };
    picks.iter().map(|p| on.iter().find_map(|b| kept(b, p.0)).unwrap_or((EdgeRef::NONE, String::new()))).collect()
}

/// The rim names of the edges of `sheet` that the names of the extension `f` for which `old` holds
/// find now, one slot a name. `None` for every other name, for an edge with no rim name, and for a
/// pick that may not be on that edge any more ([`PickBody::is_the_picked`]).
pub(super) fn lasting_names(sheet: &ModelBody, f: &Feature, old: impl Fn(&str) -> bool) -> Vec<Option<String>> {
    let on = PickBody { b: sheet, bounds: OnceCell::new() };
    let index = edge_name_index(sheet);
    let picks = edge_picks(&f.kind);
    let lasting = |i: usize, name: &String| {
        let edge = Some(name).filter(|n| old(n)).and_then(|n| index.find_exact(n).or_else(|| legacy_rim_edge(sheet, n)))?;
        let new = index.rim_name(edge)?;
        let (_, p) = *picks.get(i)?;
        let hit = locate_edge(sheet, name, p).ok().filter(|hit| hit.edge == edge)?;
        on.is_the_picked(name, &hit, p, f.edge_places().get(i)).then(|| new.clone())
    };
    f.edge_names.iter().enumerate().map(|(i, name)| lasting(i, name)).collect()
}

/// The edges a patch, a boundary surface or an extension picks, each with the body it is given on, in the
/// order their places and names are kept in. Empty for every other kind.
fn edge_picks(kind: &FeatureKind) -> Vec<(Option<&BodyName>, Vec3)> {
    match kind {
        FeatureKind::Patch { body, edges, continuity, .. } => {
            edges.iter().chain(continuity.edges.iter().map(|e| &e.edge)).map(|p| (body.as_ref(), p.0)).collect()
        }
        FeatureKind::SurfaceNetwork { u, v, .. } => u.iter().chain(v).flat_map(|c| c.edges.iter().map(move |p| (c.body.as_ref(), p.0))).collect(),
        FeatureKind::SurfaceExtend { body, edges, .. } => edges.iter().map(|p| (Some(body), p.0)).collect(),
        _ => Vec::new(),
    }
}

/// What a feature being redefined had of its picks. A window sends every pick again as it was saved,
/// which is no new pick.
pub(super) struct Redefined<'a> {
    old: &'a Feature,
    was: Vec<(Option<&'a BodyName>, Vec3)>,
}

impl<'a> Redefined<'a> {
    pub(super) fn of(old: &'a Feature) -> Self {
        Redefined { old, was: edge_picks(&old.kind) }
    }

    /// `fresh`, what [`kept_at`] keeps of `picks` on `bodies`, the feature's picks from its pick `first`
    /// on, given on `body`: with the place and the name the feature had, together, for each pick sent
    /// as it was saved while it still lies on the edge its name finds. At a corner of that edge `fresh`
    /// may name the one beside it, which the feature doesn't use (#38231).
    pub(super) fn keep(&self, bodies: &[&ModelBody], body: Option<&BodyName>, first: usize, picks: &[Position], fresh: &mut [(EdgeRef, String)]) {
        let lies_on = |name: &str, p: Vec3| bodies.iter().find_map(|b| locate_edge(b, name, p).ok()).is_some_and(|hit| hit.on_point);
        for (k, (p, slot)) in picks.iter().map(|p| p.0).zip(fresh).enumerate() {
            let sent_again =
                |i: &usize| self.was.get(*i).is_some_and(|(on, at)| at.dist(p) < 1e-9 && (on.is_none() || body.is_none() || *on == body));
            let same_slot = Some(first.saturating_add(k)).filter(sent_again);
            let Some(had) = same_slot.or_else(|| (0..self.was.len()).find(sent_again)).and_then(|i| self.old.edge_pick(i)) else { continue };
            if !slot.1.is_empty() && (had.1 == slot.1 || lies_on(&had.1, p)) {
                *slot = had;
            }
        }
    }
}
