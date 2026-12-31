//! Extrusions, revolutions, sweeps, lofts and screw sweeps of numbered profile pieces, built by
//! scx through the adapter ([`crate::scx::ops::sweeps`]); the result comes back as an scx body
//! with its history.
//!
//! History is in the builders' vocabulary ([`FaceOrigin::Profile`], [`FaceOrigin::Cap`]), read
//! from scx's typed record of the faces by role. A wall the adapter names by its place in the
//! profile it was handed is renamed here by the drawn segments its piece stands for
//! ([`Piece::numbers`]).

use std::collections::BTreeSet;
use std::sync::Arc;

use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::history::FaceOrigin as Origin;
use solidcraft_kernel_api::{HeldBody, SweepOptions};
use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use crate::body::Body;
use crate::failure::location::{Placed, Site, place};
use crate::numbered::{NumberedLoop, NumberedRegion};
use crate::scx::ScxBody;
use crate::scx::ops::sweeps as xsweeps;
use crate::{KernelError, Result};

/// A profile segment as a sweep gets it, with the profile segments it stands for.
#[derive(Clone)]
pub(crate) struct Piece {
    pub seg: Seg2,
    pub numbers: Vec<usize>,
    /// The segment as drawn that names it: itself, or for collinear lines joined into one, the
    /// first of them.
    pub drawn: Seg2,
    /// It carries on the piece before it as one curve (pieces of one ellipse or spline).
    pub joins_previous: bool,
}

/// The segments of `loops` as pieces, loop after loop.
pub(crate) fn pieces<'a>(loops: impl IntoIterator<Item = &'a NumberedLoop>) -> Vec<Piece> {
    loops
        .into_iter()
        .flat_map(|l| l.lp.segs.iter().enumerate().map(|(i, s)| Piece { seg: *s, numbers: l.numbers(i).to_vec(), drawn: *s, joins_previous: false }))
        .collect()
}

/// The pieces of `joined` (`drawn` with collinear lines joined): outer loop, then holes, each
/// joined line named by the first line drawn under it.
pub(crate) fn region_pieces(joined: &NumberedRegion, drawn: &NumberedRegion) -> Vec<Piece> {
    let firsts: Vec<Seg2> = drawn.loops().flat_map(|l| l.lp.segs.iter().copied()).collect();
    pieces(joined.loops())
        .into_iter()
        .map(|mut x| {
            if x.numbers.len() > 1
                && let Some(first) = firsts.iter().find(|d| d.start() == x.seg.start())
            {
                x.drawn = *first;
            }
            x
        })
        .collect()
}

fn not_supported(what: &str) -> KernelError {
    KernelError::Failed(format!("not supported yet: {what}"))
}

/// How an extrusion's walls lean.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Draft {
    /// Radians; positive grows the profile (as [`crate::extrude_tapered`] takes it).
    pub taper: f64,
    /// A height (less than the distance) the walls first stand straight for, before they slope
    /// on to the same far end ([`crate::extrude_tapered_between`]'s foot).
    pub foot: f64,
    /// How the sharp corners close.
    pub corner: crate::DraftCorner,
}

/// Refuses what no sweep does, before any work.
pub(crate) fn refuse(what: &str) -> KernelError {
    not_supported(what)
}

/// How close a profile's pieces must meet to close a loop.
fn meets(a: Vec2, b: Vec2) -> bool {
    a.dist(b) <= 1e-9 * (1.0 + a.len().max(b.len()))
}

/// The closed loops `pieces` run in, in order: each loop ends where its first piece starts.
pub(crate) fn loops_of(pieces: &[Piece]) -> Result<Vec<Loop2>> {
    let mut out = Vec::new();
    let mut lp: Vec<Seg2> = Vec::new();
    for x in pieces {
        lp.push(x.seg);
        if let Some(first) = lp.first()
            && meets(x.seg.end(), first.start())
        {
            out.push(Loop2 { segs: std::mem::take(&mut lp) });
        }
    }
    if !lp.is_empty() || out.is_empty() {
        return Err(KernelError::Invalid("the profile's pieces do not close".into()));
    }
    Ok(out)
}

