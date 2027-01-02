//! Butt welds on the walls of a hollow section's end (B17-1, B17-16): a box section end to end with
//! another, a cap plate flush on its end, the flat top of a mitred frame. The end face goes round the
//! bore, so it is no plate's end: the groove is read across the wall picked, from its outer face in
//! to the bore, and the bead runs along that wall, or round every wall with All around.
//!
//! The other side of a wall is its face in the bore, as a tube's is for a fillet.
//!
//! Round tubes are not read here: [`crate::weld_groove_revolved`] turns their groove about the axis.

use solidcraft_kernel::api::{Seg2, Vec3};
use solidcraft_kernel::topology::TopoLoop;
use solidcraft_kernel::{Body, FillOptions};

use super::{
    BuiltWeld, GROOVE_REACH, Picked, Result, SQUARE_FACE, TOUCH, WeldBuildRefusal, WeldNotice, butt_faces, dot, groove_name, in_passes,
    in_plain_words, leaning, lies_against, named, other_side_added, passes_of, picked, plate_across, rings, size, to_segment, tube_groove, vsub,
    wants_passes, within_gap,
};
use crate::weld::WeldSettings;
use crate::weld_groove::{GroovePick, GrooveRefusal, HighLow, MARK_HEIGHT, ends, groove_weld_on_wall};
use crate::weld_groove_bent::{BentPick, BentRefusal, STANDS_SHUT, ToeSection, curves_on_plate, hollow_groove_weld, hollow_section, opened_on_plate};
use crate::weld_passes::{PassRefusal, Section};

const NO_FAR_SIDE: WeldBuildRefusal = WeldBuildRefusal::Picks("the other part closes the section here: there is no wall to weld on the other side");
/// Why a butt weld on a hopper's end is refused ([`leans`]).
pub(super) const WALLS_LEAN: &str = "the walls of one of these parts lean off its end and do not run on into the other part's walls (a hopper on a plate), which is no butt joint: pick the outside of a wall of each part and weld their corner with a fillet";
const NOT_ROUND: WeldBuildRefusal = WeldBuildRefusal::Picks("the walls square to this joint do not run closed round it");

/// One face along a tube, outside or in the bore, that a wall of its end `land` is welded from.
struct Side {
    face: usize,
    /// The groove faces from it to the end face, that one last: a bevel, a J's arc.
    groove: Vec<usize>,
    /// The edges it shares with the first of them.
    toe: Vec<usize>,
    /// The middle of the first of those.
    at: [f64; 3],
    bore: bool,
}

/// Whether face `f` runs along `n` all over (`Some(true)`), or leans towards it as a bevel does
/// (`Some(false)`), told at its edges' points; `None` for a face looking away.
fn runs_along(body: &Body, edges: &[(Vec<u32>, Vec<Vec3>)], f: usize, n: [f64; 3]) -> Option<bool> {
    let mut leans: Vec<f64> = Vec::new();
    for p in edges.iter().filter(|(fs, _)| fs.contains(&(f as u32))).flat_map(|(_, pts)| pts) {
        let m = body.face_normal_at(f, *p).ok()??;
        leans.push(dot([m.x, m.y, m.z], n));
    }
    if leans.is_empty() || leans.iter().any(|d| *d <= -SQUARE_FACE) {
        return None;
    }
    Some(leans.iter().all(|d| *d < SQUARE_FACE))
}

/// The loops of face `f`, each its edges.
fn loops(body: &Body, f: usize) -> Vec<Vec<usize>> {
    let all = body.topology().face_loops(f).unwrap_or_default();
    all.into_iter().filter_map(|l| if let TopoLoop::Edges(run) = l { Some(run.iter().map(|&(e, _)| e as usize).collect()) } else { None }).collect()
}

