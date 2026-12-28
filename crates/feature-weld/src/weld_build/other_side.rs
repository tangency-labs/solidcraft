//! The other side's weld where it is a weld of its own (W62): which types the joint takes there, and
//! what is told where it is not laid (B29-U1, B29-U2).

use solidcraft_kernel::{Body, BoolOp, KernelError};

use super::{
    BuiltWeld, Result, WeldBuildRefusal, WeldNotice, arrow_side, both_over_root, build_weld, groove_shape_for, groove_shape_of, halves,
    in_plain_words, joints_between, lengths, mitre, no_other_side, not_twice, other_side_added, other_side_closed, picked, read_plate, side_paths,
    sides_in_passes, starting_at, t_cut_one_face,
};
use crate::weld::{WeldOtherSide, WeldPick, WeldSettings};
use crate::weld_fillet::openings::between;
use crate::weld_joints::JointKind;

/// Why the other side's own weld is not laid where the arrow side's runs all the way round: that one
/// is there on both sides.
pub(crate) const ONE_BEAD: &str = "the seam runs all the way round, so both sides are one bead";

/// Why it is not laid where the arrow side's weld leaves no room.
pub(super) const FILLED: &str = "the arrow side's weld already fills its place";

/// The weld types that can be laid as the other side's own weld of `s` on `parts`: what the Weld
/// panel offers there. A fillet where there is a corner, a butt weld where a groove or a gap is open
/// to that side, an edge weld at the plates' far ends, tacks where any of them can run. A spot, plug,
/// seam, stud or surfacing weld lies at a place of its own, which the arrow side's picks do not name:
/// it is a weld picked by itself. `None` where the other side has no weld of its own.
pub fn other_side_types(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<&'static str>> {
    let own = s.other_side.as_ref().filter(|_| s.both_sides && s.path.is_none())?;
    if let Some(types) = super::asked_whole(s, parts, other_side_types) {
        return types;
    }
    let fits = |weld_type: &str| {
        let asked = WeldSettings { other_side: Some(WeldOtherSide { weld_type: weld_type.to_owned(), ..own.clone() }), ..s.clone() };
        halves(&asked, parts).is_some_and(|(arrow, other)| takes(&arrow, &other, parts))
    };
    let mut types: Vec<&'static str> = ["fillet", "butt", "edge"].into_iter().filter(|weld_type| fits(weld_type)).collect();
    if !types.is_empty() {
        types.push("tack");
    }
    Some(types)
}

/// Whether the joint of `arrow` has a place for `other` on its other side ([`halves`]).
fn takes(arrow: &WeldSettings, other: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    // (a T cut from one face, with a joint of its own on each side: `other` was given its picks there)
    if other.side == "arrow" {
        return true;
    }
    match (arrow.weld_type.as_str(), other.weld_type.as_str()) {
        ("fillet", "fillet") | ("edge", "edge") => no_other_side(other, parts).is_none(),
        // (the root of a groove cut from the arrow side is welded from behind; a T cut from one face
        // has only its uncut face there)
        ("butt", "butt") => !t_cut_one_face(arrow, parts),
        // (between two parts: a fillet's two foot edges on one web are no seam of that web)
        ("fillet", "butt") => open_behind(groove_between(other, parts)),
        (_, "butt") => open_behind(groove_shape_of(other, parts)),
        (_, "fillet") => {
            let Ok((pair, joints, _)) = joints_between(other, parts, Some(JointKind::InsideCorner), "a fillet needs a corner of two parts") else {
                return false;
            };
            // (two plates end to end, their bevels meeting at the root: a groove, no corner)
            let end_to_end = read_plate(pair[0], pair[1]).is_some() && read_plate(pair[1], pair[0]).is_some();
            !joints.is_empty() && !end_to_end
        }
        _ => false,
    }
}

/// Whether a groove of `shape` is open to both sides.
fn open_behind(shape: Option<&str>) -> bool {
    matches!(shape, Some("square" | "x" | "k" | "uu" | "jj"))
}

