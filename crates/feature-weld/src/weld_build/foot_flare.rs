//! The flare-bevel under the flat end of a round bar or tube that stands over a round of the other part: a tube
//! on a box section as wide as itself, where the box's rounded edges fall away beside it, or a bar sawn off
//! square against a round post. `weld_flare` wants a straight wall or a whole bar lying along a flat, and refuses
//! these. The bead fills the stretch where a fillet round the foot stops ([`super::partly_off`], [`super::sawn`])
//! and ends against that fillet's two ends. The parts are only read. The solid is [`FootChannel`]'s.
//!
//! A butt weld does not know the size of the fillet beside it, which decides where that one stops in an ISO
//! document: it goes by a throat of its own where it has one, else by the size a new fillet opens with.
//!
//! A tube may be wider than its box ([`wide`]): beside it the bead runs from the tube's rim to where the box's
//! corner ends in its side. No clause draws that: it is carried on from EN 1090-2:2008+A1:2011 Figure E.5, a box
//! brace as wide as its chord. It holds as long as the tube's wall stands over the corner; past that its bore is open
//! beside the box
//! ([`BORE_OPEN`]).
//!
//! Under a solid bar wider than its box, however wide, the bead ends flush with the box's side and the rim stays bare
//! (AlexanderMech, 24 Dec 2026). The groove's depth `s` is measured from that plane: ISO 2553:2019 Table 6 No. 1.7 draws it
//! so for a box's corner on a wall that runs on past it, and AWS D1.1:2025 4.5.1.4 rates such a weld as filled flush.
//!
//! The same holds on a round post, where the post is widest. Off the middle of a post both sides are built, the far one as long
//! as the gap there passes the limit beyond the bar's middle ([`FAR_OFF`]). A bar or tube may lean along the round, its end cut
//! to lie on it: its rim is then that of one standing straight, drawn out along the round.
//!
//! It may stand off the round by less than the gap a fillet bridges: the bead then fills that gap too, in to the line where the
//! two are nearest or to a tube's bore. Farther off it is refused with both numbers.
//!
//! Not here (refused as before): one leaning across the round, a bevelled or coped end. A concave face
//! and blended toes are laid flat or plain, and told, as beside every round.

use std::f64::consts::TAU;

use cad_geom::foot_channel::{FootChannel, Patch, Place, SAME, Skin, bore_open};
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{
    Body, Contour, EdgeSpec, FaceSpec, FillFailure, FillOptions, FillSide, KernelError, SurfSpec, edge_circle, sew_touching_traced,
};

use super::crossing::Bar;
use super::sawn::{same_axis, skin};
use super::{
    GAP_SLACK, Picked, Result, TOUCH, WeldBuildRefusal, WeldNote, WeldNotice, arr, cross, dot, fillet_leg, fillet_throat, on_face, plate_thickness,
    run_length, side_by_side, vadd, vscale, vsub, vunit, wants_passes,
};
use crate::weld::WeldSettings;
use crate::weld_flare::FlareRefusal;
use crate::weld_joints::{DEFAULT_REACH_MM, max_gap};

type P3 = [f64; 3];

/// Two directions square to each other, or along one line.
const IN_LINE: f64 = 1e-6;
/// The throat a new fillet opens with (`weld.create`, the Weld panel).
const OPENING_THROAT: f64 = 3.0;

/// The joint has no stretch for a flare-bevel.
const NO_CHANNEL: WeldBuildRefusal =
    WeldBuildRefusal::WrongJoint("the gap beside this foot stays within what a fillet bridges, all the way round: weld it with a fillet");

/// The bead's faces do not close to a solid.
const NOT_LAID: WeldBuildRefusal = WeldBuildRefusal::WrongJoint(
    "the flare-bevel beside the foot of this bar or tube cannot be built here. Weld round the foot with a fillet, and where that stops lay a \
     floating Butt along a sketch line",
);

/// The far side of a bar well off the middle of a post gapes from before the bar's own middle on.
const FAR_OFF: WeldBuildRefusal = WeldBuildRefusal::WrongJoint(
    "this bar stands so far off the middle of the round part that its far side is open nearly all the way across: cope the bar to the round \
     part, or set it nearer the middle, and weld it with a fillet",
);

/// The tube's wall stands wholly out past the side of the box.
const BORE_OPEN: WeldBuildRefusal = WeldBuildRefusal::WrongJoint(
    "this tube is too wide for the part it stands on: its wall stands out past that part's side, so beside the rounded edge its bore is open \
     and there is nothing to weld it to. Use a tube whose wall stands over the part",
);

