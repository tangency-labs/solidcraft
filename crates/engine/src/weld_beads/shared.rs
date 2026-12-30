//! Metal that welds of their own would lay twice where they meet in a corner or cross each other (Q3, B42-4): the
//! weld made first lays it. Each weld's beads are built and kept whole, as if it were alone; what the view draws,
//! `weld.to_bodies` copies and `weld.export` weighs is each weld's less the whole beads of those before it. So the
//! result depends on the order the welds were made in, never on the order they are built in, and an edit cuts anew
//! only the welds whose own beads, or a neighbour's before it, are other solids now. A weld made a body
//! (`weld.to_bodies`) keeps its place among them. Where two fillets end at an outside corner of a part, bare between
//! them, the later one runs on round it to the other ([`turned`]).

use super::{Aabb3, Building, Built, WeldBeads, apart, build, cut_short, shape_of};
use crate::Session;
use solidcraft_doc::kernel::Body;
use solidcraft_doc::weld::{WeldRecord, WeldSettings};
use solidcraft_doc::weld_build::{LessShared, TOUCH, WeldNotice, end_corners, joints_laid, less_shared, round_corner, smooth_corners, still_bare};
use solidcraft_doc::weld_follow::{follow_picks, weld_workers};
use solidcraft_doc::{ModelBody, ModelState};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// Whether the metal welds share is worked out at all. Off: nothing draws, weighs or copies what is left of a weld
/// yet, so each weld is whole, as its preview then is. The part of the weld work that reads the cuts turns it on,
/// and brings the tests of what they leave.
pub(super) const ON: bool = false;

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
    #[expect(dead_code, reason = "called from the later weld parts")]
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
    #[expect(dead_code, reason = "called from the later weld parts")]
    pub(super) fn told(&self, id: u64, beads: &[ModelBody]) -> Vec<WeldNotice> {
        self.left.get(&id).filter(|(of, _)| same(&of.own, beads)).map(|(_, cut)| told_of(cut)).unwrap_or_default()
    }

    /// The cut kept for weld `id`, where it is `against`'s.
    #[expect(dead_code, reason = "called from the later weld parts")]
    fn kept(&self, id: u64, against: &Against) -> Option<LessShared> {
        self.left.get(&id).filter(|(of, _)| of.is(against)).map(|(_, cut)| cut.clone())
    }

    /// Whether anything is [`Shared::told`].
    fn tells(&self) -> bool {
        self.left.values().any(|(_, cut)| cut.refused > 0 || cut.steps > 0 || cut.bare > 0)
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
            let near = metal.iter().zip(&boxes).take(n).filter(|&(_, other)| cross(around, other)).flat_map(|(other, _)| &other.beads);
            let earlier: Vec<Body> = near.filter(|(_, b)| laid.beads.iter().any(|(_, a)| cross(a, b))).map(|(bead, _)| bead.clone()).collect();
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
            let against = Against { own: laid.beads.iter().map(|(bead, _)| bead.clone()).collect(), earlier, corners };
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
            let built = self.built.get(id).filter(|b| b.failed.is_none() && takes_part(&b.settings))?;
            let there = !self.early.contains(id);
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
    solidcraft_kernel::kernel_thread("weld-beads").spawn(all).is_ok()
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
    let cut = left_of(&Against { own: beads.to_vec(), earlier: Vec::new(), corners }, world);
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
        if !ON || settings.weld_type != "fillet" {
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
                let there = !w.suppressed && !held.early.contains(&w.id);
                let built = held.built.get(&w.id).filter(|b| there && b.failed.is_none())?;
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Three plates in a box corner, a flat a5 of its own along each inside edge: 25 mm2 x 100, 100 and 80 long. While
    /// nothing reads the cuts each is drawn whole, none is made for it, and the preview of a weld looks at no other.
    #[test]
    fn welds_that_meet_are_whole_and_nothing_is_cut_for_them() {
        let mut s = Session::default();
        for (name, [l, w, h], corner) in [
            ("Floor", [110.0, 110.0, 10.0], [0.0, 0.0, 0.0]),
            ("WallX", [110.0, 10.0, 80.0], [0.0, 0.0, 10.0]),
            ("WallY", [10.0, 100.0, 80.0], [0.0, 10.0, 10.0]),
        ] {
            s.execute("solid.box", &json!({"length":l,"width":w,"height":h,"corner":corner,"operation":"new","body_name":name})).unwrap();
        }
        for (part, at) in [("WallX", [60.0, 10.0, 10.0]), ("WallY", [10.0, 60.0, 10.0]), ("WallY", [10.0, 10.0, 50.0])] {
            let index = s.world_state().unwrap().body(part).unwrap().body.nearest_edge(at.into(), 1e-6).unwrap().unwrap().0;
            let line = json!([{"body":part,"index":index,"edge":at}]);
            s.execute("weld.create", &json!({"weld_type":"fillet","face":"flat","size":{"a":5},"picks":{"line":line}})).unwrap();
        }
        let bodies = s.weld_beads();
        for (weld, want) in s.doc.welds.iter().zip([2500.0, 2500.0, 2000.0]) {
            let own = bodies.iter().filter(|b| s.weld_of_body(&b.name) == Some(weld.id));
            let volume: f64 = own.map(|b| b.body.volume_at(1e-9).unwrap()).sum();
            assert!((volume - want).abs() < 0.02, "weld {}: {volume}, by hand {want}", weld.id);
        }
        assert!(s.weld_beads.lock().unwrap().shared.left.is_empty(), "a cut nothing reads");
        assert!(s.corner_neighbours(&s.doc.welds[2].settings, None, &s.world_state().unwrap()).is_empty());
    }
}