/// The groove between the parts the picks of `s` name, as [`groove_shape_for`] reads it.
fn groove_between(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<&'static str> {
    let groove = picked(s, "groove", parts).ok()?;
    let picks: Vec<(&str, usize, bool, [f64; 3])> = groove.iter().filter_map(|p| Some((parts.get(p.part)?.0, p.index, p.edge, p.at?))).collect();
    groove_shape_for(parts, &picks)
}

/// Whether `n` says the other side is not built.
pub(super) fn lost(n: &WeldNotice) -> bool {
    matches!(n, WeldNotice::OtherSideNotBuilt { .. })
}

/// Whether `n` says the arrow side is not built.
pub(super) fn arrow_lost(n: &WeldNotice) -> bool {
    matches!(n, WeldNotice::ArrowSideNotBuilt { .. })
}

/// Whether `why` says that a weld does not fit a joint that is there: a gap past the standard's limit, a size too large, a
/// bead the kernel does not make. The weld's other side is laid all the same then (Q135, W560). Picks that name no place, no
/// such joint, a missing size and a kernel call that was stopped are none: they refuse the whole weld.
pub(super) fn does_not_fit(why: &WeldBuildRefusal) -> bool {
    use crate::weld_edge::EdgeRefusal as Edge;
    use crate::weld_fillet::FilletRefusal as Fillet;
    use crate::weld_fillet_apart::FilletRefusal as Apart;
    use crate::weld_flare::FlareRefusal as Flare;
    use crate::weld_groove::GrooveRefusal as Groove;
    use crate::weld_groove_bent::BentRefusal as Bent;
    use crate::weld_groove_revolved::RevolvedRefusal as Revolved;
    use crate::weld_tack::TackRefusal as Tack;
    use WeldBuildRefusal as Why;
    let answered = |failure: &KernelError| !matches!(failure, KernelError::Stopped(_) | KernelError::Heal(_));
    match why {
        Why::TooFarApart { .. } | Why::NotchTooWide { .. } | Why::TooLarge { .. } | Why::LegTooLarge { .. } => true,
        // (a face with no room for any leg is no corner)
        Why::FilletApart(Apart::LegPastFace { fits, .. }) => fits.is_some(),
        Why::FilletApart(Apart::GapPastStandard { .. } | Apart::GapGrowsPast { .. } | Apart::Fill { .. }) => true,
        Why::Edge(Edge::GapTooWide { .. } | Edge::EndsApart { .. } | Edge::CrownTooLarge { .. } | Edge::ConcaveTooDeep { .. }) => true,
        Why::Tack(Tack::Gap { gap, .. }) => *gap > 0.0,
        Why::Groove(groove) | Why::Bent(Bent::Groove(groove)) | Why::Revolved(Revolved::Groove(groove)) => match groove {
            Groove::RootOpeningPastLimit { .. } | Groove::LegPastFace { .. } | Groove::Fill { .. } => true,
            Groove::Kernel(failure) => answered(failure),
            _ => false,
        },
        Why::Kernel(failure)
        | Why::Fillet(Fillet::Kernel(failure))
        | Why::FilletApart(Apart::Kernel(failure))
        | Why::Edge(Edge::Kernel(failure))
        | Why::Tack(Tack::Kernel(failure))
        | Why::Flare(Flare::Kernel(failure)) => answered(failure),
        _ => false,
    }
}

/// Whether the two sides `arrow` and `other` are one bead: on a mitre whose seam closes on itself.
pub(super) fn one_bead(arrow: &WeldSettings, other: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    matches!(other.weld_type.as_str(), "edge" | "butt") && mitre::one_ring(arrow, parts)
}