/// Which pieces go on the curve of the piece before them ([`Piece::joins_previous`]), loop by loop
/// as [`loops_of`] closes them; empty when none does (each piece its own wall).
fn joins_of(pieces: &[Piece]) -> Result<Vec<Vec<bool>>> {
    if !pieces.iter().any(|x| x.joins_previous) {
        return Ok(Vec::new());
    }
    let mut rest = pieces;
    let mut out = Vec::new();
    for lp in loops_of(pieces)? {
        let (this, after) = rest.split_at_checked(lp.segs.len()).ok_or_else(|| KernelError::Invalid("the profile's pieces do not close".into()))?;
        out.push(this.iter().map(|x| x.joins_previous).collect());
        rest = after;
    }
    Ok(out)
}

/// Whether `t` goes on the curve of `s`, the segment before it ([`Piece::joins_previous`]): what
/// the held kernel asks of a profile's neighbouring segments.
fn one_curve_of(pieces: &[Piece]) -> impl Fn(&Seg2, &Seg2) -> bool {
    move |s, t| pieces.windows(2).any(|w| matches!(w, [a, b] if b.joins_previous && a.seg == *s && b.seg == *t))
}

/// The region `pieces` bound: the first loop outer, the rest holes.
fn region_of(pieces: &[Piece]) -> Result<Region2> {
    let mut loops = loops_of(pieces)?.into_iter();
    let outer = loops.next().ok_or_else(|| KernelError::Invalid("the profile has no loop".into()))?;
    Ok(Region2 { outer, holes: loops.collect() })
}

/// The one loop `pieces` close.
fn loop_of(pieces: &[Piece]) -> Result<Loop2> {
    match <[Loop2; 1]>::try_from(loops_of(pieces)?) {
        Ok([l]) => Ok(l),
        Err(_) => Err(KernelError::Invalid("the section is not one closed loop".into())),
    }
}

fn numbers_of<'a>(pieces: impl IntoIterator<Item = &'a Piece>) -> Vec<Vec<usize>> {
    pieces.into_iter().map(|x| x.numbers.clone()).collect()
}

/// The scx body the adapter made, its walls renamed from their place in the profile it was handed
/// (`Profile { segment: i }`) to the drawn segments `numbers[i]`; with `flip_caps` the start and
/// end caps change places (a loft built from the section given last).
fn renamed(what: &str, made: Arc<dyn HeldBody>, numbers: Option<&[Vec<usize>]>, flip_caps: bool) -> Result<Body> {
    let b = crate::scx::ours(&*made).map_err(KernelError::from)?;
    let mut history = b.history.clone();
    if let Some(h) = &mut history {
        for (_, prov) in &mut h.faces {
            let mut out = Vec::with_capacity(prov.origins.len());
            for o in &prov.origins {
                match *o {
                    Origin::Profile { segment } => match numbers.and_then(|n| n.get(segment)) {
                        Some(ns) => out.extend(ns.iter().map(|n| Origin::Profile { segment: *n })),
                        None => out.push(*o),
                    },
                    Origin::Cap { end } if flip_caps => out.push(Origin::Cap { end: !end }),
                    _ => out.push(*o),
                }
            }
            out.sort_unstable();
            out.dedup();
            prov.origins = out;
        }
    }
    made_from_nothing(
        what,
        Body::of_scx(ScxBody {
            body: Arc::clone(b.shared()),
            history,
            ids: std::sync::OnceLock::new(),
            joins: std::sync::OnceLock::new(),
            display_holes: Arc::default(),
            folded: b.folded.clone(),
            creases_read: b.creases_read,
        }),
    )
}

/// Why the sweep `body` folds through itself, where it does ([`Body::is_folded_sweep`]): the place
/// of its tightest bend, the path's radius there and how far the profile reaches (main's #38478,
/// #39597). `None` for any other body.
pub fn folded_sweep_words(body: &Body) -> Option<String> {
    folded_sweep_said(body).map(|(words, _)| words)
}

