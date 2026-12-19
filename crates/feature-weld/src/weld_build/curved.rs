//! Weld playground (local only, never a PR): a fillet along contact edges (cope cuts, round
//! tubes, joints of several parts), built by the curved bead builder (`solidcraft-weld-curved`).
//! It runs only where [`on`] says so. Each root of the joint is a bead of its own; the beads as sewn are
//! shown at once, and then cut off at the other parts. A root the builder cannot do is left out
//! and named with the reason, never built in triangles.

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError};

use solidcraft_geom::Vec3Geom as _;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, KernelError, PointClass, map_on_threads};
use solidcraft_weld_curved::{Cover, Ends, Finish, HOLLOW_LEFT, Joint, Refusal, Sewn, Size, fillet_sewn_ended};

use super::contact::{JointRun, ModelSnapshot, WeldTask, contact_edges, joint_runs, snapshot};
use super::{BuiltWeld, Result, TOUCH, WeldNotice, fillet_face, fillet_runs_closed, fillet_size, picked, wants_passes};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_contact::{ContactEdge, Root, fillet_legs};
use crate::weld_fillet::{FilletFace, MAX_TUBE_FILLET_DEGREES};

/// The most reasons for a missing bead named one by one.
const MOST_REASONS: usize = 4;

/// The most beads cut at once. A joint's cuts take as long as its slowest bead however many run
/// (1.3 to 1.6 s of 8 s on Test_Frame's upper joint, 12 cores): 6 to 16 threads took the same 2.7
/// s there and 24 took 3.1 s, at two and a half times the work of 8. Why beads cut side by side
/// slow each other down is not known; it is not the parts they share.
const CUT_AT_ONCE: usize = 8;

/// Whether the app builds these joints with the curved builder first: `WELD_CURVED=1`. Otherwise
/// it takes them where the current builder does not do the joint ([`instead_of`]).
pub fn on() -> bool {
    std::env::var_os("WELD_CURVED").is_some_and(|v| v == "1")
}

/// One root of a joint, and its bead before the cuts or why it has none.
struct SewnRoot {
    root: Root,
    /// Where it is, for a notice: its part and edge.
    name: String,
    sewn: std::result::Result<Sewn, Refusal>,
}

/// A joint as read from a weld's picks: reading it takes far longer than sewing its beads, and its
/// size and face change nothing in it. The weld editor keeps the last one.
pub(super) struct JointRead {
    model: ModelSnapshot,
    picks: Vec<WeldPick>,
    around: bool,
    /// Read for a weld with tapered or rounded ends ([`shaped`]).
    shaped: bool,
    /// Every part as what cuts a bead off: a tube's hollow is closed once, for the sewing and
    /// the cuts of every size.
    covers: Vec<Cover>,
    pub(super) roots: Vec<Root>,
}

impl JointRead {
    fn fits(&self, parts: &[(&str, &Body)], picks: &[WeldPick], s: &WeldSettings) -> bool {
        self.picks == picks
            && self.around == s.all_around
            && self.shaped == shaped(s)
            && self.model.len() == parts.len()
            && self.model.iter().zip(parts).all(|((old, body), &(name, now))| old == name && body.same_shape(now))
    }
}

/// A joint's beads as sewn, and what they were sewn from: the weld editor keeps the last one, so
/// that the build behind a preview cuts the preview's beads and does not sew them again.
pub(super) struct SewnJoint {
    joint: Arc<JointRead>,
    size: Size,
    end: End,
    roots: Vec<SewnRoot>,
}

impl SewnJoint {
    /// The beads as sewn, in the roots' order.
    pub(super) fn bodies(&self) -> Vec<Body> {
        self.roots.iter().filter_map(|r| r.sewn.as_ref().ok()).flat_map(|s| s.bead.bodies.iter().cloned()).collect()
    }
}

/// The joint of a weld this builder is for: a fillet on one side along its whole joint (no
/// intermittent lengths, From/To, passes, or faces set on each half), along the edges picked or all
/// around them, where an edge is curved or lies on a curved face, or all around several parts, and
/// along straight edges too where its ends are shaped; the one `task`'s editor holds where it is
/// this joint. `None` for every other weld.
pub(super) fn joint(s: &WeldSettings, parts: &[(&str, &Body)], task: Option<&WeldTask>) -> Option<Arc<JointRead>> {
    if !takes(s) {
        return None;
    }
    let picks = s.picks.get("line")?;
    let Some(task) = task else { return read_joint(s, parts, picks) };
    let mut held = task.edit.joint.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(joint) = held.as_ref()
        && joint.fits(parts, picks, s)
    {
        return Some(joint.clone());
    }
    let joint = read_joint(s, parts, picks)?;
    *held = Some(joint.clone());
    Some(joint)
}

