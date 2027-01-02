//! A fillet along contact edges (cope cuts, round
//! tubes, joints of several parts), built by the curved bead builder (`solidcraft-weld-curved`).
//! It takes the joints [`chosen`] gives it. Each root of the joint is a bead of its own; the beads as sewn are
//! shown at once, and then cut off at the other parts. A root the builder cannot do is left out
//! and named with the reason, never built in triangles.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, PoisonError};

use cad_geom::about_line::{lean, leaving, less_along, off_line, square_share, turned_to};
use cad_geom::det::DetMath;
use solidcraft_geom::Vec3Geom as _;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::bead::{self, End};
use solidcraft_kernel::{Body, EdgeCurve, EdgeCurveKind, FaceSurface, KernelError, face_surface, map_on_threads};
use solidcraft_weld_curved::{
    Bead, Corner, Cover, Ends, Finish, HOLLOW_LEFT, Joint, Length, Refusal, Sewn, Size, corner, fillet_length_sewn, fillet_sewn_ended, shaped_end,
    slack,
};

use super::clear::Under;
use super::contact::{JointRun, ModelSnapshot, WeldTask, contact_edges, joint_runs, lost_picks, snapshot};
use super::{
    BuiltWeld, FilletSize, Picked, Result, TOUCH, WeldNotice, arr, fillet_faces, fillet_in_passes, fillet_leg, fillet_runs_closed, fillet_size,
    picked, plate_edge,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_contact::{ContactEdge, Root, fillet_legs};
use crate::weld_fillet::{FilletFace, FilletWeld, OutsideCorner, OutsideCorners, RootJoint, roots_told};
use crate::weld_tolerance::Deviation;

/// The most reasons for a missing bead named one by one.
const MOST_REASONS: usize = 4;

/// The most beads cut at once. A joint's cuts take as long as its slowest bead however many run
/// (1.3 to 1.6 s of 8 s on Test_Frame's upper joint, 12 cores): 6 to 16 threads took the same 2.7
/// s there and 24 took 3.1 s, at two and a half times the work of 8. Why beads cut side by side
/// slow each other down is not known; it is not the parts they share.
const CUT_AT_ONCE: usize = 8;

/// Two walls that turn less than this at the edge between them (its sine, 3 degrees) carry on
/// smoothly: there is no corner to go round.
const TURNS: f64 = 0.05;
/// The most a corner's wall legs are lifted ([`Corner::lift`]): a root 60 degrees off level.
const MOST_LIFT: f64 = 2.0;

/// Whether the picks of `s` name a curved joint, from the picks alone and at once: a fillet this
/// builder can do ([`takes`]) picked by an edge that is neither straight nor round (a cope's foot on
/// a tube), by round edges only, by a face that is not flat (a round tube's skin), or by any edge
/// that lies on another part's round face ([`on_round`]; all around, where a side of the foot next
/// to the picked one does: FT10, a square bar on a round tube, got its two straight sides only). The Weld
/// panel asks it before the build starts, to show the beads as drafted.
pub fn by_picks(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    if !takes(s) || super::round_a_bent_sheet(s, parts) || super::through_foot::round_bar_around(s, parts) {
        return false;
    }
    let Ok(line) = picked(s, "line", parts) else { return false };
    let kind = |p: &Picked| parts.get(p.part).map(|(_, body)| body.edge_curve_kind(p.index));
    let edges: Vec<&Picked> = line.iter().filter(|p| p.edge).collect();
    let curved_edge =
        edges.iter().any(|&p| kind(p).is_some_and(|k| !matches!(k, EdgeCurveKind::Line | EdgeCurveKind::Polyline | EdgeCurveKind::Circle { .. })));
    // (not a bend's foot picked with a wall beside it: straight and round, as their foot edges are, W437)
    let walled = line.iter().any(|f| !f.edge && edges.iter().any(|e| e.part == f.part));
    let arcs_only = !walled && !edges.is_empty() && edges.iter().all(|&p| kind(p).is_some_and(|k| matches!(k, EdgeCurveKind::Circle { .. })));
    let round = |p: &&Picked| !p.edge && parts.get(p.part).is_some_and(|(_, body)| body.planar_face(p.index).is_none());
    let curved_faces: Vec<usize> = line.iter().filter(round).map(|p| p.part).collect();
    let round_on_round = curved_faces.windows(2).any(|w| matches!(w, [a, b] if a != b));
    // (passes and a face on each half: on a flat seat the builders before this one lay both, with
    // the same legs, and they stay theirs there)
    let theirs = fillet_in_passes(s) || fillet_faces(s).1.is_some();
    // (nor a bend tighter than the leg, picked alone: this builder's section folds over itself there, W545)
    if curved_edge || round_on_round || (!theirs && (arcs_only || !curved_faces.is_empty()) && !super::tight_bends::named(s, parts)) {
        // (but round a leaning foot's rounded corners, whose legs follow each side's angle, and blended toes round
        // a sheet's bend, which this builder lays plain: W745)
        return !super::foot::leans(s, parts) && !super::blended_run::alone(s, parts);
    }
    // (blended toes are the prisms' along a straight run: not built here)
    if s.blend_toes {
        return false;
    }
    // (a ring over a rounded edge that no builder before this one closes)
    if super::foot::misses_the_round(s, parts) {
        return true;
    }
    let leg = fillet_leg(s).unwrap_or(0.0);
    let round = |part: usize, edge: usize| on_round(part, edge, parts, leg);
    edges.iter().any(|p| round(p.part, p.index))
        || s.all_around
            && edges.iter().any(|p| {
                let Some((_, body)) = parts.get(p.part) else { return false };
                let top = body.topology();
                let mut beside: Vec<usize> = Vec::new();
                for (e, _) in top.edge_faces(p.index).into_iter().filter_map(|f| top.face_edge_loops(f)).flatten().flatten() {
                    if e as usize != p.index && !beside.contains(&(e as usize)) {
                        beside.push(e as usize);
                    }
                }
                beside.into_iter().any(|e| round(p.part, e))
            })
}

/// Whether the middle of `edge` of part `part` lies on a cylinder of another part: its outside, or
/// a bore more than twice as wide as the bead's `leg`. (In a sheet's bend as tight as the bead the
/// bead's section folds over itself here: the general builder rounds those, SM33.)
fn on_round(part: usize, edge: usize, parts: &[(&str, &Body)], leg: f64) -> bool {
    let middle = || {
        let curve = parts.get(part)?.1.edge_curve(edge)?;
        let [a, b] = curve.interval();
        curve.point(0.5 * (a + b))
    };
    let Some(p) = middle() else { return false };
    let within = |x: f64, lo: f64, hi: f64| x >= lo - TOUCH && x <= hi + TOUCH;
    parts.iter().enumerate().filter(|(k, (_, body))| *k != part && !body.is_mesh()).any(|(_, (_, body))| {
        let near = body.exact_bounds().is_ok_and(|b| within(p.x, b.min.x, b.max.x) && within(p.y, b.min.y, b.max.y) && within(p.z, b.min.z, b.max.z));
        let Some(face) = near.then(|| body.face_within(p, TOUCH).ok().flatten()).flatten() else { return false };
        let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(body, face) else { return false };
        radius > 2.0 * leg || body.face_normal_at(face, p).ok().flatten().is_some_and(|n| lean(n, off_line(p, origin, axis.vec())) > 0.0)
    })
}

/// Whether this builder takes the weld of `s` (AlexanderMech, 19 Dec night): chosen up front from its
/// picks ([`by_picks`]), never by trying the current builder first. A ring round a rod or a tube
/// on a flat face stays the current builder's, and so does every joint whose foot stands on flat
/// faces only.
pub(super) fn chosen(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    by_picks(s, parts) && !fillet_runs_closed(s, parts) && !super::sphere_takes(s, parts)
}

/// What the beads of a weld share about one part.
#[derive(Default)]
struct Beside {
    /// What the part lies under ([`Under::of`]), read the first time a bead's box crosses the part's: no bead comes near
    /// most parts of a model, and reading one compares each of its faces with all the others.
    under: OnceLock<Option<Under>>,
    /// Some bead is not known to be clear of it: the whole weld is asked about it (`out_of_parts`), so no other bead is.
    left: AtomicBool,
}

/// One root of a joint, and its bead before the cuts or why it has none.
struct SewnRoot {
    root: Root,
    /// Where it is, for a notice: its part and edge.
    name: String,
    sewn: std::result::Result<Sewn, Refusal>,
    /// The legs its throat needs did not fit ([`legs_along`]): it has those of a right angle.
    short: bool,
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
    /// The picked edges that are no root of the joint, by name.
    lost: Vec<String>,
}

impl JointRead {
    fn fits(&self, parts: &[(&str, &Body)], picks: &[WeldPick], s: &WeldSettings) -> bool {
        self.picks == picks
            && self.around == around(s, parts)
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
    by_throat: bool,
    ends: [End; 2],
    begin: Option<Begin>,
    fused: Fused,
    roots: Vec<SewnRoot>,
    corners: SewnCorners,
}

/// The pieces that carry the weld round the outside corners of the standing parts, each with a
/// root it stands on (for the parts that cut it), and how many corners have none, with why.
#[derive(Default)]
struct SewnCorners {
    made: Vec<(Root, Sewn)>,
    open: usize,
    why: String,
}

impl SewnJoint {
    /// The beads as sewn, in the roots' order, then the corners.
    pub(super) fn bodies(&self) -> Vec<Body> {
        let beads = self.roots.iter().filter_map(|r| r.sewn.as_ref().ok());
        beads.chain(self.corners.made.iter().map(|(_, piece)| piece)).flat_map(|s| s.bead.bodies.iter().cloned()).collect()
    }
}

/// How the notice of a bead asked for all around that does not end where it starts begins: its symbol has
/// no circle ([`crate::weld::WeldSettings::as_built`]).
pub(crate) const STAYS_OPEN: &str = "All around: the bead does not close";

/// Told of tapered or rounded ends on a weld that closes on itself.
pub(super) const NO_ENDS: &str = "This weld runs all the way round: it has no ends to taper or round.";

/// The joint of a weld this builder is for: a fillet on one side along its whole joint (no
/// intermittent lengths or From/To), along the edges picked or all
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
    // (both sides and passes: `round_joint`, around this builder's bead. Sent elsewhere for passes,
    // a model ten times larger, a leg past the single-pass fillet, was another shape: B49-3)
    s.weld_type == "fillet" && !s.both_sides && s.side != "other" && s.spans.is_none() && s.stretch.is_none() && s.extent.is_none()
}

/// What tells a weld's start end from its last end: a pick's part, its face where the weld starts
/// at the end that face touches (a saved start), and its point, which the start is nearest else.
pub(super) type Begin = (usize, Option<usize>, [f64; 3]);

/// Where the weld of `s` starts: its saved start, else its first pick. `None` where its two ends
/// are the same shape, and it does not matter which is which.
pub(super) fn begin_of(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Begin> {
    let [first, last] = super::end_shapes(s);
    if first == last {
        return None;
    }
    let pick = |kind: &str| -> Option<Begin> {
        let face = |p: &Picked| (kind == "start" && !p.edge).then_some(p.index);
        picked(s, kind, parts).ok()?.iter().find_map(|p| Some((p.part, face(p), p.at?)))
    };
    pick("start").or_else(|| pick("line"))
}

/// Whether the weld's ends are asked for tapered or rounded.
fn shaped(s: &WeldSettings) -> bool {
    super::end_shapes(s) != [End::Square; 2]
}

/// Whether the joint is looked for on past the picks: all around, but not where the picks close the
/// loop themselves, which are then the joint as they are (W127).
fn around(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    s.all_around && !super::fillet_picks_closed(s, parts)
}

fn read_joint(s: &WeldSettings, parts: &[(&str, &Body)], picks: &[WeldPick]) -> Option<Arc<JointRead>> {
    let started = web_time::Instant::now();
    let line = picked(s, "line", parts).ok()?;
    let edges = contact_edges(&line, parts, around(s, parts), shaped(s))?;
    let found = started.elapsed().as_secs_f64();
    // (a weld whose every joint is a ring is another builder's)
    if fillet_runs_closed(s, parts) {
        return None;
    }
    let parents: Vec<&Body> = parts.iter().map(|p| p.1).collect();
    let roots = roots_of(&parents, &edges, &line, around(s, parts));
    if std::env::var_os("PG_FRAME_TRACE").is_some() {
        solidcraft_geom::note!(
            "WAIT   in that: {} edges found in {found:.3} s, {} roots read from them in {:.3} s",
            edges.len(),
            roots.len(),
            started.elapsed().as_secs_f64() - found
        );
    }
    Some(Arc::new(JointRead {
        model: snapshot(parts),
        picks: picks.to_vec(),
        around: around(s, parts),
        shaped: shaped(s),
        covers: parents.into_iter().map(Cover::new).collect(),
        lost: lost_picks(&line, parts, &roots),
        roots,
    }))
}

/// The roots along `edges`, which the picks `line` gave, one that two members share once.
fn roots_of(parents: &[&Body], edges: &[ContactEdge], line: &[Picked], all_around: bool) -> Vec<Root> {
    let selected = |JointRun { roots, selected }: JointRun| roots.into_iter().filter(move |r| selected.iter().any(|e| e.edge == r.edge));
    joint_runs(parents, edges, line, all_around).into_iter().flat_map(selected).collect()
}

/// The weld's legs and face as the curved builder takes them.
pub(super) fn size_of(s: &WeldSettings) -> Result<Size> {
    let (size, (face, second)) = (fillet_size(s)?, fillet_faces(s));
    // z1 up the standing part's wall, z2 along the part below, as the Weld panel draws them and
    // the other builders lay them
    let [wall, seat] = fillet_legs(size, face);
    let finish = match face {
        FilletFace::Flat => Finish::Flat,
        FilletFace::Concave { depth } => Finish::Concave { depth },
        FilletFace::Convex { height } => Finish::Convex { height },
    };
    // a face on each half, the first on the standing part's (two flat halves are the flat face)
    let sagitta = |face: FilletFace| match face {
        FilletFace::Flat => 0.0,
        FilletFace::Concave { depth } => -depth,
        FilletFace::Convex { height } => height,
    };
    if let Some(halves) = second.map(|second| [sagitta(face), sagitta(second)]).filter(|h| *h != [0.0; 2]) {
        let legs = match size {
            // (the right-angle legs whose throat is left whole by a half that dips)
            FilletSize::Throat(a) => {
                let square = std::f64::consts::FRAC_PI_2;
                bead::legs_and_throat(bead::Size::Throat(a), square, bead::BeadFace::Halves(halves)).map_or([wall, seat], |(legs, _)| legs)
            }
            FilletSize::Legs(_) => [wall, seat],
        };
        return Ok(Size { legs, finish: Finish::Halves(halves) });
    }
    Ok(Size { legs: [wall, seat], finish })
}

/// The throat with penetration the beads of a joint are fused to, and what is told of the one asked.
type Fused = (Option<f64>, Option<WeldNotice>);

/// [`Fused`] of the weld `s` along `joint`: no deeper than its parts hold, read at nine places along each root as the
/// standards' notices are, for where the faces open wider the same depth goes farther behind them. None for a weld laid in
/// passes, which are laid in the bead without it (W86).
/// shortcut: none under passes here; upgrade with the root under the root pass, as `deep_fillet_passes` has it.
fn penetration(s: &WeldSettings, parts: &[(&str, &Body)], joint: &JointRead) -> Fused {
    let (Some(&asked), Ok(size)) = (s.size.get("s"), size_of(s)) else { return (None, None) };
    if super::round_joint::laid_in_passes(s, parts, joint) {
        return (None, Some(WeldNotice::PenetrationNotDrawn));
    }
    // (as the legs are at a right angle; the middle of a face of two halves is on the line between the toes)
    let toes = [[0.0, size.legs[0]], [size.legs[1], 0.0]].map(|[x, y]| solidcraft_kernel::api::Vec2::new(x, y));
    let face = if let (face, None) = fillet_faces(s) { face } else { FilletFace::Flat };
    let drawn = |deep: f64| super::deep::under_legs(toes, solidcraft_kernel::api::Vec2::new(0.0, 0.0), face, deep).map(|_| deep);
    if let Err(why) = drawn(asked) {
        return (None, Some(why));
    }
    let dip = if let FilletFace::Concave { depth } = face { depth } else { 0.0 };
    let by_throat = matches!(fillet_size(s), Ok(FilletSize::Throat(_)));
    let parents: Vec<&Body> = parts.iter().map(|p| p.1).collect();
    let ends = ends_of(&parents, &joint.roots, super::end_shapes(s), begin_of(s, parts));
    let (mut deep, mut thin) = (asked, None);
    for (root, ends) in joint.roots.iter().zip(&ends) {
        // (as `sew_roots` has them)
        let own = if by_throat { legs_along(&parents, root, ends, size.legs[0]) } else { None };
        let legs = own.filter(|(_, fits)| *fits).map_or(size.legs, |(legs, _)| legs);
        // (a hair in from a root's ends, where an edge of the part rises)
        for cut in (0..=8).filter_map(|k| cut_at(&parents, root, legs, (f64::from(k) / 8.0).clamp(0.01, 0.99))) {
            for (i, part) in [root.rest, root.below].into_iter().enumerate() {
                let held = cut.held(i, dip, deep);
                if held < deep {
                    (deep, thin) = (held, Some(part));
                }
            }
        }
    }
    let Some((part, _)) = thin.and_then(|part| parts.get(part)) else { return (Some(deep), None) };
    let built = drawn(deep).ok();
    (built, Some(WeldNotice::PenetrationHeld { asked, built, part: (*part).to_owned() }))
}

/// The bead's section `share` of the way along `root`, its `legs` up the wall and along the seat as chords.
fn cut_at<'a>(parents: &[&'a Body], root: &Root, legs: [f64; 2], share: f64) -> Option<super::deep::Cut<'a>> {
    let [wall, seat]: [&'a Body; 2] = [*parents.get(root.rest)?, *parents.get(root.below)?];
    let curve = wall.edge_curve(root.edge)?;
    let [a, b] = curve.interval();
    let t = a + (b - a) * share;
    let (at, tan) = (curve.point(t)?, curve.tangent(t)?);
    let normal = |body: &Body, face: usize| body.face_normal_at(face, body.point_lies_on_face(face, at, TOUCH).ok().flatten()?).ok().flatten();
    let (n, m) = (normal(wall, root.wall)?, normal(seat, root.support_face)?);
    let toe = |body: &Body, face: usize, way: Vec3, leg: f64| {
        let flat = at + way * leg;
        body.point_lies_on_face(face, flat, leg).ok().flatten().unwrap_or(flat)
    };
    Some(super::deep::Cut {
        root: at,
        out: less_along(n + m, tan, 1.0)?,
        toes: [toe(wall, root.wall, less_along(m, n, 1.0)?, legs[0]), toe(seat, root.support_face, less_along(n, m, 1.0)?, legs[1])],
        faces: [(wall, root.wall, n), (seat, root.support_face, m)],
    })
}

