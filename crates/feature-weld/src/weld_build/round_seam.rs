//! A lapped seam all the way round two round sheets lapped one in the other (#24180 W683: a duct's sleeve,
//! a drum's end, a muffler), from one click on the lap or on its round edge. [`super::lap::rim`] knows a flat
//! lid's rim and [`super::seam_path`] a straight edge of the sheet; a whole tube has neither. The path is the
//! circle through the click about the tubes' axis, and each zone of the marks is a plain ring on the outer
//! faces, as wide and as high as on flat sheets ([`crate::weld_spot::MARKS`]).
//! A fusion seam there is its cross-section turned about the axis ([`fusion_seam_round`]).
//! Between two clicks the path is the arc on the face, the short way round ([`legs`]), and its From/To and lengths
//! are laid along that; two clicks further off one level than a hand is ([`HAND`]) are joined by a run that climbs
//! evenly from the one to the other ([`Slant`]), a fusion seam and a roll seam's nugget also between any two of more clicks
//! ([`climbed`]). Past [`SEEN`] of a turn it is built here too, a shorter one as a straight seam is. The tubes may be
//! half shells, or any piece of a tube between two lines along it, which the seam stays clear of.
//! shortcut: tubes about one axis, a resistance seam's marks square at the ends of a long run (its nugget has round
//! ones); upgrade when a round end there is asked for.

use std::f64::consts::{FRAC_PI_3, PI, TAU};

use cad_geom::about_line::{Swing, beside_line, lean, off_line, reach_round, same_line};
use cad_geom::slant::Slant;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::profiles::zone_tolerance;
use solidcraft_kernel::{Body, EdgeCurveKind, FaceSurface, PathSeg, face_surface};