/// How far apart (squared) the first point of the loop `run` and its farthest one lie.
fn spread(edges: &[(Vec<u32>, Vec<Vec3>)], run: &[usize]) -> f64 {
    let points: Vec<[f64; 3]> = run.iter().filter_map(|&e| edges.get(e)).flat_map(|(_, pts)| pts.iter().map(|p| [p.x, p.y, p.z])).collect();
    points.first().map_or(0.0, |q| points.iter().map(|p| dot(vsub(*p, *q), vsub(*p, *q))).fold(0.0, f64::max))
}

/// How far across face `f` is, by its outer loop.
fn width(body: &Body, f: usize) -> f64 {
    let edges = body.edge_faces_and_points();
    loops(body, f).iter().map(|run| spread(&edges, run)).fold(0.0, f64::max).sqrt()
}

/// The faces along the tube round its end face `land`, outside and in the bore.
fn sides(body: &Body, land: usize) -> Option<Vec<Side>> {
    let edges = body.edge_faces_and_points();
    let n = body.face_plane_normal(land).ok()??.value;
    let of = |e: usize| edges.get(e).map_or(&[][..], |(fs, _)| fs.as_slice());
    let loops = loops(body, land);
    // the outer loop is the one that reaches furthest
    let outer = (0..loops.len()).max_by(|&i, &j| spread(&edges, &loops[i]).total_cmp(&spread(&edges, &loops[j])))?;
    let mut out = Vec::new();
    for (k, run) in loops.iter().enumerate() {
        // from the end face out, a groove face at a time, to the first face that runs along the tube
        let mut seen = vec![land];
        let mut chains: Vec<Vec<usize>> = Vec::new();
        let mut on = |beside: &[u32], chain: &[usize], chains: &mut Vec<Vec<usize>>| {
            for f in beside.iter().map(|&f| f as usize) {
                if !seen.contains(&f) {
                    seen.push(f);
                    chains.push(std::iter::once(f).chain(chain.iter().copied()).collect());
                }
            }
        };
        run.iter().for_each(|&e| on(of(e), &[land], &mut chains));
        let mut at = 0;
        while let Some(chain) = chains.get(at).cloned() {
            at += 1;
            let [f, groove @ ..] = chain.as_slice() else { continue };
            match (runs_along(body, &edges, *f, n), groove.first()) {
                (Some(true), Some(&first)) => {
                    let toe: Vec<usize> = (0..edges.len()).filter(|&e| [*f, first].iter().all(|&g| of(e).contains(&(g as u32)))).collect();
                    let Some(m) = toe.first().and_then(|&e| solidcraft_kernel::edge_middle(body, e).ok().flatten()) else { continue };
                    out.push(Side { face: *f, groove: groove.to_vec(), toe, at: [m.x, m.y, m.z], bore: k != outer });
                }
                // (a bevel, a J's arc and a second bevel are the most a preparation has)
                (Some(false), _) if chain.len() < 5 => {
                    edges.iter().filter(|(fs, _)| fs.contains(&(*f as u32))).for_each(|(fs, _)| on(fs, &chain, &mut chains));
                }
                _ => {}
            }
        }
    }
    Some(out)
}

/// The end faces of `a` and `b` that look at each other, nearest first, one of them round a bore; and
/// how far they stand apart.
pub(super) fn lands(a: &Body, b: &Body) -> Option<([usize; 2], f64)> {
    let flat = |body: &Body| -> Vec<(usize, [f64; 3], [f64; 3], bool)> {
        (0..body.face_count())
            .filter_map(|f| {
                let o = body.planar_face(f)?.origin;
                Some((f, body.face_plane_normal(f).ok()??.value, [o.x, o.y, o.z], loops(body, f).len() > 1))
            })
            .collect()
    };
    let (fa, fb) = (flat(a), flat(b));
    if !fa.iter().chain(&fb).any(|f| f.3) {
        return None;
    }
    let mut best: Option<([usize; 2], f64)> = None;
    for &(f, n, o, bore) in &fa {
        for &(g, m, q, other) in &fb {
            let off = dot(n, vsub(q, o));
            if (bore || other) && dot(n, m) < -0.9999 && (-TOUCH..=GROOVE_REACH).contains(&off) && best.is_none_or(|(_, d)| off < d) {
                best = Some(([f, g], off));
            }
        }
    }
    best
}