/// The angles and the diameters of the tube joints among `roots`, told as the builders before this
/// one tell them (B49-3: told at one size of a model and not at another).
fn tubes_told(parents: &[&Body], roots: &[SewnRoot]) -> Vec<WeldNotice> {
    let sewn = |r: &SewnRoot| {
        let open = r.sewn.as_ref().ok()?.bead.stats.open;
        Some(([(r.root.rest, r.root.wall), (r.root.below, r.root.support_face)], open))
    };
    let tubes: Vec<_> = roots.iter().filter_map(sewn).collect();
    crate::weld_fillet::tubes_told(parents, &tubes).into_iter().map(WeldNotice::Fillet).collect()
}

/// The legs a bead sized by its throat needs along root `r`, `square` the leg of a right angle, where it
/// is a run of its own along a round (a bar or a lug on a pipe, B19-2): the faces meet at one angle all
/// along it, and the legs come from that angle, as along flat faces; on the round the leg is an arc that
/// long, as the prism along such a joint has it ([`super::lying_run`]). And whether they lie on the
/// joint's flat face. `None` where the angle changes, or the weld goes on from the run: there every bead
/// keeps the legs of a right angle (Q5, AlexanderMech, 9 Dec).
fn legs_along(parents: &[&Body], r: &Root, ends: &Ends, square: f64) -> Option<([f64; 2], bool)> {
    if ends.shapes.iter().any(Option::is_none) || !ends.meets.is_empty() {
        return None;
    }
    let (rest, seat) = (*parents.get(r.rest)?, *parents.get(r.below)?);
    if !matches!(rest.edge_curve_kind(r.edge), EdgeCurveKind::Line) {
        return None;
    }
    let curve = rest.edge_curve(r.edge)?;
    let [a, b] = curve.interval();
    let (from, to, middle) = (curve.point(a)?, curve.point(b)?, curve.point(0.5 * (a + b))?);
    let along = leaving([from, to], from, TOUCH)?;
    let sides = [(rest, r.wall), (seat, r.support_face)];
    // each face's radius, none for a flat one
    let radius = |(body, face): (&Body, usize)| match face_surface(body, face)? {
        FaceSurface::Plane { .. } => Some(None),
        FaceSurface::Cylinder { axis, radius, .. } if square_share(axis.vec(), along) < 1e-6 => Some(Some(radius)),
        _ => None,
    };
    let radii = [radius(sides[0])?, radius(sides[1])?];
    if radii == [None, None] {
        return None;
    }
    let normal = |(body, face): (&Body, usize)| body.face_normal_at(face, middle).ok().flatten();
    let normals = [normal(sides[0])?, normal(sides[1])?];
    let facing = lean(normals[0], normals[1]);
    // (nearly shut, a bar that all but touches a flat face: gauge legs, as that prism has them)
    if !(-0.95..1.0 - 1e-6).contains(&facing) {
        return None;
    }
    let leg = square / (1.0 - facing).sqrt();
    let mut legs = [leg; 2];
    let mut fits = true;
    for (i, radius) in radii.into_iter().enumerate() {
        match radius {
            Some(radius) if leg / radius < std::f64::consts::FRAC_PI_2 => legs[i] = 2.0 * radius * (leg / (2.0 * radius)).det_sin(),
            Some(_) => fits = false,
            None => {
                let toe = middle + less_along(normals[1 - i], normals[i], 1.0)? * (0.98 * leg);
                fits &= sides[i].0.point_lies_on_face(sides[i].1, toe, TOUCH).ok().flatten().is_some();
            }
        }
    }
    Some((legs, fits))
}