use super::{
    BuiltWeld, Heat, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, arr, fit_up, fusion_depth, heat, lap, lengths, named, picked,
    rotate_about_m, seam_line, seam_openings, seam_shows, sheets_fit, size, spot_stack, vadd, vscale, vsub, vunit,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::{PlacedSection, row_round};
use crate::weld_fusion::{FusionShape, FusionWeld, fusion_seam_round, fusion_seam_site_as_found, widest_in_hollow};
use crate::weld_rolled::turned;
use crate::weld_seam::{SeamFound, SeamPiece, SeamRefusal, SeamShows, nugget_round};
use crate::weld_spot::{MARKS, MarkTop, SpotNotice};
use crate::weld_surfacing::whole_face;

type P3 = [f64; 3];

/// How far before the face clicked the line into the sheets starts (mm).
const BEFORE: f64 = 0.01;

/// How far round its tube a seam is seen well enough from its start to be built as a straight one is (rad).
const SEEN: f64 = FRAC_PI_3;

/// How far along from its start a fusion seam's site is read, the tubes being the same all the way round (mm): so
/// short that the face lies level there within [`TOUCH`].
const AHEAD: f64 = 0.5;

/// How far off level, or off the line along the tube, a run clicked by hand is still taken as that: 5 degrees, as a slope.
pub(super) const HAND: f64 = 0.0875;

/// One tube of the lap: its two walls where the line in from the click meets them.
struct Sheet {
    part: usize,
    faces: [usize; 2],
    radii: [f64; 2],
    /// How far along that line each wall is, and how far each reaches along the axis.
    at: [f64; 2],
    reach: [[f64; 2]; 2],
    /// How far each reaches round it behind the seam's start and ahead of it (rad); `None`: all the way.
    round: [Option<[f64; 2]>; 2],
}

/// A tube's wall between two level rims: its radius, how far it reaches along the axis, and, of a piece of a tube, the ways
/// from the axis to its straight edges and how far round it goes between them.
struct Wall {
    radius: f64,
    reach: [f64; 2],
    piece: Option<(Vec<Vec3>, f64)>,
}

impl Wall {
    /// [`Sheet::round`] of it from the way `from`, about `axis`; `None` where its edges are not read.
    fn round(&self, axis: Vec3, from: Vec3) -> Option<Option<[f64; 2]>> {
        let Some((sides, span)) = &self.piece else { return Some(None) };
        reach_round(axis, from, sides, *span).map(Some)
    }
}

/// A seam round tubes lapped one in the other.
struct RoundSeam {
    /// The face clicked, and where the seam starts on it.
    lead: Picked,
    start: P3,
    /// The seam's own centre, how far along the axis from its origin that is, and the axis.
    centre: P3,
    level: f64,
    axis: P3,
    /// How far it runs about `axis`, the way it points (rad): a whole turn from one click.
    angle: f64,
    /// The run where it climbs, about `axis`, and the level it ends at: `level` where it does not.
    slant: Option<Slant>,
    end: f64,
    /// Whether the face clicked looks away from the axis.
    outward: bool,
    /// Whether the other tubes are found under the click, not picked.
    found: bool,
    /// The tubes, the one clicked first.
    sheets: Vec<Sheet>,
}

/// Face `face` of `body`, with the pieces of its skin the kernel parts it in, where it is a tube's wall about the axis `about`: a cylinder between two whole circles, or two
/// arcs of them and two lines along the axis. `None` for any other face.
fn wall(body: &Body, face: usize, about: (Vec3, Vec3), zone: f64) -> Option<Wall> {
    let on_axis = |p: Vec3, a: Vec3| same_line((p, a), about, 1e-6, zone);
    let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(body, face) else { return None };
    if !on_axis(origin, axis.vec()) {
        return None;
    }
    // (each level with the turn its arcs make)
    let (mut rims, mut sides): (Vec<(f64, f64)>, Vec<Vec3>) = (Vec::new(), Vec::new());
    let skin = whole_face(body, face);
    let own = body.edge_faces_and_points();
    let parting = |e: &usize| own.get(*e).is_some_and(|(faces, _)| faces.len() > 1 && faces.iter().all(|f| skin.contains(&(*f as usize))));
    for e in body.rim_edges(&skin).ok()?.into_iter().filter(|e| !parting(e)) {
        let (center, axis, span) = match body.edge_curve_kind(e) {
            EdgeCurveKind::Circle { center, axis, span, .. } => (center, axis, span),
            EdgeCurveKind::Line => {
                let edges = body.edge_faces_and_points();
                let points = &edges.get(e)?.1;
                sides.push(beside_line([*points.first()?, *points.last()?], about, zone)?);
                continue;
            }
            _ => return None,
        };
        if !on_axis(center, axis.vec()) {
            return None;
        }
        let level = lean(Vec3::from(vsub(arr(center), arr(about.0))), about.1);
        match rims.iter_mut().find(|(l, _)| (*l - level).abs() <= zone) {
            Some((_, turn)) => *turn += span.abs(),
            None => rims.push((level, span.abs())),
        }
    }
    let [(a, one), (b, other)] = rims[..] else { return None };
    let whole = one >= TAU - 1e-6 && other >= TAU - 1e-6;
    // (a piece's two rims go as far round as each other)
    if whole != sides.is_empty() || (one - other).abs() > 1e-6 {
        return None;
    }
    Some(Wall { radius, reach: [a.min(b), a.max(b)], piece: (!whole).then_some((sides, one)) })
}

/// The axis (a point on it and its direction) and the radius of the one round face all the picks of `line` lie on.
fn round_face(line: &[Picked], parts: &[(&str, &Body)]) -> Option<(Vec3, Vec3, f64)> {
    let first = line.first()?;
    if line.iter().any(|p| p.edge || p.part != first.part) {
        return None;
    }
    let body = parts.get(first.part)?.1;
    let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(body, first.index) else { return None };
    let skin = whole_face(body, first.index);
    if line.iter().any(|p| !skin.contains(&p.index)) {
        return None;
    }
    Some((origin, axis.vec(), radius))
}

/// What a run between two clicks on a tube is meant for.
#[derive(Clone, Copy, PartialEq)]
enum Meant {
    Level,
    Along,
    Climbs,
}

/// How far a run from `a` to `b` on the face of [`round_face`] goes round it (rad) and along it, and what it is meant for.
/// `None` for one place clicked twice.
fn step(a: Vec3, b: Vec3, (origin, axis, radius): (Vec3, Vec3, f64)) -> Option<(f64, f64, Meant)> {
    let up = lean(b - a, axis);
    let angle = Swing::between(axis, off_line(a, origin, axis), off_line(b, origin, axis))?.angle;
    let (round, high) = (angle.abs() * radius, up.abs());
    let meant = if angle.abs() > 1e-6 && high <= TOUCH.max(HAND * round) {
        Meant::Level
    } else if high <= TOUCH {
        return None;
    } else if round <= TOUCH.max(HAND * high) {
        Meant::Along
    } else {
        Meant::Climbs
    };
    Some((angle, up, meant))
}

/// How far the run between the two picks `line` turns about the axis of their round face and climbs along it. `None` for
/// other picks, and for a run meant level or along the axis.
fn climbing(line: &[Picked], parts: &[(&str, &Body)]) -> Option<[f64; 2]> {
    let [a, b] = line else { return None };
    let (angle, up, meant) = step(a.at?.into(), b.at?.into(), round_face(line, parts)?)?;
    (meant == Meant::Climbs).then_some([angle, up])
}

/// The path through the picks of `line` on one round face, each step along its axis or square round it, or as near to
/// that as a hand clicks ([`HAND`]): a step round goes the short way, and steps on the same way are one, round up to a
/// whole turn. `None` for any other picks, and for one straight run along the axis between its two clicks.
pub(super) fn legs(line: &[Picked], parts: &[(&str, &Body)]) -> Option<Vec<PathSeg>> {
    let round = round_face(line, parts)?;
    let (origin, axis, radius) = round;
    let mut segs: Vec<PathSeg> = Vec::new();
    let mut a = Vec3::from(line.first()?.at?);
    let mut held = line.len() > 2;
    for next in line.iter().skip(1) {
        let b = Vec3::from(next.at?);
        let from = off_line(a, origin, axis);
        let (angle, up, meant) = step(a, b, round)?;
        if meant == Meant::Level {
            let start = std::mem::replace(&mut a, b - axis * up);
            if let Some(PathSeg::Arc { angle: so_far, .. }) = segs.last_mut()
                && *so_far * angle > 0.0
            {
                *so_far += angle;
                if so_far.abs() > TAU + 1e-6 {
                    return None;
                }
                continue;
            }
            segs.push(PathSeg::Arc { a: start, center: start - from, axis, angle });
        } else if meant == Meant::Along {
            held |= angle.abs() * radius > TOUCH;
            let to = a + axis * up;
            let start = std::mem::replace(&mut a, to);
            if let Some(PathSeg::Line { a: from, b }) = segs.last_mut()
                && lean(*b - *from, axis) * up > 0.0
            {
                *b = a;
                continue;
            }
            segs.push(PathSeg::Line { a: start, b: a });
        } else {
            return None;
        }
    }
    (held || segs.iter().any(|seg| matches!(seg, PathSeg::Arc { .. }))).then_some(segs)
}

/// What the user is told of the clicks of seam `s` on a tube that were taken as level or along it though a hand put them
/// off that ([`HAND`]): how far, at most.
pub(super) fn straightened(s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<WeldNotice> {
    let read = || -> Option<[f64; 2]> {
        let own = own_clicks(s, parts)?;
        let round = round_face(&own, parts)?;
        let (origin, axis, radius) = round;
        let mut a = Vec3::from(own.first()?.at?);
        let mut off = [0.0_f64; 2];
        for next in own.iter().skip(1) {
            let b = Vec3::from(next.at?);
            let (angle, up, meant) = step(a, b, round)?;
            match meant {
                Meant::Level => off[0] = off[0].max(up.abs()),
                Meant::Along => off[1] = off[1].max(angle.abs() * radius),
                Meant::Climbs => {}
            }
            a = meant_run(a, (origin, axis, radius), (angle, up, meant))?.at(1.0);
        }
        Some(off)
    };
    let [level, along] = read().unwrap_or_default();
    let mut told = Vec::new();
    if level > TOUCH {
        told.push(format!("The clicks lie up to {level:.2} mm off level: the seam runs level round the tube from its first click."));
    }
    if along > TOUCH {
        told.push(format!(
            "The clicks lie up to {along:.2} mm beside the line along the tube: the seam runs straight along it from its first click."
        ));
    }
    told.into_iter().map(WeldNotice::Curved).collect()
}

/// The clicks of seam `s` on the part clicked first.
fn own_clicks(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<Picked>> {
    let line = picked(s, "line", parts).ok()?;
    let part = line.first()?.part;
    Some(line.into_iter().filter(|p| p.part == part).collect())
}

/// The run from `a` on the round face `round` that a [`step`] is meant for.
fn meant_run(a: Vec3, (origin, axis, radius): (Vec3, Vec3, f64), (angle, up, meant): (f64, f64, Meant)) -> Option<Slant> {
    let from = off_line(a, origin, axis);
    let (angle, rise) = match meant {
        Meant::Level => (angle, 0.0),
        Meant::Along => (0.0, up),
        Meant::Climbs => (angle, up),
    };
    Some(Slant { centre: a - from, axis, out: vunit(arr(from))?.into(), radius, angle, rise })
}

/// The runs between the three or more clicks of the seam `s` on one round face, each level, along or climbing.
/// `None` where none climbs ([`legs`]), and for a seam neither rolled nor fused.
fn climbs(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<Slant>> {
    if !matches!(heat(s), Ok(Heat::Resistance | Heat::Fusion(_))) {
        return None;
    }
    let own = own_clicks(s, parts).filter(|own| own.len() > 2)?;
    let round = round_face(&own, parts)?;
    let mut a = Vec3::from(own.first()?.at?);
    let (mut runs, mut any) = (Vec::new(), false);
    for next in own.iter().skip(1) {
        let to = step(a, next.at?.into(), round)?;
        any |= to.2 == Meant::Climbs;
        let run = meant_run(a, round, to)?;
        a = run.at(1.0);
        runs.push(run);
    }
    any.then_some(runs)
}

/// The seam `s` through three or more clicks on a tube, one of them higher or lower than a level run goes: each run
/// a seam of its own ([`super::seam`]), one body a kind where they meet, its From/To and lengths laid along them all. A roll
/// seam by its nugget, whose round ends close the turn. `None` for any other seam.
/// shortcut: a roll seam's marks end square and would leave a wedge open at each turn: refused; upgrade with round ends there.
pub(super) fn climbed(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Result<BuiltWeld>> {
    let runs = climbs(s, parts)?;
    if matches!(heat(s), Ok(Heat::Resistance)) && !matches!(seam_shows(s), SeamShows::Nugget { .. }) {
        return Some(Err(SeamRefusal::Invalid("a roll seam's marks are not drawn where it climbs a tube and turns: choose its nugget alone").into()));
    }
    let line = picked(s, "line", parts).ok()?;
    let lead = line.first()?.part;
    let saved = s.picks.get("line").filter(|saved| saved.len() == line.len())?;
    let (own, others): (Vec<_>, Vec<_>) = saved.iter().cloned().zip(&line).partition(|(_, p)| p.part == lead);
    let (own, others): (Vec<WeldPick>, Vec<WeldPick>) = (own.into_iter().map(|p| p.0).collect(), others.into_iter().map(|p| p.0).collect());
    let (runs, own) = one_climb(runs, own);
    Some(through(s, parts, &runs, &own, &others))
}

/// The `runs` between the clicks `own`, two that climb on as one made one: the click between them, on that climb within [`TOUCH`], is left out.
fn one_climb(runs: Vec<Slant>, mut own: Vec<WeldPick>) -> (Vec<Slant>, Vec<WeldPick>) {
    let mut kept: Vec<Slant> = Vec::new();
    for run in runs {
        let between = kept.len();
        if let Some(last) = kept.last_mut().filter(|last| last.angle * run.angle > 0.0 && between < own.len()) {
            let (angle, rise) = (last.angle + run.angle, last.rise + run.rise);
            if angle.abs() < PI && (rise * last.angle / angle - last.rise).abs() <= TOUCH {
                (last.angle, last.rise) = (angle, rise);
                own.remove(between);
                continue;
            }
        }
        kept.push(run);
    }
    (kept, own)
}

/// [`climbed`], its `runs` between the clicks `own`, with the picks on the `others`.
fn through(s: &WeldSettings, parts: &[(&str, &Body)], runs: &[Slant], own: &[WeldPick], others: &[WeldPick]) -> Result<BuiltWeld> {
    let mut starts = vec![0.0];
    for run in runs {
        starts.push(starts.last().copied().unwrap_or(0.0) + run.length());
    }
    let length = starts.last().copied().unwrap_or(0.0);
    let (mut past, row) = (Vec::new(), super::row_of(s, 0.0, false));
    let laid = row.map(|row| row_round(&row, length, false, 1, &mut past)).transpose()?;
    let stretches: Vec<[f64; 2]> =
        laid.as_ref().map_or_else(|| vec![[0.0, length]], |laid| laid.iter().filter(|l| !l.skip).map(|l| l.span.map(|f| f * length)).collect());
    let mut bare = lengths::whole_of(s);
    // (each run starts at its own first click)
    bare.picks.remove("start");
    let mut built = BuiltWeld { bodies: Vec::new(), notices: vec![WeldNotice::PathLength { length }] };
    for [from, to] in stretches {
        let mut bodies: Vec<Body> = Vec::new();
        for ((run, start), clicks) in runs.iter().zip(&starts).zip(own.windows(2)) {
            let (a, b) = ((from - start).max(0.0), (to - start).min(run.length()));
            if b - a <= TOUCH {
                continue;
            }
            let mut leg = bare.clone();
            let ends = clicks.iter().zip([0.0, 1.0]).map(|(click, share)| WeldPick { face: Some(arr(run.at(share))), ..click.clone() });
            leg.picks.insert("line".to_owned(), ends.chain(others.iter().cloned()).collect());
            if b - a < run.length() - TOUCH {
                leg.extent = Some([a, b - a]);
            }
            // (a roll seam's nugget has round ends however short its run round the tube is)
            let rolled = if matches!(heat(s), Ok(Heat::Resistance)) { read_from(&leg, parts, 0.0) } else { None };
            let mut one = match rolled {
                Some(seam) => lengths::along_curves(&leg, parts, seam.marks(&leg, parts)?, &seam.course()),
                None => super::seam(&leg, parts)?.0,
            };
            // (the path's length and course are told of it all)
            one.notices.retain(|n| !matches!(n, WeldNotice::PathLength { .. } | WeldNotice::PathCourse { .. } | WeldNotice::ExtentPastEnd { .. }));
            let own = std::mem::take(&mut one.bodies);
            seam_openings::join(&mut built, one);
            let ahead = [0.0, JUST_ON].map(|share| arr(run.at(share)));
            if bodies.is_empty() { bodies = own } else { united(&mut bodies, &own, ahead, run.radius, size(s, "w")?)? }
        }
        built.bodies.extend(bodies);
    }
    let Some(laid) = laid else { return Ok(built) };
    let at = |along: f64| {
        let k = starts.partition_point(|start| *start <= along).clamp(1, runs.len()) - 1;
        let run = runs[k];
        arr(run.at(((along - starts[k]) / run.length()).clamp(0.0, 1.0)))
    };
    if s.extent.is_some() {
        let mut points = vec![(0.0, at(0.0))];
        for (run, start) in runs.iter().zip(&starts) {
            let steps = run.points();
            let each = run.length() / (steps.len() - 1).max(1) as f64;
            points.extend(steps.into_iter().enumerate().skip(1).map(|(k, p)| (start + k as f64 * each, arr(p))));
        }
        built.notices.push(WeldNotice::PathCourse { points });
    }
    if s.spans.is_some() {
        let placed = laid.iter().map(|l| {
            let along = l.span.map(|f| f * length);
            PlacedSection { number: l.number, ends: along.map(at), skip: l.skip, other_side: false, along }
        });
        built.notices.push(super::sections_told([at(0.0), at(length)], placed.collect(), false));
        built.notices.extend(past.into_iter().map(WeldNotice::Fillet));
    } else if !past.is_empty() {
        built.notices.push(WeldNotice::ExtentPastEnd { length });
    }
    Ok(built)
}

/// The share of a run whose end shows which way it sets off.
const JUST_ON: f64 = 1e-3;

/// The bodies `own` of a run that meets the one of `all`, joined to them, a kind to a kind ([`crate::weld_fusion::met`]).
fn united(all: &mut [Body], own: &[Body], ahead: [P3; 2], radius: f64, w: f64) -> Result<()> {
    const APART: SeamRefusal = SeamRefusal::NotBuiltOnCurved("a seam that turns from one run on a tube into the next");
    // (over an opening a run is more than one length)
    if own.len() != all.len() {
        return Err(APART.into());
    }
    for (all, one) in all.iter_mut().zip(own) {
        let joined = crate::weld_fusion::met(all, one, ahead, radius, w).ok_or(APART)?;
        *all = joined;
    }
    Ok(())
}

/// The seam `s` names round tubes lapped one in the other. `None` for any other seam.
fn read(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<RoundSeam> {
    read_from(s, parts, SEEN)
}

/// [`read`], of a run between two clicks that turns by more than `least` (rad); one that climbs is read however short.
fn read_from(s: &WeldSettings, parts: &[(&str, &Body)], least: f64) -> Option<RoundSeam> {
    if !matches!(heat(s), Ok(Heat::Resistance | Heat::Fusion(_))) {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let lead = *line.first()?;
    let own: Vec<Picked> = line.iter().filter(|p| p.part == lead.part).copied().collect();
    let climbs = climbing(&own, parts);
    let one_click = own.len() == 1;
    let turn = if one_click {
        TAU
    } else if let Some([angle, _]) = climbs {
        angle
    } else {
        let [PathSeg::Arc { angle, .. }] = legs(&own, parts)?[..] else { return None };
        if angle.abs() <= least {
            return None;
        }
        angle
    };
    let (body, click, w) = (parts.get(lead.part)?.1, lead.at?, size(s, "w").ok()?);
    let zone = zone_tolerance().ok()?;
    let own: Vec<usize> =
        if lead.edge { body.edge_faces_and_points().get(lead.index)?.0.iter().map(|&f| f as usize).collect() } else { vec![lead.index] };
    let (face, about, [low, high]) = own.into_iter().find_map(|f| {
        let Some(FaceSurface::Cylinder { origin, axis, .. }) = face_surface(body, f) else { return None };
        let about = (origin, axis.vec());
        Some((f, about, wall(body, f, about, zone)?.reach))
    })?;
    let axis = arr(about.1);
    // through the click, or the seam's width in from the edge clicked, as from a straight one
    let clicked = lean(Vec3::from(vsub(click, arr(about.0))), about.1);
    let level = match lead.edge {
        true if clicked - low < high - clicked => low + w,
        true => high - w,
        false => clicked,
    };
    if !(low..=high).contains(&level) {
        return None;
    }
    let start = vadd(click, vscale(axis, level - clicked));
    let out = arr(body.face_normal_at(face, start.into()).ok().flatten()?);
    let area = picked(s, "area", parts).ok()?;
    let below: Vec<usize> = named(&[&line, &area]).into_iter().filter(|&i| i != lead.part).collect();
    let order = spot_stack(lead.part, face, &below, start, parts).ok()?;
    let (way, from) = (Vec3::from(vscale(axis, turn.signum())), off_line(start.into(), about.0, about.1));
    let tube = |&part: &usize| {
        let sheet = parts.get(part)?.1;
        let mut hits = sheet.face_hits_by_ray(vadd(start, vscale(out, BEFORE)), vscale(out, -1.0)).ok()?;
        hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        let [near, far, ..] = &hits[..] else { return None };
        let (a, b) = (wall(sheet, near.face, about, zone)?, wall(sheet, far.face, about, zone)?);
        let round = [a.round(way, from)?, b.round(way, from)?];
        Some(Sheet {
            part,
            faces: [near.face, far.face],
            radii: [a.radius, b.radius],
            at: [near.distance, far.distance],
            reach: [a.reach, b.reach],
            round,
        })
    };
    let mut sheets: Vec<Sheet> = order.iter().filter_map(tube).collect();
    sheets.sort_by(|a, b| a.at[0].total_cmp(&b.at[0]));
    if below.is_empty() {
        // (found, not picked: one apart past the second is another part, as under a spot)
        let apart = (2..sheets.len()).find(|&k| sheets[k].at[0] - sheets[k - 1].at[1] > zone);
        sheets.truncate(apart.unwrap_or(sheets.len()));
        if sheets.get(1).map(|sheet| &sheet.part) != order.get(1) {
            return None;
        }
    } else if sheets.len() < order.len() {
        return None;
    }
    if sheets.len() < 2 || sheets[0].part != lead.part {
        return None;
    }
    // (one click runs all the way round whole tubes only)
    if one_click && sheets.iter().any(|sheet| sheet.round != [None; 2]) {
        return None;
    }
    let outward = lean(Vec3::from(out), off_line(Vec3::from(start), about.0, about.1)) > 0.0;
    let centre = vadd(arr(about.0), vscale(axis, level));
    let slant = climbs.and_then(|[angle, up]| {
        let out = vsub(start, centre);
        let (about, way) = (vscale(axis, angle.signum()), Vec3::from(vunit(out)?));
        let radius = lean(Vec3::from(out), way);
        Some(Slant { centre: centre.into(), axis: about.into(), out: way, radius, angle: angle.abs(), rise: up * angle.signum() })
    });
    Some(RoundSeam {
        lead: Picked { index: face, at: Some(start), edge: false, ..lead },
        slant,
        end: level + climbs.map_or(0.0, |[_, up]| up),
        start,
        centre,
        level,
        axis: vscale(axis, turn.signum()),
        angle: turn.abs(),
        outward,
        found: below.is_empty(),
        sheets,
    })
}

impl RoundSeam {
    /// The circle, or the arc of it, it runs along on the face clicked; a climbing run in short lines on it.
    fn course(&self) -> Vec<PathSeg> {
        if let Some(slant) = &self.slant {
            return slant.points().windows(2).map(|p| PathSeg::Line { a: p[0], b: p[1] }).collect();
        }
        vec![PathSeg::Arc { a: self.start.into(), center: self.centre.into(), axis: self.axis.into(), angle: self.angle }]
    }

    /// Where `run`, a stretch of [`RoundSeam::course`], starts on the face, how far it turns about the axis and climbs along
    /// it, and the level it ends at. `None` for no stretch.
    fn stretch(&self, run: &[PathSeg]) -> Option<(P3, [f64; 2], f64)> {
        let (first, last) = (run.first()?, run.last()?);
        let Some(slant) = &self.slant else {
            let angle = run.iter().map(|seg| if let PathSeg::Arc { angle, .. } = seg { *angle } else { 0.0 }).sum();
            return Some((arr(first.start()), [angle, 0.0], self.level));
        };
        let (a, b) = (slant.share(first.start()), slant.share(last.end()));
        Some((arr(slant.at(a)), [slant.angle * (b - a), slant.rise * (b - a)], self.level + (self.end - self.level) * b))
    }

    /// Refuses a seam `w` wide that comes nearer than half of that to the straight edge of a half shell.
    /// shortcut: read for the whole run between the clicks, also where its From/To stops short of the edge.
    fn clear_of_sides(&self, w: f64, order: &[usize], parts: &[(&str, &Body)]) -> Result<()> {
        for (k, sheet) in self.sheets.iter().enumerate() {
            for ((face, r), round) in sheet.faces.into_iter().zip(sheet.radii).zip(sheet.round) {
                if round.is_some_and(|[behind, ahead]| behind.min(ahead - self.angle) * r < w / 2.0) {
                    return Err(WeldBuildRefusal::from(SeamRefusal::EdgeInsideSeam { sheet: k, face }).on_sheets(order, parts));
                }
            }
        }
        Ok(())
    }

    /// The seam welded by a fusion process, each of its From/To and lengths a seam with both its ends.
    fn melted(&self, s: &WeldSettings, parts: &[(&str, &Body)], shape: FusionShape) -> Result<BuiltWeld> {
        let course = self.course();
        let laid = lengths::stretches(s, parts, &course, false)?;
        let order: Vec<usize> = self.sheets.iter().map(|sheet| sheet.part).collect();
        let sheets: Vec<&Body> = order.iter().filter_map(|&i| Some(parts.get(i)?.1)).collect();
        let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
        let mut w = size(s, "w")?;
        // (in a hollow too narrow for it the widest that fits, told: W507)
        let fits = sheets.first().and_then(|body| widest_in_hollow(body, self.lead.index, self.start));
        if let Some(fits) = fits.filter(|fits| w > fits * (1.0 + 1e-9)) {
            built.notices.push(WeldNotice::SizeReduced { share: fits / w });
            w = fits;
        }
        self.clear_of_sides(w, &order, parts)?;
        let whole = [course.clone()];
        for run in laid.as_ref().map_or(&whole[..], |laid| laid.runs.as_slice()) {
            let Some((start, angle, end)) = self.stretch(run) else { continue };
            let r = self.sheets.first().map_or(1.0, |sheet| sheet.radii[0]);
            let ahead = vadd(self.centre, rotate_about_m(vsub(start, self.centre), self.axis, angle[0].min(AHEAD / r)));
            let on = |sheets: &[&Body]| fusion_seam_site_as_found(sheets, 0, self.lead.index, start, &[SeamPiece::Line { to: ahead }], w);
            // on tubes found, the nearest one only when the stack does not take it, as along a straight seam
            let found = match on(&sheets) {
                Err(_) if self.found && sheets.len() > 2 => on(&sheets[..2]),
                found => found,
            };
            let SeamFound { site, notices: off, gaps } = found.map_err(|e| WeldBuildRefusal::from(e).on_sheets(&order, parts))?;
            // (the site is its start's: a run that climbs must stay on the tubes at its end too)
            for (k, sheet) in self.sheets.iter().enumerate().take(site.sheets.len()) {
                for (face, [low, high]) in sheet.faces.into_iter().zip(sheet.reach) {
                    if self.slant.is_some() && (end - low).min(high - end) < w / 2.0 {
                        return Err(WeldBuildRefusal::from(SeamRefusal::EdgeInsideSeam { sheet: k, face }).on_sheets(&order, parts));
                    }
                }
            }
            let (thicknesses, left) = sheets_fit::fused(s, &site.sheets, (&gaps[..], &off[..]), !self.found, &order, parts)?;
            let depth = fusion_depth(s);
            let weld = FusionWeld { start: site.start, path: site.path.clone(), normal: site.normal, thicknesses, width: w, shape, depth };
            let made = fusion_seam_round(&sheets, &site, &weld, (self.axis, angle))?;
            let left = left.into_iter().chain(super::faying_size(&weld));
            built.bodies.extend(made.pieces.into_iter().map(|piece| piece.body));
            for notice in made.notices.into_iter().map(WeldNotice::Seam).chain(left) {
                if !built.notices.contains(&notice) {
                    built.notices.push(notice);
                }
            }
        }
        let Some(laid) = laid else { return Ok(lengths::along_curves(s, parts, built, &course)) };
        built.notices.extend(laid.notices);
        Ok(built)
    }

    /// Its marks, a ring a zone on the outermost and on the innermost face, its nugget, as asked, and how the sheets fit.
    fn marks(&self, s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
        let (marked, nugget) = match seam_shows(s) {
            SeamShows::Marks => (true, None),
            SeamShows::MarksAndNugget { depth } => (true, Some(depth)),
            SeamShows::Nugget { depth } => (false, Some(depth)),
        };
        if s.seam_pitch.is_some() {
            let why = "a seam all the way round two tubes is laid as one band, not as spots at a pitch: leave the spot pitch out";
            return Err(SeamRefusal::Invalid(why).into());
        }
        let MarkTop::Flat { thickness } = MARKS.top else {
            return Err(SeamRefusal::Invalid("seam marks that are not flat").into());
        };
        let (w, zone) = (size(s, "w")?, zone_tolerance().map_err(|e| super::KernelError::Failed(format!("zone tolerance: {e}")))?);
        if !(w.is_finite() && thickness * w >= zone) {
            return Err(SeamRefusal::Invalid("a seam so narrow that its marks are thinner than the zone tolerance").into());
        }
        let h = thickness * w;
        let order: Vec<usize> = self.sheets.iter().map(|sheet| sheet.part).collect();
        self.clear_of_sides(w, &order, parts)?;
        let [core, band, mut edge] = [MARKS.core, MARKS.band, MARKS.edge].map(|f| f * w / 2.0);
        for (k, sheet) in self.sheets.iter().enumerate() {
            for (face, [low, high]) in sheet.faces.into_iter().zip(sheet.reach) {
                let room = (self.level.min(self.end) - low).min(high - self.level.max(self.end));
                if room < band - zone {
                    return Err(WeldBuildRefusal::from(SeamRefusal::EdgeInsideSeam { sheet: k, face }).on_sheets(&order, parts));
                }
                edge = edge.min(room).max(band);
            }
        }
        let mut spans = vec![[-core, core], [-band, -core], [core, band]];
        // (an edge zone held to the band's width is not drawn)
        if edge - band >= zone {
            spans.extend([[-edge, -band], [band, edge]]);
        }
        let from = vunit(vsub(self.start, self.centre)).ok_or(SeamRefusal::Invalid("a seam round no axis"))?;
        let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
        let (first, last) = (self.sheets.first(), self.sheets.last());
        let faces = [(first.map(|sheet| sheet.radii[0]), self.outward), (last.map(|sheet| sheet.radii[1]), !self.outward)];
        for (radius, outward) in faces {
            let Some(r) = radius.filter(|_| marked) else { continue };
            let skin = if outward { [r, r + h] } else { [r - h, r] };
            for span in &spans {
                let Some(slant) = &self.slant else {
                    built.bodies.push(turned(self.centre, self.axis, from, skin, *span, self.angle).map_err(SeamRefusal::from)?);
                    continue;
                };
                let (plane, section) = slant.skin(skin, *span).ok_or(SeamRefusal::Invalid("a seam that climbs a tube by no length"))?;
                let swept = solidcraft_kernel::sweep_helix(&plane, &section, slant.centre, slant.axis, slant.pitch(), slant.turns());
                built.bodies.push(swept.map_err(SeamRefusal::from)?);
            }
        }
        if let Some(depth) = nugget {
            let [first, second] = &self.sheets[..] else {
                let why = "a seam's nugget is drawn between two sheets only: choose the marks alone for more sheets";
                return Err(SeamRefusal::Invalid(why).into());
            };
            let thick = |sheet: &Sheet| (sheet.radii[0] - sheet.radii[1]).abs();
            let (inner, outer) = if self.outward { (second, first) } else { (first, second) };
            let radius = (first.radii[1] + second.radii[0]) / 2.0;
            let level = Slant { centre: self.centre.into(), axis: self.axis.into(), out: from.into(), radius, angle: self.angle, rise: 0.0 };
            let run = self.slant.map_or(level, |slant| Slant { radius, ..slant });
            built.bodies.push(nugget_round([thick(inner), thick(outer)], depth, w, &run)?);
        }
        for (k, pair) in self.sheets.windows(2).enumerate() {
            let gap = pair[1].at[0] - pair[0].at[1];
            let notice = match gap {
                g if g > zone => SpotNotice::Gap { sheet: k + 1, gap },
                g if g < -zone => SpotNotice::Overlap { sheet: k + 1, overlap: -gap },
                _ => continue,
            };
            built.notices.push(fit_up(notice, None, &order, parts));
        }
        Ok(built)
    }
}

/// The fusion seam `s` along `segs`, runs along a tube and round it ([`legs`]): each run a seam of its own, and one body
/// a kind (cap, zone, root) where they meet. Its From/To and lengths are laid along the whole path. The start its
/// From/To chose afresh comes with it.
pub(super) fn by_legs(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    lead: Picked,
    area: &[Picked],
    segs: &[PathSeg],
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let bare = lengths::whole_of(s);
    let found = lengths::stretches(s, parts, segs, true)?;
    let whole = [segs.to_vec()];
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    for run in found.as_ref().map_or(&whole[..], |found| found.runs.as_slice()) {
        let mut bodies: Vec<Body> = Vec::new();
        for (k, seg) in run.iter().enumerate() {
            let at = arr(seg.start());
            let lead = Picked { at: Some(at), ..lead };
            let (mut leg, _) = lap::turned(&bare, parts, lead, area, std::slice::from_ref(seg), false)?;
            // (the path's length is told of it all)
            leg.notices.retain(|n| !matches!(n, WeldNotice::PathLength { .. }));
            let own = std::mem::take(&mut leg.bodies);
            seam_openings::join(&mut built, leg);
            if k == 0 {
                bodies = own;
                continue;
            }
            let to = match seg {
                PathSeg::Arc { center, axis, angle, .. } => {
                    let c = arr(*center);
                    vadd(c, rotate_about_m(vsub(at, c), arr(*axis), angle * JUST_ON))
                }
                _ => arr(seg.end()),
            };
            let radius = own_clicks(s, parts).and_then(|own| round_face(&own, parts)).map_or(0.0, |round| round.2);
            united(&mut bodies, &own, [at, to], radius, size(s, "w")?)?;
        }
        built.bodies.extend(bodies);
    }
    let Some(found) = found else { return Ok((lengths::along_curves(s, parts, built, segs), None)) };
    built.notices.extend(found.notices);
    Ok((built, found.start))
}

/// The place a seam round tubes or cones starts at, and its path: all the way round, or through its clicks.
/// `None` for any other seam.
pub(super) fn ring(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(Picked, Vec<PathSeg>)> {
    read(s, parts).map(|seam| (seam.lead, seam.course())).or_else(|| super::cone_seam::ring(s, parts)).or_else(|| {
        let (line, _) = seam_line(s, parts).ok()?;
        let climbing = || {
            // (one run's end is the next one's start)
            let runs = climbs(s, parts)?;
            let points: Vec<Vec3> = runs.iter().enumerate().flat_map(|(k, run)| run.points().into_iter().skip(usize::from(k > 0))).collect();
            Some(points.windows(2).map(|p| PathSeg::Line { a: p[0], b: p[1] }).collect())
        };
        Some((*line.first()?, legs(&line, parts).or_else(climbing)?))
    })
}

/// The seam `s` round lapped tubes, cut to its lengths. `None` for any other seam.
pub(super) fn laid(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Result<BuiltWeld>> {
    let seam = read(s, parts)?;
    if let Ok(Heat::Fusion(shape)) = heat(s) {
        return Some(seam.melted(s, parts, shape));
    }
    Some(seam.marks(s, parts).map(|built| lengths::along_curves(s, parts, built, &seam.course())))
}