/// The butt weld `s` right through a square gap, its `sides` (the arrow side, the other one) each with a face of its own and
/// one of them hollow: one bead, as one alike on both sides is ([`super::butt`]). A side at a time, each bead filled the
/// whole gap, flat at its back, and the other one's hollow with it (W977). `None` for any other weld and joint, and where
/// that bead does not build: a side at a time, each clear of the other's hollow ([`hollows_kept`]).
pub(super) fn hollow_through(s: &WeldSettings, sides: [&WeldSettings; 2], parts: &[(&str, &Body)]) -> Option<BuiltWeld> {
    let hollow = |side: &WeldSettings| side.face == "concave" && !side.blend_toes;
    let whole = |side: &WeldSettings| {
        let plain = side.weld_type == "butt" && side.penetration != "partial" && !side.add_fillet && side.root == "as_welded";
        plain && !super::wants_passes(side)
    };
    // (the same lengths on both are cut from the one bead)
    let [arrow, other] = sides;
    if s.staggered || arrow.spans != other.spans || arrow.extent != other.extent {
        return None;
    }
    if !(sides.into_iter().any(hollow) && sides.into_iter().all(whole) && s.sections.is_empty()) || groove_shape_of(s, parts) != Some("square") {
        return None;
    }
    let s = WeldSettings { all_around: false, root: "as_welded".to_owned(), ..s.clone() };
    // (a relief's corner and the open seam over a folded one are filled by their own builders)
    if super::corner_fill::square_run(&s, parts).is_some() || super::corner_fill::rip_alone(&s, parts).is_some() {
        return None;
    }
    let laid = |s: &WeldSettings, parts: &[(&str, &Body)]| -> Option<BuiltWeld> {
        // (so are a tab's slot, a mitre's seam and a hollow section's walls)
        if !super::round_groove::butt_slots(parts, &picked(s, "groove", parts).ok()?).0.is_empty() {
            return None;
        }
        if mitre::butt_on_seam(s, parts).or_else(|| super::leaning::butt(s, parts)).or_else(|| super::hollow::butt(s, parts)).is_some() {
            return None;
        }
        let mut built = super::butt_from(s, parts, false, true).and_then(|built| super::butt_to_stretch(s, parts, built)).ok()?;
        super::butt_extent(s, parts, &mut built).ok()?;
        Some(built)
    };
    if let Some(built) = laid(&s, parts) {
        return Some(built);
    }
    // a seam between two ends of one part: between its halves, as [`super::build_any`] has it
    let at_seam = super::seam::seam_picks(&s, parts);
    let s = at_seam.as_ref().unwrap_or(&s);
    let (name, halves, split) = super::one_part_halves(s, parts)?;
    if super::notch_fill(s, parts, None, false).is_some() || super::slit_fill(s, parts, true).is_some() {
        return None;
    }
    let mut all: Vec<(&str, &Body)> = parts.iter().copied().filter(|(n, _)| *n != name).collect();
    all.extend(halves.iter().map(|(n, b)| (n.as_str(), b)));
    laid(&split, &all)
}

/// Cuts `beads`, the arrow side's and the other side's of the butt weld `s` in a square gap, its `sides`, clear of the hollow of
/// the other one's Concave face: each fills the gap past its own face, and that hollow with it, where [`hollow_through`] lays no
/// one bead (lengths, passes, partial penetration, round tubes). Whether either side has such a hollow.
pub(super) fn hollows_kept(s: &WeldSettings, sides: [&WeldSettings; 2], parts: &[(&str, &Body)], beads: [&mut Vec<Body>; 2]) -> bool {
    let hollow = |side: &WeldSettings| side.weld_type == "butt" && side.face == "concave" && !side.blend_toes && !side.add_fillet;
    let butts = sides.into_iter().all(|side| side.weld_type == "butt") && sides.into_iter().any(hollow);
    if !butts || (s.groove != "square" && groove_shape_of(s, parts) != Some("square")) {
        return false;
    }
    let [arrow, other] = sides.map(|side| if hollow(side) { hollows(side, parts) } else { Vec::new() });
    let [near, far] = beads;
    clear_of(near, &other);
    clear_of(far, &arrow);
    !arrow.is_empty() || !other.is_empty()
}