/// Whether every bead of `joint` has the legs its throat needs at the joint's angle ([`legs_along`]):
/// those the builders before this one give it too.
pub(super) fn by_angle(s: &WeldSettings, parts: &[(&str, &Body)], joint: &JointRead) -> bool {
    let Ok(size) = size_of(s) else { return false };
    let parents: Vec<&Body> = parts.iter().map(|p| p.1).collect();
    let ends = ends_of(&parents, &joint.roots, super::end_shapes(s), begin_of(s, parts));
    !ends.is_empty() && joint.roots.iter().zip(&ends).all(|(r, ends)| legs_along(&parents, r, ends, size.legs[0]).is_some_and(|(_, fits)| fits))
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
    let (size, by_throat) = (size_of(s)?, matches!(fillet_size(s)?, FilletSize::Throat(_)));
    let (ends, begin) = (super::end_shapes(s), begin_of(s, parts));
    let fused = penetration(s, parts, joint);
    let sew = || -> Result<Arc<SewnJoint>> {
        let roots = sew_roots(parts, joint, (size, by_throat), fused.0, ends, begin, task)?;
        let corners = sew_corners(parts, joint, &roots, size, task)?;
        Ok(Arc::new(SewnJoint { joint: joint.clone(), size, by_throat, ends, begin, fused: fused.clone(), roots, corners }))
    };
    let Some(task) = task else { return sew() };
    // Held while the beads are sewn: the build that starts behind a preview waits for them.
    let mut held = task.edit.sewn.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(beads) = held.as_ref()
        && (beads.size, beads.by_throat) == (size, by_throat)
        && (beads.ends, beads.begin) == (ends, begin)
        && beads.fused == fused
        && Arc::ptr_eq(&beads.joint, joint)
    {
        return Ok(beads.clone());
    }
    let beads = sew()?;
    *held = Some(beads.clone());
    Ok(beads)
}