/// A bar's flat end: where its axis meets it, the way out of the bar, the bar's radius and a tube's inner one. Of a bar that
/// leans, the way it leans along the end, and how much longer the end is that way than across it.
#[derive(Clone, Copy)]
struct End {
    lean: Option<(P3, f64)>,
    at: P3,
    n: P3,
    radius: f64,
    bore: Option<f64>,
}

/// The flat ends of `body` that are a whole disc or ring square to a round bar's axis, or cut aslant through it.
fn ends(body: &Body) -> Vec<End> {
    let edges = body.edge_faces_and_points();
    let end = |f: usize| -> Option<End> {
        let n = body.face_plane_normal(f).ok().flatten()?.value;
        // the walls round it, each with how far its edges go round
        let mut walls: Vec<(Bar, f64)> = Vec::new();
        for (e, (fs, _)) in edges.iter().enumerate().filter(|(_, (fs, _))| fs.contains(&(f as u32))) {
            let wall = skin(body, *fs.iter().find(|&&g| g as usize != f)? as usize)?;
            // (all round a bar cut aslant: an end with no other edges closes on the bar's skin alone)
            let turned = if dot(wall.1, n).abs() > 1.0 - IN_LINE { edge_circle(body, e)?.angle } else { TAU };
            match walls.iter_mut().find(|(w, _)| (w.2 - wall.2).abs() <= TOUCH) {
                Some((_, all)) => *all += turned,
                None => walls.push((wall, turned)),
            }
        }
        walls.sort_by(|(a, _), (b, _)| b.2.total_cmp(&a.2));
        let (outer, bore) = match walls[..] {
            [(outer, _)] => (outer, None),
            [(outer, _), (inner, _)] if same_axis(&outer, &inner) => (outer, Some(inner.2)),
            _ => return None,
        };
        let whole = walls.iter().all(|(_, turned)| *turned >= TAU * (1.0 - 1e-9));
        let foot = arr(body.planar_face(f)?.origin);
        let along = dot(outer.1, n);
        // (a cut all but along the bar is no end of it)
        if !whole || along.abs() < 0.1 {
            return None;
        }
        let at = vadd(outer.0, vscale(outer.1, dot(vsub(foot, outer.0), n) / along));
        let lean = (along.abs() <= 1.0 - IN_LINE).then(|| vsub(outer.1, vscale(n, along))).and_then(vunit).map(|way| (way, 1.0 / along.abs()));
        Some(End { lean, at, n, radius: outer.2, bore })
    };
    (0..body.face_count()).filter_map(end).collect()
}

/// A bar's end over a round of another part, on the side of it the round falls away to.
struct Over {
    /// How far the end stands off the round where they are nearest; 0 where they touch.
    gap: f64,
    /// The bar's place in the pair picked.
    bar: usize,
    end: End,
    /// The round's radius, and how far its line of touch lies from the bar's axis.
    round: f64,
    offset: f64,
    place: Place,
    /// Whether the bar's rim stands out past the round's end: a bar or tube wider than its box or post.
    wide: bool,
    /// Whether the round goes on past its widest, as a post does and a box's corner does not.
    post: bool,
}

impl Over {
    /// Whether the tube's bore comes out past the round's end.
    fn open(&self) -> bool {
        self.wide && self.end.bore.is_some_and(|bore| bore_open(self.round, bore, self.offset))
    }
}

/// Whether a flat face of `body` that looks along `out` reaches to `p`.
fn walled(body: &Body, p: P3, out: P3) -> bool {
    (0..body.face_count()).any(|f| {
        let looks = body.face_plane_normal(f).ok().flatten().is_some_and(|n| dot(n.value, out) > 1.0 - IN_LINE);
        looks && on_face(body, f, p, GAP_SLACK).is_some()
    })
}

