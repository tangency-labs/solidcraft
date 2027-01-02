//! Metal that welds of their own would lay twice where they meet in a corner or cross each other (Q3, B42-4): the
//! weld made first lays it. Each weld's beads are built and kept whole, as if it were alone; what the view draws,
//! `weld.to_bodies` copies and `weld.export` weighs is each weld's less the whole beads of those before it. So the
//! result depends on the order the welds were made in, never on the order they are built in, and an edit cuts anew
//! only the welds whose own beads, or a neighbour's before it, are other solids now. A weld made a body
//! (`weld.to_bodies`) keeps its place among them. Where two fillets end at an outside corner of a part, bare between
//! them, the later one runs on round it to the other ([`turned`]).

use super::{Aabb3, Building, Built, CLEAR_MM, WeldBeads, apart, build, cut_short, deposited_only, region, shape_of};
use crate::Session;
use solidcraft_doc::kernel::Body;
use solidcraft_doc::weld::{WeldRecord, WeldSettings};
use solidcraft_doc::weld_build::{
    BuiltWeld, LessShared, TOUCH, WeldNotice, end_corners, joints_laid, less_shared, round_corner, smooth_corners, still_bare,
};
use solidcraft_doc::weld_follow::{follow_picks, weld_workers};
use solidcraft_doc::{ModelBody, ModelState};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// Whether a weld of `settings` takes part. shortcut: no plug weld, whose beads round a part standing in its hole
/// are another task's (w521); take them in when that is settled.
fn takes_part(settings: &WeldSettings) -> bool {
    settings.weld_type != "plug"
}

/// One weld's beads, and those of the welds before it that their boxes cross: held, so that no other solids can
/// take their place in memory and pass for them.
#[derive(Clone)]
struct Against {
    own: Vec<Body>,
    earlier: Vec<Body>,
    /// The weld of each of `earlier`.
    of: Vec<u64>,
    corners: Vec<Corner>,
}

impl Against {
    /// Whether what is worked out for `of` holds for this too.
    fn is(&self, of: &Self) -> bool {
        let asked = |c: &Corner| (c.both.clone(), c.mine.clone(), c.beside.clone(), c.theirs.clone(), c.unlike.clone());
        let alike = |a: &Corner, b: &Corner| all_same(&a.other, &b.other) && all_same(&a.out, &b.out) && asked(a) == asked(b);
        all_same(&self.own, &of.own)
            && all_same(&self.earlier, &of.earlier)
            && self.corners.len() == of.corners.len()
            && self.corners.iter().zip(&of.corners).all(|(a, b)| alike(a, b))
    }
}

/// A fillet and one made before it whose beads touch: they may end at one outside corner of a part.
#[derive(Clone)]
struct Corner {
    /// The beads of the earlier one.
    other: Vec<Body>,
    /// What lays both in one bead with the settings of the later one, from end to end: the two, put together where the
    /// parts are ([`one_weld`]), or one along a sketch, one way or the other, tried in turn. Empty where no one weld
    /// lays both.
    both: Vec<Vec<WeldSettings>>,
    /// The later one alone from end to end, where it is not (From/To, lengths, a side with a weld of its own).
    mine: Option<WeldSettings>,
    /// The picks of the earlier one alone so, where its beads are not that.
    beside: Option<WeldSettings>,
    /// The earlier one from end to end with its own settings, where they are others and its beads are not that.
    theirs: Option<WeldSettings>,
    /// Where their settings differ, and the sizes may too: the two from end to end, each with its own, the later one's
    /// first.
    unlike: Option<Box<[WeldSettings; 2]>>,
    /// The two welds' own beads among the parts, where they are bodies now: not there while these are built.
    out: Vec<Body>,
}

impl Corner {
    /// Run `drawn`, the beads `own` of the later weld as drawn so far, on round the corners to the earlier one: the
    /// pieces laid, and whether a step stands there. `ends`: the corners ([`end_corners`]).
    fn lay(&self, own: &[Body], ends: &[[f64; 3]], drawn: &mut [Body], parts: &ModelState) -> (Vec<Body>, bool) {
        // from the one size to the other, where the kernel builds that at each corner; else at the later one's size
        // (a root under a bead, s, is not the corner's: the step stays)
        let rooted = |both: &&[WeldSettings; 2]| both.iter().any(|s| s.size.contains_key("s"));
        if let Some([mine, theirs]) = self.unlike.as_deref().filter(|both| !rooted(both)) {
            let mut smooth = drawn.to_vec();
            let named: Vec<(&str, &Body)> = parts.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
            let [mine, theirs] = [mine, theirs].map(|settings| joints_laid(|| build(settings, parts)).1);
            let pieces = smooth_corners(&mut smooth, &self.other, &mine, &theirs, &named);
            if !pieces.is_empty() && still_bare(ends, &pieces) == 0 {
                drawn.clone_from_slice(&smooth);
                return (pieces, false);
            }
        }
        let volume = |beads: &[Body]| beads.iter().map(|b| b.volume_at(1e-9)).sum::<Option<f64>>().unwrap_or(0.0);
        let alone = |asked: &Option<WeldSettings>| match asked {
            None => Some(Vec::new()),
            Some(settings) => build(settings, parts).ok().map(|(beads, _)| beads),
        };
        if self.both.is_empty() {
            return (Vec::new(), false);
        }
        let (Some(mine), Some(beside)) = (alone(&self.mine), alone(&self.beside)) else { return (Vec::new(), false) };
        let runs = [mine.as_slice(), beside.as_slice()].concat();
        for both in &self.both {
            let Some(Ok((both, _))) = one_weld(both, parts).map(|one| build(&one, parts)) else { continue };
            // (of another size, with a step at the other's end)
            let pieces = round_corner(own, drawn, &self.other, &runs, &both);
            if !pieces.is_empty() {
                let theirs = if self.theirs.is_some() { alone(&self.theirs).unwrap_or_default() } else { self.other.clone() };
                let step = self.unlike.is_some() && (volume(&theirs) - volume(&beside)).abs() > 1e-3 * volume(&theirs);
                return (pieces, step);
            }
        }
        (Vec::new(), false)
    }
}

/// The fillets `of` as the one weld to be built on `parts`; one alone as it is.
fn one_weld(of: &[WeldSettings], parts: &ModelState) -> Option<WeldSettings> {
    if let [one] = of {
        return Some(one.clone());
    }
    let bodies: Vec<&ModelBody> = parts.bodies.iter().collect();
    let named: Vec<(&str, &Body)> = parts.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    // (the joint behind a part is read off the picks: where they are now)
    let now: Vec<WeldSettings> = of.iter().map(|s| follow_picks(s, &bodies).unwrap_or_else(|_| s.clone())).collect();
    solidcraft_doc::weld_build::on_one_side(&now, &named)
}