/// Points along each of `roots`, its ends first and last.
fn lines_of(parents: &[&Body], roots: &[Root]) -> Vec<Vec<Vec3>> {
    let read = |r: &Root| {
        let Some(curve) = parents.get(r.rest).and_then(|b| b.edge_curve(r.edge)) else { return Vec::new() };
        let [a, b] = curve.interval();
        (0..=64).filter_map(|k| curve.point(a + (b - a) * f64::from(k) / 64.0)).collect()
    };
    roots.iter().map(read).collect()
}

/// An outside corner of a standing part where two roots of the weld end at the foot of the upright
/// edge between their walls: the two roots, the corner's point, and how the weld goes round it.
struct Turn {
    roots: [usize; 2],
    at: Vec3,
    way: Corner,
}

/// The weld's outside corners. Not one: a rounded edge, where the walls run on smoothly; an inside
/// corner, where the two beads lie over each other already; an edge that is no straight line; a
/// point where more than two roots of the part end.
fn turns_of(parents: &[&Body], roots: &[Root], lines: &[Vec<Vec3>]) -> Vec<Turn> {
    // each root's two ends, with the way the root leaves each
    let ends = |i: usize| -> Option<[(Vec3, Vec3); 2]> {
        let r = roots.get(i)?;
        let curve = parents.get(r.rest)?.edge_curve(r.edge)?;
        let line = lines.get(i)?;
        let (p, q) = (*line.first()?, *line.last()?);
        let [a, b] = curve.interval();
        let away = |t: f64, from: Vec3, to: Option<&Vec3>| -> Option<Vec3> {
            let tan = curve.tangent(t)?;
            Some(turned_to(tan, *to? - from))
        };
        Some([(p, away(a, p, line.get(1))?), (q, away(b, q, line.get(line.len().checked_sub(2)?))?)])
    };
    let ends: Vec<Option<[(Vec3, Vec3); 2]>> = (0..roots.len()).map(ends).collect();
    let mut out: Vec<Turn> = Vec::new();
    for (i, r) in roots.iter().enumerate() {
        for &(at, leaves) in ends.get(i).into_iter().flatten().flatten() {
            let met: Vec<(usize, Vec3)> = (0..roots.len())
                .filter(|&j| j != i && roots.get(j).is_some_and(|o| o.rest == r.rest))
                .flat_map(|j| ends.get(j).into_iter().flatten().flatten().map(move |&(p, way)| (j, p, way)))
                .filter(|(_, p, _)| (*p - at).len() <= TOUCH)
                .map(|(j, _, way)| (j, way))
                .collect();
            let &[(j, other_leaves)] = &met[..] else { continue };
            let (Some(other), Some(body)) = (roots.get(j), parents.get(r.rest)) else { continue };
            if j < i || other.wall == r.wall {
                continue;
            }
            // the walls' shared edge up from here
            let top = body.topology();
            let up = top.face_edge_loops(r.wall).into_iter().flatten().flatten().find_map(|(e, _)| {
                let e = e as usize;
                if !top.edge_faces(e).contains(&other.wall) || !matches!(body.edge_curve_kind(e), EdgeCurveKind::Line) {
                    return None;
                }
                let curve = body.edge_curve(e)?;
                let [p, q] = curve.interval().map(|t| curve.point(t));
                leaving([p?, q?], at, TOUCH)
            });
            let Some(up) = up else { continue };
            // outside: each root runs off behind the other's wall
            let normal = |wall: usize| body.face_normal_at(wall, at).ok().flatten();
            let (Some(n), Some(m)) = (normal(r.wall), normal(other.wall)) else { continue };
            if lean(leaves, m) > -TURNS || lean(other_leaves, n) > -TURNS {
                continue;
            }
            let level = [leaves, other_leaves].map(|t| square_share(t, up)).into_iter().fold(1.0, f64::min);
            out.push(Turn { roots: [i, j], at, way: Corner { along: up, lift: (1.0 / level.max(1e-9)).min(MOST_LIFT) } });
        }
    }
    out
}

/// The pieces round the corners of `joint`'s weld, from its beads as sewn.
fn sew_corners(parts: &[(&str, &Body)], joint: &JointRead, roots: &[SewnRoot], size: Size, task: Option<&WeldTask>) -> Result<SewnCorners> {
    let parents: Vec<&Body> = parts.iter().map(|p| p.1).collect();
    let turns = turns_of(&parents, &joint.roots, &lines_of(&parents, &joint.roots));
    let made = map_on_threads(&turns, usize::MAX, |turn| {
        if stopped(task) {
            return None;
        }
        let [a, b] = turn.roots.map(|i| roots.get(i));
        // (a bead that is not there is told by its own notice)
        let (Some(a), Some(b)) = (a, b) else { return None };
        let (Ok(first), Ok(last)) = (&a.sewn, &b.sewn) else { return None };
        let same = (a.root.below, a.root.support_face) == (b.root.below, b.root.support_face);
        let Some(seat) = parents.get(a.root.below).filter(|_| same) else {
            return Some(Err("the two sides there stand on different faces".to_owned()));
        };
        let piece = corner(seat, a.root.support_face, [first, last], turn.at, &turn.way, size);
        Some(piece.map(|piece| (a.root, piece)).map_err(|why| why.to_string()))
    });
    if stopped(task) {
        return Err(superseded());
    }
    let mut out = SewnCorners::default();
    for piece in made {
        match piece {
            Some(Some(Ok(made))) => out.made.push(made),
            Some(Some(Err(why))) => {
                out.open += 1;
                out.why = why;
            }
            Some(None) => {}
            None => {
                out.open += 1;
                out.why = "the builder stopped there".to_owned();
            }
        }
    }
    Ok(out)
}