/// The hollows under the Concave face of the butt weld `side`: what its bead with a flat face has more.
fn hollows(side: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<Body> {
    let laid = |face: &str| {
        let plain = WeldSettings { face: face.to_owned(), passes_shown: false, pass_height: None, ..side.clone() };
        lengths::build(&plain, parts, None, false).map_or_else(|_| Vec::new(), |(built, _)| built.bodies)
    };
    let hollowed = laid("concave");
    if hollowed.is_empty() {
        return Vec::new();
    }
    let left = |body: Body| hollowed.iter().try_fold(body, |rest, bead| solidcraft_kernel::boolean(&rest, bead, BoolOp::Cut).ok().flatten());
    laid("flat").into_iter().filter_map(left).collect()
}

/// `beads` with the room of `hollows` left out. One the kernel does not cut stays as it is.
fn clear_of(beads: &mut Vec<Body>, hollows: &[Body]) {
    for hollow in hollows {
        let cut = |bead: Body| {
            if super::boxes_beyond(&bead, hollow, -1e-6) {
                return Some(bead);
            }
            solidcraft_kernel::boolean(&bead, hollow, BoolOp::Cut).unwrap_or(Some(bead))
        };
        *beads = std::mem::take(beads).into_iter().filter_map(cut).collect();
    }
}

/// The other side's weld `far` where the arrow side does not fit (`why`), told so; `why` where that side is not laid either.
pub(super) fn laid_alone(far: Result<BuiltWeld>, why: WeldBuildRefusal) -> Result<BuiltWeld> {
    match far {
        Ok(mut far) if !far.bodies.is_empty() && !far.notices.iter().any(lost) => {
            as_behind(far.notices.iter_mut());
            far.notices.push(WeldNotice::ArrowSideNotBuilt { why: in_plain_words(&why) });
            Ok(far)
        }
        _ => Err(why),
    }
}

/// `laid`, the weld `s` as built; where it is alike on both sides and only its arrow side does not fit, the other side
/// ([`laid_alone`]).
pub(super) fn or_behind(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    laid: Result<(BuiltWeld, Option<WeldPick>)>,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let whole = match laid {
        Err(why) if s.both_sides && s.other_side.is_none() && !s.all_around && does_not_fit(&why) => why,
        laid => return laid,
    };
    let Some((arrow, other)) = s.sides_alone().filter(|(arrow, other)| !one_bead(arrow, other, parts)) else { return Err(whole) };
    // (what refused the two may be the other side's)
    match build_weld(&arrow, parts) {
        Err(why) if does_not_fit(&why) => Ok((laid_alone(build_weld(&other, parts), why)?, None)),
        _ => Err(whole),
    }
}

/// Why the lengths of a butt weld on both sides are not staggered on a groove cut from one side.
const ONE_WAY: WeldBuildRefusal = WeldBuildRefusal::WrongJoint(
    "this groove is cut from one side, and its other side's weld is a run on the root of these lengths, so they cannot be staggered: \
     turn Staggered off, or give the other side a weld of its own",
);
/// Why they are not on a mitre whose seam closes on itself.
const ONE_RING: WeldBuildRefusal = WeldBuildRefusal::WrongJoint(
    "the seam of this mitre runs all the way round, so both sides are one bead and its lengths cannot be staggered: turn Staggered off",
);
/// Why there are none on the other side of two parts that have none at one level: its lengths would lie between the arrow side's.
const NO_BACK: WeldBuildRefusal =
    WeldBuildRefusal::WrongJoint("the two parts have no common other side at this joint, one is solid or much deeper there");
/// Told where the other side's lengths lost metal to the arrow side's.
const CUT_BACK: &str =
    "The other side's lengths run into the arrow side's, which fill the groove there: they are cut back to the room between those.";

/// Two places on the path of the weld `told` of, less than half of it apart, in the order its lengths run.
pub(super) fn way_round(told: &[WeldNotice]) -> Option<[[f64; 3]; 2]> {
    let path = side_paths(told).first().copied()?;
    let one = told.iter().find_map(|n| if let WeldNotice::Sections { sections, .. } = n { sections.first() } else { None })?;
    let ([a, b], [from, to]) = (one.ends, one.along);
    Some(if to - from > 0.5 * path { [b, a] } else { [a, b] })
}

/// The way round of each path of the weld `told` of that has a length on it ([`way_round`]), in the order they are laid.
pub(super) fn ways_round(told: &[WeldNotice]) -> Option<Vec<crate::weld_fillet::PathWay>> {
    let apart = told.iter().find_map(|n| if let WeldNotice::JointPaths { lengths, .. } = n { Some(lengths.clone()) } else { None });
    let paths = apart.or_else(|| Some(vec![*side_paths(told).first()?]))?;
    let rows = told.iter().filter_map(|n| if let WeldNotice::Sections { sections, .. } = n { Some(sections) } else { None });
    let laid: Vec<_> = rows.flatten().collect();
    let (mut out, mut start) = (Vec::new(), 0.0);
    for path in paths {
        // (`along` runs on over the paths)
        let on = |middle: f64| start <= middle && middle < start + path;
        if let Some(one) = laid.iter().find(|p| on(0.5 * (p.along[0] + p.along[1]))) {
            let ([a, b], [from, to]) = (one.ends, one.along);
            out.push(if to - from > 0.5 * path { ([b, a], (to - start) / path) } else { ([a, b], (from - start) / path) });
        }
        start += path;
    }
    (!out.is_empty()).then_some(out)
}

/// Told where the paths that the notices of a weld's two sides, `near` and `far`, tell of are not as long as each other:
/// staggered at one pitch, a length on one side comes to lie opposite one on the other (the same pitch on both: his
/// ruling, 24 Dec).
pub(super) fn drift_told(near: &[WeldNotice], far: &[WeldNotice]) -> Option<WeldNotice> {
    let path = |told: &[WeldNotice]| side_paths(told).first().copied();
    let (arrow, other) = path(near).zip(path(far))?;
    ((arrow - other).abs() > lengths::ALONG).then(|| {
        WeldNotice::Curved(format!(
            "The weld's path is {arrow:.1} mm long on the arrow side and {other:.1} mm on the other: at the same pitch on both, the staggered \
             lengths do not stay opposite the gaps all the way."
        ))
    })
}

/// The butt weld `s` with its lengths staggered ([`WeldSettings::staggered_butt`]; ISO 2553:2019 3.11.2, C.2.3; AWS
/// A2.4:2012 7.5.4), and the start they are laid from: each side of the groove filled in its own lengths, the other side's
/// half a pitch on from the same end and the same way round, cut back where the arrow side's already fill. The pitch is
/// each side's own (AWS A2.4:2012 7.5.1), so round a tube the two rows drift apart: told.
///
/// # Errors
/// [`WeldBuildRefusal::WrongJoint`] where the two sides are no two beads; the arrow side's builder's.
pub(super) fn staggered(s: &WeldSettings, parts: &[(&str, &Body)], curved: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let Some((arrow, mut other)) = s.sides_alone() else { return Err(ONE_WAY) };
    if t_cut_one_face(&arrow, parts) || other_side_closed(&other, parts) {
        return Err(ONE_WAY);
    }
    if one_bead(&arrow, &other, parts) {
        return Err(ONE_RING);
    }
    let (mut built, start) = lengths::build(&arrow, parts, None, curved)?;
    both_over_root(s, &mut built);
    let (near, laid) = (built.notices.len(), built.bodies.len());
    other.staggered = true;
    other.near_way = way_round(&built.notices);
    // (laid on the arrow side for want of another, they would close its gaps)
    let mut far = match no_other_side(&other, parts) {
        Some(why) => Err(WeldBuildRefusal::WrongJoint(why)),
        None => lengths::build(&starting_at(&other, start.as_ref()), parts, None, curved).map(|(far, _)| far),
    };
    if far.as_ref().is_ok_and(|far| arrow_side::laid_there(&far.notices)) {
        far = Err(NO_BACK);
    }
    if let Ok(far) = &mut far {
        sides_in_passes(&mut built.notices, &mut far.notices);
    }
    let drift = far.as_ref().ok().and_then(|far| drift_told(&built.notices, &far.notices));
    let metal = |bodies: &[Body]| -> f64 { bodies.iter().filter_map(|b| b.volume_at(1e-6)).sum() };
    let asked = far.as_ref().map_or(0.0, |far| metal(&far.bodies));
    other_side_added(&mut built, far, true);
    let left = metal(built.bodies.get(laid..).unwrap_or_default());
    if !built.notices.iter().skip(near).any(lost) {
        if built.bodies.len() == laid {
            built.notices.push(WeldNotice::OtherSideNotBuilt { why: FILLED.to_owned() });
        } else if left < asked * (1.0 - 1e-3) {
            built.notices.push(WeldNotice::Curved(CUT_BACK.to_owned()));
        }
    }
    as_behind(built.notices.iter_mut().skip(near));
    built.notices.extend(drift.filter(|_| built.bodies.len() > laid));
    Ok((built, start))
}

/// The notices `told` of a weld built by itself as the other side's: the Weld panel edits its lengths there.
pub(super) fn as_behind<'a>(told: impl Iterator<Item = &'a mut WeldNotice>) {
    for notice in told {
        if let WeldNotice::TacksLaid { asked, there } = notice {
            asked.swap(0, 1);
            there.swap(0, 1);
        }
        if let WeldNotice::Sections { sections, .. } = notice {
            sections.iter_mut().for_each(|p| p.other_side = true);
        }
        if let WeldNotice::Pieces { pieces, .. } = notice {
            pieces.iter_mut().for_each(|p| p.placed.other_side = true);
        }
    }
}