/// The corner the fillets `mine` and `theirs`, made before it, may meet at. One weld lays both where both are picked on
/// parts, each on its side or on both, or follow curves of one sketch; the others only have a bare corner told.
/// shortcut: so for a side with a weld of its own, whose size the corner on that side would need; build that side as a
/// weld alone when it is asked for.
fn corner_of(mine: &WeldSettings, theirs: &WeldSettings, other: Vec<Body>, out: Vec<Body>) -> Option<Corner> {
    if mine.weld_type != "fillet" || theirs.weld_type != "fillet" {
        return None;
    }
    let own_side = mine.other_side.is_some() || theirs.other_side.is_some();
    let both_sides = !own_side && (mine.both_sides || theirs.both_sides);
    // (along a sketch nothing stands between the two sides, whose beads touch all along: there both are built on both)
    let sides = |s: &WeldSettings| if s.path.is_some() { both_sides } else { s.both_sides && s.other_side.is_none() };
    // `s` from end to end of its joint, flush there: where the beads themselves reach a corner is read from them. (All
    // around goes: a bead that closes has no end, and one that could not go round ends as its picks do.)
    let plain = |s: &WeldSettings| {
        let (ends, both_sides) = (WeldSettings::default().ends, sides(s));
        let mut run = WeldSettings { both_sides, ends, last_end: None, spans: None, extent: None, stretch: None, other_side: None, ..shape_of(s) };
        (run.all_around, run.staggered) = (false, false);
        if both_sides {
            run.side = WeldSettings::default().side;
        }
        run.sections.clear();
        run.picks.retain(|group, _| run.path.is_some() || group == "line");
        run
    };
    let (own, earlier) = (plain(mine), plain(theirs));
    let along = |of: &WeldSettings| {
        let on = if of.path.is_some() { &own } else { of };
        let (picks, path, contact) = (of.picks.clone(), of.path.clone(), of.contact);
        WeldSettings { picks, path, contact, both_sides: on.both_sides, side: on.side.clone(), ..own.clone() }
    };
    let both = match (&own.path, &earlier.path) {
        (None, None) if own.contact.is_none() && earlier.contact.is_none() => vec![vec![own.clone(), earlier.clone()]],
        // (curves are chained from the first one named on)
        (Some(a), Some(b)) if a.sketch == b.sketch && a.contours.is_empty() && b.contours.is_empty() => {
            let run = |first: &[String], then: &[String]| {
                let mut run = own.clone();
                if let Some(path) = &mut run.path {
                    path.curves = [first, then].concat();
                }
                run
            };
            vec![vec![run(&b.curves, &a.curves)], vec![run(&a.curves, &b.curves)]]
        }
        _ => Vec::new(),
    };
    let beside = along(&earlier);
    let bare = |s: &WeldSettings| {
        let mut bare = WeldSettings { picks: BTreeMap::new(), path: None, contact: None, groove: String::new(), ..s.clone() };
        // (which side of its joint a bead lies on is no matter of its size)
        if s.path.is_none() {
            (bare.both_sides, bare.side) = (false, String::new());
        }
        bare
    };
    let unlike = bare(&own) != bare(&earlier);
    let sizes = unlike.then(|| Box::new([own.clone(), earlier.clone()]));
    let whole = earlier == shape_of(theirs);
    Some(Corner {
        other,
        both,
        mine: (own != shape_of(mine)).then_some(own),
        beside: (unlike || !whole).then_some(beside),
        theirs: (unlike && !whole).then_some(earlier),
        unlike: sizes,
        out,
    })
}

/// The metal of one weld: its beads, each with its box.
struct Laid {
    weld: u64,
    /// They are bodies of the model now, cut when they were made: others are cut at them, they at none.
    made: bool,
    beads: Vec<(Body, Aabb3)>,
}

/// The cuts to be made, of the metal laid as it was at `turn`.
#[derive(Clone)]
pub(super) struct Due {
    turn: u64,
    welds: Vec<(u64, Against)>,
    /// What they lie on.
    world: Arc<ModelState>,
}

/// What the welds of a design leave each other.
#[derive(Default)]
pub(super) struct Shared {
    /// Of every weld that lays metal, in the order the welds were made.
    metal: Vec<Laid>,
    /// Goes up as `metal` changes: a cut made for an earlier one is dropped.
    turn: u64,
    left: BTreeMap<u64, (Against, LessShared)>,
    due: BTreeMap<u64, Against>,
    /// What [`WeldBeads::building`] says is being done is cuts alone, which no command needs.
    pub(super) cutting: bool,
    /// Beads are out of date and wait for what is being done to end.
    pub(super) behind: bool,
}

/// Whether `bodies` are the solids of `beads`, whatever their colour.
fn same(bodies: &[Body], beads: &[ModelBody]) -> bool {
    bodies.len() == beads.len() && bodies.iter().zip(beads).all(|(a, b)| a.same_shape(&b.body))
}

fn all_same(a: &[Body], b: &[Body]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.same_shape(b))
}

impl Shared {
    /// Weld `id`'s `beads` without what earlier welds lay; `None` where they are drawn whole: nothing is shared, or
    /// the cut is not made yet.
    pub(super) fn left_of(&self, id: u64, beads: &[ModelBody]) -> Option<Vec<ModelBody>> {
        let (of, cut) = self.left.get(&id)?;
        let left = cut.left.as_ref()?;
        if !same(&of.own, beads) {
            return None;
        }
        let kept =
            |(bead, left): (&ModelBody, &Option<Body>)| Some(ModelBody::new(bead.name.clone(), left.clone()?.with_color(bead.body.color()), 0));
        Some(beads.iter().zip(left).filter_map(kept).collect())
    }

    pub(super) fn take_kernel_forms(&self, out: &mut Vec<solidcraft_kernel::LetGoForm>) {
        for bead in self.left.values().filter_map(|(_, cut)| cut.left.as_ref()).flatten().flatten() {
            bead.take_kernel_form(out);
        }
    }

    /// What is told of weld `id`, drawn as `beads`: where the kernel could not cut it at an earlier one, and where it
    /// turns a corner to one of another size.
    pub(super) fn told(&self, id: u64, beads: &[ModelBody]) -> Vec<WeldNotice> {
        self.left.get(&id).filter(|(of, _)| same(&of.own, beads)).map(|(_, cut)| told_of(cut)).unwrap_or_default()
    }

    /// The welds made before weld `id`, drawn as `beads`, that it runs into, each with how much of its metal (mm³) is left
    /// to that one (W60).
    pub(super) fn runs_into(&self, id: u64, beads: &[ModelBody]) -> BTreeMap<u64, f64> {
        let mut into = BTreeMap::new();
        if let Some((against, cut)) = self.left.get(&id).filter(|(of, _)| same(&of.own, beads)) {
            for (weld, taken) in against.of.iter().zip(&cut.taken).filter(|(_, taken)| **taken > 0.0) {
                *into.entry(*weld).or_insert(0.0) += *taken;
            }
        }
        into
    }

    /// The cut kept for weld `id`, where it is `against`'s.
    fn kept(&self, id: u64, against: &Against) -> Option<LessShared> {
        self.left.get(&id).filter(|(of, _)| of.is(against)).map(|(_, cut)| cut.clone())
    }

    /// Whether anything is [`Shared::told`], or [`Shared::runs_into`] another weld.
    fn tells(&self) -> bool {
        self.left.values().any(|(_, cut)| cut.refused > 0 || cut.steps > 0 || cut.bare > 0 || cut.left.is_some())
    }

    /// `metal` is what `welds` lay now: the cuts that still hold are kept, the others are due.
    fn lay(&mut self, metal: Vec<Laid>, welds: &[WeldRecord]) {
        self.turn = self.turn.wrapping_add(1);
        self.due.clear();
        let mut known = std::mem::take(&mut self.left);
        // the boxes first: each weld's, then its beads'
        let around = |laid: &Laid| {
            let mut around = Aabb3::EMPTY;
            for (_, bounds) in laid.beads.iter().filter(|(_, bounds)| !bounds.is_empty()) {
                around.add(bounds.min);
                around.add(bounds.max);
            }
            around
        };
        let boxes: Vec<Aabb3> = metal.iter().map(around).collect();
        let cross = |a: &Aabb3, b: &Aabb3| !apart(a, b, -TOUCH);
        for (n, (laid, around)) in metal.iter().zip(&boxes).enumerate().filter(|(_, (laid, _))| !laid.made) {
            let near = metal.iter().zip(&boxes).take(n).filter(|&(_, other)| cross(around, other));
            let near = near.flat_map(|(other, _)| other.beads.iter().map(move |bead| (other.weld, bead)));
            let near = near.filter(|(_, (_, b))| laid.beads.iter().any(|(_, a)| cross(a, b)));
            let (of, earlier): (Vec<u64>, Vec<Body>) = near.map(|(weld, (bead, _))| (weld, bead.clone())).unzip();
            let settings = |id: u64| welds.iter().find(|w| w.id == id).map(|w| &w.settings);
            let corner = |other: &Laid| {
                if !other.beads.iter().any(|(_, b)| laid.beads.iter().any(|(_, a)| !apart(a, b, TOUCH))) {
                    return None;
                }
                let beads: Vec<Body> = other.beads.iter().map(|(bead, _)| bead.clone()).collect();
                let out = if other.made { beads.clone() } else { Vec::new() };
                corner_of(settings(laid.weld)?, settings(other.weld)?, beads, out)
            };
            let beside = metal.iter().zip(&boxes).take(n).filter(|&(_, other)| !apart(around, other, TOUCH));
            let corners: Vec<Corner> = beside.filter_map(|(other, _)| corner(other)).collect();
            if earlier.is_empty() && corners.is_empty() {
                continue;
            }
            let against = Against { own: laid.beads.iter().map(|(bead, _)| bead.clone()).collect(), earlier, of, corners };
            match known.remove(&laid.weld).filter(|(was, _)| was.is(&against)) {
                Some(kept) => {
                    self.left.insert(laid.weld, kept);
                }
                None => {
                    self.due.insert(laid.weld, against);
                }
            }
        }
        self.metal = metal;
    }