/// How each root's bead ends: as `shapes` where the weld starts and where it ends, but not where
/// another root of the weld goes on from there, which is no end of the weld; and where other roots
/// end along it. Of roots that meet end to end, the weld starts at the free end `begin` names,
/// whichever way their edges run (W123).
pub(super) fn ends_of(parents: &[&Body], roots: &[Root], shapes: [End; 2], begin: Option<Begin>) -> Vec<Ends> {
    let lines = lines_of(parents, roots);
    let turns = turns_of(parents, roots, &lines);
    let tips: Vec<Option<[Vec3; 2]>> = lines.iter().map(|line| Some([*line.first()?, *line.last()?])).collect();
    let met = |p: Vec3, q: Vec3| (q - p).len() <= TOUCH;
    // (a root that closes on itself goes on from its own end)
    let goes_on =
        |i: usize, p: Vec3| tips.iter().enumerate().any(|(j, other)| other.iter().flatten().filter(|q| met(p, **q)).count() > usize::from(j == i));
    // each root's path, by the lowest root it reaches end to end, and the free end each path starts
    // at: its root and which end of it
    let mut path: Vec<usize> = (0..roots.len()).collect();
    let mut changed = true;
    let joined = |i: usize, j: usize| tips[i].iter().flatten().any(|p| tips[j].iter().flatten().any(|q| met(*p, *q)));
    while changed {
        changed = false;
        for i in 0..roots.len() {
            for j in 0..roots.len() {
                if path[j] < path[i] && joined(i, j) {
                    path[i] = path[j];
                    changed = true;
                }
            }
        }
    }
    let off = |p: Vec3| {
        begin.map_or(0.0, |(part, face, at)| {
            let touches = |f: usize| parents.get(part).is_some_and(|b| b.point_lies_on_face(f, p, TOUCH).ok().flatten().is_some());
            if face.is_some_and(touches) { -1.0 } else { (p - Vec3::from(at)).len() }
        })
    };
    let mut starts: BTreeMap<usize, (f64, usize, usize)> = BTreeMap::new();
    for (i, own) in tips.iter().enumerate() {
        for (k, p) in own.iter().flatten().enumerate().filter(|(_, p)| !goes_on(i, **p)) {
            let off = off(*p);
            if starts.get(&path[i]).is_none_or(|start| off < start.0) {
                starts.insert(path[i], (off, i, k));
            }
        }
    }
    let starts_at = |i: usize, k: usize| starts.get(&path[i]).is_some_and(|start| (start.1, start.2) == (i, k));
    lines
        .iter()
        .zip(&tips)
        .enumerate()
        .map(|(i, (line, own))| {
            let Some(own) = own else { return Ends::both(shapes[0]) };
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
            let corners = own.map(|p| turns.iter().find(|turn| turn.roots.contains(&i) && met(p, turn.at)).map(|turn| turn.way));
            let shapes = [0, 1].map(|k| (!goes_on(i, own[k])).then(|| shapes[usize::from(!starts_at(i, k))]));
            Ends { shapes, meets, seats, corners, deep: None, own_edges: false }
        })
        .collect()
}

/// The stand-in for the plate under `root` where its leg of `leg` there would pass the plate's own edge ([`plate_edge`]).
fn floor_of(parents: &[&Body], root: &Root, leg: f64) -> Option<(Body, usize)> {
    let curve = parents.get(root.rest)?.edge_curve(root.edge)?;
    let [a, b] = curve.interval();
    let points: Option<Vec<[f64; 3]>> = (0..=256).map(|k| curve.point(a + (b - a) * f64::from(k) / 256.0).map(arr)).collect();
    plate_edge::under_root(parents, root.below, root.support_face, &points?, leg)
}

fn sew_roots(
    parts: &[(&str, &Body)],
    joint: &JointRead,
    (size, by_throat): (Size, bool),
    deep: Option<f64>,
    shapes: [End; 2],
    begin: Option<Begin>,
    task: Option<&WeldTask>,
) -> Result<Vec<SewnRoot>> {
    let parents: Vec<&Body> = parts.iter().map(|p| p.1).collect();
    let mut ends = ends_of(&parents, &joint.roots, shapes, begin);
    ends.iter_mut().for_each(|ends| ends.deep = deep);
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
        let (Some(wall), Some(seat)) = (parents.get(r.rest), parents.get(r.below)) else {
            return Some((Err(Refusal::Layout("a root names no part")), false));
        };
        let others = others(r, &joint.covers);
        let ends = ends.get(*i)?;
        let floor = floor_of(&parents, r, size.legs[1]);
        let ends = &Ends { own_edges: floor.is_some(), ..ends.clone() };
        let (seat, seat_face) = floor.as_ref().map_or((*seat, r.support_face), |(floor, top)| (floor, *top));
        let joint = Joint { wall, wall_face: r.wall, edge: r.edge, seat, seat_face, others: &others };
        // the legs the throat needs at the joint's own angle, else those of a right angle
        let own = if by_throat { legs_along(&parents, r, ends, size.legs[0]) } else { None };
        let made = own.filter(|(_, fits)| *fits).and_then(|(legs, _)| fillet_sewn_ended(&joint, Size { legs, ..size }, ends).ok());
        let short = made.is_none() && own.is_some_and(|(legs, _)| legs[0] > size.legs[0]);
        let mut sewn = made.map_or_else(|| fillet_sewn_ended(&joint, size, ends), Ok);
        // (legs from the joint's own angle leave the throat asked; where those did not fit, `short` tells it)
        if own.is_some()
            && let Ok(sewn) = &mut sewn
        {
            sewn.bead.stats.throat = None;
        }
        Some((sewn, short))
    });
    if stopped(task) {
        return Err(superseded());
    }
    let mut roots: Vec<(usize, SewnRoot)> = queue
        .into_iter()
        .zip(made)
        .map(|((i, _, root), sewn)| {
            let name = format!("{} edge {}", parts.get(root.rest).map_or("?", |p| p.0), root.edge);
            let (sewn, short) = sewn.flatten().unwrap_or((Err(Refusal::Layout("the builder stopped on this root")), false));
            (i, SewnRoot { root, name, sewn, short })
        })
        .collect();
    roots.sort_by_key(|(i, _)| *i);
    Ok(roots.into_iter().map(|(_, r)| r).collect())
}

/// What a length of the weld covers of one of a joint's roots ([`Lengths::bead`]): the root's place, whether
/// its parameter rises the way the length runs, and the stretch, with the length's shaped ends on it.
pub(super) struct Covered {
    pub(super) root: usize,
    pub(super) rises: bool,
    pub(super) length: Length,
}

/// A joint as its whole bead is laid along it, for sewing lengths of the weld on their own.
pub(super) struct Lengths<'a> {
    parents: Vec<&'a Body>,
    joint: Arc<JointRead>,
    /// Each root's ends and size as the whole bead has them there.
    ends: Vec<Ends>,
    sizes: Vec<Size>,
    under: Vec<Beside>,
    /// Deep penetration: the bead lies in the parts on purpose.
    fused: bool,
}