/// The other side's own weld `far`, as built from `other`, without the tacks its builder laid on the
/// arrow side for want of a joint behind (it says so in a notice).
pub(super) fn behind_only(other: &WeldSettings, parts: &[(&str, &Body)], far: Result<BuiltWeld>) -> Result<BuiltWeld> {
    let far = far?;
    if other.weld_type != "tack" || !far.notices.iter().any(lost) {
        return Ok(far);
    }
    let why: Vec<WeldNotice> = far.notices.iter().filter(|n| lost(n)).take(1).cloned().collect();
    let front = WeldSettings { side: "arrow".into(), ..other.clone() };
    let mut front = lengths::build(&front, parts, None, false)?.0;
    let sections = far.notices.iter().filter_map(|n| if let WeldNotice::Sections { sections, .. } = n { Some(sections) } else { None });
    let places: Vec<[[f64; 3]; 2]> = sections.flatten().filter(|tack| !tack.skip).map(|tack| tack.ends).collect();
    let all = far.bodies.clone();
    let Some(mut far) = not_twice(&mut front, far) else { return Ok(BuiltWeld { bodies: Vec::new(), notices: why }) };
    // the symbol and the weld list count the ones that are left
    let lies =
        |beads: &[Body], [a, b]: [[f64; 3]; 2]| [a, between([a, b], 0.5), b].into_iter().any(|p| lengths::off_bead(beads, p) <= lengths::ALONG);
    let dropped = places.iter().filter(|&&place| lies(&all, place) && !lies(&far.bodies, place)).count();
    match far.notices.iter_mut().find_map(|n| if let WeldNotice::TacksLaid { there, .. } = n { Some(there) } else { None }) {
        Some(there) => there[0] = there[0].saturating_sub(dropped),
        None if dropped > 0 => far.notices.push(WeldNotice::TacksLaid { asked: [places.len(), 0], there: [places.len() - dropped, 0] }),
        None => {}
    }
    // some of the joints have an other side: their tacks are laid
    for notice in far.notices.iter_mut().filter(|n| lost(n)) {
        *notice = WeldNotice::Curved("The other side's tacks are left out where the parts have no joint on that side.".to_owned());
    }
    Ok(far)
}