    /// The cuts still to be made, of the welds on `world`.
    pub(super) fn due(&self, world: &Arc<ModelState>) -> Option<Due> {
        let welds = || self.due.iter().map(|(id, against)| (*id, against.clone())).collect();
        (!self.due.is_empty()).then(|| Due { turn: self.turn, welds: welds(), world: world.clone() })
    }

    /// Keep `left`, worked out for `due`. (One whose cut broke off stays whole, told as one refused, and is not asked
    /// for again at every frame.)
    fn keep(&mut self, due: Due, left: Vec<Option<LessShared>>) {
        if self.turn != due.turn {
            return;
        }
        for ((id, against), left) in due.welds.into_iter().zip(left) {
            self.due.remove(&id);
            self.left.insert(id, (against, left.unwrap_or(LessShared { refused: 1, ..LessShared::default() })));
        }
    }
}

/// What is told of a weld that was cut and turned so.
fn told_of(cut: &LessShared) -> Vec<WeldNotice> {
    let uncut = (cut.refused > 0).then(|| {
        format!(
            "This weld could not be cut where it meets a weld made before it (places: {}): the metal both lie in is drawn and counted twice.",
            cut.refused
        )
    });
    let step = (cut.steps > 0)
        .then(|| "This weld meets a weld of another size at a corner: it turns the corner at its own size, with a step to the other one.".to_owned());
    let bare = (cut.bare > 0).then(|| {
        format!(
            "This weld ends at a corner where a weld made before it ends too, and it could not be run round to it (corners: {}): the corner \
             stays bare. One weld on one side, along just the two edges or curves that meet there, may go round it.",
            cut.bare
        )
    });
    uncut.into_iter().chain(step).chain(bare).map(WeldNotice::Curved).collect()
}

/// The boxes of `built`'s `count` beads as they were measured with them, and moved with them since: the last of its
/// [`region`]. (After a turn a box is a little larger than the bead's own, which is measured where it is cut: measured
/// here, a turned weldment's beads held the window thread.)
fn bead_boxes(built: &Built, count: usize) -> Option<&[Aabb3]> {
    let region = built.region.as_ref()?;
    region.get(region.len().checked_sub(count)?..)
}

impl WeldBeads {
    /// Set out what the welds `made`, in the order they were made, lay where another did before; `bodies`, those that
    /// are bodies now ([`Session::converted_beads`]); `welds`, all of the design. False where nothing changed. (A weld
    /// that does not build now, or shows a stand-in, lays nothing.)
    pub(super) fn share_metal(&mut self, made: &[u64], bodies: &BTreeMap<u64, Vec<Body>>, welds: &[WeldRecord]) -> bool {
        let laid = |id: &u64| -> Option<(u64, bool, Vec<&Body>)> {
            if let Some(bodies) = bodies.get(id) {
                return Some((*id, true, bodies.iter().collect()));
            }
            let built = self.built.get(id).filter(|b| b.lost() == 0 && takes_part(&b.settings))?;
            let there = !self.early.contains(id) && self.put_aside(*id).is_none();
            Some((*id, false, built.beads.as_deref().ok().filter(|_| there)?.iter().map(|b| &b.body).collect()))
        };
        let metal: Vec<(u64, bool, Vec<&Body>)> = made.iter().filter_map(laid).collect();
        let is = |was: &Laid, (weld, made, beads): &(u64, bool, Vec<&Body>)| {
            was.weld == *weld && was.made == *made && was.beads.len() == beads.len() && was.beads.iter().zip(beads).all(|((a, _), b)| a.same_shape(b))
        };
        let was = &self.shared.metal;
        if was.len() == metal.len() && was.iter().zip(&metal).all(|(was, now)| is(was, now)) {
            return false;
        }
        let boxed = |(weld, made, beads): (u64, bool, Vec<&Body>)| {
            let known = self.built.get(&weld).filter(|_| !made).and_then(|built| bead_boxes(built, beads.len()));
            let bounds = |k: usize, bead: &Body| known.and_then(|boxes| boxes.get(k).copied()).or_else(|| bead.exact_bounds().ok());
            let beads = beads.into_iter().enumerate().map(|(k, bead)| (bead.clone(), bounds(k, bead).unwrap_or(Aabb3::EMPTY))).collect();
            Laid { weld, made, beads }
        };
        let metal: Vec<Laid> = metal.into_iter().map(boxed).collect();
        let told = self.shared.tells();
        self.shared.lay(metal, welds);
        if told {
            self.told = self.told.wrapping_add(1);
        }
        true
    }

    /// Keep `left`, the cuts made for `due`, and have what is told of them read again.
    pub(super) fn keep_cuts(&mut self, due: Due, left: Vec<Option<LessShared>>) {
        self.shared.keep(due, left);
        if self.shared.tells() {
            self.told = self.told.wrapping_add(1);
        }
    }
}

/// The cuts of `due`, made on this thread's kernel; none where the work was cut short.
pub(super) fn cut_now(due: &Due) -> Option<Vec<Option<LessShared>>> {
    let left = solidcraft_kernel::map_on_threads(&due.welds, weld_workers(), |(_, against)| left_of(against, &due.world));
    (!cut_short()).then_some(left)
}

/// The beads of `against` on `world`, each run on round the outside corners where it ends at an earlier fillet (Q3), and
/// how many of these it meets with a step and how many stay bare; none where it turns no corner.
fn turned(against: &Against, world: &Arc<ModelState>) -> (Option<Vec<Body>>, usize, usize) {
    let (mut drawn, mut turns, mut steps, mut bare) = (against.own.clone(), false, 0, 0);
    for corner in &against.corners {
        let ends = end_corners(&against.own, &corner.other);
        if ends.is_empty() {
            continue;
        }
        let mut parts = std::borrow::Cow::Borrowed(&**world);
        if !corner.out.is_empty() {
            parts.to_mut().bodies.retain(|b| !corner.out.iter().any(|out| out.same_shape(&b.body)));
        }
        let (pieces, step) = corner.lay(&against.own, &ends, &mut drawn, &parts);
        turns |= !pieces.is_empty();
        steps += usize::from(step);
        bare += still_bare(&ends, &pieces);
    }
    (turns.then_some(drawn), steps, bare)
}

fn left_of(against: &Against, world: &Arc<ModelState>) -> LessShared {
    let (round, steps, bare) = turned(against, world);
    let mut cut = less_shared(round.as_deref().unwrap_or(&against.own), &against.earlier);
    (cut.steps, cut.bare) = (steps, bare);
    if cut.left.is_none() {
        cut.left = round.map(|beads| beads.into_iter().map(Some).collect());
    }
    for bead in cut.left.iter_mut().flatten().flatten() {
        *bead = bead.keeping_meshes();
    }
    cut
}

/// Make the cuts of `due` on a thread of their own, the welds drawn whole until they are all there. False where no
/// thread can be started (the web build).
pub(super) fn cut_soon(shared: &Arc<Mutex<WeldBeads>>, due: Due) -> bool {
    let shared = shared.clone();
    let all = move || {
        let done = Building(shared);
        let cut = |(_, against): &(u64, Against)| {
            // (its design closed: nobody is left to draw it)
            if Arc::strong_count(&done.0) == 1 {
                return LessShared::default();
            }
            let cut = left_of(against, &due.world);
            for bead in cut.left.iter().flatten().flatten() {
                ModelBody::new(String::new(), bead.clone(), 0).make_drawn();
            }
            cut
        };
        let left = solidcraft_kernel::map_on_threads(&due.welds, weld_workers(), cut);
        if let Ok(mut held) = done.0.lock() {
            held.keep_cuts(due, left);
        }
    };
    solidcraft_kernel::kernel_thread("weld-beads").spawn(solidcraft_kernel::held_kernel::carrying(all)).is_ok()
}