impl<'a> Lengths<'a> {
    /// The joint of the weld `s`, which has no lengths itself; `None` where another builder lays it.
    pub(super) fn of(s: &WeldSettings, parts: &[(&str, &'a Body)], task: &WeldTask, curved: bool) -> Option<Self> {
        let behind = super::round_joint::from_behind(s, parts);
        let s = behind.as_ref().unwrap_or(s);
        if !(curved || chosen(s, parts)) {
            return None;
        }
        let joint = joint(s, parts, Some(task))?;
        let capped = super::curved_sheet_cap(s, parts);
        let s = capped.as_ref().map_or(s, |(capped, _)| capped);
        let (size, by_throat) = (size_of(s).ok()?, matches!(fillet_size(s).ok()?, FilletSize::Throat(_)));
        let parents: Vec<&'a Body> = parts.iter().map(|p| p.1).collect();
        let mut ends = ends_of(&parents, &joint.roots, super::end_shapes(s), begin_of(s, parts));
        let (deep, _) = penetration(s, parts, &joint);
        ends.iter_mut().for_each(|ends| ends.deep = deep);
        // (as `sew_roots` has them)
        let own = |(r, ends): (&Root, &Ends)| {
            let legs = if by_throat { legs_along(&parents, r, ends, size.legs[0]) } else { None };
            legs.filter(|(_, fits)| *fits).map_or(size, |(legs, _)| Size { legs, ..size })
        };
        let sizes = joint.roots.iter().zip(&ends).map(own).collect();
        let under = parents.iter().map(|_| Beside::default()).collect();
        Some(Lengths { ends, sizes, under, fused: s.size.contains_key("s"), parents, joint })
    }

    /// Each root's curve, in the roots' order.
    pub(super) fn curves(&self) -> Vec<Option<EdgeCurve>> {
        self.joint.roots.iter().map(|r| self.parents.get(r.rest)?.edge_curve(r.edge)).collect()
    }

    /// The joint of the root `r`, `others` its other parts.
    fn joint_at<'j>(&'j self, r: &Root, others: &'j [&'j Cover]) -> Option<Joint<'j>> {
        let (wall, seat) = (*self.parents.get(r.rest)?, *self.parents.get(r.below)?);
        Some(Joint { wall, wall_face: r.wall, edge: r.edge, seat, seat_face: r.support_face, others })
    }

    /// How long an end shaped as `end` is with its tip at the parameter `t` of the root `root`, and the share
    /// of its legs the bead keeps at that tip ([`shaped_end`]).
    pub(super) fn end(&self, root: usize, t: f64, end: End) -> Option<(f64, f64)> {
        shaped_end(&self.joint_at(self.joint.roots.get(root)?, &[])?, t, self.sizes.get(root)?.legs, end)
    }

    /// One length of the weld, along the stretches `run` of its roots, in order, cut off at the other parts as
    /// the whole bead is; `None` where any of it cannot be made so.
    pub(super) fn bead(&self, parts: &[(&str, &Body)], run: &[Covered], task: &WeldTask) -> Option<Vec<Body>> {
        let last = run.len().checked_sub(1)?;
        // (each length asks anew: what one before it is in doubt about says nothing of this one, W654)
        self.under.iter().for_each(|beside| beside.left.store(false, Ordering::Relaxed));
        // whether the length goes on from the start (0) or the end (1) of the root under its `k`-th stretch
        let goes_on = |k: usize, which: usize, rises: bool| if (which == 1) == rises { k < last } else { k > 0 };
        let stretches: Vec<(usize, &Covered)> = run.iter().enumerate().collect();
        let sewn = map_on_threads(&stretches, usize::MAX, |&(k, on)| {
            let r = self.joint.roots.get(on.root)?;
            let mut ends = self.ends.get(on.root)?.clone();
            // (a corner of the standing part the length does not go round is no corner of it)
            for (which, corner) in ends.corners.iter_mut().enumerate() {
                if !goes_on(k, which, on.rises) {
                    *corner = None;
                }
            }
            let others = others(r, &self.joint.covers);
            let size = *self.sizes.get(on.root)?;
            let floor = floor_of(&self.parents, r, size.legs[1]);
            ends.own_edges = floor.is_some();
            let mut joint = self.joint_at(r, &others)?;
            if let Some((floor, top)) = &floor {
                (joint.seat, joint.seat_face) = (floor, *top);
            }
            let sewn = fillet_length_sewn(&joint, size, &ends, &on.length).ok()?;
            let stats = sewn.bead.stats;
            (stats.length - stats.covered - stats.bare <= 2.0 * TOUCH).then_some(sewn)
        });
        let sewn: Vec<Sewn> = sewn.into_iter().map(Option::flatten).collect::<Option<_>>()?;
        let mut corners: Vec<(Root, Sewn)> = Vec::new();
        for (on, beads) in run.windows(2).zip(sewn.windows(2)) {
            let ([on, next], [bead, after]) = (on, beads) else { continue };
            let which = usize::from(on.rises);
            let Some(way) = self.ends.get(on.root).and_then(|ends| ends.corners[which]) else { continue };
            let (r, beyond) = (self.joint.roots.get(on.root)?, self.joint.roots.get(next.root)?);
            if (r.below, r.support_face) != (beyond.below, beyond.support_face) {
                return None;
            }
            let at = self.parents.get(r.rest)?.edge_curve(r.edge)?.point(on.length.on[which])?;
            let size = *self.sizes.get(on.root)?;
            corners.push((*r, corner(self.parents.get(r.below)?, r.support_face, [bead, after], at, &way, size).ok()?));
        }
        let beads = run.iter().zip(&sewn).filter_map(|(on, bead)| Some((self.joint.roots.get(on.root)?, bead)));
        let queue: Vec<(&Root, &Sewn)> = beads.chain(corners.iter().map(|(r, piece)| (r, piece))).collect();
        let least = self.sizes.iter().flat_map(|size| size.legs).fold(f64::INFINITY, f64::min);
        let ask = queue.len() > 1 && !self.fused;
        let cut = map_on_threads(&queue, CUT_AT_ONCE, |(r, bead)| cut_off(r, bead, &self.joint.covers, &self.under, slack(least), ask));
        if stopped(Some(task)) {
            return None;
        }
        let (mut bodies, mut clear_of) = (Vec::new(), vec![true; parts.len()]);
        for cut in cut {
            let (bead, clear) = cut?;
            if bead.notices.iter().any(|n| n.starts_with("not cut at part")) {
                return None;
            }
            clear_of.iter_mut().zip(clear).for_each(|(all, one)| *all &= one);
            bodies.extend(bead.bodies);
        }
        let bodies = joined(bodies);
        super::keep_clear(&bodies, parts, &clear_of);
        let bodies = if self.fused { bodies } else { super::out_of_parts(bodies, parts).0 };
        (!bodies.is_empty()).then_some(bodies)
    }
}

/// `sewn`, a bead along `root`, cut off at the other parts, and which of the parts (`covers`) nothing of it
/// lies in: apart from it by their boxes, cut out of it, proved clear of it but for a dip of `dip`, or, where
/// `ask`ed, sharing nothing with it as the kernel says; every other part is left to `out_of_parts`. That one asks
/// about the whole weld, all its beads joined, on one thread: slow on a joint of many beads (62 on Test_Frame's upper
/// joint), of which one in doubt was enough. What a weld shares with a part is what its beads do (W654).
fn cut_off(root: &Root, sewn: &Sewn, covers: &[Cover], beside: &[Beside], dip: f64, ask: bool) -> (Bead, Vec<bool>) {
    let bead = sewn.trimmed(&others(root, covers));
    let mut place = 0;
    let clear = covers
        .iter()
        .enumerate()
        .map(|(k, cover)| {
            let (at, other) = (place, cuts(root, k, cover.body.is_mesh()));
            place += usize::from(other);
            if bead.bodies.iter().all(|b| !super::boxes_cross(b, &cover.body)) || (other && bead.cut.contains(&at)) {
                return true;
            }
            let Some(beside) = beside.get(k).filter(|beside| !beside.left.load(Ordering::Relaxed)) else { return false };
            let proved = sewn.cells().is_some_and(|cells| {
                let under = beside.under.get_or_init(|| Under::of(&cover.body)).as_ref();
                under.is_some_and(|under| under.clear_of(cells, dip))
            });
            let clear = proved || (ask && bead.bodies.iter().all(|b| super::run_into::shares_nothing(b, &cover.body)));
            if !clear {
                beside.left.store(true, Ordering::Relaxed);
            }
            clear
        })
        .collect();
    (bead, clear)
}