/// [`folded_sweep_words`] with the place they name.
pub fn folded_sweep_said(body: &Body) -> Option<(String, Placed)> {
    let held = body.scx_held().ok()?;
    let folds = &held.folded.as_ref()?.faces.folds;
    folds.iter().min_by(|a, b| a.radius.total_cmp(&b.radius)).map(fold_words)
}

/// [`folded_sweep_said`] of one bend.
pub(crate) fn fold_words(fold: &scx_paths::Fold) -> (String, Placed) {
    let mm = crate::blend::trimmed_mm;
    let (x, y, z) = (fold.at.x, fold.at.y, fold.at.z);
    place(
        format!(
            "the profile reaches too far into a bend in the path: at ({}, {}, {}) the path's radius is {} mm and the profile reaches {} mm towards the inside of the bend: keep it within the radius there, or widen the bend",
            mm(x),
            mm(y),
            mm(z),
            mm(fold.radius),
            mm(fold.reach)
        ),
        Site::at([x, y, z]),
    )
}

/// scx's refusal of a sweep for a piece of its path, or two that run into each other, in the user's
/// words (behaviour decision 264): scx numbers the pieces from 0 along the path as it was given, the
/// user reads them from 1 (decision 98). It carries the place where scx gives one. `None` for a
/// refusal that is no piece's.
pub(crate) fn path_refused(e: &scx_make::MakeError) -> Option<solidcraft_kernel_api::BackendError> {
    use scx_make::{MakeError, Refusal as R, Unsupported as U};
    use solidcraft_kernel_api::BackendError;
    let mm = crate::blend::trimmed_mm;
    let shown = solidcraft_values::numbering::shown;
    let percent = |fraction: f64| crate::blend::trimmed_mm((fraction * 1000.0).round() / 10.0);
    let invalid = |said: String| Some(BackendError::Invalid(said));
    match e {
        MakeError::Refused(refusal) => match *refusal {
            R::TightArc { piece, radius, reach } => invalid(format!(
                "the profile reaches too far into a bend in the path: in piece {} of the path the radius is {} mm and the profile reaches {} mm towards the inside of the bend: keep it within the radius there, or widen the bend",
                shown(piece),
                mm(radius),
                mm(reach)
            )),
            R::MitresMeet { piece } => invalid(format!(
                "piece {} of the path is too short for the corners at its two ends: the profile's walls would fold there. Make that piece longer or the profile narrower",
                shown(piece)
            )),
            R::ShortPiece { piece, length } => invalid(format!(
                "piece {} of the path is too short to sweep: it carries a corner of the profile only {} mm along. Make that piece longer, or leave it out",
                shown(piece),
                mm(length)
            )),
            R::ArcTurn { piece, angle } => invalid(format!(
                "the arc in piece {} of the path turns by {}°, a whole turn or nearly one, so the sweep would run into itself: shorten the arc",
                shown(piece),
                mm(angle.to_degrees())
            )),
            R::HelixStations { piece, .. } => {
                invalid(format!("the helix in piece {} of the path has too many turns for one sweep: use fewer turns, or sweep it in parts", shown(piece)))
            }
            R::HelixPrecision { piece } => invalid(format!(
                "the helix in piece {} of the path is too small beside the rest of the path to be swept with it: sweep it on its own",
                shown(piece)
            )),
            R::MeetsItself { first, second } => invalid(format!(
                "the sweep may run into itself: the path comes back near itself at {}% and {}% of its length. Lead the path farther from itself there, or make the profile smaller",
                percent(first),
                percent(second)
            )),
            R::PiecesMeet { first, second, at } => Some(
                BackendError::Invalid(format!(
                    "the sweep runs into itself: piece {} of the path meets piece {} at ({}, {}, {}). Lead the path farther from itself there, or make the profile smaller",
                    shown(second),
                    shown(first),
                    mm(at.x),
                    mm(at.y),
                    mm(at.z)
                ))
                .at(Site::at([at.x, at.y, at.z]).into()),
            ),
            R::PiecesUndecided { first, second } => invalid(format!(
                "pieces {} and {} of the path come so near each other that it can't be told whether the sweep runs into itself there. Lead them farther apart, or make the profile smaller",
                shown(first),
                shown(second)
            )),
            _ => None,
        },
        MakeError::Unsupported(unsupported) => {
            let said = match *unsupported {
                U::WallsBesideAxis { piece, reach, .. } => format!(
                    "the profile reaches {} mm past the middle of the bend in piece {} of the path, and the walls on either side of the bend lie on each other there: widen the bend or make the profile narrower",
                    mm(reach),
                    shown(piece)
                ),
                U::HelixPiece { piece } => format!("piece {} of the path is a helix, which can't be swept together with the rest of this path", shown(piece)),
                U::EndsWallLost { piece } => {
                    format!("the ends of the sweep lie against each other, and the wall along piece {} of the path is lost where they join", shown(piece))
                }
                U::CornerWallLost { piece } => {
                    format!("the wall along piece {} of the path is lost at a corner beside an arc: make the corner round, or the profile narrower", shown(piece))
                }
                U::CornerOnArc { corner } | U::CornerCurved { corner } => {
                    format!("corner {} of the path is beside an arc, and the sweep's walls can't be joined there: make the corner round", shown(corner))
                }
                _ => return None,
            };
            Some(BackendError::Failed(format!("not supported yet: {said}")))
        }
        _ => None,
    }
}