/// Whether this builder is for a weld of `s` at all, from its settings alone: a fillet on one side
/// along its whole joint.
fn takes(s: &WeldSettings) -> bool {
    if s.weld_type != "fillet" || s.both_sides || s.side == "other" || s.spans.is_some() || s.stretch.is_some() {
        return false;
    }
    // what this builder does not have: the playground's own builders take it
    !(s.extent.is_some() || wants_passes(s) || s.different_halves || s.last_end.as_ref().is_some_and(|end| *end != s.ends))
}

/// The shape asked for of the weld's ends.
pub(super) fn end_of(s: &WeldSettings) -> End {
    match s.ends.as_str() {
        "tapered" => End::Taper,
        "rounded" => End::Round,
        _ => End::Square,
    }
}

/// Whether the weld's ends are asked for tapered or rounded.
fn shaped(s: &WeldSettings) -> bool {
    matches!(s.ends.as_str(), "tapered" | "rounded")
}

fn read_joint(s: &WeldSettings, parts: &[(&str, &Body)], picks: &[WeldPick]) -> Option<Arc<JointRead>> {
    let started = web_time::Instant::now();
    let edges = contact_edges(&picked(s, "line", parts).ok()?, parts, s.all_around, shaped(s))?;
    let found = started.elapsed().as_secs_f64();
    // (a weld whose every joint is a ring is another builder's)
    if fillet_runs_closed(s, parts) {
        return None;
    }
    let parents: Vec<&Body> = parts.iter().map(|p| p.1).collect();
    let roots = roots_of(&parents, &edges);
    if std::env::var_os("PG_FRAME_TRACE").is_some() {
        eprintln!(
            "WAIT   in that: {} edges found in {found:.3} s, {} roots read from them in {:.3} s",
            edges.len(),
            roots.len(),
            started.elapsed().as_secs_f64() - found
        );
    }
    Some(Arc::new(JointRead {
        model: snapshot(parts),
        picks: picks.to_vec(),
        around: s.all_around,
        shaped: shaped(s),
        covers: parents.into_iter().map(Cover::new).collect(),
        roots,
    }))
}

/// The roots along `edges`, one that two members share once.
fn roots_of(parents: &[&Body], edges: &[ContactEdge]) -> Vec<Root> {
    let selected = |JointRun { roots, selected }: JointRun| roots.into_iter().filter(move |r| selected.iter().any(|e| e.edge == r.edge));
    joint_runs(parents, edges).into_iter().flat_map(selected).collect()
}

/// The weld's legs and face as the curved builder takes them.
fn size_of(s: &WeldSettings) -> Result<Size> {
    let (size, face) = (fillet_size(s)?, fillet_face(s));
    // z1 up the standing part's wall, z2 along the part below, as the Weld panel draws them and
    // the other builders lay them (`weld_contact`'s own beads have them the other way round)
    let [wall, seat] = fillet_legs(size, face);
    let finish = match face {
        FilletFace::Flat => Finish::Flat,
        FilletFace::Concave { depth } => Finish::Concave { depth },
        FilletFace::Convex { height } => Finish::Convex { height },
    };
    Ok(Size { legs: [wall, seat], finish })
}

fn superseded() -> super::WeldBuildRefusal {
    KernelError::Failed("superseded weld preview".into()).into()
}

fn stopped(task: Option<&WeldTask>) -> bool {
    task.is_some_and(|t| !t.current())
}

/// Whether part `k` is one that cuts off the bead at `root`. (A mesh has no faces to cut at.)
fn cuts(root: &Root, k: usize, mesh: bool) -> bool {
    k != root.rest && k != root.below && !mesh
}

/// The other parts at `root`, as what cuts its bead off.
fn others<'c>(root: &Root, covers: &'c [Cover]) -> Vec<&'c Cover> {
    covers.iter().enumerate().filter(|(k, c)| cuts(root, *k, c.body.is_mesh())).map(|(_, c)| c).collect()
}