/// The weld of `joint`: every root's bead cut off at the other parts, and what was left out.
pub(super) fn build(s: &WeldSettings, parts: &[(&str, &Body)], joint: &Arc<JointRead>, task: Option<&WeldTask>) -> Result<BuiltWeld> {
    let joint = sewn(s, parts, joint, task)?;
    let started = web_time::Instant::now();
    let beads = joint.roots.iter().filter_map(|r| Some((r.name.as_str(), &r.root, r.sewn.as_ref().ok()?)));
    let pieces = joint.corners.made.iter().map(|(root, piece)| ("a corner", root, piece));
    let mut queue: Vec<(usize, &str, &Root, &Sewn)> = beads.chain(pieces).enumerate().map(|(i, (name, root, sewn))| (i, name, root, sewn)).collect();
    queue.sort_by(|a, b| b.3.bead.stats.length.total_cmp(&a.3.bead.stats.length));
    let under: Vec<Beside> = parts.iter().map(|_| Beside::default()).collect();
    // (one bead is the whole weld, asked about as such; a fused one lies in its parts on purpose)
    let ask = queue.len() > 1 && !s.size.contains_key("s");
    let slack = slack(joint.size.legs[0].min(joint.size.legs[1]));
    let cut = map_on_threads(&queue, CUT_AT_ONCE, |(_, _, root, sewn)| {
        if stopped(task) {
            return None;
        }
        // (The kernel's check of each bead is not made here: on Test_Frame's upper joint it was 4
        // to 11 s of work beside 14 to 19 s of cuts, only to name beads that are shown anyway.)
        Some(cut_off(root, sewn, &joint.joint.covers, &under, slack, ask))
    });
    if std::env::var_os("PG_FRAME_TRACE").is_some() {
        let all = started.elapsed().as_secs_f64();
        let each = || cut.iter().flatten().flatten().map(|(bead, _)| bead.stats.trim);
        solidcraft_geom::note!(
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
    let mut clear_of = vec![true; parts.len()];
    for ((_, name, _, sewn), cut) in beads {
        let Some((bead, clear)) = cut.flatten() else {
            // the cut stopped: the bead as it was shown
            clear_of.fill(false);
            uncut.push(name.to_owned());
            bodies.extend(sewn.bead.bodies.iter().cloned());
            continue;
        };
        if let Some(why) = bead.notices.iter().find(|n| n.starts_with("not cut at part")) {
            uncut.push(format!("{name} ({why})"));
        }
        left_in_hollow |= bead.notices.iter().any(|n| n.starts_with(HOLLOW_LEFT));
        clear_of.iter_mut().zip(clear).for_each(|(all, one)| *all &= one);
        bodies.extend(bead.bodies);
    }
    let joining = web_time::Instant::now();
    let bodies = joined(bodies);
    super::keep_clear(&bodies, parts, &clear_of);
    if std::env::var_os("PG_FRAME_TRACE").is_some() {
        solidcraft_geom::note!("WAIT   in that: joined into {} bodies in {:.3} s", bodies.len(), joining.elapsed().as_secs_f64());
    }
    let left_out = refusals(&joint.roots);
    if bodies.is_empty() {
        let why = left_out.first().map_or("no root of the joint carries a bead", String::as_str);
        return Err(KernelError::Failed(format!("no curved bead was built: {why}")).into());
    }
    let mut notices = Vec::new();
    let short: Vec<&str> = joint.roots.iter().filter(|r| r.short && r.sewn.is_ok()).map(|r| r.name.as_str()).collect();
    if !short.is_empty() {
        notices.push(format!(
            "The throat is smaller than asked along {}: the faces open wider than 90° there, and the longer legs it needs do not fit on them.",
            short.join(", ")
        ));
    }
    if s.blend_toes {
        notices.push("Blended toes are not built on this curved joint: the bead is laid with plain toes.".to_owned());
    }
    if !joint.joint.lost.is_empty() {
        notices.push(format!("No bead along {}: there is no inside corner between two parts there for a fillet.", joint.joint.lost.join(", ")));
    }
    if joint.corners.open > 0 {
        notices.push(format!("The bead is open at {} corner(s) of the standing part: {}.", joint.corners.open, joint.corners.why));
    }
    let (length, covered) =
        joint.roots.iter().filter_map(|r| r.sewn.as_ref().ok()).fold((0.0, 0.0), |(l, c), s| (l + s.bead.stats.length, c + s.bead.stats.covered));
    // (an opening under the root, B14-7: told as the other fillets tell it, below)
    let bare: f64 = joint.roots.iter().filter_map(|r| r.sewn.as_ref().ok()).map(|s| s.bead.stats.bare).sum();
    if length - covered - bare > 1.0 {
        notices.push(format!(
            "{:.0} mm of the {length:.0} mm of root under these beads carries none (a gap in a bead, or a stretch that was not built).",
            length - covered - bare
        ));
    }
    let parents: Vec<&Body> = parts.iter().map(|p| p.1).collect();
    // (where the faces open wide a face as deep as asked would lie in a part: drawn as deep as fits, B16-9)
    if let Finish::Concave { depth } = joint.size.finish {
        let dip = joint.roots.iter().filter_map(|r| r.sewn.as_ref().ok()?.bead.stats.dip).fold(depth, f64::min).max(0.0);
        if depth - dip > TOUCH {
            notices.push(format!(
                "A concave face {depth:.2} mm deep does not fit all along this joint: where it fits least it is laid {dip:.2} mm deep, the most that stays clear of the parts."
            ));
        }
    }
    let free = ends_of(&parents, &joint.joint.roots, joint.ends, joint.begin).iter().flat_map(|ends| ends.shapes).flatten().count();
    if joint.ends != [End::Square; 2] && free == 0 {
        notices.push(NO_ENDS.to_owned());
    }
    // (round one standing part: on a frame a root also ends where another part covers it)
    let one = joint.joint.roots.windows(2).all(|w| w[0].rest == w[1].rest);
    if joint.joint.around && one && free > 0 {
        notices.push(format!("{STAYS_OPEN}, it stops at {free} place(s) where the foot has no corner for a fillet to run on in."));
    }
    if !uncut.is_empty() {
        notices.push(format!("Not cut off everywhere at the other parts: {}.", uncut.join(", ")));
    }
    if left_in_hollow {
        let open: Vec<&str> = joint.joint.covers.iter().zip(parts).filter(|(cover, _)| cover.left_open()).map(|(_, part)| part.0).collect();
        notices.extend(hollow_notice(&open));
    }
    let left_out = left_out.into_iter().map(WeldNotice::CurvedRootsLeftOut);
    let mut notices: Vec<WeldNotice> = left_out.chain(notices.into_iter().map(WeldNotice::Curved)).collect();
    notices.extend(standards_told(s, parts, &joint));
    notices.extend(thinner_told(s, &joint));
    notices.extend(tubes_told(&parents, &joint.roots));
    if bare > 1.0 {
        notices.push(WeldNotice::Fillet(crate::weld_fillet::FilletNotice::StopsAtGap { joint: 1, stretches: bodies.len(), length: covered }));
    }
    notices.extend(joint.fused.1.clone());
    if joint.roots.iter().any(|r| r.sewn.as_ref().is_ok_and(|sewn| sewn.bead.stats.unfused)) {
        notices.push(WeldNotice::PenetrationNotDrawn);
    }
    // shortcut: no root in the piece round an outside corner, as under a straight foot's; upgrade when one is asked for
    if joint.fused.0.is_some() && !joint.corners.made.is_empty() {
        notices.push(WeldNotice::PenetrationNotAtCorners);
    }
    Ok(BuiltWeld { bodies, notices })
}

/// The least throat of the beads of `joint` that keep the legs of a right angle where the parts open wider (Q5), where
/// `s` asks for a throat and it is less.
fn thinner_told(s: &WeldSettings, joint: &SewnJoint) -> Option<WeldNotice> {
    let Ok(FilletSize::Throat(asked)) = fillet_size(s) else { return None };
    let beads = joint.roots.iter().filter_map(|r| Some(r.sewn.as_ref().ok()?.bead.stats));
    let wide = beads.filter(|stats| stats.open[1] > 90.0 + 1e-6);
    let (throat, at) = wide.filter_map(|stats| stats.throat).min_by(|a, b| a.0.total_cmp(&b.0))?;
    let told = crate::weld_fillet::FilletNotice::ThroatThinner { joint: 1, throat, asked, at: super::arr(at) };
    (asked - throat > super::GAP_SLACK).then_some(WeldNotice::Fillet(told))
}

/// The angle, throat and face height notices the other fillet builders give, for the beads of `joint`
/// (B43-7): one joint, its faces' angle read at nine places along each root, but where a third part
/// covers the root. A tube on a tube's own notices (its zones, its diameters' ratio) and the advice on a
/// T's preparation are not given here.
/// shortcut: legs are read against the least throat at the first root's middle; read every root when a
/// weld is found whose shortest throat lies elsewhere.
fn standards_told(s: &WeldSettings, parts: &[(&str, &Body)], joint: &SewnJoint) -> Vec<WeldNotice> {
    use cad_geom::det::DetMath as _;
    let parents: Vec<&Body> = parts.iter().map(|p| p.1).collect();
    let (Ok(size), [part, others @ ..]) = (fillet_size(s), &parents[..]) else { return Vec::new() };
    let read = |root: &Root| -> Option<RootJoint> {
        let (wall, seat) = (*parents.get(root.rest)?, *parents.get(root.below)?);
        let curve = wall.edge_curve(root.edge)?;
        let [a, b] = curve.interval();
        let normal = |body: &Body, face: usize, p: Vec3| {
            let on = body.point_lies_on_face(face, p, TOUCH).ok().flatten()?;
            body.face_normal_at(face, on).ok().flatten().map(super::arr)
        };
        let angle = |p: Vec3| -> Option<f64> {
            let (n, m) = (normal(wall, root.wall, p)?, normal(seat, root.support_face, p)?);
            Some(std::f64::consts::PI - super::dot(n, m).clamp(-1.0, 1.0).det_acos())
        };
        let covered = |p: Vec3| {
            parents.iter().enumerate().any(|(k, body)| {
                cuts(root, k, body.is_mesh())
                    && !super::box_beyond(body, super::arr(p), 0.0)
                    && matches!(body.classify_point(p), Ok(solidcraft_kernel::PointClass::Inside))
            })
        };
        let middle = curve.point(0.5 * (a + b))?;
        let at_middle = angle(middle)?;
        let along = (0..=8).filter_map(|k| curve.point(a + (b - a) * f64::from(k) / 8.0)).filter(|p| !covered(*p)).filter_map(angle);
        let range = along.fold([at_middle; 2], |[lo, hi], x| [lo.min(x), hi.max(x)]);
        Some(RootJoint {
            joint: 1,
            angle: at_middle,
            range,
            at: super::arr(middle),
            bodies: [root.rest, root.below],
            faces: [root.wall, root.support_face],
            tee: false,
        })
    };
    let roots: Vec<RootJoint> = joint.roots.iter().filter(|r| r.sewn.is_ok()).filter_map(|r| read(&r.root)).collect();
    let weld = FilletWeld {
        part,
        others: others.to_vec(),
        picks: Vec::new(),
        size,
        face: super::fillet_face(s),
        other_side: false,
        spans: Vec::new(),
        row: None,
        start: None,
        start_at: None,
        way: None,
        ends: [End::Square; 2],
        corner: OutsideCorners::from(OutsideCorner::Wrap),
        family: s.family(),
        level: super::level(s),
        concavity: s.tolerances.get(Deviation::Concavity.key()).copied(),
        convexity: s.tolerances.get(Deviation::Convexity.key()).copied(),
        second: None,
    };
    roots_told(&weld, &roots).into_iter().map(WeldNotice::Fillet).collect()
}

/// The one line told where beads run into the hollow of parts (`open`, by name) that could not be
/// closed: what lies in it stays. The kernel's refusal is not told (F8: its whole Delete Face
/// message was, once for every root of the joint).
pub(super) fn hollow_notice(open: &[&str]) -> Option<String> {
    (!open.is_empty()).then(|| format!("Beads are not cut away inside the hollow of {}.", open.join(", ")))
}

/// Whether `bodies`, a union, still have `piece` in them: the middle of its longest edge. (The kernel's
/// union of the four beads round a branch flush with its run's side came back as one body with one of
/// them gone, and 27 mm of the joint was bare: B16-1.)
pub(super) fn keeps(bodies: &[Body], piece: &Body) -> bool {
    let edges = (0..piece.edge_count()).filter_map(|i| {
        let curve = piece.edge_curve(i)?;
        let [a, b] = curve.interval();
        let (p, middle, q) = (curve.point(a)?, curve.point(0.5 * (a + b))?, curve.point(b)?);
        Some(((middle - p).len() + (q - middle).len(), middle))
    });
    let Some((_, p)) = edges.max_by(|a, b| a.0.total_cmp(&b.0)) else { return true };
    // (on its skin a point may read a hair outside)
    let gone = |b: &Body| matches!(b.classify_point(p), Ok(solidcraft_kernel::PointClass::Outside)) && matches!(b.face_within(p, TOUCH), Ok(None));
    !bodies.iter().all(gone)
}

/// The beads as whole shapes: the ones that touch (one root's bead going on into the next round a
/// tube, the beads meeting where three parts meet) made one body: sewn by the whole ends they share
/// ([`super::shared_ends`]), else united, each group at once
/// (item 18: pieces never joined, 3-4 solids at a corner; AlexanderMech, 16 Dec: one clean shape). A
/// group the kernel cannot unite stays in its pieces, as built.
pub(super) fn joined(bodies: Vec<Body>) -> Vec<Body> {
    let _span = solidcraft_profile::span("weld", "beads joined");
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
        if let Some(whole) = super::shared_ends::joined(pieces) {
            return Some(whole);
        }
        // boxes that meet without the beads touching come back as lumps of their own
        let lumps = solidcraft_kernel::union_all(&pieces.iter().collect::<Vec<_>>())
            .ok()
            .and_then(|whole| whole.lumps().ok())
            .filter(|lumps| !lumps.is_empty() && pieces.iter().all(|piece| keeps(lumps, piece)));
        if lumps.as_ref().is_some_and(|l| l.len() == 1) {
            return lumps;
        }
        // not united at once, or into several lumps: those that touch united two at a time
        let left = one_by_one(lumps.as_deref().unwrap_or(pieces));
        if std::env::var_os("PG_FRAME_TRACE").is_some() {
            let at_once = lumps.as_ref().map_or("failed".to_owned(), |l| format!("{} lumps", l.len()));
            solidcraft_geom::note!(
                "WAIT   in that: {} beads whose boxes meet: united at once {at_once}, one by one {} bodies",
                pieces.len(),
                left.len()
            );
        }
        Some(left)
    });
    groups.into_iter().zip(united).flat_map(|(pieces, united)| united.flatten().unwrap_or(pieces)).collect()
}