/// `body`, `what` made from no operands, with the history scx gave it as the body's own
/// ([`Body::history`]), checked over no operands (a history that does not hold is refused),
/// and the body checked as the evaluation's validation mode says ([`crate::validation`]).
pub(crate) fn made_from_nothing(what: &str, body: Body) -> Result<Body> {
    let body = match body.kernel_history(Some(&[])) {
        Some(Ok(history)) => body.with_history(history, &[])?,
        Some(Err(e)) => return Err(e),
        None => body,
    };
    crate::validation::check_step(what, body)
}

/// The cylinder of radius `radius` on `plane` from `lo` to `hi` along its normal: the extrusion
/// of `region`, its one circle.
pub(crate) fn cylinder(plane: &Plane, radius: f64, lo: f64, hi: f64, region: &Region2) -> Result<Body> {
    if !(radius.is_finite() && radius > 0.0) {
        return Err(KernelError::Invalid("cylinder radius".into()));
    }
    let numbered =
        crate::numbered::number_regions(std::slice::from_ref(region)).pop().ok_or_else(|| KernelError::Invalid("cylinder profile".into()))?;
    extrude(plane, &pieces(numbered.loops()), Some(region), lo, hi - lo, 1.0, None)
}

/// The profile `pieces` (of `region` as drawn, where given) on `plane`, moved `from` along its
/// normal and extruded `distance` along `sign` × the normal, its walls leaning by `draft`.
pub(crate) fn extrude(
    plane: &Plane,
    pieces: &[Piece],
    region: Option<&Region2>,
    from: f64,
    distance: f64,
    sign: f64,
    draft: Option<Draft>,
) -> Result<Body> {
    let sign = if sign < 0.0 { -1.0 } else { 1.0 };
    let (drawn, numbers) = match region {
        Some(r) => (r.clone(), None),
        None => (region_of(pieces)?, Some(numbers_of(pieces))),
    };
    if let Some(d) = draft {
        // Starting off the profile's plane, `pieces` are the section where the solid starts
        // (`crate::build`'s draft extrusion offsets the profile there), so that section is the
        // region on the plane moved there, numbered as the pieces are.
        let (base, drawn, numbers, from) =
            if from == 0.0 { (*plane, drawn, numbers, 0.0) } else { (plane.offset(from), region_of(pieces)?, Some(numbers_of(pieces)), 0.0) };
        let taper = solidcraft_kernel_api::Taper { from, to: from + distance, foot: d.foot, dir_sign: sign, angle: d.taper, corner: d.corner };
        let made = xsweeps::extrude_tapered(&base, &drawn, &taper)?;
        return renamed("a tapered extrusion", made, numbers.as_deref(), false);
    }
    let joins = one_curve_of(pieces);
    let whole = region.is_some() && pieces.iter().any(|x| x.numbers.len() > 1 || x.joins_previous);
    let sides = if whole { solidcraft_kernel_api::ExtrudeSides::Whole(&joins) } else { solidcraft_kernel_api::ExtrudeSides::AsDrawn };
    let made = xsweeps::extrude(plane, &drawn, from, from + sign * distance, sides)?;
    let body = renamed("an extrusion", made, numbers.as_deref(), false)?;
    let Some(region) = region.filter(|_| sign > 0.0) else { return Ok(body) };
    let Some(sources) = body.history().map(|h| extrusion_sources(h, plane, pieces, region, from, distance)).transpose()? else { return Ok(body) };
    Ok(body.with_face_sources(Some(Arc::new(sources))))
}