/// The beads of `joint`, sewn and not yet cut: the ones `task`'s editor holds where they are of
/// this joint and size.
pub(super) fn sewn(s: &WeldSettings, parts: &[(&str, &Body)], joint: &Arc<JointRead>, task: Option<&WeldTask>) -> Result<Arc<SewnJoint>> {
    let size = size_of(s)?;
    let end = end_of(s);
    let sew = || -> Result<Arc<SewnJoint>> {
        Ok(Arc::new(SewnJoint { joint: joint.clone(), size, end, roots: sew_roots(parts, joint, size, end, task)? }))
    };
    let Some(task) = task else { return sew() };
    // Held while the beads are sewn: the build that starts behind a preview waits for them.
    let mut held = task.edit.sewn.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(beads) = held.as_ref()
        && beads.size == size
        && beads.end == end
        && Arc::ptr_eq(&beads.joint, joint)
    {
        return Ok(beads.clone());
    }
    let beads = sew()?;
    *held = Some(beads.clone());
    Ok(beads)
}

/// How each root's bead ends: as `end` at its start and end, but not where another root of the weld
/// goes on from there, which is no end of the weld; and where other roots end along it.
pub(super) fn ends_of(parents: &[&Body], roots: &[Root], end: End) -> Vec<Ends> {
    let lines: Vec<Vec<Vec3>> = roots
        .iter()
        .map(|r| {
            let Some(curve) = parents.get(r.rest).and_then(|b| b.edge_curve(r.edge)) else { return Vec::new() };
            let [a, b] = curve.interval();
            (0..=64).filter_map(|k| curve.point(a + (b - a) * f64::from(k) / 64.0)).collect()
        })
        .collect();
    let tips: Vec<Option<[Vec3; 2]>> = lines.iter().map(|line| Some([*line.first()?, *line.last()?])).collect();
    let met = |p: Vec3, q: Vec3| (q - p).len() <= TOUCH;
    // (a root that closes on itself goes on from its own end)
    let goes_on =
        |i: usize, p: Vec3| tips.iter().enumerate().any(|(j, other)| other.iter().flatten().filter(|q| met(p, **q)).count() > usize::from(j == i));
    lines
        .iter()
        .zip(&tips)
        .enumerate()
        .map(|(i, (line, own))| {
            let Some(own) = own else { return Ends::both(end) };
            // (twice the touch: a curved root bows off the steps it is read in)
            let along = |p: Vec3| !own.iter().any(|q| met(p, *q)) && line.windows(2).any(|w| p.dist_to_segment(w[0], w[1]) <= 2.0 * TOUCH);
            // the parts the next beads at its ends lie on, as `others` gives them to its bead
            let root = roots.get(i);
            let place = |part: usize| {
                (0..parents.len()).filter(|k| root.is_some_and(|r| cuts(r, *k, parents.get(*k).is_some_and(|b| b.is_mesh())))).position(|k| k == part)
            };
            let mut seats: Vec<(usize, usize)> = Vec::new();
            for (next, other) in roots.iter().zip(&tips) {
                let touches = other.iter().flatten().any(|q| own.iter().any(|p| met(*p, *q)));
                if touches
                    && let Some(k) = place(next.below)
                    && !seats.contains(&(k, next.support_face))
                {
                    seats.push((k, next.support_face));
                }
            }
            let meets = tips
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .flat_map(|(_, other)| other.iter().flatten().copied())
                .filter(|p| along(*p))
                .collect();
            Ends { shapes: own.map(|p| (!goes_on(i, p)).then_some(end)), meets, seats }
        })
        .collect()
}