/// The side of `among` nearest `at`, outside or in the bore as `bore` says.
fn nearest_side(among: &[Side], at: [f64; 3], bore: bool) -> Option<usize> {
    let far = |s: &Side| dot(vsub(s.at, at), vsub(s.at, at));
    (0..among.len()).filter(|&i| among[i].bore == bore).min_by(|&i, &j| far(&among[i]).total_cmp(&far(&among[j])))
}

/// A butt joint on the end of a hollow section.
pub(super) struct Joint {
    /// The hollow part, then the other: their places in the weld's parts.
    pair: [usize; 2],
    sides: [Vec<Side>; 2],
    /// The hollow part's sides the picks name.
    chosen: Vec<usize>,
    gap: f64,
}

/// Each part's outer faces and groove faces along a run of walls.
type Faces = [(Vec<usize>, Vec<usize>); 2];

impl Joint {
    /// The joint the picks `groove` name; `None` for any other, a wall with a notch or a hole in it
    /// among them, which the plates' own reader refuses in its words.
    pub(super) fn of(groove: &[Picked], parts: &[(&str, &Body)]) -> Option<Self> {
        Self::read(groove, parts)?.ok()
    }

    /// As [`Joint::of`], with why the first wall named gives no groove.
    fn read(groove: &[Picked], parts: &[(&str, &Body)]) -> Option<std::result::Result<Self, BentRefusal>> {
        let mut groove = groove.to_vec();
        if let Some((part, index)) = plate_across(&groove, parts) {
            groove.push(Picked { part, index, at: None, edge: false });
        }
        let [mut a, mut b] = named(&[&groove])[..] else { return None };
        let ([mut f, mut g], gap) = lands(parts[a].1, parts[b].1)?;
        // (a plate the section stands on may have holes of its own: the section is the narrower one)
        let across = [width(parts[a].1, f), width(parts[b].1, g)];
        let mut wider = across[1] > across[0] + TOUCH;
        if loops(parts[a].1, f).len() < 2 || (loops(parts[b].1, g).len() > 1 && across[0] > across[1] + TOUCH) {
            (a, b, f, g) = (b, a, g, f);
            wider = across[0] > across[1] + TOUCH;
        }
        let sides = [sides(parts[a].1, f)?, sides(parts[b].1, g)?];
        // (a round tube's end has no flat side)
        if !sides[0].iter().any(|x| !x.bore && parts[a].1.planar_face(x.face).is_some()) {
            return None;
        }
        let mut chosen = Vec::new();
        let mut on_plate = None;
        for p in groove.iter().filter(|p| p.part == a || p.part == b) {
            let Some(q) = p.at else { continue };
            let k = usize::from(p.part == b);
            // (a click on the plate it stands on names a wall only where no other pick does)
            if k == 1 && wider && !p.edge && p.index == g {
                on_plate = on_plate.or(Some(q));
                continue;
            }
            let edges = parts[p.part].1.edge_faces_and_points();
            // the face picked, else the wall whose toe the click lies nearest
            let off = |x: &Side| {
                if !p.edge && x.face == p.index {
                    return -1.0;
                }
                let points = x.toe.iter().filter_map(|&e| edges.get(e)).flat_map(|(_, pts)| pts.windows(2));
                points
                    .filter_map(|w| if let [u, v] = w { Some(to_segment(q, [[u.x, u.y, u.z], [v.x, v.y, v.z]])) } else { None })
                    .fold(f64::INFINITY, f64::min)
            };
            // (the end face itself names the wall, not its bore: two clicks half way through one wall were
            // read as one outside and one in the bore, and gave two beads in one gap, W544)
            let on_end = !p.edge && p.index == if k == 0 { f } else { g };
            let own = sides[k].iter().filter(|x| !(on_end && x.bore)).min_by(|x, y| off(x).total_cmp(&off(y)))?;
            let i = if k == 0 { sides[0].iter().position(|x| x.face == own.face) } else { nearest_side(&sides[0], own.at, own.bore) }?;
            if !chosen.contains(&i) {
                chosen.push(i);
            }
        }
        if let (true, Some(q)) = (chosen.is_empty(), on_plate) {
            chosen.extend(nearest_side(&sides[0], q, false));
        }
        let joint = Self { pair: [a, b], sides, chosen, gap };
        let read = joint.section(parts, joint.chosen.get(..1)?, false)?;
        Some(read.map(|_| joint))
    }