/// What a face of a swept body is.
#[derive(Clone, Debug, PartialEq)]
enum Role {
    Start,
    End,
    /// A wall, swept from these pieces.
    Wall(BTreeSet<usize>),
    Unknown,
}

/// The construction sources [`extrude`] gives its faces, for a straight extrusion of `pieces` (as
/// [`crate::build::extrusion_plans`] plans it) from `from` by `distance`, read from its history
/// (each wall's profile segments, each cap's end): a face whose history is none of those has none.
pub(crate) fn extrusion_sources(
    history: &crate::history::History,
    plane: &Plane,
    pieces: &[Piece],
    region: &Region2,
    from: f64,
    distance: f64,
) -> Result<Vec<Option<crate::FaceSource>>> {
    use crate::history::FaceOrigin;
    let base = plane.offset(from);
    let top = plane.offset(from + distance);
    let roles: Vec<Role> = history
        .faces
        .iter()
        .map(|f| match f.origins[..] {
            [FaceOrigin::Cap { end: false }] => Role::Start,
            [FaceOrigin::Cap { end: true }] => Role::End,
            ref origins => {
                let segments: BTreeSet<usize> =
                    origins.iter().map_while(|o| if let FaceOrigin::Profile { segment } = o { Some(*segment) } else { None }).collect();
                if segments.is_empty() || segments.len() != origins.len() {
                    return Role::Unknown;
                }
                // The pieces swept from those segments, and from no other.
                let set: BTreeSet<usize> = pieces
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| !x.numbers.is_empty() && x.numbers.iter().all(|n| segments.contains(n)))
                    .map(|(i, _)| i)
                    .collect();
                if set.is_empty() { Role::Unknown } else { Role::Wall(set) }
            }
        })
        .collect();
    Ok(extrude_sources(&roles, pieces, Some(region), plane, &base, &top))
}

/// The construction sources of a straight extrusion's faces along the normal of `sketch`: each cap
/// the region at its end (both caps found once each), each wall swept from one piece that piece
/// as drawn, a line's with the wall's plane.
fn extrude_sources(
    roles: &[Role],
    pieces: &[Piece],
    region: Option<&Region2>,
    sketch: &Plane,
    base: &Plane,
    top: &Plane,
) -> Vec<Option<crate::FaceSource>> {
    let once = |role: &Role| roles.iter().filter(|r| *r == role).count() == 1;
    let caps = region.filter(|r| once(&Role::Start) && once(&Role::End) && numbered_segments(r) <= 4096);
    roles
        .iter()
        .map(|role| match role {
            Role::Start => caps.map(|r| crate::FaceSource::ExtrudeCap {
                high: false,
                region: r.clone(),
                plane: Plane { origin: base.origin, x: sketch.x, y: -sketch.y },
            }),
            Role::End => caps.map(|r| crate::FaceSource::ExtrudeCap { high: true, region: r.clone(), plane: *top }),
            Role::Wall(set) if set.len() == 1 => set.first().and_then(|i| pieces.get(*i)).map(|x| {
                let plane = match x.seg {
                    Seg2::Line { a, b } => (b - a).normalized().and_then(|d| {
                        let foot = a - d * a.dot(d);
                        Plane::new(sketch.to_world(foot), sketch.dir_to_world(d), sketch.normal())
                    }),
                    _ => None,
                };
                crate::FaceSource::ExtrudeSide { segment: x.drawn, plane, coalesced: false }
            }),
            // The one wall over a whole run of pieces of one curve: named by its first piece.
            Role::Wall(set) if run_starts(pieces, set).is_some() => run_starts(pieces, set)
                .and_then(|i| pieces.get(i))
                .map(|x| crate::FaceSource::ExtrudeSide { segment: x.drawn, plane: None, coalesced: false }),
            _ => None,
        })
        .collect()
}