fn sew_roots(parts: &[(&str, &Body)], joint: &JointRead, size: Size, end: End, task: Option<&WeldTask>) -> Result<Vec<SewnRoot>> {
    let parents: Vec<&Body> = parts.iter().map(|p| p.1).collect();
    let ends = ends_of(&parents, &joint.roots, end);
    // the longest roots first, so that none of them starts last and holds up the rest
    let long = |r: &Root| {
        parents.get(r.rest).and_then(|b| b.edge_curve(r.edge)).map_or(0.0, |curve| {
            let [a, b] = curve.interval();
            let points: Vec<_> = (0..=16).filter_map(|k| curve.point(a + (b - a) * f64::from(k) / 16.0)).collect();
            points.windows(2).map(|w| (w[1] - w[0]).len()).sum::<f64>()
        })
    };
    let mut queue: Vec<(usize, f64, Root)> = joint.roots.iter().copied().enumerate().map(|(i, r)| (i, long(&r), r)).collect();
    queue.sort_by(|a, b| b.1.total_cmp(&a.1));
    let made = map_on_threads(&queue, usize::MAX, |(i, _, r)| {
        if stopped(task) {
            return None;
        }
        let (Some(wall), Some(seat)) = (parents.get(r.rest), parents.get(r.below)) else { return Some(Err(Refusal::Layout("a root names no part"))) };
        let others = others(r, &joint.covers);
        let ends = ends.get(*i)?;
        Some(fillet_sewn_ended(&Joint { wall, wall_face: r.wall, edge: r.edge, seat, seat_face: r.support_face, others: &others }, size, ends))
    });
    if stopped(task) {
        return Err(superseded());
    }
    let mut roots: Vec<(usize, SewnRoot)> = queue
        .into_iter()
        .zip(made)
        .map(|((i, _, root), sewn)| {
            let name = format!("{} edge {}", parts.get(root.rest).map_or("?", |p| p.0), root.edge);
            let sewn = sewn.flatten().unwrap_or(Err(Refusal::Layout("the builder stopped on this root")));
            (i, SewnRoot { root, name, sewn })
        })
        .collect();
    roots.sort_by_key(|(i, _)| *i);
    Ok(roots.into_iter().map(|(_, r)| r).collect())
}

/// The weld of `joint`: every root's bead cut off at the other parts, and what was left out.
pub(super) fn build(s: &WeldSettings, parts: &[(&str, &Body)], joint: &Arc<JointRead>, task: Option<&WeldTask>) -> Result<BuiltWeld> {
    let joint = sewn(s, parts, joint, task)?;
    let started = web_time::Instant::now();
    let mut queue: Vec<(usize, &SewnRoot, &Sewn)> = joint.roots.iter().enumerate().filter_map(|(i, r)| Some((i, r, r.sewn.as_ref().ok()?))).collect();
    queue.sort_by(|a, b| b.2.bead.stats.length.total_cmp(&a.2.bead.stats.length));
    let cut = map_on_threads(&queue, CUT_AT_ONCE, |(_, r, sewn)| {
        if stopped(task) {
            return None;
        }
        let bead = sewn.trimmed(&others(&r.root, &joint.joint.covers));
        // (The kernel's check of each bead is not made here: on Test_Frame's upper joint it was 4
        // to 11 s of work beside 14 to 19 s of cuts, only to name beads that are shown anyway.)
        Some(bead)
    });
    if std::env::var_os("PG_FRAME_TRACE").is_some() {
        let all = started.elapsed().as_secs_f64();
        let each = || cut.iter().flatten().flatten().map(|bead| bead.stats.trim);
        eprintln!(
            "WAIT   in that: cut in {all:.3} s; {:.3} s of cuts on all threads together, the slowest {:.3} s",
            each().sum::<f64>(),
            each().fold(0.0, f64::max)
        );
    }
    if stopped(task) {
        return Err(superseded());
    }
    let mut beads: Vec<_> = queue.into_iter().zip(cut).collect();
    beads.sort_by_key(|((i, ..), _)| *i);

    let (mut bodies, mut uncut): (Vec<Body>, Vec<String>) = (Vec::new(), Vec::new());
    let mut left_in_hollow = false;
    for ((_, r, sewn), cut) in beads {
        let Some(bead) = cut.flatten() else {
            // the cut stopped: the bead as it was shown
            uncut.push(r.name.clone());
            bodies.extend(sewn.bead.bodies.iter().cloned());
            continue;
        };
        if let Some(why) = bead.notices.iter().find(|n| n.starts_with("not cut at part")) {
            uncut.push(format!("{} ({why})", r.name));
        }
        left_in_hollow |= bead.notices.iter().any(|n| n.starts_with(HOLLOW_LEFT));
        bodies.extend(bead.bodies);
    }
    let joining = web_time::Instant::now();
    let bodies = joined(bodies);
    if std::env::var_os("PG_FRAME_TRACE").is_some() {
        eprintln!("WAIT   in that: joined into {} bodies in {:.3} s", bodies.len(), joining.elapsed().as_secs_f64());
    }
    let mut notices = refusals(&joint.roots);
    if bodies.is_empty() {
        let why = notices.first().map_or("no root of the joint carries a bead", String::as_str);
        return Err(KernelError::Failed(format!("no curved bead was built: {why}")).into());
    }
    let (length, covered) =
        joint.roots.iter().filter_map(|r| r.sewn.as_ref().ok()).fold((0.0, 0.0), |(l, c), s| (l + s.bead.stats.length, c + s.bead.stats.covered));
    if length - covered > 1.0 {
        notices.push(format!(
            "{:.0} mm of the {length:.0} mm of root under these beads carries none (a gap in a bead, or a stretch that was not built).",
            length - covered
        ));
    }
    let parents: Vec<&Body> = parts.iter().map(|p| p.1).collect();
    if joint.end != End::Square && ends_of(&parents, &joint.joint.roots, joint.end).iter().all(|ends| ends.shapes == [None; 2]) {
        notices.push("This weld runs all the way round: it has no ends to taper or round.".to_owned());
    }
    if !uncut.is_empty() {
        notices.push(format!("Not cut off everywhere at the other parts: {}.", uncut.join(", ")));
    }
    if left_in_hollow {
        let open: Vec<&str> = joint.joint.covers.iter().zip(parts).filter(|(cover, _)| cover.left_open()).map(|(_, part)| part.0).collect();
        notices.extend(hollow_notice(&open));
    }
    Ok(BuiltWeld { bodies, notices: notices.into_iter().map(WeldNotice::Curved).collect() })
}