/// A fillet of the design that one shown in the Weld panel may meet at a corner ([`Session::corner_neighbours`]).
pub struct CornerNeighbour {
    settings: WeldSettings,
    beads: Vec<Body>,
    /// They are bodies of the model now.
    made: bool,
}

/// What the fillet `settings`, its beads `beads` on `world`, is drawn as once it is placed: run on round the corners to
/// those of `among`, with what is told of these. None where it meets none. Slow like the preview: for a thread of its own.
pub fn preview_corners(
    settings: &WeldSettings,
    beads: &[Body],
    among: &[CornerNeighbour],
    world: &Arc<ModelState>,
) -> Option<(Vec<Body>, Vec<String>)> {
    let boxes = |beads: &[Body]| beads.iter().filter_map(|b| b.exact_bounds().ok()).collect::<Vec<Aabb3>>();
    let own = boxes(beads);
    let touch = |n: &&CornerNeighbour| boxes(&n.beads).iter().any(|b| own.iter().any(|a| !apart(a, b, TOUCH)));
    let corner = |n: &CornerNeighbour| corner_of(settings, &n.settings, n.beads.clone(), if n.made { n.beads.clone() } else { Vec::new() });
    let corners: Vec<Corner> = among.iter().filter(touch).filter_map(corner).collect();
    if corners.is_empty() {
        return None;
    }
    // (what it shares with them is taken out as it is placed)
    let cut = left_of(&Against { own: beads.to_vec(), earlier: Vec::new(), of: Vec::new(), corners }, world);
    let told: Vec<String> = told_of(&cut).iter().filter_map(WeldNotice::text).collect();
    let turned = cut.left.map(|left| left.into_iter().flatten().collect::<Vec<Body>>());
    for bead in turned.iter().flatten() {
        ModelBody::new(String::new(), bead.clone(), 0).make_drawn();
    }
    (turned.is_some() || !told.is_empty()).then(|| (turned.unwrap_or_else(|| beads.to_vec()), told))
}

impl Session {
    /// The fillets made before the weld `editing`, before a new one all of them, with their beads as they are held for
    /// `world`: what [`preview_corners`] looks among. Nothing is built or measured.
    pub fn corner_neighbours(&self, settings: &WeldSettings, editing: Option<u64>, world: &ModelState) -> Vec<CornerNeighbour> {
        if settings.weld_type != "fillet" {
            return Vec::new();
        }
        let converted = self.converted_welds();
        let mut bodies = self.converted_beads(editing.unwrap_or(u64::MAX), world);
        let Ok(held) = self.weld_beads.lock() else { return Vec::new() };
        let before = |w: &&WeldRecord| w.settings.weld_type == "fillet" && editing.is_none_or(|own| w.id < own);
        let neighbour = |w: &WeldRecord| {
            let made = converted.contains(&w.id);
            let beads = if made {
                bodies.remove(&w.id)?
            } else {
                let there = !w.suppressed && !held.early.contains(&w.id) && held.put_aside(w.id).is_none();
                let built = held.built.get(&w.id).filter(|b| there && b.lost() == 0)?;
                built.beads.as_ref().ok()?.iter().map(|b| b.body.clone()).collect()
            };
            Some(CornerNeighbour { settings: w.settings.clone(), beads, made })
        };
        self.doc.welds.iter().filter(before).filter_map(neighbour).collect()
    }

    /// The beads made bodies (`weld.to_bodies`) that still are as they were made, where `world` has them, by their weld:
    /// metal a weld made after it does not lay again. Only those of welds made before weld `before`.
    pub(super) fn converted_beads(&self, before: u64, world: &ModelState) -> BTreeMap<u64, Vec<Body>> {
        let mut beads: BTreeMap<u64, Vec<Body>> = BTreeMap::new();
        let made: BTreeSet<u64> = self.doc.weld_bodies.iter().filter(|b| b.weld < before).map(|b| b.feature).collect();
        for body in world.bodies.iter().filter(|b| made.contains(&b.feature)) {
            if let Some(weld) = self.weld_copied_in(&body.name).filter(|w| takes_part(&w.settings)) {
                beads.entry(weld.id).or_default().push(body.body.clone());
            }
        }
        beads
    }