    /// Each part's faces along the hollow part's sides `run`; with `through` those from the wall's far
    /// face too. `None` where the other part has no side there.
    fn faces(&self, run: &[usize], through: bool) -> Option<Faces> {
        let mut out: Faces = Default::default();
        for (k, (outer, groove)) in out.iter_mut().enumerate() {
            let sides = &self.sides[k];
            for &i in run {
                let own = &self.sides[0][i];
                let side = if k == 0 { own } else { &sides[nearest_side(sides, own.at, own.bore)?] };
                let far = if through { nearest_side(sides, side.at, !side.bore).map(|j| &sides[j]) } else { None };
                outer.push(side.face);
                groove.extend(side.groove.iter().chain(far.iter().flat_map(|x| &x.groove)));
            }
            for list in [outer, groove] {
                list.sort_unstable();
                list.dedup();
            }
        }
        Some(out)
    }

    /// The groove read across the walls `run`.
    fn section(&self, parts: &[(&str, &Body)], run: &[usize], through: bool) -> Option<std::result::Result<ToeSection, BentRefusal>> {
        let [(oa, fa), (ob, fb)] = self.faces(run, through)?;
        let [a, b] = self.pair.map(|i| parts[i].1);
        Some(hollow_section([&BentPick { part: a, faces: &fa, outer: &oa }, &BentPick { part: b, faces: &fb, outer: &ob }]))
    }

    /// `chosen` in runs of walls that meet at a corner.
    fn runs(&self, body: &Body, chosen: &[usize]) -> Vec<Vec<usize>> {
        let t = body.topology();
        let ends = |i: usize| -> Vec<u32> { self.sides[0][i].toe.iter().filter_map(|&e| t.edge_vertices(e)).flatten().collect() };
        let mut runs: Vec<Vec<usize>> = Vec::new();
        for &i in chosen {
            let mine = ends(i);
            let (met, apart): (Vec<_>, Vec<_>) = runs.into_iter().partition(|run| run.iter().any(|&j| ends(j).iter().any(|v| mine.contains(v))));
            runs = apart;
            runs.push(met.into_iter().flatten().chain([i]).collect());
        }
        runs
    }