/// Each round of `other` that an end of `bar` touches along its crest, or stands a gap off, and reaches out over, no farther than the
/// round itself goes, or past it over a box, where the round ends in a flat side, or a post, which goes on round.
fn over(bar: &Body, other: &Body, index: usize) -> Vec<Over> {
    let rounds: Vec<(usize, Bar)> = (0..other.face_count()).filter_map(|g| Some((g, skin(other, g)?))).collect();
    if rounds.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for end in ends(bar) {
        for &(face, (centre, axis, round)) in &rounds {
            let between = vsub(centre, end.at);
            let apart = dot(between, end.n) - round;
            if dot(axis, end.n).abs() > IN_LINE || !(-GAP_SLACK..=DEFAULT_REACH_MM).contains(&apart) {
                continue;
            }
            let gap = if apart <= GAP_SLACK { 0.0 } else { apart };
            let across = cross(axis, end.n);
            let off = dot(between, across);
            // (a bar that leans does so along the round)
            let longer = match end.lean {
                Some((way, longer)) if dot(way, axis).abs() > 1.0 - IN_LINE => longer,
                Some(_) => continue,
                None => 1.0,
            };
            for way in [1.0, -1.0] {
                // (a post falls away to both sides; a box's corner is not there on the other)
                let offset = if off.abs() <= GAP_SLACK { 0.0 } else { off * way };
                let (x, z) = (vscale(across, way), vscale(end.n, -1.0));
                let place = Place { at: vadd(end.at, vscale(x, offset)), axes: [x, vscale(cross(z, x), longer), z] };
                // the round lies under the bar's rim there, its outside
                let out = (end.radius - offset).min(round);
                let down = round - (round * round - out * out).max(0.0).sqrt();
                let under = vadd(place.at, vadd(vscale(x, out), vscale(z, -gap - down)));
                let wide = end.radius - offset > round + SAME;
                // (the corner of a box ends in its side)
                let boxed = || walled(other, vadd(place.at, vadd(vscale(x, round), vscale(z, -gap - round))), x);
                if out <= 0.0 || !on_face(other, face, under, GAP_SLACK).is_some_and(|(_, n)| dot(n, x) > 0.0) {
                    continue;
                }
                // (10 degrees on past where a post is widest)
                let past = vadd(place.at, vadd(vscale(x, 0.9848 * round), vscale(z, -gap - 1.1736 * round)));
                let post = on_face(other, face, past, TOUCH).is_some_and(|(_, n)| dot(n, z) < 0.0);
                if !wide || post || boxed() {
                    found.push(Over { gap, bar: index, end, round, offset, place, wide, post });
                }
            }
        }
    }
    found
}

/// How far out over the round the picks lie from the bar's axis: the bar's own, else the other part's.
fn leans(over: &Over, picks: [&Picked; 2]) -> Option<f64> {
    let own = [picks[over.bar], picks[1 - over.bar]];
    own.into_iter().filter_map(|p| Some(dot(vsub(p.at?, over.end.at), over.place.axes[0]))).find(|out| out.abs() > TOUCH)
}

/// The end over a round that the picks name, on their side, or with `other` across the bar from it. `None`
/// where the two parts have none.
fn chosen(parts: &[(&str, &Body)], picks: [&Picked; 2], other: bool) -> Option<std::result::Result<Over, FlareRefusal>> {
    let [a, b] = picks.map(|p| parts[p.part].1);
    let mut all = over(a, b, 0);
    all.extend(over(b, a, 1));
    if all.is_empty() {
        return None;
    }
    if all.iter().all(|x| leans(x, picks).is_none()) {
        return Some(Err(FlareRefusal::SideUnclear));
    }
    let far = |x: &Over| picks[x.bar].at.map_or(0.0, |q| run_length([q, x.end.at]));
    let named = |x: &&Over| leans(x, picks).is_some_and(|out| out > 0.0);
    let near = all.iter().filter(named).min_by(|x, y| far(x).total_cmp(&far(y)))?;
    let (at, way) = (near.end.at, near.place.axes[0]);
    let mate = |x: &Over| run_length([x.end.at, at]) <= TOUCH && (dot(x.place.axes[0], way) < 0.0) == other;
    let k = all.iter().position(mate);
    Some(k.map(|k| all.swap_remove(k)).ok_or(FlareRefusal::NoOther))
}

/// Whether the end the picks name, or with `other` the one across from it, is that of a bar or tube wider than its
/// box, or of one that leans. The reader of a round on a flat fills no more there than the stretch where the bar's end covers
/// the corner.
pub(super) fn wide(parts: &[(&str, &Body)], picks: [&Picked; 2], other: bool) -> bool {
    matches!(chosen(parts, picks, other), Some(Ok(over)) if over.wide || over.end.lean.is_some())
}