/// The first piece of the run of joined pieces `set` is exactly (all of it, and nothing else).
fn run_starts(pieces: &[Piece], set: &BTreeSet<usize>) -> Option<usize> {
    let (&first, &last) = (set.first()?, set.last()?);
    let run = pieces.get(first..=last)?;
    let whole = last - first + 1 == set.len()
        && run.first().is_some_and(|x| !x.joins_previous)
        && run.iter().skip(1).all(|x| x.joins_previous)
        && pieces.get(last + 1).is_none_or(|x| !x.joins_previous);
    (set.len() > 1 && whole).then_some(first)
}

fn numbered_segments(r: &Region2) -> usize {
    r.outer.segs.len() + r.holes.iter().map(|h| h.segs.len()).sum::<usize>()
}

/// A drafted extrusion of a region with holes: `outer` and `holes` the loops' pieces, `all` the
/// region's pieces in their numbering (outer, then the holes), which the walls' roles name. scx's
/// tapered extrusion takes the holes with the outline: each wall leans by the taper on the
/// material's side.
#[allow(clippy::too_many_arguments)]
pub(crate) fn extrude_drafted_with_holes(
    plane: &Plane,
    outer: &[Piece],
    holes: &[Vec<Piece>],
    all: &[Piece],
    from: f64,
    distance: f64,
    sign: f64,
    draft: Draft,
) -> Result<Body> {
    let mut loops: Vec<Piece> = outer.to_vec();
    for h in holes {
        loops.extend(h.iter().cloned());
    }
    if loops.len() != all.len() {
        return Err(KernelError::Invalid("a drafted extrusion's loops and numbering differ".into()));
    }
    let named: Vec<Piece> = loops.into_iter().zip(all).map(|(x, a)| Piece { numbers: a.numbers.clone(), ..x }).collect();
    extrude(plane, &named, None, from, distance, sign, Some(draft))
}

/// The profile `pieces` on `plane` turned `angle` radians (signed, right-handed about `axis`)
/// about the axis through `origin` (both in the plane). Segments on the axis sweep nothing. Each
/// run of pieces of one curve ([`Piece::joins_previous`]) turns into one face, and each run of arcs
/// of one circle too when `join_arcs`.
pub(crate) fn revolve(plane: &Plane, pieces: &[Piece], origin: Vec3, axis: Vec3, angle: f64, join_arcs: bool) -> Result<Body> {
    let local = |v: Vec3| Vec2::new(v.dot(plane.x), v.dot(plane.y));
    let axis2 = solidcraft_kernel_api::Axis2 { origin: local(origin - plane.origin), dir: local(axis) };
    let joins = one_curve_of(pieces);
    let sides = match (join_arcs, pieces.iter().any(|x| x.joins_previous)) {
        (true, true) => solidcraft_kernel_api::RevolveSides::JoinArcsAndFreeForm(&joins),
        (true, false) => solidcraft_kernel_api::RevolveSides::JoinArcs,
        (false, true) => solidcraft_kernel_api::RevolveSides::JoinFreeForm(&joins),
        (false, false) => solidcraft_kernel_api::RevolveSides::AsDrawn,
    };
    let region = region_of(pieces)?;
    // `angle` is already turned toward the sketch normal ([`crate::build`] flips it for a
    // profile on the side where the axis turns it away): right-handed about `axis`. The held
    // kernel's revolve takes the angle as drawn and makes that same flip itself, so it is undone
    // here; flipped twice, a partial revolve would come out mirrored.
    let far = pieces
        .iter()
        .flat_map(|x| [0.0, 0.5, 1.0].map(|t| plane.to_world(x.seg.point_at(t))))
        .map(|q| {
            let w = q - origin;
            w - axis * (w.dot(axis) / axis.dot(axis))
        })
        .max_by(|a, b| a.len().total_cmp(&b.len()));
    let flipped = far.is_some_and(|radial| axis.cross(radial).dot(plane.normal()) < 0.0);
    let angle = if flipped { -angle } else { angle };
    let made = xsweeps::revolve(plane, &region, axis2, angle, sides)?;
    renamed("a revolution", made, Some(&numbers_of(pieces)), false)
}