    /// The bead along the walls `run`.
    fn bead(&self, s: &WeldSettings, parts: &[(&str, &Body)], run: &[usize], through: bool, options: &FillOptions) -> Result<BuiltWeld> {
        let [(oa, fa), (ob, fb)] = self.faces(run, through).ok_or(NO_FAR_SIDE)?;
        let [a, b] = self.pair.map(|i| parts[i].1);
        let bent = [&BentPick { part: a, faces: &fa, outer: &oa }, &BentPick { part: b, faces: &fb, outer: &ob }];
        // (ends that touch have no groove: the seam's mark alone is laid, no root behind it)
        let untold = || {
            let inside = run.first().is_some_and(|&i| self.sides[0][i].bore);
            wants_passes(s).then_some(WeldNotice::PassesNotShown).into_iter().chain(leaning::root_left_out(s, inside))
        };
        // one flat wall: a straight groove, with all that is laid on one (but a blended face on a plate: as round a corner, H132)
        if let ([oa], [ob]) = (oa.as_slice(), ob.as_slice())
            && a.planar_face(*oa).is_some()
            && !curves_on_plate(bent, options)?
        {
            let mut read = hollow_section(bent)?;
            let gap = opened_on_plate(bent, &mut read, s.root_gap);
            let picks = [&GroovePick { part: a, faces: &fa, outer: *oa }, &GroovePick { part: b, faces: &fb, outer: *ob }];
            return match groove_weld_on_wall(picks, options, read.edge(), read.run(), &read.walls, gap) {
                Ok(mut g) => {
                    g.offset = g.offset.map(HighLow::round);
                    in_passes(s, g, None)
                }
                Err(GrooveRefusal::NoGroove(ng)) => {
                    let mark = ng.mark(&ng.arrow, ng.arrow.mark_width(), MARK_HEIGHT)?;
                    let told = super::high_low::told(s, ng.offset.map(HighLow::round));
                    Ok(BuiltWeld { bodies: vec![mark], notices: ng.notes.into_iter().map(WeldNotice::Groove).chain(told).chain(untold()).collect() })
                }
                Err(e) => Err(e.into()),
            };
        }
        let g = hollow_groove_weld(bent, options, s.root_gap)?;
        let mut notices: Vec<WeldNotice> = g.notes.iter().cloned().map(WeldNotice::Groove).collect();
        if g.mark {
            notices.extend(untold());
            return Ok(BuiltWeld { bodies: vec![g.body], notices });
        }
        // shortcut: layers side by side are drawn on one straight wall only; upgrade when asked for round a section
        let section = |frame: &solidcraft_kernel::api::Plane| {
            if *frame == g.section {
                Ok(Section::along(frame, &g.region, g.path.clone()))
            } else {
                Err(PassRefusal::Invalid("passes side by side round a hollow section"))
            }
        };
        match passes_of(s, &g.section, &section, None, &mut notices)? {
            Some(bodies) if !bodies.is_empty() => Ok(BuiltWeld { bodies, notices }),
            _ => Ok(BuiltWeld { bodies: vec![g.body], notices }),
        }
    }

    /// The beads from the side picked, or from the walls' other faces (`far`); `through`: one bead
    /// through the wall with a face on each side.
    fn beads(&self, s: &WeldSettings, parts: &[(&str, &Body)], far: bool, through: bool) -> Result<BuiltWeld> {
        let sides = &self.sides[0];
        let depth = if s.penetration == "partial" { Some(size(s, "s")?) } else { None };
        let mut chosen: Vec<usize> = Vec::new();
        for &i in &self.chosen {
            let i = if far { nearest_side(sides, sides[i].at, !sides[i].bore).ok_or(NO_FAR_SIDE)? } else { i };
            if !chosen.contains(&i) {
                chosen.push(i);
            }
        }
        let hung = self.gap > TOUCH && super::hangs_in_gap(s, parts);
        let along = |run: &[usize]| {
            butt_faces(s, through, hung, &|_| None, &|face, second_face| {
                self.bead(s, parts, run, through, &FillOptions { run_out: None, face, second_face, depth })
            })
        };
        let body = parts[self.pair[0]].1;
        let mut told = Vec::new();
        if s.all_around
            && let Some(bore) = chosen.first().map(|&i| sides[i].bore)
        {
            let all: Vec<usize> = (0..sides.len()).filter(|&i| sides[i].bore == bore).collect();
            let round = match self.runs(body, &all).as_slice() {
                [run] => along(run).and_then(|bead| if rings(&bead.bodies) { Ok(bead) } else { Err(NOT_ROUND) }),
                _ => Err(NOT_ROUND),
            };
            match round {
                Ok(bead) => return Ok(bead),
                Err(why) => told.push(WeldNotice::AroundNotBuilt { why: in_plain_words(&why) }),
            }
        }
        let mut built = BuiltWeld { bodies: Vec::new(), notices: told };
        for run in self.runs(body, &chosen) {
            let bead = along(&run)?;
            built.bodies.extend(bead.bodies);
            for notice in bead.notices {
                if !built.notices.contains(&notice) {
                    built.notices.push(notice);
                }
            }
        }
        super::high_low::dedup(s, &mut built.notices);
        Ok(built)
    }