/// Whether a butt weld's picks lie where a bar's end stands over a round: a flare-bevel's joint, whatever groove
/// its plain end would be read as. One click names it on the bar only: on the other part it may mean any seam.
pub(super) fn names(picks: &[Picked], parts: &[(&str, &Body)]) -> bool {
    side_by_side::pairs(picks, parts).iter().any(|[p, q]| {
        let over = chosen(parts, [p, q], false).and_then(std::result::Result::ok).filter(|x| !x.open());
        let out = over.and_then(|x| {
            let out = leans(&x, [p, q])? - x.offset;
            (picks.len() > 1 || x.bar == 0).then_some(out)
        });
        out.is_some_and(|out| out > TOUCH)
    })
}

/// The flare-bevel `s` under the bar's end the picks name, or on its far side with `other`, and what the user
/// is told. `None` where no round bar's end stands over a round.
pub(super) fn laid(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    picks: [&Picked; 2],
    options: &FillOptions,
    other: bool,
) -> Option<Result<(Vec<Body>, Vec<WeldNotice>)>> {
    Some(chosen(parts, picks, other)?.map_err(WeldBuildRefusal::from).and_then(|over| bead(s, parts, picks, options, &over)))
}

/// Whether a Butt, as a new one is laid, fills what the fillet `s` round the outside of a round foot leaves bare: `feet`
/// are the foot's part and the one it stands on, `radius` is the wall's the fillet runs round. It is built here, so that
/// the fillet's notice names it only where it can be laid; a side the fillet bridges to the end has nothing to fill.
pub(super) fn fills(s: &WeldSettings, feet: [(&str, &Body); 2], radius: f64) -> bool {
    let butt = WeldSettings {
        weld_type: "butt".into(),
        groove: "flare_bevel".into(),
        symbol_standard: s.symbol_standard.clone(),
        quality: s.quality.clone(),
        inches: s.inches,
        ..WeldSettings::default()
    };
    let options = FillOptions { face: Contour::Flat, second_face: None, depth: None, run_out: None };
    let [foot, on] = [0, 1].map(|part| Picked { part, index: 0, at: None, edge: false });
    let sides = over(feet[0].1, feet[1].1, 0).into_iter().filter(|side| (side.end.radius - radius).abs() <= TOUCH);
    let laid: Vec<_> = sides.map(|side| bead(&butt, &feet, [&foot, &on], &options, &side).err()).collect();
    laid.iter().any(Option::is_none) && laid.iter().flatten().all(|why| *why == NO_CHANNEL)
}