fn plain_options(orientation: crate::SweepOrientation) -> SweepOptions {
    SweepOptions { orientation, twist: 0.0, scale: 1.0, rails: Vec::new(), rail_fit: crate::RailFit::Scale }
}

/// The profile `pieces` on `plane` swept along `path`, turning with it, or only moving along it
/// when `translate`.
pub(crate) fn sweep(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg], translate: bool) -> Result<Body> {
    let orientation = if translate { crate::SweepOrientation::Parallel } else { crate::SweepOrientation::Perpendicular };
    swept(plane, pieces, path, &plain_options(orientation))
}

/// The profile `region` on `plane` swept along `path` by the sweep options `ctl` (orientation,
/// twist, end scale, guide rails).
pub(crate) fn sweep_controlled(plane: &Plane, region: &NumberedRegion, path: &[crate::PathSeg], ctl: &crate::SweepControl) -> Result<Body> {
    swept(plane, &pieces(region.loops()), path, &crate::sweep_api::options(ctl))
}

/// The profile `pieces` on `plane` swept along `path` by the sweep options `ctl`.
pub(crate) fn sweep_pieces_controlled(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg], ctl: &crate::SweepControl) -> Result<Body> {
    swept(plane, pieces, path, &crate::sweep_api::options(ctl))
}

fn swept(plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg], options: &SweepOptions) -> Result<Body> {
    let region = region_of(pieces)?;
    let made = xsweeps::sweep(plane, &region, &joins_of(pieces)?, &crate::sweep_api::spans(path), options)?;
    renamed("a sweep", made, Some(&numbers_of(pieces)), false)
}

/// Refused unless a loft has 1…[`crate::MAX_LOFT_RAILS`] guide rails.
pub(crate) fn check_rail_count(n: usize) -> Result<()> {
    let most = crate::MAX_LOFT_RAILS;
    if (1..=most).contains(&n) { Ok(()) } else { Err(KernelError::Invalid(format!("a loft takes 1…{most} guide rails"))) }
}

/// A loft from the section `pieces` on `plane` to `apex`: the base is the start cap, each wall
/// comes from the segment it stands on.
pub(crate) fn loft_to_point(plane: &Plane, pieces: &[Piece], apex: Vec3) -> Result<Body> {
    let made = xsweeps::loft_to_point(plane, &loop_of(pieces)?, apex, &[], crate::RailFit::Scale, "a loft to a point")?;
    renamed("a loft to a point", made, Some(&numbers_of(pieces)), false)
}

/// [`loft_to_point`] with a tangent tip: a dome.
pub(crate) fn loft_to_point_tangent(plane: &Plane, pieces: &[Piece], apex: Vec3) -> Result<Body> {
    let made = xsweeps::loft_to_point_tangent(plane, &loop_of(pieces)?, apex)?;
    renamed("a dome loft", made, Some(&numbers_of(pieces)), false)
}

/// [`loft_to_point`] following 1…[`crate::MAX_LOFT_RAILS`] guide `rails` (polylines from the
/// section to the apex), as the pin's loft takes them.
pub(crate) fn loft_to_point_with_rails(plane: &Plane, pieces: &[Piece], apex: Vec3, rails: &[Vec<Vec3>], fit: crate::RailFit) -> Result<Body> {
    check_rail_count(rails.len())?;
    let made = xsweeps::loft_to_point(plane, &loop_of(pieces)?, apex, rails, fit, "a loft to a point along rails")?;
    renamed("a loft to a point along rails", made, Some(&numbers_of(pieces)), false)
}