/// `pieces` united one at a time, where the kernel cannot unite them all at once (the Test Frame's
/// top ring: five beads, two of them 11 mm3 slices, left in pieces; AlexanderMech 18 Dec: one solid
/// like the bottom ring): each piece into the first body it unites with as one lump, round after
/// round while any does; a piece the kernel unites with none stays a body of its own.
pub(super) fn one_by_one(pieces: &[Body]) -> Vec<Body> {
    let mut out: Vec<Body> = pieces.to_vec();
    // which body each is, a union a new one: two bodies the kernel did not unite are not asked
    // about again round after round (its answer to the same two is the same)
    let mut which: Vec<usize> = (0..out.len()).collect();
    let mut next = out.len();
    let mut asked = std::collections::BTreeSet::new();
    let mut joined_any = true;
    while joined_any && out.len() > 1 {
        joined_any = false;
        let mut i = 1;
        while i < out.len() {
            let into = (0..i).find_map(|j| {
                if !asked.insert((which[j], which[i])) {
                    return None;
                }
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
                let one = whole.lumps().ok()?.len() == 1 && [j, i].iter().all(|&k| keeps(std::slice::from_ref(&whole), &out[k]));
                one.then_some((j, whole))
            });
            if let Some((j, whole)) = into {
                out[j] = whole;
                out.remove(i);
                which[j] = next;
                which.remove(i);
                next += 1;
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