fn bead(s: &WeldSettings, parts: &[(&str, &Body)], picks: [&Picked; 2], options: &FillOptions, over: &Over) -> Result<(Vec<Body>, Vec<WeldNotice>)> {
    if over.open() {
        return Err(BORE_OPEN);
    }
    let [bar, on] = [over.bar, 1 - over.bar].map(|k| parts[picks[k].part]);
    // where the fillet round this foot stops (a round bar is as thick as it is wide)
    let round = [Some(2.0 * over.end.radius), (over.offset == 0.0 || over.post).then_some(2.0 * over.round)];
    let walls = [plate_thickness(bar.1), plate_thickness(on.1)];
    let thickness = round.into_iter().chain(walls).flatten().reduce(f64::min);
    let mut fillet = WeldSettings { weld_type: "fillet".into(), ..s.clone() };
    if fillet_throat(&fillet).is_none() {
        fillet.size.insert("a".to_owned(), OPENING_THROAT);
    }
    let (Some(limit), Some(leg), Some(throat)) = (max_gap(&fillet, thickness), fillet_leg(&fillet), fillet_throat(&fillet)) else {
        return Err(NO_CHANNEL);
    };
    if over.gap >= limit.mm {
        return Err(WeldBuildRefusal::TooFarApart { gap: over.gap, max: limit.mm, what: "a flare-bevel groove weld", standard: limit.source });
    }
    let refused = |why: FillFailure, fit: Option<f64>| WeldBuildRefusal::from(FlareRefusal::Fill { why, fit });
    let side = FillSide::Face;
    let height = match options.face {
        Contour::Flat => 0.0,
        Contour::Convex { height } => height,
        Contour::Concave { depth } => return Err(refused(FillFailure::ConcaveFaceCrossesWall { side, depth }, None)),
        Contour::ConvexBlended { .. } => return Err(refused(FillFailure::BlendedToesOffChord { side }, None)),
    };
    if options.run_out.is_some() {
        // (the bar's end stops at the weld's edge: nothing to run out over)
        return Err(refused(FillFailure::BlendedToesOffChord { side }, None));
    }
    let channel = FootChannel {
        round: over.round,
        bar: over.end.radius,
        bore: over.end.bore,
        offset: over.offset,
        gap: over.gap,
        limit: limit.mm,
        depth: options.depth,
        height,
        beside: leg,
    };
    let (Some(highest), Some(half), Some(reach)) = (channel.highest(), channel.half(), channel.reach()) else {
        // (how far out from the line of touch the gap passes the limit)
        let fall = limit.mm - over.gap;
        let edge = (fall * (2.0 * over.round - fall)).max(0.0).sqrt();
        return Err(if edge + over.offset < 0.0 { FAR_OFF } else { NO_CHANNEL });
    };
    let half = half * over.end.lean.map_or(1.0, |(_, longer)| longer);
    if height > highest {
        return Err(refused(FillFailure::ConvexFaceTooHigh { side, height }, Some(highest)));
    }
    let patches = channel.patches(&over.place).ok_or(NOT_LAID)?;
    // the round runs on under all of it
    let on_round = patches.iter().filter(|p| matches!(p.skin, Skin::Round { .. })).flat_map(|p| &p.edges);
    let lands: Vec<Vec3> = on_round.flat_map(|e| e.iter().step_by(3)).map(|p| Vec3::from(*p)).collect();
    if !on.1.points_within_faces(&lands, GAP_SLACK)?.iter().all(|on| *on) {
        return Err(FlareRefusal::PlateShort.into());
    }
    let faces: Vec<FaceSpec> = patches.iter().map(face).collect();
    let sewn = sew_touching_traced(&faces).map_err(|why| if matches!(why, KernelError::Stopped(_)) { why.into() } else { NOT_LAID });
    let body = sewn?.0;

    let end = |to: f64| vadd(over.place.at, vscale(over.place.axes[1], to));
    let mut text = format!(
        "{:.0} mm of the foot of {} is filled, where {} falls away from it by more than the {:.2} mm {} allows a fillet a{throat:.1}: weld the rest \
         with a fillet",
        2.0 * half,
        bar.0,
        on.0,
        limit.mm,
        limit.source
    );
    if over.gap > 0.0 {
        text.push_str(&format!(". {} stands {:.2} mm off {}: that gap is filled too, in to where the two are nearest", bar.0, over.gap, on.0));
    }
    if over.wide && over.end.bore.is_none() {
        text.push_str(&format!(". It ends flush with the side of {}: the rim of {} stands out past it and stays bare", on.0, bar.0));
    }
    let mut told = vec![WeldNotice::PathRun { ends: [end(-reach), end(reach)] }, WeldNotice::Groove(WeldNote { text, warning: false })];
    told.extend(channel.deep().map(|built| WeldNotice::FlareDepth { asked: options.depth, built }));
    // (thin or far out, a tube's wall leaves the root open under its bore)
    if let (Some([open, held]), Some(root)) = (channel.open_root(), max_gap(s, None))
        && open > root.mm
    {
        let text = format!(
            "in its middle the bore of {} ends {open:.1} mm above the rounded edge of {}, more than the {:.2} mm of {}: the weld is held on \
             {held:.1} mm of that edge there",
            bar.0, on.0, root.mm, root.source
        );
        told.push(WeldNotice::Groove(WeldNote { text, warning: true }));
    }
    if wants_passes(s) {
        told.push(WeldNotice::PassesNotShown);
    }
    Ok((vec![body], told))
}

/// `patch` as the kernel's sewing takes it.
fn face(patch: &Patch) -> FaceSpec {
    let edge = |points: &Vec<P3>| match points[..] {
        [a, b] => EdgeSpec::Line { a: a.into(), b: b.into() },
        _ => EdgeSpec::Chain { degree: 3, ctrl: points.iter().map(|p| Vec3::from(*p)).collect() },
    };
    let surface = match &patch.skin {
        Skin::Flat => SurfSpec::Plane,
        Skin::Ruled([a, b]) => SurfSpec::Ruled { a: edge(a), b: edge(b) },
        Skin::Round { from, to, centre, axis, turn } => {
            SurfSpec::Revolved { a: (*from).into(), b: (*to).into(), axis_origin: (*centre).into(), axis: (*axis).into(), angle: *turn }
        }
    };
    let probe = (!matches!(patch.skin, Skin::Flat)).then(|| (patch.at.into(), patch.out.into()));
    FaceSpec { loops: vec![patch.edges.iter().map(edge).collect()], surface, probe }
}