/// The one line told where beads run into the hollow of parts (`open`, by name) that could not be
/// closed: what lies in it stays. The kernel's refusal is not told (F8: its whole Delete Face
/// message was, once for every root of the joint).
pub(super) fn hollow_notice(open: &[&str]) -> Option<String> {
    (!open.is_empty()).then(|| format!("Beads are not cut away inside the hollow of {}.", open.join(", ")))
}

/// The beads as whole shapes: the ones that touch (one root's bead going on into the next round a
/// tube, the beads meeting where three parts meet) united into one body, each group at once
/// (item 18: pieces never joined, 3-4 solids at a corner; Alexander, 16 Dec: one clean shape). A
/// group the kernel cannot unite stays in its pieces, as built.
pub(super) fn joined(bodies: Vec<Body>) -> Vec<Body> {
    let boxes: Vec<_> = bodies.iter().map(|b| b.exact_bounds().ok()).collect();
    let meet = |i: usize, j: usize| match (&boxes[i], &boxes[j]) {
        (Some(a), Some(b)) => {
            a.min.x <= b.max.x + TOUCH
                && b.min.x <= a.max.x + TOUCH
                && a.min.y <= b.max.y + TOUCH
                && b.min.y <= a.max.y + TOUCH
                && a.min.z <= b.max.z + TOUCH
                && b.min.z <= a.max.z + TOUCH
        }
        _ => false,
    };
    // groups of beads whose boxes meet, each bead in the group of the first it meets
    let mut group: Vec<usize> = (0..bodies.len()).collect();
    let root = |group: &[usize], mut k: usize| {
        while group[k] != k {
            k = group[k];
        }
        k
    };
    for i in 0..bodies.len() {
        for j in 0..i {
            if meet(i, j) {
                let (a, b) = (root(&group, i), root(&group, j));
                group[a.max(b)] = a.min(b);
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<Body>> = BTreeMap::new();
    for (k, body) in bodies.into_iter().enumerate() {
        groups.entry(root(&group, k)).or_default().push(body);
    }
    let groups: Vec<Vec<Body>> = groups.into_values().collect();
    let united = map_on_threads(&groups, CUT_AT_ONCE, |pieces| {
        if pieces.len() < 2 {
            return None;
        }
        // boxes that meet without the beads touching come back as lumps of their own
        let lumps = solidcraft_kernel::union_all(&pieces.iter().collect::<Vec<_>>())
            .ok()
            .and_then(|whole| whole.lumps().ok())
            .filter(|lumps| !lumps.is_empty());
        if lumps.as_ref().is_some_and(|l| l.len() == 1) {
            return lumps;
        }
        // not united at once, or into several lumps: those that touch united two at a time
        let left = one_by_one(lumps.as_deref().unwrap_or(pieces));
        if std::env::var_os("PG_FRAME_TRACE").is_some() {
            let at_once = lumps.as_ref().map_or("failed".to_owned(), |l| format!("{} lumps", l.len()));
            eprintln!("WAIT   in that: {} beads whose boxes meet: united at once {at_once}, one by one {} bodies", pieces.len(), left.len());
        }
        Some(left)
    });
    groups.into_iter().zip(united).flat_map(|(pieces, united)| united.flatten().unwrap_or(pieces)).collect()
}

/// `pieces` united one at a time, where the kernel cannot unite them all at once (the Test Frame's
/// top ring: five beads, two of them 11 mm3 slices, left in pieces; Alexander 18 Dec: one solid
/// like the bottom ring): each piece into the first body it unites with as one lump, round after
/// round while any does; a piece the kernel unites with none stays a body of its own.
pub(super) fn one_by_one(pieces: &[Body]) -> Vec<Body> {
    let mut out: Vec<Body> = pieces.to_vec();
    let mut joined_any = true;
    while joined_any && out.len() > 1 {
        joined_any = false;
        let mut i = 1;
        while i < out.len() {
            let into = (0..i).find_map(|j| {
                let (Ok(a), Ok(b)) = (out[j].exact_bounds(), out[i].exact_bounds()) else { return None };
                let apart = a.min.x > b.max.x + TOUCH
                    || b.min.x > a.max.x + TOUCH
                    || a.min.y > b.max.y + TOUCH
                    || b.min.y > a.max.y + TOUCH
                    || a.min.z > b.max.z + TOUCH
                    || b.min.z > a.max.z + TOUCH;
                if apart {
                    return None;
                }
                let whole = solidcraft_kernel::boolean(&out[j], &out[i], solidcraft_kernel::BoolOp::Union).ok().flatten()?;
                (whole.lumps().ok()?.len() == 1).then_some((j, whole))
            });
            if let Some((j, whole)) = into {
                out[j] = whole;
                out.remove(i);
                joined_any = true;
            } else {
                i += 1;
            }
        }
    }
    out
}

/// The roots with no bead, by reason: the reason most of them have first.
fn refusals(roots: &[SewnRoot]) -> Vec<String> {
    let mut by_reason: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for r in roots {
        if let Err(why) = &r.sewn {
            by_reason.entry(why.to_string()).or_default().push(&r.name);
        }
    }
    let mut reasons: Vec<(String, Vec<&str>)> = by_reason.into_iter().collect();
    reasons.sort_by_key(|(_, names)| std::cmp::Reverse(names.len()));
    let rest: usize = reasons.iter().skip(MOST_REASONS).map(|(_, names)| names.len()).sum();
    let mut out: Vec<String> = reasons
        .iter()
        .take(MOST_REASONS)
        .map(|(why, names)| format!("No bead on {} of {} roots ({}): {why}.", names.len(), roots.len(), names.join(", ")))
        .collect();
    if rest > 0 {
        out.push(format!("No bead on {rest} more roots, for other reasons."));
    }
    out
}

/// How near (mm) a bead lies to a point of its joint's root for the root to carry it there.
const HOLDS: f64 = 0.5;

/// Stretches each edge of a joint is read in, for how much of it carries a bead.
const COVER_STEPS: u32 = 32;

/// A fillet as the current builder made it, or as this builder made it instead.
pub(super) enum Chosen {
    Current(BuiltWeld, Option<WeldPick>),
    Curved(BuiltWeld),
}

/// The current builder's fillet `current`, or this builder's where the current one does not do
/// the joint (Alexander, 18 Dec): it refused, or its beads leave part of the edges picked bare
/// (all around: part of the joint's whole loop), and this builder's beads cover more of it.
/// Joints the current builder does whole stay with it. Where neither builds, the current
/// builder's reason stands; beads that leave part of the joint bare say how much.
pub(super) fn instead_of(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    task: Option<&WeldTask>,
    current: Result<(BuiltWeld, Option<WeldPick>)>,
) -> Result<Chosen> {
    if !takes(s) {
        return current.map(|(built, start)| Chosen::Current(built, start));
    }
    let mut edges: Vec<(usize, usize)> =
        picked(s, "line", parts).map_or(Vec::new(), |line| line.iter().filter(|p| p.edge).map(|p| (p.part, p.index)).collect());
    edges.sort_unstable();
    edges.dedup();
    let picked_lines = stretches(parts, &edges);
    let held_now = |lines: &[(Vec3, f64)]| current.as_ref().ok().map(|(built, _)| held(&built.bodies, lines));
    let now = held_now(&picked_lines);
    // the edges picked carry beads all along, and nothing more is asked
    if !s.all_around
        && let Some(now) = now
        && !bare(length(&picked_lines), now)
    {
        return told_bare(current, &picked_lines, now);
    }
    let Some(joint) = joint(s, parts, task) else { return told_bare(current, &picked_lines, now.unwrap_or(0.0)) };
    let lines = if s.all_around {
        let mut roots: Vec<(usize, usize)> = joint.roots.iter().map(|r| (r.rest, r.edge)).collect();
        roots.sort_unstable();
        roots.dedup();
        stretches(parts, &roots)
    } else {
        picked_lines
    };
    let now = if s.all_around { held_now(&lines) } else { now };
    if let Some(now) = now
        && !bare(length(&lines), now)
    {
        return told_bare(current, &lines, now);
    }
    match build(s, parts, &joint, task) {
        Ok(curved) if now.is_none_or(|now| held(&curved.bodies, &lines) > now + 1.0) => Ok(Chosen::Curved(curved)),
        Err(why) if stopped(task) => Err(why),
        Ok(curved) => {
            // why the curved beads leave it bare too, root by root
            let why = curved.notices.into_iter().filter(|n| matches!(n, WeldNotice::Curved(text) if text.starts_with("No bead on")));
            let mut chosen = told_bare(current, &lines, now.unwrap_or(0.0))?;
            if let Chosen::Current(built, _) = &mut chosen
                && bare(length(&lines), now.unwrap_or(0.0))
            {
                built.notices.extend(why);
            }
            Ok(chosen)
        }
        Err(_) => told_bare(current, &lines, now.unwrap_or(0.0)),
    }
}

/// This builder's fillet before the current builder's, where a picked edge runs where a tube meets
/// a tube and their outer faces open past [`MAX_TUBE_FILLET_DEGREES`] somewhere (item 25,
/// Alexander 18 Dec): the current builder stops its bead there after some 30 s, then this one
/// builds the same bead in 3 to 4. `None` for every other weld, and where this builder lays no
/// bead: the current builder has its go then ([`instead_of`]).
pub(super) fn first(s: &WeldSettings, parts: &[(&str, &Body)], task: Option<&WeldTask>) -> Result<Option<BuiltWeld>> {
    if !takes(s) || !tube_past_fillet_stop(s, parts) {
        return Ok(None);
    }
    let Some(joint) = joint(s, parts, task) else { return Ok(None) };
    match build(s, parts, &joint, task) {
        Ok(built) => Ok(Some(built)),
        Err(why) if stopped(task) => Err(why),
        Err(_) => Ok(None),
    }
}

/// Whether a picked edge of `s` lies where the outer faces of two round tubes meet, opening past
/// [`MAX_TUBE_FILLET_DEGREES`] at one of its [`COVER_STEPS`] stretches: the local dihedral angle
/// Ψ is 180° less the angle between the two faces' outward normals there. Of the picked part's
/// faces along the edge, the one opening widest is its outer face (a cope's face looks into the
/// other tube).
pub(super) fn tube_past_fillet_stop(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let Ok(line) = picked(s, "line", parts) else { return false };
    let boxes: Vec<_> = parts.iter().map(|p| p.1.exact_bounds().ok()).collect();
    let near = |o: usize, p: Vec3| {
        boxes[o].as_ref().is_some_and(|b| {
            p.x >= b.min.x - TOUCH
                && p.x <= b.max.x + TOUCH
                && p.y >= b.min.y - TOUCH
                && p.y <= b.max.y + TOUCH
                && p.z >= b.min.z - TOUCH
                && p.z <= b.max.z + TOUCH
        })
    };
    let tube = |b: &Body, f: usize| solidcraft_kernel::exact_cylinder_face(b, f).is_some_and(|c| !c.internal);
    let normal = |b: &Body, f: usize, p: Vec3| {
        let v = b.face_normal_at(f, p).ok().flatten()?;
        let l = v.len();
        (l > 0.0).then(|| [v.x / l, v.y / l, v.z / l])
    };
    // Ψ past the stop: the normals less than 180° - stop apart
    let least = cad_geom::det::DetMath::det_cos(std::f64::consts::PI - MAX_TUBE_FILLET_DEGREES.to_radians());
    line.iter().filter(|p| p.edge).any(|pick| {
        let Some(&(_, body)) = parts.get(pick.part) else { return false };
        let Some(faces) = body.edge_faces_and_points().get(pick.index).map(|e| e.0.clone()) else { return false };
        stretches(parts, &[(pick.part, pick.index)]).iter().any(|&(p, _)| {
            parts.iter().enumerate().filter(|&(o, _)| o != pick.part && near(o, p)).any(|(_, &(_, other))| {
                let Some(f) = other.face_within(p, TOUCH).ok().flatten().filter(|&f| tube(other, f)) else { return false };
                let Some(m) = normal(other, f, p) else { return false };
                faces
                    .iter()
                    .map(|&g| g as usize)
                    .filter(|&g| tube(body, g))
                    .filter_map(|g| normal(body, g, p))
                    .any(|n| n[0] * m[0] + n[1] * m[1] + n[2] * m[2] > least)
            })
        })
    })
}

/// The current builder's fillet, told how much of the joint's `lines` its beads leave bare where
/// that is more than [`bare`] lets pass (`held`: how much they cover).
fn told_bare(current: Result<(BuiltWeld, Option<WeldPick>)>, lines: &[(Vec3, f64)], held: f64) -> Result<Chosen> {
    let (mut built, start) = current?;
    let all = length(lines);
    if !built.bodies.is_empty() && bare(all, held) {
        built.notices.push(WeldNotice::Curved(format!("{:.0} mm of the {all:.0} mm of joint picked carries no bead.", all - held)));
    }
    Ok(Chosen::Current(built, start))
}

/// Whether beads along `held` mm of a joint `all` mm long leave too much of it bare: more than 1
/// mm and 2 % of it (a bead cut back a little at a third part is not bare).
pub(super) fn bare(all: f64, held: f64) -> bool {
    all - held > (0.02 * all).max(1.0)
}

pub(super) fn length(lines: &[(Vec3, f64)]) -> f64 {
    lines.iter().map(|l| l.1).sum()
}

/// Each of `edges` (part, edge) in [`COVER_STEPS`] stretches, as (its middle, its length).
pub(super) fn stretches(parts: &[(&str, &Body)], edges: &[(usize, usize)]) -> Vec<(Vec3, f64)> {
    let mut out = Vec::new();
    for &(part, edge) in edges {
        let Some(curve) = parts.get(part).and_then(|p| p.1.edge_curve(edge)) else { continue };
        let [a, b] = curve.interval();
        let at = |k: f64| curve.point(a + (b - a) * k / f64::from(COVER_STEPS));
        for k in 0..COVER_STEPS {
            let k = f64::from(k);
            if let (Some(p), Some(middle), Some(q)) = (at(k), at(k + 0.5), at(k + 1.0)) {
                out.push((middle, (q - p).len()));
            }
        }
    }
    out
}

/// How much (mm) of `stretches` the beads `bodies` lie along: a stretch whose middle is in a bead
/// or within [`HOLDS`] of one.
pub(super) fn held(bodies: &[Body], stretches: &[(Vec3, f64)]) -> f64 {
    let boxes: Vec<_> = bodies.iter().map(|b| b.exact_bounds().ok()).collect();
    let on = |p: Vec3| {
        bodies.iter().zip(&boxes).any(|(body, bounds)| {
            let near = bounds.as_ref().is_none_or(|b| {
                p.x >= b.min.x - HOLDS
                    && p.x <= b.max.x + HOLDS
                    && p.y >= b.min.y - HOLDS
                    && p.y <= b.max.y + HOLDS
                    && p.z >= b.min.z - HOLDS
                    && p.z <= b.max.z + HOLDS
            });
            near && (body.face_and_dist_at(p, HOLDS).is_some() || matches!(body.classify_point(p), Ok(PointClass::Inside)))
        })
    };
    stretches.iter().filter(|(p, _)| on(*p)).map(|(_, l)| l).sum()
}