/// The profile `pieces` on `plane` carried by a screw motion about the axis through `origin`
/// along `axis`: `turns` right-handed turns, rising `pitch` per turn.
pub(crate) fn screw(plane: &Plane, pieces: &[Piece], origin: Vec3, axis: Vec3, pitch: f64, turns: f64) -> Result<Body> {
    screw_radial(plane, pieces, origin, axis, pitch, turns, &[], false)
}

/// [`screw`] with the profile moved `offset(t)` mm off the axis at turn t (negative: towards it),
/// piecewise linear through `law`'s (turn, offset) pairs: a groove fading over a runout.
#[allow(clippy::too_many_arguments)]
pub(crate) fn screw_radial(
    plane: &Plane,
    pieces: &[Piece],
    origin: Vec3,
    axis: Vec3,
    pitch: f64,
    turns: f64,
    law: &[(f64, f64)],
    continuous_flanks: bool,
) -> Result<Body> {
    let region = region_of(pieces)?;
    let helix = solidcraft_kernel_api::Helix { origin, axis, pitch, turns, law: (!law.is_empty()).then_some(law), continuous_flanks };
    let made = xsweeps::screw(plane, &region, &helix)?;
    renamed("a screw sweep", made, Some(&numbers_of(pieces)), false)
}

/// Directions of travel read along each path segment, to find the nearest point.
const CROSSING_SAMPLES: usize = 32;

/// Which segment of `path` holds the point nearest `q`, and how far (0…1) along it.
pub(crate) fn nearest_on_chain(path: &[crate::PathSeg], q: Vec3) -> Option<(usize, f64)> {
    let mut best: Option<(usize, f64, f64)> = None;
    for (k, s) in path.iter().enumerate() {
        let dist = |f: f64| seg_at(s, f).map_or(f64::INFINITY, |(p, _)| p.dist(q));
        let n = CROSSING_SAMPLES as f64;
        let Some(i) = (0..=CROSSING_SAMPLES).min_by(|a, b| dist(*a as f64 / n).total_cmp(&dist(*b as f64 / n))) else { continue };
        let (mut lo, mut hi) = (((i as f64) - 1.0).max(0.0) / n, ((i as f64) + 1.0).min(n) / n);
        for _ in 0..60 {
            let (a, b) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
            if dist(a) < dist(b) {
                hi = b;
            } else {
                lo = a;
            }
        }
        let f = 0.5 * (lo + hi);
        if let Some((p, _)) = seg_at(s, f)
            && best.is_none_or(|(_, _, d)| p.dist(q) < d)
        {
            best = Some((k, f, p.dist(q)));
        }
    }
    best.map(|(k, f, _)| (k, f))
}

/// The point `f` (0…1) of the way along a path segment by length, and the unit direction of travel
/// there.
fn seg_at(s: &crate::PathSeg, f: f64) -> Option<(Vec3, Vec3)> {
    match *s {
        crate::PathSeg::Line { a, b } => Some((a.lerp(b, f), (b - a).normalized()?)),
        crate::PathSeg::Arc { a, center, axis, angle } => {
            let k = axis.normalized()?;
            let q = crate::build::rotate_about(a, center, k, angle * f);
            Some((q, (k.cross(q - center) * angle.signum()).normalized()?))
        }
        // The parameter whose length from the start is that share of the curve's.
        crate::PathSeg::Curve { plane, seg } => {
            let want = seg.length() * f;
            let (mut lo, mut hi) = (0.0f64, 1.0f64);
            for _ in 0..48 {
                let t = 0.5 * (lo + hi);
                if seg.split_at(t).0.length() < want {
                    lo = t;
                } else {
                    hi = t;
                }
            }
            let t = 0.5 * (lo + hi);
            Some((plane.to_world(seg.point_at(t)), plane.dir_to_world(seg.derivative(t)).normalized()?))
        }
        crate::PathSeg::Bezier(b) => b.along(f),
        // scx's closed forms ([`crate::PathSeg::along`]).
        crate::PathSeg::Helix { .. } => s.along(f),
    }
}