    /// What is told of the groove's preparation (W70).
    // shortcut: read across the first wall picked; every wall if ends come up that are not cut alike all round
    fn told(&self, s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<WeldNotice> {
        let [ours, theirs] = &self.sides;
        let [a, b] = self.pair.map(|i| parts[i].1);
        let read = || {
            let first = *self.chosen.first()?;
            let far = s.side == "other" && !s.both_sides;
            let i = if far { nearest_side(ours, ours[first].at, !ours[first].bore)? } else { first };
            let own = &ours[i];
            let mut read = self.section(parts, &[i], s.both_sides)?.ok()?.prepared(false)?;
            // (two tubes end to end: the other part hollow too, its wall in line with this one, not a plate stood on)
            let beside = &theirs[nearest_side(theirs, own.at, own.bore)?];
            let up = a.face_plane_normal(own.face).ok().flatten()?.value;
            let off = b.face_square_level(beside.face, up.into(), a.planar_face(own.face)?.origin).ok().flatten();
            let within = read.thickness[0]?;
            read.butt = theirs.iter().any(|side| side.bore) && off.is_some_and(|off| off.level.abs() < within);
            Some(read)
        };
        super::pulled::of_read(s, read().as_ref(), true)
    }

    /// The weld `s`: from the side picked, the other one, or both.
    fn weld(&self, s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
        if !s.both_sides {
            return self.beads(s, parts, s.side == "other", false);
        }
        if s.penetration != "partial" && self.gap > TOUCH {
            return self.beads(s, parts, false, true);
        }
        let mut built = self.beads(s, parts, false, false)?;
        let mut far = self.beads(s, parts, true, false);
        if let Ok(far) = &mut far {
            super::sides_in_passes(&mut built.notices, &mut far.notices);
        }
        other_side_added(&mut built, far, true);
        Ok(built)
    }
}

/// The butt weld `s` on the end of a hollow section; `None` for any other joint.
pub(super) fn butt(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Result<BuiltWeld>> {
    if s.add_fillet {
        return None;
    }
    let mut picks = picked(s, "groove", parts).ok()?;
    picks.extend(picked(s, "area", parts).ok()?);
    let joint = match Joint::read(&picks, parts)? {
        Ok(joint) => joint,
        // (the plates' readers would take the bore for a hole in a plate's end)
        Err(BentRefusal::Groove(GrooveRefusal::Invalid(why))) if why == STANDS_SHUT => return Some(Err(WeldBuildRefusal::WrongJoint(why))),
        Err(_) => return None,
    };
    let backing = picked(s, "backing", parts).ok()?;
    Some(within_gap(s, joint.pair.map(|i| parts[i].1), groove_name(s)).and_then(|()| {
        let mut built = joint.weld(s, parts)?;
        built.notices.extend(joint.told(s, parts));
        // (a sleeve or strip in the bore: the wall is filled down to it, as a pipe's is to its ring)
        match backing.iter().find(|p| !built.bodies.iter().any(|b| lies_against(b, parts[p.part].1))) {
            Some(strip) => Err(GrooveRefusal::BackingNotUnderRoot { face: strip.index }.into()),
            None => Ok(built),
        }
    }))
}

/// Whether one of the two parts `groove` names is hollow at the end it stands on the other with, and none of its
/// walls runs along the joint there: they all lean off it (B33-6), and [`Joint::of`] reads no wall.
pub(super) fn leans(groove: &[Picked], parts: &[(&str, &Body)]) -> bool {
    let mut groove = groove.to_vec();
    if let Some((part, index)) = plate_across(&groove, parts) {
        groove.push(Picked { part, index, at: None, edge: false });
    }
    let [a, b] = named(&[&groove])[..] else { return false };
    let Some((ends, _)) = lands(parts[a].1, parts[b].1) else { return false };
    [a, b].into_iter().zip(ends).any(|(part, end)| {
        let body = parts[part].1;
        loops(body, end).len() > 1 && sides(body, end).is_some_and(|sides| sides.is_empty())
    })
}

/// The edges the bead of `s` runs along on the hollow part, and that part; `None` for any other joint.
pub(super) fn course(s: &WeldSettings, groove: &[Picked], parts: &[(&str, &Body)]) -> Option<(usize, Vec<usize>)> {
    let joint = Joint::of(groove, parts)?;
    let sides = &joint.sides[0];
    let far = s.side == "other" && !s.both_sides;
    let chosen: Vec<usize> =
        joint.chosen.iter().filter_map(|&i| if far { nearest_side(sides, sides[i].at, !sides[i].bore) } else { Some(i) }).collect();
    let bore = sides[*chosen.first()?].bore;
    let on = |i: &usize| if s.all_around { sides[*i].bore == bore } else { chosen.contains(i) };
    Some((joint.pair[0], (0..sides.len()).filter(on).flat_map(|i| sides[i].toe.iter().copied()).collect()))
}

/// Whether picks (part, record index, whether an edge, the point) lie on a hollow section's end whose
/// walls run closed round it: for the Weld panel, which offers All around there.
pub fn on_hollow(parts: &[(&str, &Body)], picks: &[(&str, usize, bool, [f64; 3])]) -> bool {
    if let Some(joint) = leaning::Joint::of(&read_picks(parts, picks), parts) {
        return joint.closes();
    }
    if tube_groove::closes(&read_picks(parts, picks), parts) {
        return true;
    }
    joint_of(parts, picks).is_some_and(|joint| {
        let outside: Vec<usize> = (0..joint.sides[0].len()).filter(|&i| !joint.sides[0][i].bore).collect();
        outside.len() > 2 && joint.runs(parts[joint.pair[0]].1, &outside).len() == 1
    })
}

fn read_picks(parts: &[(&str, &Body)], picks: &[(&str, usize, bool, [f64; 3])]) -> Vec<Picked> {
    let read = |&(name, index, edge, at): &(&str, usize, bool, [f64; 3])| {
        Some(Picked { part: parts.iter().position(|(n, _)| *n == name)?, index, at: Some(at), edge })
    };
    picks.iter().filter_map(read).collect()
}

fn joint_of(parts: &[(&str, &Body)], picks: &[(&str, usize, bool, [f64; 3])]) -> Option<Joint> {
    Joint::of(&read_picks(parts, picks), parts)
}

/// How one plate of a groove is cut: whether it opens to the arrow side, to the other side, has a curved
/// face, and has a root face higher than a third of the groove.
pub(super) type Cut = (bool, bool, bool, bool);

/// How the two walls picked are cut, with their places in `parts`.
pub(super) fn cuts(parts: &[(&str, &Body)], picks: &[(&str, usize, bool, [f64; 3])]) -> Option<([usize; 2], [Cut; 2])> {
    // (walls that lean are cut to no groove: square)
    if let Some(joint) = leaning::Joint::of(&read_picks(parts, picks), parts) {
        return Some((joint.pair, [(false, false, false, false); 2]));
    }
    let joint = joint_of(parts, picks)?;
    let read = joint.section(parts, joint.chosen.get(..1)?, true)?.ok()?.whole;
    let cut = |wall: &[Seg2], out: f64| -> Cut {
        // how far each point stands back from the wall's nearest to the other one
        let near = wall.iter().flat_map(|s| <[_; 2]>::from(ends(s))).map(|p| p.x * out).fold(f64::NEG_INFINITY, f64::max);
        let back = |x: f64| near - x * out > TOUCH;
        let (Some(first), Some(last)) = (wall.first(), wall.last()) else { return (false, false, false, false) };
        let high = |s: &Seg2| (ends(s).0 - ends(s).1).y.abs();
        let root: f64 = wall.iter().filter(|s| !back(ends(s).0.x) && !back(ends(s).1.x)).map(high).sum();
        let (top, bottom) = (back(ends(first).0.x), back(ends(last).1.x));
        let curved = wall.iter().any(|s| matches!(s, Seg2::Arc { .. }));
        (top, bottom, curved, (top || bottom) && root > wall.iter().map(high).sum::<f64>() / 3.0)
    };
    Some((joint.pair, [cut(&read[0], 1.0), cut(&read[1], -1.0)]))
}