    /// Leave of each of `laid`, the beads of welds on `world` by the welds' ids, the metal it lays itself, for its
    /// mass: what a weld made before it lays there too is that one's, and a corner it turns to one is its own. The cuts
    /// the view holds are taken as they are; the others are made here, side by side.
    pub(crate) fn leave_shared(&self, laid: Vec<(u64, &mut BuiltWeld)>, world: &Arc<ModelState>) {
        let converted = self.converted_welds();
        let bodies = self.converted_beads(u64::MAX, world);
        let part = |id: u64| self.doc.welds.iter().any(|w| w.id == id && takes_part(&w.settings));
        let lays = |w: &&solidcraft_doc::weld::WeldRecord| {
            takes_part(&w.settings) && if converted.contains(&w.id) { bodies.contains_key(&w.id) } else { !w.suppressed }
        };
        // the beads of the welds, those asked for first, then what is built for them
        let mut others: BTreeMap<u64, Vec<Body>> = laid.iter().map(|(id, built)| (*id, built.bodies.clone())).collect();
        others.extend(bodies.iter().map(|(id, beads)| (*id, beads.clone())));
        let mut due: Vec<(u64, Against)> = Vec::new();
        for (id, built) in laid.iter().filter(|(id, _)| part(*id)) {
            let boxes: Vec<Aabb3> = built.bodies.iter().filter_map(|b| b.exact_bounds().ok()).collect();
            let mut earlier: Vec<(u64, Body)> = Vec::new();
            let mut corners: Vec<(u64, Corner)> = Vec::new();
            let settings = |id: u64| self.doc.welds.iter().find(|w| w.id == id).map(|w| deposited_only(&w.settings));
            for weld in self.doc.welds.iter().filter(lays).filter(|w| w.id < *id) {
                // (its beads lie at its parts: one whose parts all stand clear of these is not built for this)
                let far = |parts: Vec<Aabb3>| parts.iter().all(|p| boxes.iter().all(|b| apart(p, b, CLEAR_MM)));
                if !others.contains_key(&weld.id) && region(&weld.settings, world, &Ok(Vec::new())).is_some_and(far) {
                    continue;
                }
                let beads = others.entry(weld.id).or_insert_with(|| self.weld_laid_on(weld.id, world).map(|built| built.bodies).unwrap_or_default());
                let near = |bead: &&Body| bead.exact_bounds().is_ok_and(|b| boxes.iter().any(|own| !apart(own, &b, -TOUCH)));
                earlier.extend(beads.iter().filter(near).map(|bead| (weld.id, bead.clone())));
                let touch = |bead: &Body| bead.exact_bounds().is_ok_and(|b| boxes.iter().any(|own| !apart(own, &b, TOUCH)));
                if beads.iter().any(touch)
                    && let (Some(mine), Some(theirs)) = (settings(*id), settings(weld.id))
                {
                    let out = [*id, weld.id].iter().filter_map(|id| bodies.get(id)).flatten().cloned().collect();
                    corners.extend(corner_of(&mine, &theirs, beads.clone(), out).map(|corner| (weld.id, corner)));
                }
            }
            if earlier.is_empty() && corners.is_empty() {
                continue;
            }
            // (in the order the welds were made, as the view cuts them)
            earlier.sort_by_key(|(weld, _)| *weld);
            corners.sort_by_key(|(weld, _)| *weld);
            let (of, earlier) = earlier.into_iter().unzip();
            let corners = corners.into_iter().map(|(_, corner)| corner).collect();
            due.push((*id, Against { own: built.bodies.clone(), earlier, of, corners }));
        }
        let mut cuts: BTreeMap<u64, LessShared> = BTreeMap::new();
        if let Ok(held) = self.weld_beads.lock() {
            cuts.extend(due.iter().filter_map(|(id, against)| Some((*id, held.shared.kept(*id, against)?))));
        }
        due.retain(|(id, _)| !cuts.contains_key(id));
        let made = solidcraft_kernel::map_on_threads(&due, weld_workers(), |(_, against)| left_of(against, world));
        cuts.extend(due.iter().zip(made).filter_map(|((id, _), cut)| Some((*id, cut?))));
        for (id, built) in laid {
            if let Some(left) = cuts.remove(&id).and_then(|cut| cut.left) {
                built.bodies = left.into_iter().flatten().collect();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// What two flat fillets with legs `l` and `m` along two edges of an inside corner share: the integral of
    /// (l - t)(m - t) up to the smaller, l; L^3 / 3 where they are alike.
    fn two(l: f64, m: f64) -> f64 {
        let (l, m) = (l.min(m), l.max(m));
        l * l * m / 2.0 - l * l * l / 6.0
    }

    /// A flat fillet's leg for its throat.
    fn leg(a: f64) -> f64 {
        a * std::f64::consts::SQRT_2
    }

    fn boxed(s: &mut Session, name: &str, size: [f64; 3], corner: [f64; 3]) {
        let p = json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":"new","body_name":name});
        s.execute("solid.box", &p).unwrap();
    }

    /// A flat fillet of throat `a` along the edge of `part` through `at`.
    fn fillet(s: &Session, part: &str, at: [f64; 3], a: f64) -> Value {
        let index = s.world_state().unwrap().body(part).unwrap().body.nearest_edge(at.into(), 1e-6).unwrap().unwrap().0;
        json!({"weld_type":"fillet","face":"flat","size":{"a":a},"density":7850,"picks":{"line":[{"body":part,"index":index,"edge":at}]}})
    }

    /// Three plates in a box corner at (10, 10, 10), a weld a5 of its own along each inside edge: the floor's two 100
    /// long, 2500 mm3, the upright 80 long, 2000 mm3.
    fn box_corner() -> Session {
        let mut s = Session::default();
        boxed(&mut s, "Floor", [110.0, 110.0, 10.0], [0.0, 0.0, 0.0]);
        boxed(&mut s, "WallX", [110.0, 10.0, 80.0], [0.0, 0.0, 10.0]);
        boxed(&mut s, "WallY", [10.0, 100.0, 80.0], [0.0, 10.0, 10.0]);
        for (part, at) in [("WallX", [60.0, 10.0, 10.0]), ("WallY", [10.0, 60.0, 10.0]), ("WallY", [10.0, 10.0, 50.0])] {
            let weld = fillet(&s, part, at, 5.0);
            s.execute("weld.create", &weld).unwrap();
        }
        s
    }

    /// The volume each weld of the design draws among `bodies`.
    fn drawn(s: &Session, bodies: &[ModelBody]) -> Vec<f64> {
        let of = |id: u64| bodies.iter().filter(|b| s.weld_of_body(&b.name) == Some(id)).map(|b| b.body.volume_at(1e-9).unwrap()).sum();
        s.doc.welds.iter().map(|w| of(w.id)).collect()
    }

    /// The volume the weld list weighs each weld of the design by (7.85e-6 kg/mm3).
    fn weighed(s: &mut Session) -> Vec<f64> {
        let list: Value = serde_json::from_str(s.execute("weld.export", &json!({})).unwrap()["text"].as_str().unwrap()).unwrap();
        list["welds"].as_array().unwrap().iter().map(|w| w["mass_kg"].as_f64().unwrap() / 7850e-9).collect()
    }

    fn is(what: &str, got: &[f64], want: &[f64]) {
        let near = got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.02);
        assert!(near, "{what}: {got:?}, by hand {want:?}");
    }

    /// B42-4a: the box corner's three welds, 7000 mm3 each on its own. Each two share L^3 / 3 = 117.85, all three
    /// L^3 / 4 = 88.39, so the second lays 2382.15 and the third 1852.69: in the view, in a file opened again, built
    /// afresh, weighed (7.85e-6 kg/mm3) and as bodies. Each stays as long as it is, 80 and 100.
    #[test]
    fn welds_that_meet_in_a_corner_lay_their_metal_once_w591() {
        let l = leg(5.0);
        let want = [2500.0, 2500.0 - two(l, l), 2000.0 - 2.0 * two(l, l) + l * l * l / 4.0];
        let mut s = box_corner();
        is("as made", &drawn(&s, &s.weld_beads()), &want);
        {
            let mut held = s.weld_beads.lock().unwrap();
            held.built.clear();
            held.before.clear();
        }
        is("built afresh", &drawn(&s, &s.weld_beads()), &want);
        let bytes = s.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
        let (doc, model) = solidcraft_io::read_design_with_model(&bytes).unwrap();
        let opened = Session::opened(doc, model.as_ref());
        is("opened again", &drawn(&opened, &opened.weld_beads()), &want);

        is("weighed, in mm3", &weighed(&mut s), &want);
        let list: Value = serde_json::from_str(s.execute("weld.export", &json!({})).unwrap()["text"].as_str().unwrap()).unwrap();
        let told = |key: &str| list["welds"].as_array().unwrap().iter().map(|w| w[key].as_f64().unwrap()).collect::<Vec<_>>();
        is("their lengths", &told("joint_length_mm"), &[100.0, 100.0, 80.0]);

        let parts = s.world_state().unwrap().bodies.len();
        s.execute("weld.to_bodies", &json!({})).unwrap();
        let made: Vec<f64> = s.world_state().unwrap().bodies.iter().skip(parts).map(|b| b.body.volume_at(1e-9).unwrap()).collect();
        is("as bodies", &made, &want);
    }

    /// The first weld made a3 (legs l 4.243, 9 mm2, 900 mm3) shares l^2 L / 2 - l^3 / 6 = 50.91 with each of the others,
    /// l^3 / 12 less where all three meet: 2449.09 and 1875.78. Suppressed or deleted it leaves the others what they
    /// share, the second whole again; and an undo takes it back.
    #[test]
    fn a_later_weld_follows_the_earlier_one_it_meets_w591() {
        let (l, big) = (leg(3.0), leg(5.0));
        let alike = [2500.0, 2500.0 - two(big, big), 2000.0 - 2.0 * two(big, big) + big * big * big / 4.0];
        let smaller = [900.0, 2500.0 - two(l, big), 2000.0 - two(l, big) - two(big, big) + two(l, big) - l * l * l / 12.0];
        let without = [2500.0, 2000.0 - two(big, big)];
        let mut s = box_corner();
        let first = s.doc.welds[0].id;
        let mut edit = fillet(&s, "WallX", [60.0, 10.0, 10.0], 3.0);
        edit["replace"] = json!(first);
        s.execute("weld.create", &edit).unwrap();
        is("the first one smaller", &drawn(&s, &s.weld_beads()), &smaller);
        s.execute("edit.undo", &json!({})).unwrap();
        is("undone", &drawn(&s, &s.weld_beads()), &alike);
        s.execute("weld.suppress", &json!({"ids":[first],"suppressed":true})).unwrap();
        is("the first one suppressed", &drawn(&s, &s.weld_beads()), &[&[0.0][..], &without[..]].concat());
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("weld.delete", &json!({"id":first})).unwrap();
        is("the first one deleted", &drawn(&s, &s.weld_beads()), &without);
        s.execute("edit.undo", &json!({})).unwrap();
        is("back", &drawn(&s, &s.weld_beads()), &alike);
    }

    /// W60: the weld check tells of each weld that runs into one made before it, as information: the box corner's second
    /// leaves the first what the two share, l^3 / 3 = 117.85 mm3; the third as much, and the second what is not the first's
    /// already, l^3 / 3 - l^3 / 4 = 29.46. With the first deleted the third leaves the second all 117.85. Two fillets on
    /// either side of a stem, which meet nowhere, tell nothing.
    #[test]
    fn a_weld_that_runs_into_another_is_told_w953() {
        let told = |s: &mut Session| {
            let checked = s.execute("inspect.weld_check", &json!({"enabled": true})).unwrap();
            let rows = checked["findings"].as_array().unwrap().iter().filter(|f| f["rule"] == "runs_into");
            let row = |f: &Value| {
                assert_eq!(f["grade"], "ok", "{f}");
                let text = f["text"].as_str().unwrap();
                let into = text.split_once("runs into ").unwrap().1.split_once(',').unwrap().0;
                let much = text.split_once(": ").unwrap().1.split_once(" mm³").unwrap().0;
                format!("{} {into} {much}", f["number"].as_str().unwrap())
            };
            rows.map(row).collect::<Vec<_>>()
        };
        let mut s = box_corner();
        assert_eq!(told(&mut s), ["W2 W1 117.85", "W3 W1 117.85", "W3 W2 29.46"]);
        let first = s.doc.welds[0].id;
        s.execute("weld.delete", &json!({"id":first})).unwrap();
        assert_eq!(told(&mut s), ["W3 W2 117.85"]);

        let mut s = Session::default();
        boxed(&mut s, "Plate", [100.0, 60.0, 8.0], [0.0, 0.0, -8.0]);
        boxed(&mut s, "Stem", [100.0, 8.0, 40.0], [0.0, 26.0, 0.0]);
        for y in [26.0, 34.0] {
            let weld = fillet(&s, "Stem", [50.0, y, 0.0], 4.0);
            s.execute("weld.create", &weld).unwrap();
        }
        assert!(told(&mut s).is_empty());
    }

    /// The window draws the welds whole at once and cut when that is done beside it; then it draws the same world.
    /// A command that ties the welds' parts before it moves them does not wait for a cut.
    #[test]
    fn the_window_waits_for_no_cut_w591() {
        let s = box_corner();
        let cut = |s: &Session| s.weld_beads.lock().unwrap().shared.left.len();
        s.tie_welds_to_model();
        assert_eq!(cut(&s), 0);
        let world = s.world_state().unwrap();
        let first = s.with_weld_beads_soon(world.clone());
        is("at once", &drawn(&s, &first.bodies.to_vec()), &[2500.0, 2500.0, 2000.0]);
        for _ in 0..12_000 {
            if !s.weld_beads_building() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let shown = s.with_weld_beads_soon(world.clone());
        let l = leg(5.0);
        is("cut", &drawn(&s, &shown.bodies.to_vec()), &[2500.0, 2500.0 - two(l, l), 2000.0 - 2.0 * two(l, l) + l * l * l / 4.0]);
        assert!(!s.weld_beads_building() && cut(&s) == 2);
        assert!(Arc::ptr_eq(&s.with_weld_beads_soon(world), &shown));
    }

    /// B42-1's fillet a5 of 120 over two plates' flush butt weld crosses it and only touches it: 3000 mm3, both whole.
    #[test]
    fn a_fillet_over_a_flush_butt_weld_keeps_all_its_metal_w591() {
        let mut s = Session::default();
        boxed(&mut s, "PlateA", [59.5, 90.0, 10.0], [0.0, 0.0, 0.0]);
        boxed(&mut s, "PlateB", [59.5, 90.0, 10.0], [60.5, 0.0, 0.0]);
        boxed(&mut s, "Web", [120.0, 10.0, 50.0], [0.0, 40.0, 10.0]);
        let picks =
            [("PlateA", [59.5, 20.0, 10.0]), ("PlateB", [60.5, 20.0, 10.0])].map(|(part, at)| fillet(&s, part, at, 1.0)["picks"]["line"][0].clone());
        let butt = json!({"weld_type":"butt","groove":"square","face":"flat","size":{"h":1},"picks":{"groove":picks}});
        s.execute("weld.create", &butt).unwrap();
        let over = fillet(&s, "Web", [30.0, 40.0, 10.0], 5.0);
        s.execute("weld.create", &over).unwrap();
        is("the fillet", &drawn(&s, &s.weld_beads())[1..], &[3000.0]);
        assert!(s.weld_beads.lock().unwrap().shared.left.values().all(|(_, cut)| cut.left.is_none() && cut.refused == 0));
    }

    /// A move waits for no cut, which changes no part a weld ties; for beads out of date behind the cuts it does.
    #[test]
    fn a_move_waits_for_no_cut_but_for_a_bead_w591() {
        let s = box_corner();
        let _ = s.weld_beads();
        let set = |on: bool| {
            let mut held = s.weld_beads.lock().unwrap();
            (held.building, held.shared.cutting) = (on, on);
        };
        set(true);
        assert!(s.weld_beads_building() && !s.waits_for_weld_beads("solid.move"), "only cuts under way");
        s.keep_early_weld(s.doc.welds[0].id, Vec::new());
        s.weld_beads.lock().unwrap().before.clear();
        assert!(s.waits_for_weld_beads("solid.move"), "a bead to be built after them");
        set(false);
        let l = leg(5.0);
        is("built", &drawn(&s, &s.weld_beads()), &[2500.0, 2500.0 - two(l, l), 2000.0 - 2.0 * two(l, l) + l * l * l / 4.0]);
    }

    /// The box corner's first weld made a body lays its 2500 mm3 still: the others lay 2382.15 and 1852.69 as before,
    /// drawn and weighed. It is cut at none itself, whatever its builder does at a body beside a joint.
    #[test]
    fn a_weld_made_a_body_keeps_its_metal_w591() {
        let l = leg(5.0);
        let want = [2500.0, 2500.0 - two(l, l), 2000.0 - 2.0 * two(l, l) + l * l * l / 4.0];
        let mut s = box_corner();
        let _ = s.weld_beads();
        let ids: Vec<u64> = s.doc.welds.iter().map(|w| w.id).collect();
        let world = s.world_state().unwrap();
        {
            let mut held = s.weld_beads.lock().unwrap();
            let first: Vec<Body> = held.built.remove(&ids[0]).unwrap().beads.unwrap().iter().map(|b| b.body.clone()).collect();
            held.shared = Shared::default();
            assert!(held.share_metal(&ids, &BTreeMap::from([(ids[0], first)]), &s.doc.welds));
            let due = held.shared.due(&world).unwrap();
            assert_eq!(due.welds.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ids[1..].to_vec());
            let cuts = cut_now(&due).unwrap();
            let volumes = cuts.iter().map(|cut| cut.as_ref().unwrap().left.as_ref().unwrap()[0].as_ref().unwrap().volume_at(1e-9).unwrap());
            is("cut at the body", &volumes.collect::<Vec<_>>(), &want[1..]);
        }
        s.execute("weld.to_bodies", &json!({"ids":[ids[0]]})).unwrap();
        is("drawn beside it", &drawn(&s, &s.weld_beads()), &[0.0, want[1], want[2]]);
        is("weighed", &weighed(&mut s), &want);
    }

    /// B42-4b: a stem 100 x 8 welded along its front and at its end, a weld each. Alike (a5, legs L 7.0711) the later one
    /// runs on round the corner to the first, a quarter cone, pi L^3 / 12 = 92.56 mm3: 25 x 100 and 25 x 8 + 92.56, drawn,
    /// opened again and weighed. An a3 (9 mm2) after an a5, and an a5 after an a3: the a5 goes round at its full size and comes down
    /// beside the a3, over 3.2 of the end's 8 mm and over 7.0711 of the front's 100 (W246), and no step is told. By hand that
    /// is (l² + l Δ + 13/35 Δ²) / 2 - 9 = 7.485714 mm2 in the mean, with l = 3 √2 and Δ = 2 √2. (The corner grew from the one size to the
    /// other, 47.657741 mm3.) The first one a body, the corner stays; gone, it is bare.
    #[test]
    fn welds_that_meet_at_an_outside_corner_run_round_it_w622() {
        let cone = |a: f64| std::f64::consts::PI * leg(a) * leg(a) * leg(a) / 12.0;
        for (first, then) in [(5.0, 5.0), (5.0, 3.0), (3.0, 5.0)] {
            let what = |now: &str| format!("a{then} after a{first}, {now}");
            let mut s = Session::default();
            boxed(&mut s, "Plate", [200.0, 100.0, 10.0], [-100.0, -50.0, -10.0]);
            boxed(&mut s, "Stem", [100.0, 8.0, 40.0], [-50.0, -4.0, 0.0]);
            for (at, a) in [([0.0, -4.0, 0.0], first), ([50.0, 0.0, 0.0], then)] {
                let weld = fillet(&s, "Stem", at, a);
                s.execute("weld.create", &weld).unwrap();
            }
            let down = 7.485_714_286 * if first > then { 3.2 } else { leg(5.0) };
            let corner = if first == then { cone(then) } else { cone(5.0) + down };
            let want = [first * first * 100.0, then * then * 8.0 + corner];
            is(&what("drawn"), &drawn(&s, &s.weld_beads()), &want);
            let ids: Vec<u64> = s.doc.welds.iter().map(|w| w.id).collect();
            let steps =
                ids.iter().map(|id| s.weld_notices(*id).unwrap().iter().filter(|n| n.text().is_some_and(|t| t.contains("with a step"))).count());
            assert_eq!(steps.collect::<Vec<_>>(), [0, 0], "{}", what("told"));
            is(&what("weighed"), &weighed(&mut s), &want);
            let bytes = s.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
            let (doc, model) = solidcraft_io::read_design_with_model(&bytes).unwrap();
            let opened = Session::opened(doc, model.as_ref());
            is(&what("opened again"), &drawn(&opened, &opened.weld_beads()), &want);
            s.execute("weld.to_bodies", &json!({"ids":[ids[0]]})).unwrap();
            is(&what("the first one a body"), &drawn(&s, &s.weld_beads()), &[0.0, want[1]]);
            s.execute("edit.undo", &json!({})).unwrap();
            s.execute("weld.delete", &json!({"id":ids[0]})).unwrap();
            is(&what("the first one deleted"), &drawn(&s, &s.weld_beads()), &[then * then * 8.0]);
        }
    }

    /// The a5 along the stem's front and the a3 at its end, 72 mm3, with a post whose corner stands 2 mm off the stem's both
    /// ways: the corner between them, a quarter cone of 92.560060 mm3 and 3.2 mm of the way down (above), without the 22.144785 that lie in the post
    /// (integrated apart), no step.
    #[test]
    fn a_corner_between_two_sizes_stays_out_of_a_post_w622c() {
        let mut s = Session::default();
        boxed(&mut s, "Plate", [200.0, 100.0, 10.0], [-100.0, -50.0, -10.0]);
        boxed(&mut s, "Stem", [100.0, 8.0, 40.0], [-50.0, -4.0, 0.0]);
        boxed(&mut s, "Post", [10.0, 10.0, 40.0], [52.0, -16.0, 0.0]);
        for (at, a) in [([0.0, -4.0, 0.0], 5.0), ([50.0, 0.0, 0.0], 3.0)] {
            let weld = fillet(&s, "Stem", at, a);
            s.execute("weld.create", &weld).unwrap();
        }
        is("drawn", &drawn(&s, &s.weld_beads()), &[2500.0, 72.0 + 92.560_060 + 23.954_286 - 22.144_785]);
        let later = s.doc.welds[1].id;
        assert!(!s.weld_notices(later).unwrap().iter().any(|n| n.text().is_some_and(|t| t.contains("with a step"))));
    }

    /// W246: an a3 at the end of a stem 12 thick, 9 mm2 x 12, between two a5 along its sides, 25 mm2 x 100, in every order they can be made in.
    /// Each a5 goes round its corner, a quarter cone, and comes down over 2/5 of the 12 mm, so both have room there. Whoever lays them, the
    /// metal of the three together is the same by hand, and no step is told.
    #[test]
    fn a_short_side_between_two_larger_welds_has_room_for_both_w246() {
        let cone = std::f64::consts::PI * leg(5.0) * leg(5.0) * leg(5.0) / 12.0;
        let want = 2.0 * 2500.0 + 108.0 + 2.0 * (cone + 7.485_714_286 * 4.8);
        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let mut s = Session::default();
            boxed(&mut s, "Plate", [200.0, 100.0, 10.0], [-100.0, -50.0, -10.0]);
            boxed(&mut s, "Stem", [100.0, 12.0, 40.0], [-50.0, -6.0, 0.0]);
            for k in order {
                let (at, a) = [([0.0, -6.0, 0.0], 5.0), ([50.0, 0.0, 0.0], 3.0), ([0.0, 6.0, 0.0], 5.0)][k];
                let weld = fillet(&s, "Stem", at, a);
                s.execute("weld.create", &weld).unwrap();
            }
            let all: f64 = drawn(&s, &s.weld_beads()).iter().sum();
            assert!((all - want).abs() < 1e-2, "{order:?}: {all}, by hand {want}");
            let ids: Vec<u64> = s.doc.welds.iter().map(|w| w.id).collect();
            let corner = |n: &WeldNotice| n.text().is_some_and(|t| t.contains("corner"));
            assert!(!ids.iter().any(|id| s.weld_notices(*id).unwrap().iter().any(corner)), "{order:?}");
        }
    }

    /// How many corners weld `id` is told to leave bare.
    fn bare(s: &Session, id: u64) -> f64 {
        let told = s.weld_notices(id).unwrap().iter().filter_map(WeldNotice::text).find_map(|t| {
            let (_, rest) = t.split_once("(corners: ")?;
            rest.split_once(')')?.0.parse().ok()
        });
        told.unwrap_or(0.0)
    }

    /// Welds on the foot of a stem 100 x `thick` on a plate, one after the other: along the edge at each place, a5, flat and
    /// on the arrow side but for what is said with it. The volume each draws, and how many corners are told bare.
    fn on_stem(thick: f64, welds: &[([f64; 3], Value)]) -> (Vec<f64>, f64) {
        let mut s = Session::default();
        boxed(&mut s, "Plate", [200.0, 100.0, 10.0], [-100.0, -50.0, -10.0]);
        boxed(&mut s, "Stem", [100.0, thick, 40.0], [-50.0, -thick / 2.0, 0.0]);
        for (at, more) in welds {
            let mut weld = fillet(&s, "Stem", *at, 5.0);
            weld.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            s.execute("weld.create", &weld).unwrap();
        }
        let laid = drawn(&s, &s.weld_beads());
        let told: f64 = s.doc.welds.iter().map(|w| bare(&s, w.id)).sum();
        (laid, told)
    }

    /// The stem of [`welds_that_meet_at_an_outside_corner_run_round_it_w622`], legs L 7.0711, a quarter cone 92.56 mm3 at a
    /// corner. Welded on both sides, 2 x 2500, and at one end, 200, two corners lie between them, and the later weld turns
    /// both: 385.12, or 5185.12 where the sides come second. Both ends in one weld (both sides of an end): four, 770.25. The
    /// other side alone and an end: one. From/To over half the front, 1250, reaches one of two end welds: 492.56 for the
    /// two. None is told.
    #[test]
    fn a_corner_is_laid_on_both_sides_and_with_from_to_w622b() {
        let cone = std::f64::consts::PI * leg(5.0) * leg(5.0) * leg(5.0) / 12.0;
        let (front, end, far_end) = ([0.0, -4.0, 0.0], [50.0, 0.0, 0.0], [-50.0, 0.0, 0.0]);
        let (plain, both) = (json!({}), json!({"both_sides":true}));
        for (what, welds, want) in [
            ("both sides, an end", [(front, both.clone()), (end, plain.clone())], [5000.0, 200.0 + 2.0 * cone]),
            ("an end, both sides", [(end, plain.clone()), (front, both.clone())], [200.0, 5000.0 + 2.0 * cone]),
            ("both sides, both ends", [(front, both.clone()), (end, both)], [5000.0, 400.0 + 4.0 * cone]),
            ("the other side, an end", [(front, json!({"side":"other"})), (end, plain.clone())], [2500.0, 200.0 + cone]),
        ] {
            let (laid, told) = on_stem(8.0, &welds);
            is(&format!("{what}, {told} told"), &laid, &want);
            assert_eq!(told, 0.0, "{what}");
        }
        let (laid, told) = on_stem(8.0, &[(front, json!({"extent":[50, 50]})), (end, plain.clone()), (far_end, plain)]);
        is(&format!("From/To, {told} told"), &[laid[0], laid[1] + laid[2]], &[1250.0, 400.0 + cone]);
        assert_eq!(told, 0.0, "From/To");
    }

    /// The end of a stem 6 thick, shorter than the legs of 7.07, under a crowned face: the two welds lay what one weld along
    /// both joints does, and the end's has its corner: more than the flat 6 x 25 and the quarter cone, 150 + 92.56.
    #[test]
    fn a_crowned_fillet_shorter_than_its_leg_turns_its_corner_w622b() {
        let crowned = json!({"face":"convex","size":{"a":5,"h":0.5}});
        let (front, end) = ([0.0, -3.0, 0.0], [50.0, 0.0, 0.0]);
        let (laid, told) = on_stem(6.0, &[(front, crowned.clone()), (end, crowned)]);
        assert!(told == 0.0 && laid[1] > 150.0 + 92.56, "{told} told: {laid:?}");

        let mut s = Session::default();
        boxed(&mut s, "Plate", [200.0, 100.0, 10.0], [-100.0, -50.0, -10.0]);
        boxed(&mut s, "Stem", [100.0, 6.0, 40.0], [-50.0, -3.0, 0.0]);
        let mut one = fillet(&s, "Stem", front, 5.0);
        let more = fillet(&s, "Stem", end, 5.0)["picks"]["line"][0].clone();
        one["picks"]["line"].as_array_mut().unwrap().push(more);
        (one["face"], one["size"]) = (json!("convex"), json!({"a":5,"h":0.5}));
        s.execute("weld.create", &one).unwrap();
        is("as one weld", &[laid[0] + laid[1]], &drawn(&s, &s.weld_beads()));
    }

    /// Two lines of a sketch, 40 long, that turn away from the bead's side, a weld of legs 6 along each (18 mm2, 720 mm3):
    /// together what one weld along both lays, 1496.55 with the quarter cone, pi x 6^3 / 12 = 56.55, at the corner between them.
    #[test]
    fn welds_along_two_curves_of_a_sketch_run_round_their_corner_w622b() {
        let on_lines = |apart: bool| {
            let mut s = Session::default();
            let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
            let curves = [[[0, 0], [40, 0]], [[40, 0], [40, -40]]].map(|points| {
                let made = s.execute("sketch.line", &json!({"points":points})).unwrap();
                serde_json::from_value::<Vec<String>>(made["curves"].clone()).unwrap()
            });
            s.execute("sketch.finish", &json!({})).unwrap();
            for curves in if apart { curves.to_vec() } else { vec![curves.concat()] } {
                let weld = json!({"weld_type":"fillet","size":{"z":6},"face":"flat","path":{"sketch":sketch,"curves":curves}});
                s.execute("weld.create", &weld).unwrap();
            }
            let laid = drawn(&s, &s.weld_beads());
            let told: f64 = s.doc.welds.iter().map(|w| bare(&s, w.id)).sum();
            (laid, told)
        };
        let cone = std::f64::consts::PI * 216.0 / 12.0;
        is("one weld", &on_lines(false).0, &[1440.0 + cone]);
        let (laid, told) = on_lines(true);
        is(&format!("a weld each, {told} told"), &laid, &[720.0, 720.0 + cone]);
        assert_eq!(told, 0.0);
    }

    /// The panel's a5 at the stem's end, 200 mm3, with an a5 along its front in the design: shown with the corner, 292.56,
    /// as it is drawn once placed; its own beads stay whole for Done. With no other weld there is nothing to add, nor for
    /// the front one opened again: the end one, made later, turns that corner.
    #[test]
    fn the_preview_shows_the_corner_w622b() {
        let mut s = Session::default();
        boxed(&mut s, "Plate", [200.0, 100.0, 10.0], [-100.0, -50.0, -10.0]);
        boxed(&mut s, "Stem", [100.0, 8.0, 40.0], [-50.0, -4.0, 0.0]);
        let (front, end) = (fillet(&s, "Stem", [0.0, -4.0, 0.0], 5.0), fillet(&s, "Stem", [50.0, 0.0, 0.0], 5.0));
        let shown = |s: &Session, weld: &Value, editing: Option<u64>| {
            let _ = s.weld_beads();
            let (settings, world) = s.weld_preview_plan(weld).unwrap().unwrap();
            let beads = s.weld_preview(weld).unwrap();
            let among = s.corner_neighbours(&settings, editing, &world);
            preview_corners(&settings, &beads, &among, &world).map(|(beads, told)| {
                assert!(told.is_empty(), "{told:?}");
                beads.iter().map(|b| b.volume_at(1e-9).unwrap()).sum::<f64>()
            })
        };
        assert_eq!(shown(&s, &end, None), None, "alone");
        s.execute("weld.create", &front).unwrap();
        let want = 200.0 + std::f64::consts::PI * leg(5.0) * leg(5.0) * leg(5.0) / 12.0;
        is("shown", &[shown(&s, &end, None).unwrap()], &[want]);
        s.execute("weld.create", &end).unwrap();
        is("placed", &drawn(&s, &s.weld_beads()), &[2500.0, want]);
        assert_eq!(shown(&s, &front, Some(s.doc.welds[0].id)), None, "the first one opened");
    }

    /// The weld list takes the cuts the view holds: with the second weld's held as 2500 mm3, it weighs that. And beads'
    /// boxes are those kept with them, none measured anew while the window waits: one kept 3 mm too wide is taken so.
    #[test]
    fn what_is_known_of_the_beads_is_not_worked_out_again_w591() {
        let mut s = box_corner();
        let _ = s.weld_beads();
        let ids: Vec<u64> = s.doc.welds.iter().map(|w| w.id).collect();
        {
            let mut held = s.weld_beads.lock().unwrap();
            let first = held.shared.metal[0].beads[0].0.clone();
            held.shared.left.get_mut(&ids[1]).unwrap().1.left = Some(vec![Some(first)]);
        }
        let l = leg(5.0);
        is("as held", &weighed(&mut s), &[2500.0, 2500.0, 2000.0 - 2.0 * two(l, l) + l * l * l / 4.0]);

        let world = s.world_state().unwrap();
        let mut held = s.weld_beads.lock().unwrap();
        let kept = held.built.get_mut(&ids[2]).unwrap().region.as_mut().unwrap().last_mut().unwrap();
        kept.max.y += 3.0;
        let wide = kept.max.y;
        held.shared = Shared::default();
        assert!(held.share_metal(&ids, &BTreeMap::new(), &s.doc.welds));
        assert!((held.shared.metal[2].beads[0].1.max.y - wide).abs() < 1e-9);
        assert_eq!(held.shared.due(&world).unwrap().welds.len(), 2);
    }

    /// A weld the kernel could not cut is told so, once, and no longer once the metal is laid anew.
    #[test]
    fn a_cut_that_is_refused_is_told_w591() {
        let s = box_corner();
        let _ = s.weld_beads();
        let ids: Vec<u64> = s.doc.welds.iter().map(|w| w.id).collect();
        let told = |id: u64| s.weld_notices(id).unwrap().iter().filter(|n| n.text().is_some_and(|t| t.contains("could not be cut"))).count();
        assert_eq!([told(ids[1]), told(ids[2])], [0, 0]);
        s.weld_beads.lock().unwrap().shared.left.get_mut(&ids[1]).unwrap().1 = LessShared { refused: 1, ..LessShared::default() };
        assert_eq!([told(ids[1]), told(ids[2])], [1, 0]);
        let before = s.weld_beads_told();
        let mut held = s.weld_beads.lock().unwrap();
        assert!(held.share_metal(&ids[1..], &BTreeMap::new(), &s.doc.welds), "the first one gone");
        drop(held);
        assert!(told(ids[1]) == 0 && s.weld_beads_told() != before, "read again");
    }
}
