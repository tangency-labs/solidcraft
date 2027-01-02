//! A drawing view's lines (W07, #5866): every shown body's edges and silhouettes, each named by
//! what drew it, in pieces of one visibility on paper. A body is drawn from its exact curves and
//! surfaces ([`super::exact`], V8) unless [`Fallback`] says why not; those bodies are drawn from
//! the mesh projection ([`crate::mesh_lines`]), sampled from meshes asked for chords of `chord_mm`
//! on paper. There, an edge that is a circle, or part of one, in a plane parallel to the view is
//! drawn as its exact arc ([`exact_arcs`]), cut where the mesh says its visibility changes.

use cad_geom::det::DetMath;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use cad_values::{Plane, Seg2, Vec2, Vec3};
use solidcraft_doc::Mat;
use solidcraft_doc::drawing::thread_lines::ThreadStroke;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::paper::line::{LineGroup, LineKind, Pen, Pens};
use solidcraft_geom::paper::{Dashes, Grid, Group, Item, MAX_COORDINATE_MM, MAX_RECORDS, MAX_SIDE_MM, ObjectKind};
use solidcraft_geom::prelude::*;
use solidcraft_geom::section::CurveAccuracy;
use solidcraft_geom::{Aabb2, EPS, Similarity2};
use solidcraft_kernel::PlanarPiece;
use solidcraft_kernel::hlr::{self, Source, Visibility};

use super::ShownSet;
use super::exact::{self, Fallback, PreparedBodies};
use super::hatch::FaceOutline;
use super::threads::{ThreadLine, threads};
use crate::mesh_lines::{self, Ask, Origin, Owner, Placed, Refused, View};
use crate::params::bad;
use crate::{Result, Session};

/// The chord a view's lines are sampled at unless asked, in paper millimetres.
pub const CHORD_MM: f64 = 0.01;
/// The chords a view may ask for, in paper millimetres.
pub const CHORD_RANGE: std::ops::RangeInclusive<f64> = 0.001..=1.0;
/// The finest chord the mesh is asked for, in model millimetres: the view DXF's floor. There is no
/// coarsest, so a small-scale view (below 1:100) keeps its chord on paper.
pub const MIN_MODEL_CHORD_MM: f64 = 0.0001;
/// Largest coordinate and radius a view-local paper arc may have so it still passes
/// [`solidcraft_geom::paper::check_path`] once placed anywhere on a sheet (`±MAX_SIDE_MM`).
const MAX_VIEW_ARC_MM: f64 = MAX_COORDINATE_MM - MAX_SIDE_MM;

/// Whether `seg` is a circular arc whose centre and radius fit inside the paper scene's coordinate
/// bound at every valid sheet placement (non-arc segments always return true). An arc past this
/// (such as a shallow ellipse from an off-axis section cut, or a large-radius arc magnified in a
/// detail view) is drawn as chords instead (#34580).
pub(crate) fn paper_arc_fits(seg: &Seg2) -> bool {
    !matches!(seg, Seg2::Arc { .. }) || seg.check(MAX_VIEW_ARC_MM).is_ok()
}

/// Deepest halving when flattening an oversized paper arc into chords (4096 chords max).
const MAX_ARC_HALVINGS: u32 = 12;

/// Chords of `seg` added to `path`, each within `chord` mm of the arc without raising the
/// tolerance to `radius * 1e-6` as [`Seg2Geom::polyline`] does. Returns `true` when every chord
/// meets `chord` mm within [`MAX_ARC_HALVINGS`].
pub(crate) fn flatten_paper_arc(seg: Seg2, chord: f64, path: &mut Vec<Seg2>) -> bool {
    flatten_paper_arc_depth(seg, chord, 0, path)
}

fn flatten_paper_arc_depth(seg: Seg2, chord: f64, depth: u32, path: &mut Vec<Seg2>) -> bool {
    let Seg2::Arc { sweep, .. } = seg else {
        path.push(seg);
        return true;
    };
    let (a, b) = (seg.start(), seg.end());
    let mid = seg.point_at(0.5);
    let sag = mid.dist(a.lerp(b, 0.5));
    if sweep.abs() <= std::f64::consts::PI && sag <= chord {
        path.push(Seg2::Line { a, b });
        return true;
    }
    if depth >= MAX_ARC_HALVINGS {
        path.push(Seg2::Line { a, b });
        return false;
    }
    let (first, second) = seg.split_half();
    let one = flatten_paper_arc_depth(first, chord, depth + 1, path);
    flatten_paper_arc_depth(second, chord, depth + 1, path) && one
}

/// One source's lines in a view: a placed body's edge or silhouette.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewLine {
    /// The index of the body among the shown set's.
    pub shown: usize,
    /// The body is a reference part.
    pub reference: bool,
    pub source: Source,
    /// A tangent edge that lies on the view's outline ([`mark_outline`]): it stands in for the outline
    /// there, so it draws as one. `false` for every other line.
    pub outline: bool,
    pub pieces: Vec<Piece>,
}

/// A run of a line at one visibility, on paper.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub visibility: Visibility,
    /// Paper millimetres, end to end.
    pub path: Vec<Seg2>,
    /// How closely `path` follows the true projected curve, on paper.
    pub accuracy: CurveAccuracy,
}

/// A view's lines, and what made them.
#[derive(Clone, Debug)]
pub struct Lines {
    pub lines: Vec<ViewLine>,
    /// The shown bodies' cosmetic threads, drawn where their crests are ([`threads`]).
    pub threads: Vec<ThreadLine>,
    /// Pieces drawn where another source lay too.
    pub covered: usize,
    /// The chord the mesh was asked for, in model millimetres.
    pub model_chord_mm: f64,
    pub stats: Stats,
    pub made: Made,
}

/// How a view's lines were made: how many shown bodies were drawn exact, and why the others came
/// from the mesh.
#[derive(Clone, Debug, Default)]
pub struct Made {
    /// Omitted hidden edges of exact bodies, for picking only.
    pub(crate) covered_edges: Vec<(usize, Source, Seg2)>,
    pub exact: usize,
    pub from_mesh: BTreeMap<Fallback, usize>,
    /// Edges of the bodies drawn exact that came from the mesh: splits between two faces of one
    /// surface, which `hlr` doesn't draw.
    pub split_edges: usize,
    /// Exact pieces whose visibility couldn't be told, drawn as visible.
    pub uncertain: usize,
}

impl Made {
    /// `hidden_lines`, `mesh_projection` or both: what drew the view's bodies.
    pub fn provenance(&self) -> &'static str {
        match (self.exact > 0, self.from_mesh.is_empty() && self.split_edges == 0) {
            (true, true) => "hidden_lines",
            (true, false) => "hidden_lines_and_mesh_projection",
            (false, _) => "mesh_projection",
        }
    }
}

/// What working out the lines cost, as the view DXF reports it: the mesh projection's counts (none
/// when no body is drawn from the mesh) and both paths' times.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub bodies: usize,
    pub shared_meshes: usize,
    pub triangles: usize,
    pub segments: usize,
    /// Bodies the view prepared for its exact lines; an earlier view of its sheet lent it the rest.
    pub prepared: usize,
    /// Scenes the view had `hlr` draw for its exact lines; it took the rest as drawn before.
    pub scenes: usize,
    pub prepare_ms: f64,
    pub projection_ms: f64,
    pub occlusion_ms: f64,
}

/// What a view asks of its lines.
#[derive(Clone, Copy, Debug)]
pub struct LineRequest {
    /// What the view's boundary holds, on its plane (model mm). Reference lines stop at it when the
    /// view shows model parts too: only then can they reach past it.
    pub shows: Aabb2,
    /// The model's hidden lines too.
    pub hidden: bool,
    /// Reference parts' hidden lines too.
    pub reference_hidden: bool,
    pub reference_hides_model: bool,
    /// The edges where faces meet smoothly too.
    pub tangent_edges: bool,
    /// The chord they are sampled at, on paper.
    pub chord_mm: f64,
}

/// Why a view refuses a set of bodies: it names each line by its body's name.
const ONE_NAME: &str = "two shown bodies have one name: the view can't tell their lines apart";

/// The lines of the bodies `shown` holds in the view `frame` places on paper, as `request` asks. The
/// bodies the exact lines need come from `prepared` when another view of `shown` prepared them, and
/// stay there for the next.
pub fn lines(s: &Session, shown: &ShownSet, frame: &ViewFrame, request: &LineRequest, prepared: &PreparedBodies, cmd: &str) -> Result<Lines> {
    lines_with(s, shown, frame, request, &exact::options(), prepared, cmd)
}

/// The lines of a section view that shows its cut faces alone, `faces` of the bodies `shown` holds: each
/// edge round them, whole. Every cut face lies in the cutting plane with nothing before it, so each
/// is visible and none is worked out from the rest of the part. Threads draw where these lines
/// show their crests.
pub(super) fn of_cut_faces(shown: &ShownSet, frame: &ViewFrame, faces: &[FaceOutline], chord_mm: f64) -> Lines {
    let edgeless = |face: &&FaceOutline| shown.bodies.get(face.shown).is_some_and(|body| body.edgeless);
    let line = |shown: usize, edge: usize, run: &super::hatch::EdgeRun| {
        let (accuracy, chorded) = match run.sampled_mm {
            None => (CurveAccuracy::Analytic, false),
            Some(max_sample_deviation_mm) => (CurveAccuracy::Sampled { max_sample_deviation_mm }, true),
        };
        let (path, accuracy) = exact::on_paper(&run.segs, accuracy, frame, chord_mm, chorded);
        let pieces = vec![Piece { visibility: Visibility::Visible, path, accuracy }];
        ViewLine { shown, reference: false, source: Source::Edge { edge, tangent: false }, outline: false, pieces }
    };
    let lines: Vec<ViewLine> =
        faces.iter().filter(|face| !edgeless(face)).flat_map(|face| face.edges.iter().map(|(edge, run)| line(face.shown, *edge, run))).collect();
    let model_chord_mm = chord_mm / frame.scale().factor();
    let threads = threads(shown, frame, &lines, model_chord_mm);
    let stats = Stats { bodies: faces.len(), ..Stats::default() };
    let made = Made { exact: faces.len(), ..Made::default() };
    Lines { lines, threads, covered: 0, model_chord_mm, stats, made }
}

/// [`lines`], with `hlr`'s options `opts`.
fn lines_with(
    s: &Session,
    shown: &ShownSet,
    frame: &ViewFrame,
    request: &LineRequest,
    opts: &hlr::Options,
    prepared: &PreparedBodies,
    cmd: &str,
) -> Result<Lines> {
    let chord_mm = request.chord_mm;
    let scale = frame.scale();
    let model_chord_mm = chord_mm / scale.factor();
    if !(model_chord_mm.is_finite() && model_chord_mm >= MIN_MODEL_CHORD_MM) {
        let least = MIN_MODEL_CHORD_MM * scale.factor();
        return Err(bad(
            cmd,
            format!("at {scale} a chord_mm of {chord_mm} asks the mesh for chords finer than {MIN_MODEL_CHORD_MM} mm: give chord_mm {least} or more"),
        ));
    }
    let names: BTreeSet<&str> = shown.bodies.iter().filter_map(|b| shown.body(b)).map(|b| b.name.as_str()).collect();
    let placed = mesh_lines::placed(s, &shown.state, |b| names.contains(b.name.as_str()), cmd)?;
    if placed.len() != shown.bodies.len() {
        return Err(bad(cmd, ONE_NAME));
    }
    // The edges a view draws are the display mesh's, the same rule the mesh projection follows.
    let ask = Ask { tangent_edges: request.tangent_edges, sources: true, tangent_joins: true };
    let drawn =
        exact::lines(&placed, shown, frame, request, opts, &|item| mesh_lines::drawn_edges(&item.body.body, &item.body.mesh(), ask), prepared)
            .ok_or_else(|| bad(cmd, refused(Refused::Cancelled)))?;
    let mut made = Made { uncertain: drawn.uncertain, split_edges: drawn.split.len(), ..Made::default() };
    let split: BTreeSet<(usize, usize)> = drawn.split.into_iter().collect();
    let mut stats = Stats {
        bodies: placed.len(),
        prepared: drawn.prepared,
        scenes: drawn.scenes,
        prepare_ms: drawn.prepare_ms,
        projection_ms: drawn.projection_ms,
        occlusion_ms: drawn.occlusion_ms,
        ..Stats::default()
    };
    // A later refusal can have sent an entire body to the mesh projection.
    made.covered_edges = drawn.covered_edges;
    made.covered_edges.retain(|(i, _, _)| drawn.drawn.get(*i).is_some_and(|lines| lines.is_ok()));
    let mut covered = drawn.covered;
    let mut out = Vec::new();
    let mut from_mesh = vec![false; placed.len()];
    for (i, lines) in drawn.drawn.into_iter().enumerate() {
        match lines {
            // It draws no lines, so none has to come from the mesh.
            Err(_) if shown.bodies.get(i).is_some_and(|body| body.edgeless) => {}
            Ok(lines) => {
                made.exact += 1;
                out.extend(lines);
            }
            Err(why) => {
                *made.from_mesh.entry(why).or_default() += 1;
                if let Some(slot) = from_mesh.get_mut(i) {
                    *slot = true;
                }
            }
        }
    }
    if !made.from_mesh.is_empty() || !split.is_empty() {
        // Whole bodies, and the split edges of bodies otherwise drawn exact.
        let keep = |owner: Owner| {
            let body = owner.placement as usize;
            from_mesh.get(body) == Some(&true) || matches!(owner.origin, Origin::Edge(edge) if split.contains(&(body, edge as usize)))
        };
        let meshed = meshed(&placed, shown, frame, request, model_chord_mm, &keep, prepared, cmd)?;
        out.extend(meshed.lines);
        covered += meshed.covered;
        stats = Stats {
            shared_meshes: meshed.stats.shared_meshes,
            triangles: meshed.stats.triangles,
            segments: meshed.stats.segments,
            prepare_ms: stats.prepare_ms + meshed.stats.prepare_ms,
            projection_ms: stats.projection_ms + meshed.stats.projection_ms,
            occlusion_ms: stats.occlusion_ms + meshed.stats.occlusion_ms,
            ..stats
        };
    }
    // Each body's lines together, in the shown set's order.
    out.sort_by_key(|line| line.shown);
    mark_outline(&mut out, &placed, frame);
    let threads = threads(shown, frame, &out, model_chord_mm);
    let pieces = out.iter().map(|line| line.pieces.len()).chain(threads.iter().map(|thread| thread.pieces.len()));
    if pieces.fold(0usize, usize::saturating_add) > MAX_RECORDS {
        return Err(bad(cmd, format!("the view has more than {MAX_RECORDS} line pieces: {SIMPLIFY_VIEW}")));
    }
    Ok(Lines { lines: out, threads, covered, model_chord_mm, stats, made })
}

/// Marks the tangent edges among `lines` that lie on the view's outline: those where the surface is
/// seen side on at every station measured along the edge. There the edge and the outline are one line on paper and only the
/// edge is kept, exact or from the mesh, so without the mark the outline would take the tangent
/// edges' weight. `lines` are in the shown set's order, as `placed` is.
fn mark_outline(lines: &mut [ViewLine], placed: &[Placed<'_>], frame: &ViewFrame) {
    let toward = frame.basis().normal();
    for of_body in lines.chunk_by_mut(|a, b| a.shown == b.shown) {
        let Some(item) = of_body.first().and_then(|line| placed.get(line.shown)) else { continue };
        let tangent = |line: &ViewLine| match line.source {
            Source::Edge { edge, tangent: true } => Some(edge),
            _ => None,
        };
        let edges: Vec<usize> = of_body.iter().filter_map(tangent).collect();
        if edges.is_empty() {
            continue;
        }
        let side_on = item.body.body.edges_seen_side_on(&edges, toward);
        for (line, side_on) in of_body.iter_mut().filter(|line| tangent(line).is_some()).zip(side_on) {
            line.outline = side_on;
        }
    }
}

/// The lines the mesh projection draws whose owners `keep` takes, each tested against every shown
/// body's mesh, with what was covered and what it cost. `model_chord_mm` is the chord the meshes
/// are asked for; they come from `prepared` when the view before asked for the same ones, and stay
/// there for the next.
#[allow(clippy::too_many_arguments)]
fn meshed(
    placed: &[Placed<'_>],
    shown: &ShownSet,
    frame: &ViewFrame,
    request: &LineRequest,
    model_chord_mm: f64,
    keep: &dyn Fn(Owner) -> bool,
    prepared: &PreparedBodies,
    cmd: &str,
) -> Result<Lines> {
    let LineRequest { shows, hidden, reference_hidden, reference_hides_model, tangent_edges, .. } = *request;
    let started = web_time::Instant::now();
    let of = exact::MeshesOf::new(shown, placed, model_chord_mm, tangent_edges);
    let has_reference = shown.bodies.iter().any(|body| body.reference);
    let want_hidden = hidden || (has_reference && reference_hidden);
    // A section can clip its edges and a reference can change which parts hide others.
    // Only a plain model view uses the saved intervals, and only in the state that made them.
    let cacheable = shown.section_edges.is_empty()
        && shown.cut.is_empty()
        && shown.uncut.is_none()
        && shown.closed.is_none()
        && !shown.bodies.iter().any(|body| body.edgeless)
        && !has_reference
        && prepared.serves(&shown.state);
    let key = cacheable.then(|| exact::ProjectionOf::new(of.clone(), &frame.basis()));
    let saved = key.as_ref().and_then(|key| prepared.projection(key, |view| (view.intervals.replay(want_hidden), view.sources.clone())));
    let (drawing, sources, prepare_ms) = if let Some((drawing, sources)) = saved {
        let prepare_ms = started.elapsed().as_secs_f64() * 1000.;
        (drawing.map_err(|e| bad(cmd, refused(e)))?, sources, prepare_ms)
    } else {
        let (mut scene, index) = prepared.meshes(&shown.state, of, |kept| {
            let ask = Ask { tangent_edges, sources: true, tangent_joins: true };
            let scene = mesh_lines::prepare_placed_kept(placed, cmd, model_chord_mm, ask, refused, kept)?;
            let index = mesh_lines::index_kept(&scene, &[], &mut kept.index).map_err(|e| bad(cmd, refused(e)))?;
            Ok((scene, index))
        })?;
        let prepare_ms = started.elapsed().as_secs_f64() * 1000.;
        if scene.placements.len() != shown.bodies.len() {
            return Err(bad(cmd, ONE_NAME));
        }
        // The scene places the shown bodies in the shown set's order, one placement each.
        for (placement, body) in scene.placements.iter_mut().zip(&shown.bodies) {
            placement.reference = body.reference;
            placement.edgeless = body.edgeless;
            if let Some(omit) = shown.section_edges.get(&body.index) {
                omit.show_wall_edges(&mut placement.visibility, &mut placement.tangent);
                for edge in &omit.omitted {
                    if let Some(slot) = placement.visibility.get_mut(*edge) {
                        *slot = false;
                    }
                }
                placement.edge_clips.clone_from(&omit.partial);
                placement.silhouette_clips.clone_from(&omit.silhouettes);
                // Treat the suppressed joins as accounted for so the mesh cannot draw them again
                // as silhouettes where a face of the cut is seen edge-on.
                placement.joins.extend(&omit.faces);
                placement.joins.sort_unstable();
                placement.joins.dedup();
            }
        }
        scene.reference_hides_model = reference_hides_model;
        let view = View::orthographic(&frame.basis());
        let (drawing, intervals) =
            mesh_lines::drawing_from(&scene, &index, &[], &view, want_hidden, key.is_some()).map_err(|e| bad(cmd, refused(e)))?;
        let sources = Arc::new(exact::Sources {
            shared_meshes: scene.meshes.len(),
            triangles: scene.triangle_count(),
            tangent: scene.placements.into_iter().map(|p| p.tangent).collect(),
        });
        if let (Some(of), Some(intervals)) = (key, intervals) {
            prepared.keep_projection(exact::Projection { of, intervals, sources: sources.clone() });
        }
        (drawing, sources, prepare_ms)
    };
    let has_model = shown.bodies.iter().any(|b| !b.reference);
    let is_reference = |owner: Owner| shown.bodies.get(owner.placement as usize).is_some_and(|b| b.reference);
    let mut by_owner: BTreeMap<Owner, Vec<(Vec2, Vec2, bool)>> = BTreeMap::new();
    let mut covered = 0;
    for line in &drawing.lines {
        let Some(owner) = line.owner.filter(|o| keep(*o)) else { continue };
        let reference = is_reference(owner);
        if line.hidden && !(if reference { reference_hidden } else { hidden }) {
            continue;
        }
        let kept = if reference && has_model { within(line.a, line.b, &shows) } else { Some((line.a, line.b)) };
        let Some((a, b)) = kept else { continue };
        covered += usize::from(line.covered);
        by_owner.entry(owner).or_default().push((a, b, line.hidden));
    }
    // The merge drops spans up to its tolerance long, so where two stretches meet each can stop
    // that short of the corner.
    let join = 2.0 * drawing.eps;
    let runs: Vec<(Owner, Vec<(bool, Vec<Vec2>)>)> = by_owner.into_iter().map(|(owner, stretches)| (owner, chain(&stretches, join))).collect();
    let arcs = exact_arcs(shown, placed, &frame.basis(), &runs);
    let sampled = hlr::scaled(CurveAccuracy::Sampled { max_sample_deviation_mm: 0.0 }, frame.paper_map().scale());
    let near = |radius: f64| near(model_chord_mm, radius);
    let mut out = Vec::with_capacity(runs.len());
    for (owner, runs) in runs {
        let flags = sources.tangent.get(owner.placement as usize).ok_or_else(|| bad(cmd, "a line names no placement"))?;
        let source = match owner.origin {
            Origin::Edge(edge) => Source::Edge { edge: edge as usize, tangent: flags.get(edge as usize).copied().unwrap_or(false) },
            Origin::Silhouette(face) => Source::Silhouette { face: face as usize },
        };
        let arc = arcs.get(&owner);
        let only = runs.len() == 1;
        let piece = |(is_hidden, points): &(bool, Vec<Vec2>)| {
            let visibility = if *is_hidden { Visibility::Hidden } else { Visibility::Visible };
            match arc
                .and_then(|a| on_arc(a, points, only, near, join))
                .map(|(part, whole)| (frame.seg_to_paper(&part), whole))
                .filter(|(seg, _)| paper_arc_fits(seg))
            {
                Some((seg, whole)) => Piece { visibility, path: vec![seg], accuracy: if whole { CurveAccuracy::Analytic } else { sampled } },
                None => Piece {
                    visibility,
                    path: points.windows(2).filter_map(|w| Some(frame.seg_to_paper(&Seg2::Line { a: *w.first()?, b: *w.get(1)? }))).collect(),
                    accuracy: sampled,
                },
            }
        };
        let pieces: Vec<Piece> = runs.iter().map(piece).collect();
        out.push(ViewLine { shown: owner.placement as usize, reference: is_reference(owner), source, outline: false, pieces });
    }
    let stats = Stats {
        bodies: placed.len(),
        shared_meshes: sources.shared_meshes,
        triangles: sources.triangles,
        segments: drawing.segments,
        prepare_ms,
        projection_ms: drawing.projection_ms,
        occlusion_ms: drawing.occlusion_ms,
        ..Stats::default()
    };
    Ok(Lines { lines: out, threads: Vec::new(), covered, model_chord_mm, stats, made: Made::default() })
}

/// How far a line the mesh drew may lie off the true curve of `radius` (model millimetres), for
/// chords of `model_chord_mm`: a cut point lies on a chord, so off the curve by up to its sag.
pub(super) fn near(model_chord_mm: f64, radius: f64) -> f64 {
    2.0 * model_chord_mm + radius * 1e-9
}

/// The part of the line from `a` to `b` inside `area`, if any.
pub(super) fn within(a: Vec2, b: Vec2, area: &Aabb2) -> Option<(Vec2, Vec2)> {
    let (mut lo, mut hi) = (0.0, 1.0);
    let inside = mesh_lines::clip(&mut lo, &mut hi, a.x - area.min.x, b.x - area.min.x)
        && mesh_lines::clip(&mut lo, &mut hi, area.max.x - a.x, area.max.x - b.x)
        && mesh_lines::clip(&mut lo, &mut hi, a.y - area.min.y, b.y - area.min.y)
        && mesh_lines::clip(&mut lo, &mut hi, area.max.y - a.y, area.max.y - b.y);
    inside.then(|| (a + (b - a) * lo, a + (b - a) * hi))
}

/// `lines` as the paper scene group of the view `object`, drawn with `pens` ([`paper_lines`]).
pub fn paper_group(lines: &Lines, object: u64, pens: impl Into<Pens>) -> Group {
    paper_lines(lines, object, pens).0
}

/// `lines` as the paper scene group of the view `object`, drawn with `pens`, and the index in `lines`
/// of the line each stroke draws (none for a thread's): each piece one stroke, closed when it ends
/// where it starts. Painted from the bottom: hidden pieces, dashed hidden lines, then reference
/// parts' visible ones as thin lines, then the model's as visible lines (its tangent edges on their
/// own layer, but for those on the view's outline); each with its threads after it: root lines thin,
/// limit lines as the part's edges. Widths come from the pens' layers; dash lengths from the line group alone.
pub fn paper_lines(lines: &Lines, object: u64, pens: impl Into<Pens>) -> (Group, Vec<Option<usize>>) {
    let pens = pens.into();
    let group = pens.group;
    let drawn = |piece: &Piece, width_mm: f64| {
        let hidden = piece.visibility == Visibility::Hidden;
        stroke(piece, width_mm, hidden.then(|| LineKind::Hidden.dashes_mm(group)).flatten().map(|d| d.to_vec()))
    };
    let visible_mm = pens.width_mm(Pen::Visible);
    let tangent_mm = pens.width_mm(Pen::Tangent);
    let is_tangent = |line: &ViewLine| !line.outline && matches!(line.source, Source::Edge { tangent: true, .. });
    let strokes = |reference: bool, visibility: Visibility, width_mm: f64| {
        let pieces = lines.lines.iter().enumerate().filter(move |(_, line)| line.reference == reference);
        pieces.flat_map(move |(at, line)| {
            // A model's visible tangent edge is on its own layer, unless it draws the outline; every
            // other line keeps the width given.
            let width_mm = if !reference && visibility == Visibility::Visible && is_tangent(line) { tangent_mm } else { width_mm };
            let mut phase = cad_geom::path::DashPhase::default();
            line.pieces.iter().filter_map(move |piece| {
                if piece.visibility != visibility {
                    phase.reset();
                    return None;
                }
                let mut item = drawn(piece, width_mm)?;
                // A source can retain adjacent hidden pieces after tiny visibility islands are
                // absorbed. Keep their dashes continuous while retaining each stroke's owner.
                if let Item::Stroke { path, closed, pattern: Some(pattern), .. } = &mut item {
                    // The finest shared paper grid may give two HLR seam endpoints
                    // the same printed cell. Carry phase only; keep both points as made.
                    let ends = path.first().zip(path.last()).map(|(first, last)| [first.start(), last.end()]);
                    if let Some(ends) = ends {
                        let same_cell = phase.end().is_some_and(|previous| {
                            Grid::NANOMETRE.point(previous).ok().zip(Grid::NANOMETRE.point(ends[0]).ok()).is_some_and(|(a, b)| a == b)
                        });
                        // Invalid input keeps the original stroke for scene validation; it never
                        // disappears merely because a phase cannot be carried to the next piece.
                        pattern.phase_mm =
                            phase.advance(ends, *closed, path.iter().map(Seg2::length), &pattern.lengths_mm, EPS, same_cell).unwrap_or(0.0);
                    } else {
                        phase.reset();
                    }
                } else {
                    phase.reset();
                }
                Some((item, Some(at)))
            })
        })
    };
    // A thread's piece is one segment: a limit line at the width given, a root line thin.
    let thin_mm = LineKind::Thin.width_mm(group);
    let threads = |reference: bool, visibility: Visibility, width_mm: f64| {
        let pieces = lines.threads.iter().filter(move |t| t.reference == reference).flat_map(|t| &t.pieces);
        pieces.filter(move |p| p.visibility == visibility).filter_map(move |p| {
            let width_mm = if p.stroke == ThreadStroke::Limit { width_mm } else { thin_mm.min(width_mm) };
            Some((drawn(&Piece { visibility, path: vec![p.seg], accuracy: CurveAccuracy::Analytic }, width_mm)?, None))
        })
    };
    let painted = |reference: bool, visibility: Visibility, width_mm: f64| {
        strokes(reference, visibility, width_mm).chain(threads(reference, visibility, width_mm))
    };
    let hidden_mm = pens.width_mm(Pen::Hidden);
    let hidden = painted(true, Visibility::Hidden, hidden_mm).chain(painted(false, Visibility::Hidden, hidden_mm));
    let visible = painted(true, Visibility::Visible, thin_mm).chain(painted(false, Visibility::Visible, visible_mm));
    let (items, drew) = hidden.chain(visible).unzip();
    (Group { object, kind: ObjectKind::View, items }, drew)
}

/// ISO 128-20's narrow long-dashed dotted lines in line `group`, with its Table 3 lengths: a long dash
/// of 24 widths of the narrow line, then `dots` dots of half a width, each after a gap of 3, and a gap
/// of 3 to end. One dot is ISO 128 type 04; two, type 05.
pub(super) fn chain_dashes_mm(dots: usize, group: LineGroup) -> Vec<f64> {
    let d = LineKind::Thin.width_mm(group);
    let mut lengths = vec![24.0 * d, 3.0 * d];
    for _ in 0..dots {
        lengths.extend([0.5 * d, 3.0 * d]);
    }
    lengths
}

/// A chain line `length_mm` long with `dots` dots in line `group` ([`chain_dashes_mm`]), its pattern
/// started so the first long dash is centred on the line's middle.
pub(crate) fn chain_line(dots: usize, group: LineGroup, length_mm: f64) -> Dashes {
    centred(chain_dashes_mm(dots, group), length_mm)
}

/// Paper length below which a whole stroke is a crossing spur, not an edge. The spurs seen are
/// single lines of about 1e-6 mm; ISO 128's thinnest line is 0.13 mm wide.
const MIN_PAPER_STROKE_MM: f64 = 1e-4;

/// Whether a stroke is under [`MIN_PAPER_STROKE_MM`] long and so left out. Segments of a longer path
/// stay. An arc too short to sweep is still its chord, which the line tests keep.
fn omit_short_stroke(raw: &[Seg2], path: &[Seg2]) -> bool {
    let len: f64 = path.iter().map(Seg2::length).sum();
    if len.is_finite() && len >= MIN_PAPER_STROKE_MM {
        return false;
    }
    !matches!(
        raw,
        [Seg2::Arc { radius, sweep, .. }] if radius.is_finite() && sweep.is_finite() && (radius.abs() < EPS || sweep.abs() < EPS)
    )
}

/// `lengths_mm` started where a line `length_mm` long has its first, long dash at its middle. A
/// length that isn't a finite number of 0 or more is taken as a line with no length.
pub(crate) fn centred(lengths_mm: Vec<f64>, length_mm: f64) -> Dashes {
    let period: f64 = lengths_mm.iter().sum();
    let long = lengths_mm.first().copied().unwrap_or_default();
    let length = if length_mm.is_finite() { length_mm.max(0.0) } else { 0.0 };
    let phase = (long / 2.0 - length / 2.0).rem_euclid(period);
    // Rounding can land on the period itself, which a pattern's phase stays below.
    Dashes { lengths_mm, phase_mm: if phase < period { phase } else { 0.0 } }
}

/// `lines`' visible pieces as phantom lines in line `group` (#13048), as an overlay draws the parts its
/// position moves: each piece one narrow stroke of ISO 128-20's long dash and two dots
/// ([`chain_dashes_mm`]). No piece is hidden: an overlay draws none.
pub fn phantom_items(lines: &Lines, pens: impl Into<Pens>) -> Vec<Item> {
    let pens = pens.into();
    let pieces = lines.lines.iter().flat_map(|line| &line.pieces).filter(|piece| piece.visibility == Visibility::Visible);
    let width_mm = pens.width_mm(Pen::Centre);
    pieces.filter_map(|piece| stroke(piece, width_mm, Some(chain_dashes_mm(2, pens.group)))).collect()
}

/// `piece` as one stroke `width_mm` wide, dashed `dashes` from its start: closed when it ends where
/// it starts; nothing when it has no length to draw or is too short to show ([`omit_short_stroke`]).
fn stroke(piece: &Piece, width_mm: f64, dashes: Option<Vec<f64>>) -> Option<Item> {
    let path: Vec<Seg2> = piece.path.iter().copied().filter_map(drawable).collect();
    if omit_short_stroke(&piece.path, &path) {
        return None;
    }
    let ends_meet = path.first().zip(path.last()).is_some_and(|(first, last)| last.end().dist(first.start()) <= EPS);
    // One straight line never closes on itself, however short.
    let closed = ends_meet && !matches!(path.as_slice(), [Seg2::Line { .. }]);
    let pattern = dashes.map(|lengths_mm| Dashes { lengths_mm, phase_mm: 0.0 });
    (!path.is_empty()).then_some(Item::Stroke { path, closed, width_mm, pattern })
}

/// `seg`, or nothing where it has no length to draw: a line whose ends are one point. An arc too
/// short to sweep is drawn as its chord.
pub(super) fn drawable(seg: Seg2) -> Option<Seg2> {
    match seg {
        Seg2::Arc { sweep, .. } if sweep.abs() < 1e-9 => drawable(Seg2::Line { a: seg.start(), b: seg.end() }),
        Seg2::Line { a, b } if a == b => None,
        _ => Some(seg),
    }
}

/// The edges `runs` draw that are one circular arc (or a whole circle) in a plane parallel to the
/// view, as that arc in the view's plane coordinates, by owner. `planar_edges` is asked only for
/// curved edges, and once for the placements of one shared mesh turned the same way: a part placed
/// again that way only shifts on the view's plane.
fn exact_arcs(shown: &ShownSet, placed: &[Placed<'_>], basis: &Plane, runs: &[(Owner, Vec<(bool, Vec<Vec2>)>)]) -> HashMap<Owner, Seg2> {
    let mut curved: BTreeMap<u32, BTreeSet<usize>> = BTreeMap::new();
    for (owner, pieces) in runs {
        if let Origin::Edge(edge) = owner.origin
            && pieces.iter().any(|(_, points)| points.len() > 2)
        {
            curved.entry(owner.placement).or_default().insert(edge as usize);
        }
    }
    let class = |placement: u32| placed.get(placement as usize).map(|p| (p.group, turn(&p.transform)));
    let mut classes: BTreeMap<(usize, [u64; 9]), (u32, BTreeSet<usize>)> = BTreeMap::new();
    for (&placement, edges) in &curved {
        if let Some(key) = class(placement) {
            classes.entry(key).or_insert((placement, BTreeSet::new())).1.extend(edges);
        }
    }
    // Each class's arcs, read on its first placement's body in place.
    let mut found: BTreeMap<(usize, [u64; 9]), (u32, HashMap<usize, Seg2>)> = BTreeMap::new();
    for (key, (first, edges)) in classes {
        let Some(body) = shown.bodies.get(first as usize).and_then(|b| shown.body(b)) else { continue };
        let edges: Vec<usize> = edges.into_iter().collect();
        let exact = body.body.planar_edges(basis, &edges);
        let arcs = edges.iter().zip(exact).filter_map(|(edge, pieces)| one_arc(pieces.as_deref()?).map(|arc| (*edge, arc))).collect();
        found.insert(key, (first, arcs));
    }
    let mut out = HashMap::new();
    for (&placement, edges) in &curved {
        let Some((first, arcs)) = class(placement).and_then(|key| found.get(&key)) else { continue };
        let (Some(here), Some(there)) = (placed.get(placement as usize), placed.get(*first as usize)) else { continue };
        let shift = shift(&here.transform) - shift(&there.transform);
        let Some(by) = Similarity2::new(1.0, 0.0, Vec2::new(shift.dot(basis.x), shift.dot(basis.y))) else { continue };
        for edge in edges {
            if let Some(arc) = arcs.get(edge) {
                out.insert(Owner { placement, origin: Origin::Edge(*edge as u32) }, arc.similar(&by));
            }
        }
    }
    out
}

/// An edge's pieces as one arc: the kernel gives a whole circle as two half circles. `None` unless
/// every piece is an arc of one circle, each going on from where the last one ended.
fn one_arc(pieces: &[PlanarPiece]) -> Option<Seg2> {
    let arcs = |piece: &PlanarPiece| match *piece {
        PlanarPiece::Seg(Seg2::Arc { center, radius, start, sweep }) => Some((center, radius, start, sweep)),
        _ => None,
    };
    let (center, radius, start, mut sweep) = arcs(pieces.first()?)?;
    for piece in pieces.get(1..)? {
        let next = arcs(piece)?;
        if !continues((center, radius, start, sweep), next) {
            return None;
        }
        sweep = joined_sweep(sweep, next.3)?;
    }
    Some(Seg2::Arc { center, radius, start, sweep })
}

/// Whether the arc `next` goes on along the circle of the arc `last` from where it ends, in the same
/// sweep direction. Each is `(center, radius, start, sweep)`: centre and radius to 1e-9 of the
/// radius, the start to 1e-9. Both sweeps are finite and `sweep * turn > 0`; a product, not `signum`:
/// `0.0_f64.signum()` is `1.0`, so a zero sweep would look positive. Opposite signs, zero, NaN or
/// infinity do not continue.
pub(super) fn continues((center, radius, start, sweep): (Vec2, f64, f64, f64), (c, r, s, turn): (Vec2, f64, f64, f64)) -> bool {
    let on_from_last = (start + sweep - s).rem_euclid(std::f64::consts::TAU);
    let on_from_last = on_from_last.min(std::f64::consts::TAU - on_from_last);
    sweep.is_finite()
        && turn.is_finite()
        && sweep * turn > 0.0
        && c.dist(center) <= radius * 1e-9
        && (r - radius).abs() <= radius * 1e-9
        && on_from_last <= 1e-9
}

/// The sweep of an arc of `sweep` and the arc of `turn` that [`continues`] it, joined. `None` when
/// either sweep is not finite, they oppose or either is zero (`sweep * turn <= 0`), the sum is not
/// finite, or it is past a whole turn. Each joint is only within 1e-9 of the last arc's end, so the
/// rounded sum of the pieces' sweeps can fall either side of a whole turn when they close the circle;
/// a sum within 1e-9 of one is the whole turn, exactly ±2π, as a circle's own sweep is (#212).
/// `(2π ± 1e-9) - 2π` rounds just past 1e-9, so the window allows one ulp of 2π.
pub(super) fn joined_sweep(sweep: f64, turn: f64) -> Option<f64> {
    if !(sweep.is_finite() && turn.is_finite() && sweep * turn > 0.0) {
        return None;
    }
    let full = std::f64::consts::TAU;
    let sum = sweep + turn;
    if !sum.is_finite() {
        return None;
    }
    // `(full ± 1e-9) - full` is 1e-9 plus about 8e-17; one ulp of a full turn covers it, 1e-8 does not.
    let near_full = 1e-9 + (full.next_up() - full);
    if (sum.abs() - full).abs() <= near_full {
        return Some(full.copysign(sum));
    }
    (sum.abs() < full).then_some(sum)
}

/// A placement's turn: its matrix's rotation, bit for bit.
fn turn(m: &Mat) -> [u64; 9] {
    [m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2]].map(f64::to_bits)
}

/// A placement's shift.
fn shift(m: &Mat) -> Vec3 {
    Vec3::new(m[3][0], m[3][1], m[3][2])
}

/// The part of `arc` (an edge's exact curve on the view's plane) that a piece's `points` run
/// along, and whether it is all of the edge (`only`: the piece is the edge's one run). None when a
/// point lies further than `near(radius)` from the circle. The ends are the points' own, so a piece
/// cut where the visibility changes ends where the mesh cut it; ends within `join` of the edge's own
/// are its ends (the merge stops up to that short of them).
pub(super) fn on_arc(arc: &Seg2, points: &[Vec2], only: bool, near: impl Fn(f64) -> f64, join: f64) -> Option<(Seg2, bool)> {
    let Seg2::Arc { center, radius, start, sweep } = *arc else { return None };
    let (first, last) = (*points.first()?, *points.last()?);
    if !(radius > 0.0 && sweep != 0.0) || points.iter().any(|p| (p.dist(center) - radius).abs() > near(radius)) {
        return None;
    }
    let full = std::f64::consts::TAU;
    let sense = sweep.signum();
    // How far round from the arc's start, in its own sense: 0 up to a full turn.
    let along = |p: Vec2| (((p.y - center.y).det_atan2(p.x - center.x) - start) * sense).rem_euclid(full);
    if only && points.len() > 2 && first.dist(last) <= near(radius) {
        // One closed run: the whole circle.
        return ((sweep.abs() - full).abs() <= 1e-9).then_some((*arc, true));
    }
    let (a, b) = (along(first), along(last));
    let forward = (b - a).rem_euclid(full);
    // The run's middle point says which way round it goes; two points take the shorter way.
    let ahead = match points.get(points.len() / 2).filter(|_| points.len() > 2) {
        Some(mid) => (along(*mid) - a).rem_euclid(full) <= forward,
        None => forward <= full - forward,
    };
    let (from, span) = if ahead { (a, forward) } else { (b, full - forward) };
    let whole = only && from.min(full - from) * radius <= join && (span - sweep.abs()).abs() * radius <= 2.0 * join;
    // A run along all of the edge is the edge itself, to the last bit. A part starts within half a
    // turn of 0, wherever round the edge it begins.
    let begins = (start + sense * from + std::f64::consts::PI).rem_euclid(full) - std::f64::consts::PI;
    Some(if whole { (*arc, true) } else { (Seg2::Arc { center, radius, start: begins, sweep: sense * span }, false) })
}

/// One source's stretches joined end to end where they meet, within `join`, at one visibility:
/// each run's visibility (hidden or not) and points. Stretches come in any order and either way round.
fn chain(stretches: &[(Vec2, Vec2, bool)], join: f64) -> Vec<(bool, Vec<Vec2>)> {
    let cell = |p: Vec2| [(p.x / (join * 4.0)).floor() as i64, (p.y / (join * 4.0)).floor() as i64];
    let mut ends: HashMap<[i64; 2], Vec<(usize, bool)>> = HashMap::new();
    for (i, (a, b, _)) in stretches.iter().enumerate() {
        ends.entry(cell(*a)).or_default().push((i, false));
        ends.entry(cell(*b)).or_default().push((i, true));
    }
    let mut used = vec![false; stretches.len()];
    // An unused stretch of visibility `hidden` with an end at `p`, and its other end.
    let next = |p: Vec2, hidden: bool, used: &mut Vec<bool>| -> Option<Vec2> {
        let [cx, cy] = cell(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &(i, at_b) in ends.get(&[cx + dx, cy + dy]).into_iter().flatten() {
                    let Some((a, b, h)) = stretches.get(i) else { continue };
                    let (here, there) = if at_b { (*b, *a) } else { (*a, *b) };
                    if *h == hidden && used.get(i) == Some(&false) && here.dist(p) <= join {
                        if let Some(u) = used.get_mut(i) {
                            *u = true;
                        }
                        return Some(there);
                    }
                }
            }
        }
        None
    };
    let mut runs = Vec::new();
    for (i, (a, b, hidden)) in stretches.iter().enumerate() {
        if used.get(i) != Some(&false) {
            continue;
        }
        if let Some(u) = used.get_mut(i) {
            *u = true;
        }
        let mut forward = vec![*a, *b];
        while let Some(p) = forward.last().copied().and_then(|end| next(end, *hidden, &mut used)) {
            forward.push(p);
        }
        let mut backward = Vec::new();
        while let Some(p) = backward.last().or(forward.first()).copied().and_then(|start| next(start, *hidden, &mut used)) {
            backward.push(p);
        }
        backward.reverse();
        backward.extend(forward);
        runs.push((*hidden, backward));
    }
    runs
}

const SIMPLIFY_VIEW: &str = "show fewer parts in the view or use a simpler model";
/// What to do when a view's hidden lines are most of its pieces.
const WITHOUT_HIDDEN: &str = "set the view's visual style to visible edges only, or show fewer parts in the view";

/// What a refusal of a view's lines says on a drawing, with what to do about it there.
fn refused(e: Refused) -> String {
    match e {
        Refused::Cancelled => "drawing the view was cancelled".into(),
        Refused::Pieces { most, hidden } if hidden > most / 2 => format!("{e}: {WITHOUT_HIDDEN}"),
        Refused::Work
        | Refused::Pieces { .. }
        | Refused::MeshBuffers(_)
        | Refused::IndexMemory(_)
        | Refused::ViewNodes(_)
        | Refused::SketchPoints(_) => {
            format!("{e}: {SIMPLIFY_VIEW}")
        }
        Refused::EyePlane | Refused::Invalid(_) => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    /// A view's lines refused say what happened and what to do on a drawing, never in a DXF's terms.
    #[test]
    fn a_views_refused_lines_say_what_to_do_on_a_drawing() {
        for (error, reason) in [
            (Refused::Work, "the lines take more work than the limit allows"),
            (Refused::MeshBuffers(512), "the mesh buffers exceed the 512 MiB limit"),
            (Refused::IndexMemory(700), "finding the view's lines needs at least 700 MiB of memory, more than this computer has free for it"),
            (Refused::ViewNodes(256), "the projected mesh index exceeds the 256 MiB limit"),
        ] {
            assert_eq!(refused(error), format!("{reason}: show fewer parts in the view or use a simpler model"));
        }
        assert_eq!(refused(Refused::Cancelled), "drawing the view was cancelled");
        // Too many pieces, most of them hidden: drawing the view without them is what helps.
        assert_eq!(
            refused(Refused::Pieces { most: 1_000_000, hidden: 997_301 }),
            "the lines are cut into more than 1000000 pieces, 997301 of them hidden: set the view's visual style to visible edges only, or show fewer parts in the view"
        );
        assert_eq!(
            refused(Refused::Pieces { most: 1_000_000, hidden: 2_700 }),
            "the lines are cut into more than 1000000 pieces, 2700 of them hidden: show fewer parts in the view or use a simpler model"
        );
        assert_eq!(refused(Refused::EyePlane), Refused::EyePlane.to_string());
        let invalid = Refused::Invalid("the model contains invalid coordinates");
        assert_eq!(refused(invalid), invalid.to_string());
    }

    fn lines_of(pieces: Vec<Piece>) -> Lines {
        let line = ViewLine { shown: 0, reference: false, source: Source::Edge { edge: 0, tangent: false }, outline: false, pieces };
        Lines { lines: vec![line], threads: Vec::new(), covered: 0, model_chord_mm: 0.01, stats: Stats::default(), made: Made::default() }
    }

    fn piece(visibility: Visibility, path: Vec<Seg2>) -> Piece {
        Piece { visibility, path, accuracy: CurveAccuracy::Sampled { max_sample_deviation_mm: 0.0 } }
    }

    /// Each visible piece is one stroke of the view's kind, 0.5 mm wide; a whole circle and a run
    /// that comes back to its start are closed; a line with no length is left out of its stroke,
    /// and a piece with nothing left is no stroke; an arc too short to sweep is its chord.
    #[test]
    fn visible_pieces_are_strokes_and_closed_ones_join() {
        let (a, b, c) = (Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 5.0));
        let circle = Seg2::Arc { center: a, radius: 5.0, start: 0.0, sweep: std::f64::consts::TAU };
        let lines = lines_of(vec![
            piece(Visibility::Visible, vec![Seg2::Line { a, b }, Seg2::Line { a: b, b }, Seg2::Line { a: b, b: c }]),
            piece(Visibility::Visible, vec![circle]),
            piece(Visibility::Visible, vec![Seg2::Line { a, b }, Seg2::Line { a: b, b: c }, Seg2::Line { a: c, b: a }]),
            piece(Visibility::Visible, vec![Seg2::Line { a: c, b: c }]),
            piece(Visibility::Visible, vec![Seg2::Arc { center: a, radius: 5.0, start: 0.0, sweep: 1e-13 }]),
        ]);
        let group = paper_group(&lines, 7, LineGroup::DEFAULT);
        assert_eq!((group.object, group.kind), (7, ObjectKind::View));
        let strokes: Vec<(usize, bool, f64)> = group
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Stroke { path, closed, width_mm, .. } => Some((path.len(), *closed, *width_mm)),
                Item::Fill { .. } | Item::Text(_) | Item::Picture(_) => None,
            })
            .collect();
        assert_eq!(strokes, [(2, false, 0.5), (1, true, 0.5), (3, true, 0.5), (1, false, 0.5)]);
        let chord = group.items.last().and_then(|i| match i {
            Item::Stroke { path, .. } => path.first().copied(),
            Item::Fill { .. } | Item::Text(_) | Item::Picture(_) => None,
        });
        assert!(matches!(chord, Some(Seg2::Line { .. })), "{chord:?}");
        let scene = solidcraft_geom::paper::Scene::new(Vec2::new(420.0, 297.0), vec![group]);
        assert!(scene.validate().is_ok());
    }

    #[test]
    fn paper_arc_fits_rejects_arcs_past_sheet_coordinate_limit() {
        let ok = Seg2::Arc { center: Vec2::new(-MAX_VIEW_ARC_MM, 0.0), radius: MAX_VIEW_ARC_MM, start: 0.0, sweep: 1e-4 };
        assert!(paper_arc_fits(&ok));
        // Still valid after moving to the farthest allowed sheet placement.
        let placed = ok.mapped(|p| p + Vec2::new(-MAX_SIDE_MM, MAX_SIDE_MM), solidcraft_geom::ArcMap::turn(0.0, false));
        assert!(solidcraft_geom::paper::check_path(&[placed], false).is_ok());

        let too_big = Seg2::Arc { center: Vec2::new(-200_000.0, 0.0), radius: 200_000.0, start: 0.0, sweep: 1e-4 };
        assert!(!paper_arc_fits(&too_big));
        let off_edge = Seg2::Arc { center: Vec2::new(-(MAX_VIEW_ARC_MM + 1.0), 0.0), radius: 100.0, start: 0.0, sweep: 0.5 };
        assert!(!paper_arc_fits(&off_edge));
        assert!(paper_arc_fits(&Seg2::Line { a: Vec2::ZERO, b: Vec2::new(10.0, 0.0) }));

        // Flattening a rejected 98,000 mm arc preserves the requested 0.01 mm chord tolerance.
        let near_limit = Seg2::Arc { center: Vec2::new(-98_000.0, 0.0), radius: 98_000.0, start: -0.01, sweep: 0.02 };
        assert!(!paper_arc_fits(&near_limit));
        let mut chords = Vec::new();
        assert!(flatten_paper_arc(near_limit, 0.01, &mut chords));
        assert!(chords.len() >= 16, "expected fine chords, got {}", chords.len());
        for seg in &chords {
            let Seg2::Line { a, b } = *seg else { panic!("{seg:?}") };
            let mid = a.lerp(b, 0.5);
            let radial_err = (mid.dist(Vec2::new(-98_000.0, 0.0)) - 98_000.0).abs();
            assert!(radial_err <= 0.01, "chord sag {radial_err} > 0.01");
        }
    }

    /// Reference lines come first, whatever order the lines are in, so the model's paint over them,
    /// and each role has its width.
    #[test]
    fn reference_strokes_are_thin_and_under_the_models() {
        let (a, b) = (Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0));
        let line = |reference: bool| ViewLine {
            shown: 0,
            reference,
            source: Source::Edge { edge: 0, tangent: false },
            outline: false,
            pieces: vec![piece(Visibility::Visible, vec![Seg2::Line { a, b }])],
        };
        let lines = Lines {
            lines: vec![line(false), line(true), line(false)],
            threads: Vec::new(),
            covered: 0,
            model_chord_mm: 0.01,
            stats: Stats::default(),
            made: Made::default(),
        };
        let widths: Vec<f64> = paper_group(&lines, 7, LineGroup::DEFAULT)
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Stroke { width_mm, .. } => Some(*width_mm),
                _ => None,
            })
            .collect();
        assert_eq!(
            widths,
            [
                LineKind::Thin.width_mm(LineGroup::DEFAULT),
                LineKind::Visible.width_mm(LineGroup::DEFAULT),
                LineKind::Visible.width_mm(LineGroup::DEFAULT)
            ]
        );
        assert_eq!(paper_lines(&lines, 7, LineGroup::DEFAULT).1, [Some(1), Some(0), Some(2)], "each stroke says which line it draws");
    }

    /// Hidden pieces come first, the reference parts' and then the model's, whatever order they were
    /// found in, so every visible line paints over them: each dashed, 0.25 mm wide, and closed by the
    /// same rule; a visible piece stays solid, and a hidden piece with nothing left is no stroke.
    #[test]
    fn hidden_pieces_are_dashed_strokes_under_the_visible_ones() {
        let (a, b, c) = (Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 5.0));
        let line = |reference: bool, pieces: Vec<Piece>| ViewLine {
            shown: 0,
            reference,
            source: Source::Edge { edge: 0, tangent: false },
            outline: false,
            pieces,
        };
        let model = line(
            false,
            vec![
                piece(Visibility::Visible, vec![Seg2::Line { a, b }]),
                piece(Visibility::Hidden, vec![Seg2::Line { a: b, b: c }]),
                piece(Visibility::Hidden, vec![Seg2::Line { a, b }, Seg2::Line { a: b, b: c }, Seg2::Line { a: c, b: a }]),
                piece(Visibility::Hidden, vec![Seg2::Line { a: c, b: c }]),
            ],
        );
        let reference =
            line(true, vec![piece(Visibility::Visible, vec![Seg2::Line { a: b, b: c }]), piece(Visibility::Hidden, vec![Seg2::Line { a, b: c }])]);
        let lines = Lines {
            lines: vec![model, reference],
            threads: Vec::new(),
            covered: 0,
            model_chord_mm: 0.01,
            stats: Stats::default(),
            made: Made::default(),
        };
        let group = paper_group(&lines, 7, LineGroup::DEFAULT);
        let dashes = Dashes { lengths_mm: vec![3.0, 0.75], phase_mm: 0.0 };
        let strokes: Vec<(usize, bool, f64, Option<&Dashes>)> = group
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Stroke { path, closed, width_mm, pattern } => Some((path.len(), *closed, *width_mm, pattern.as_ref())),
                Item::Fill { .. } | Item::Text(_) | Item::Picture(_) => None,
            })
            .collect();
        let hidden = (0.25, Some(&dashes));
        let want = [
            (1, false, hidden.0, hidden.1),
            (1, false, hidden.0, hidden.1),
            (3, true, hidden.0, hidden.1),
            (1, false, LineKind::Thin.width_mm(LineGroup::DEFAULT), None),
            (1, false, LineKind::Visible.width_mm(LineGroup::DEFAULT), None),
        ];
        assert_eq!(strokes, want);
        assert_eq!(paper_lines(&lines, 7, LineGroup::DEFAULT).1, [Some(1), Some(0), Some(0), Some(1), Some(0)], "each stroke's line, in paint order");
        // What the page and the files colour each stroke as (#18989): the hidden pieces as hidden lines.
        use solidcraft_io::paper::{LineRole, line_role};
        let roles: Vec<LineRole> = group.items.iter().map(|item| line_role(group.kind, item.into())).collect();
        assert_eq!(roles, [LineRole::Hidden, LineRole::Hidden, LineRole::Hidden, LineRole::Ink, LineRole::Ink]);
        let scene = solidcraft_geom::paper::Scene::new(Vec2::new(420.0, 297.0), vec![group]);
        assert!(scene.validate().is_ok());
    }

    /// A view draws in its line group: in the 0.7 mm group its visible lines are 0.7 mm, a reference
    /// part's and the hidden ones 0.35 mm, and a hidden line's dashes 4.2 and 1.05 mm.
    #[test]
    fn a_views_lines_take_their_widths_from_its_line_group() {
        let (a, b) = (Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0));
        let line = |reference: bool, visibility: Visibility| ViewLine {
            shown: 0,
            reference,
            source: Source::Edge { edge: 0, tangent: false },
            outline: false,
            pieces: vec![piece(visibility, vec![Seg2::Line { a, b }])],
        };
        let lines = Lines {
            lines: vec![line(false, Visibility::Visible), line(false, Visibility::Hidden), line(true, Visibility::Visible)],
            threads: Vec::new(),
            covered: 0,
            model_chord_mm: 0.01,
            stats: Stats::default(),
            made: Made::default(),
        };
        let drawn: Vec<(f64, Option<Vec<f64>>)> = paper_group(&lines, 7, LineGroup::Mm0_7)
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Stroke { width_mm, pattern, .. } => Some((*width_mm, pattern.as_ref().map(|p| p.lengths_mm.clone()))),
                _ => None,
            })
            .collect();
        let narrow = LineKind::Hidden.width_mm(LineGroup::Mm0_7);
        assert_eq!(narrow, 0.35);
        assert_eq!(drawn, [(0.35, Some(vec![12.0 * narrow, 3.0 * narrow])), (0.35, None), (0.7, None)]);
    }

    /// A thread's root lines are thin and its limit lines drawn as the part's edges, a reference
    /// part's all thin; hidden ones dashed. Each is painted after the lines of its kind, and no stroke
    /// of a thread names a line, so a thread can't be picked.
    #[test]
    fn a_threads_lines_are_painted_thin_with_limit_lines_as_edges() {
        use solidcraft_doc::drawing::thread_lines::ThreadPiece;
        let seg = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 12.0) };
        let one = |stroke, visibility| ThreadPiece { stroke, visibility, seg };
        let thread = |reference| ThreadLine {
            shown: 0,
            reference,
            pieces: vec![
                one(ThreadStroke::Root, Visibility::Visible),
                one(ThreadStroke::Limit, Visibility::Visible),
                one(ThreadStroke::Root, Visibility::Hidden),
            ],
        };
        let mut lines = lines_of(vec![piece(Visibility::Visible, vec![seg])]);
        lines.threads = vec![thread(false), thread(true)];
        let (group, drew) = paper_lines(&lines, 7, LineGroup::Mm0_7);
        let drawn: Vec<(f64, bool)> = group
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Stroke { width_mm, pattern, .. } => Some((*width_mm, pattern.is_some())),
                _ => None,
            })
            .collect();
        // Hidden: the reference's thread, the model's thread; visible: the reference's thread (all
        // thin), the model's line, the model's thread (root thin, limit as edges).
        assert_eq!(drawn, [(0.35, true), (0.35, true), (0.35, false), (0.35, false), (0.7, false), (0.35, false), (0.7, false)]);
        assert_eq!(drew, [None, None, None, None, Some(0), None, None]);
    }

    /// A view's group past the paper scene's 100,000 records is caught by the scene's own check.
    #[test]
    fn a_group_past_the_scenes_records_is_refused_by_its_check() {
        let one = |i: usize| piece(Visibility::Visible, vec![Seg2::Line { a: Vec2::new(i as f64 * 1e-3, 0.0), b: Vec2::new(i as f64 * 1e-3, 1.0) }]);
        let lines = lines_of((0..MAX_RECORDS).map(one).collect());
        let scene = solidcraft_geom::paper::Scene::new(Vec2::new(420.0, 297.0), vec![paper_group(&lines, 0, LineGroup::DEFAULT)]);
        assert!(scene.validate().is_err());
    }

    /// A quarter of a 5 mm circle round the origin, from 0 to 90 degrees.
    const QUARTER: Seg2 = Seg2::Arc { center: Vec2 { x: 0.0, y: 0.0 }, radius: 5.0, start: 0.0, sweep: std::f64::consts::FRAC_PI_2 };

    fn at(degrees: f64) -> Vec2 {
        let a = degrees.to_radians();
        Vec2::new(5.0 * a.det_cos(), 5.0 * a.det_sin())
    }

    fn near(_: f64) -> f64 {
        1e-6
    }

    /// A run along all of an arc is the arc itself, exact, also when its ends stop within the join of
    /// the arc's; a run cut short ends where its points do and isn't all of the edge, whichever way
    /// round its points come; a run off the circle has no arc.
    #[test]
    fn a_run_on_an_arc_is_drawn_as_its_part_of_the_arc() {
        let (part, whole) = on_arc(&QUARTER, &[at(0.0), at(45.0), at(90.0)], true, near, 1e-9).unwrap();
        assert!(whole && part == QUARTER, "{part:?}");
        for points in [[at(10.0), at(30.0), at(60.0)], [at(60.0), at(30.0), at(10.0)]] {
            let (part, whole) = on_arc(&QUARTER, &points, false, near, 1e-9).unwrap();
            let Seg2::Arc { start, sweep, .. } = part else { panic!("{part:?}") };
            assert!(!whole && (start - 10f64.to_radians()).abs() < 1e-12 && (sweep - 50f64.to_radians()).abs() < 1e-12, "{part:?}");
        }
        let (part, _) = on_arc(&QUARTER, &[at(80.0), at(70.0)], false, near, 1e-9).unwrap();
        let Seg2::Arc { start, sweep, .. } = part else { panic!("{part:?}") };
        assert!((start - 70f64.to_radians()).abs() < 1e-12 && (sweep - 10f64.to_radians()).abs() < 1e-12, "{part:?}");
        assert!(on_arc(&QUARTER, &[at(0.0), Vec2::new(4.0, 4.0), at(90.0)], true, near, 1e-9).is_none());
        // Ends that stop within the join of the arc's own, as the merge leaves them, are its ends.
        let short = |mm: f64| [at((mm / 5.0).to_degrees()), at(45.0), at(90.0 - (mm / 5.0).to_degrees())];
        assert_eq!(on_arc(&QUARTER, &short(1e-7), true, near, 1e-6), Some((QUARTER, true)));
        assert!(on_arc(&QUARTER, &short(1e-5), true, near, 1e-6).is_some_and(|(_, whole)| !whole));
    }

    /// A whole circle drawn as one closed run is the circle; a clockwise circle cut into a run that
    /// crosses its start comes out clockwise across the start.
    #[test]
    fn a_closed_run_is_the_whole_circle_and_cuts_cross_the_start() {
        let circle = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: -std::f64::consts::TAU };
        let ring: Vec<Vec2> = (0..=8).map(|i| at(-45.0 * i as f64)).collect();
        assert_eq!(on_arc(&circle, &ring, true, near, 1e-9), Some((circle, true)));
        // Closed, but beside the edge's other runs, or on a circle that is only part of its edge:
        // not the whole edge.
        assert!(on_arc(&circle, &ring, false, near, 1e-9).is_some_and(|(_, whole)| !whole));
        assert!(on_arc(&QUARTER, &ring, true, near, 1e-9).is_none());
        let (part, whole) = on_arc(&circle, &[at(20.0), at(0.0), at(-20.0)], false, near, 1e-9).unwrap();
        let Seg2::Arc { start, sweep, .. } = part else { panic!("{part:?}") };
        assert!(!whole && (start - 20f64.to_radians()).abs() < 1e-12 && (sweep + 40f64.to_radians()).abs() < 1e-12, "{part:?}");
    }

    /// A line keeps what lies in the box: all of it, its middle, one end, or nothing; one along an
    /// edge of the box is inside.
    #[test]
    fn a_line_is_cut_at_a_box() {
        let area = Aabb2 { min: Vec2::new(0.0, 0.0), max: Vec2::new(10.0, 10.0) };
        let p = Vec2::new;
        assert_eq!(within(p(1.0, 1.0), p(9.0, 9.0), &area), Some((p(1.0, 1.0), p(9.0, 9.0))));
        assert_eq!(within(p(-5.0, 5.0), p(15.0, 5.0), &area), Some((p(0.0, 5.0), p(10.0, 5.0))));
        assert_eq!(within(p(5.0, 5.0), p(5.0, 20.0), &area), Some((p(5.0, 5.0), p(5.0, 10.0))));
        assert_eq!(within(p(11.0, 0.0), p(20.0, 5.0), &area), None);
        assert_eq!(within(p(-1.0, 12.0), p(12.0, 12.0), &area), None);
        // Past a corner, though each end is inside the box along one axis.
        assert_eq!(within(p(8.0, 13.0), p(13.0, 8.0), &area), None);
        assert_eq!(within(p(10.0, 2.0), p(10.0, 8.0), &area), Some((p(10.0, 2.0), p(10.0, 8.0))));
    }

    /// `s`'s shown bodies drawn in the named `view` at 1:1, hidden lines too: from their exact curves
    /// as a view draws them, and every one from the mesh.
    fn both_ways(s: &Session, view: solidcraft_geom::drawing_view::NamedView, tangent_edges: bool) -> (Lines, Lines) {
        let (set, frame, request) = asked(s, view, tangent_edges);
        let exact = lines(s, &set, &frame, &request, &PreparedBodies::default(), "test").unwrap();
        let placed = mesh_lines::placed(s, &set.state, |_| true, "test").unwrap();
        let mesh = meshed(&placed, &set, &frame, &request, CHORD_MM, &|_| true, &PreparedBodies::default(), "test").unwrap();
        (exact, mesh)
    }

    /// `s`'s shown bodies, the named `view`'s frame at 1:1 and its request, hidden lines too.
    fn asked(s: &Session, view: solidcraft_geom::drawing_view::NamedView, tangent_edges: bool) -> (ShownSet, ViewFrame, LineRequest) {
        let basis = view.basis();
        let set = crate::drawing_view::shown(s).unwrap();
        let extents = crate::drawing_view::measure(&set, &basis).unwrap();
        let shows = crate::drawing_view::shows(&set, &basis, &extents, 0.0);
        let scale: solidcraft_geom::drawing_view::Scale = "1:1".parse().unwrap();
        let frame = crate::drawing_view::frame(basis, scale, &extents.model, Vec2::new(210.0, 148.5), "test").unwrap();
        let request = LineRequest { shows, hidden: true, reference_hidden: false, reference_hides_model: false, tangent_edges, chord_mm: CHORD_MM };
        (set, frame, request)
    }

    /// A view past `hlr`'s budget (here a budget of one curve, for a block's twelve edges) draws
    /// every body from the mesh, as before the exact lines, and says why: never a refusal the mesh
    /// path wouldn't give.
    #[test]
    fn a_view_past_the_exact_lines_budget_is_drawn_from_the_mesh() {
        let mut s = Session::default();
        run(&mut s, "solid.box", serde_json::json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
        let (set, frame, request) = asked(&s, solidcraft_geom::drawing_view::NamedView::IsoFrontRight, false);
        let budget = hlr::Options { max_tracks: 1, ..exact::options() };
        let refused = lines_with(&s, &set, &frame, &request, &budget, &PreparedBodies::default(), "test").unwrap();
        assert_eq!((refused.made.exact, refused.made.provenance()), (0, "mesh_projection"), "{:?}", refused.made);
        assert_eq!(refused.made.from_mesh, BTreeMap::from([(Fallback::Refused, 1)]));
        let placed = mesh_lines::placed(&s, &set.state, |_| true, "test").unwrap();
        let mesh = meshed(&placed, &set, &frame, &request, CHORD_MM, &|_| true, &PreparedBodies::default(), "test").unwrap();
        assert_eq!((refused.lines.len(), edges(&refused, None)), (mesh.lines.len(), edges(&mesh, None)));
    }

    /// Force the mesh path with a one-curve exact budget. After rest the sheet releases
    /// the scene, so a successful redraw without a new scene proves reuse without a clock.
    #[test]
    fn mesh_intervals_survive_hidden_line_switches_and_follow_the_sheet_budget() {
        use solidcraft_geom::drawing_view::NamedView::IsoFrontRight;
        let mut s = Session::default();
        run(&mut s, "solid.box", serde_json::json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
        let (set, frame, request) = asked(&s, IsoFrontRight, false);
        let budget = hlr::Options { max_tracks: 1, ..exact::options() };
        let draw = |hidden, prepared: &mut PreparedBodies| {
            lines_with(&s, &set, &frame, &LineRequest { hidden, ..request }, &budget, prepared, "test").unwrap()
        };
        let mut prepared = PreparedBodies::default();
        // A reference-only style on a model-only view must not precompute hidden intervals.
        let reference_only = LineRequest { hidden: false, reference_hidden: true, ..request };
        let visible = lines_with(&s, &set, &frame, &reference_only, &budget, &prepared, "test").unwrap();
        assert_eq!(visible.lines, draw(false, &mut PreparedBodies::default()).lines);
        prepared.rest();
        let first = draw(true, &mut prepared);
        assert_eq!(first.made.provenance(), "mesh_projection");
        assert!(!edges(&first, Some(Visibility::Hidden)).is_empty());
        assert!(prepared.holds_meshes());
        for hidden in [false, true] {
            prepared.rest();
            let cached = draw(hidden, &mut prepared);
            assert!(!prepared.holds_meshes());
            let cold = draw(hidden, &mut PreparedBodies::default());
            assert_eq!(cached.lines, cold.lines);
            assert_eq!(cached.covered, cold.covered);
            assert_eq!(cached.stats.segments, cold.stats.segments);
            assert_eq!(cached.stats.triangles, cold.stats.triangles);
            assert_eq!(cached.stats.shared_meshes, cold.stats.shared_meshes);
            assert_eq!(!edges(&cached, Some(Visibility::Hidden)).is_empty(), hidden);
        }
        prepared.shrink(exact::KeptKind::Index, 0);
        assert_eq!(prepared.kept_bytes(exact::KeptKind::Index), 0);
        assert_eq!(draw(true, &mut prepared).lines, first.lines);
        assert!(prepared.holds_meshes());
    }

    #[test]
    fn mesh_intervals_require_the_same_model_view_and_sampling() {
        use solidcraft_geom::drawing_view::NamedView::{Front, IsoFrontRight};
        let mut s = Session::default();
        run(&mut s, "solid.box", serde_json::json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
        let (set, frame, request) = asked(&s, IsoFrontRight, false);
        let (_, front, _) = asked(&s, Front, false);
        let placed = mesh_lines::placed(&s, &set.state, |_| true, "test").unwrap();
        let draw = |shown: &ShownSet, frame: &ViewFrame, ask: LineRequest, prepared: &mut PreparedBodies| {
            meshed(&placed, shown, frame, &ask, ask.chord_mm, &|_| true, prepared, "test").unwrap()
        };
        let mut prepared = PreparedBodies::default();
        draw(&set, &frame, request, &mut prepared);
        let mut moved = mesh_lines::placed(&s, &set.state, |_| true, "test").unwrap();
        moved[0].transform = solidcraft_doc::rigid(Vec3::new(10., 0., 0.), Vec3::ZERO, Vec3::Z, 0.);
        let shifted = |cache: &mut PreparedBodies| meshed(&moved, &set, &frame, &request, CHORD_MM, &|_| true, cache, "test").unwrap();
        let shifted_lines = shifted(&mut prepared);
        assert_eq!(shifted_lines.lines, shifted(&mut PreparedBodies::default()).lines);
        assert_ne!(shifted_lines.lines, draw(&set, &frame, request, &mut prepared).lines);
        let mut section = set.clone();
        section.section_edges.entry(set.bodies[0].index).or_default().omitted.insert(0);
        let mut reference = set.clone();
        reference.bodies[0].reference = true;
        let visible = LineRequest { hidden: false, ..request };
        for (shown, basis, ask) in [
            (&set, &front, visible),
            (&set, &frame, LineRequest { chord_mm: CHORD_MM * 2., ..visible }),
            (&set, &frame, LineRequest { tangent_edges: true, ..visible }),
            (&section, &frame, visible),
            (&reference, &frame, visible),
        ] {
            prepared.rest();
            let changed = draw(shown, basis, ask, &mut prepared);
            assert!(prepared.holds_meshes());
            assert_eq!(changed.lines, draw(shown, basis, ask, &mut PreparedBodies::default()).lines);
        }
        prepared.rest();
        draw(&set, &frame, visible, &mut prepared);
        assert!(!prepared.holds_meshes());
        let mut next = set.clone();
        next.state = Arc::new((*set.state).clone());
        prepared.carry(&next.state);
        draw(&next, &frame, visible, &mut prepared);
        assert!(prepared.holds_meshes());
    }

    /// Views of one shown set share the bodies they prepare (#13218): the block's iso view, after its
    /// front view, prepares nothing and draws the lines it draws alone. A view of another model
    /// state prepares its own and lends nothing, so the first state's views still share.
    #[test]
    fn views_of_one_shown_set_share_their_prepared_bodies() {
        use solidcraft_geom::drawing_view::NamedView::{Front, IsoFrontRight};
        let block = || {
            let mut s = Session::default();
            run(&mut s, "solid.box", serde_json::json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
            s
        };
        let (s, other) = (block(), block());
        let drawn = |s: &Session, view, prepared: &mut PreparedBodies| {
            let (set, frame, request) = asked(s, view, false);
            lines(s, &set, &frame, &request, prepared, "test").unwrap()
        };
        let mut prepared = PreparedBodies::default();
        let front = drawn(&s, Front, &mut prepared);
        let iso = drawn(&s, IsoFrontRight, &mut prepared);
        let alone = drawn(&s, IsoFrontRight, &mut PreparedBodies::default());
        assert_eq!((front.stats.prepared, iso.stats.prepared, alone.stats.prepared), (1, 0, 1));
        assert_eq!((iso.made.exact, &iso.lines), (1, &alone.lines));
        assert_eq!(drawn(&other, Front, &mut prepared).stats.prepared, 1);
        assert_eq!(drawn(&s, Front, &mut prepared).lines, front.lines);
        assert_eq!(drawn(&s, IsoFrontRight, &mut prepared).stats.prepared, 0);
    }

    /// Two copies of a part share one prepared body in a view of both. A view that leaves the first
    /// copy out places the second at the head of its group: that copy is prepared once, for it and
    /// the views after it, and drawn exact.
    #[test]
    fn a_view_without_a_parts_first_copy_prepares_the_next() {
        let (s, _) = crate::drawing_scene::tests::two_cubes();
        let (both, frame, request) = asked(&s, solidcraft_geom::drawing_view::NamedView::Front, false);
        let second = ShownSet {
            state: both.state.clone(),
            bodies: both.bodies[1..].to_vec(),
            uncut: None,
            uncut_placements: Vec::new(),
            closed: None,
            cut: Default::default(),
            section_edges: Default::default(),
            part_names: Default::default(),
        };
        let mut prepared = PreparedBodies::default();
        let drawn = |set: &ShownSet, prepared: &mut PreparedBodies| lines(&s, set, &frame, &request, prepared, "test").unwrap();
        let all = drawn(&both, &mut prepared);
        assert_eq!((both.bodies.len(), all.stats.prepared, all.made.exact), (2, 1, 2));
        let one = drawn(&second, &mut prepared);
        assert_eq!((one.stats.prepared, one.made.exact), (1, 1));
        assert_eq!(one.lines, drawn(&second, &mut PreparedBodies::default()).lines);
        assert_eq!(drawn(&second, &mut prepared).stats.prepared, 0);
    }

    /// Each shown body's edges a view draws with a piece at `visibility` or any (`None`), with their
    /// tangent flags.
    fn edges(lines: &Lines, visibility: Option<Visibility>) -> BTreeSet<(usize, usize, bool)> {
        let at = |l: &&ViewLine| visibility.is_none_or(|v| l.pieces.iter().any(|p| p.visibility == v));
        lines
            .lines
            .iter()
            .filter(at)
            .filter_map(|l| match l.source {
                Source::Edge { edge, tangent } => Some((l.shown, edge, tangent)),
                Source::Silhouette { .. } => None,
            })
            .collect()
    }

    fn run(s: &mut Session, id: &str, p: serde_json::Value) {
        s.execute(id, &p).unwrap();
    }

    /// The exact lines draw the edges the mesh draws, each with its tangent flag, whichever way the
    /// view treats tangent edges: a block in iso, a plate with a hole from the top (its upright edges
    /// seen end on), a box with a rounded edge and a cylinder in iso, a block whose front face is
    /// split, and a prism whose front bends by 0.2°, a join too smooth to show in the shading that
    /// `hlr` still draws. The round's edges and the bend are tangent edges, the split is not. Each is drawn exact. The same edges are seen; an edge only hidden is one the
    /// mesh draws too (the mesh also keeps a hidden stretch under a visible one, which `hlr` leaves
    /// out as covered).
    #[test]
    fn exact_lines_draw_the_edges_the_mesh_draws() {
        use serde_json::json;
        use solidcraft_geom::drawing_view::NamedView::{IsoFrontRight, Top};
        let mut block = Session::default();
        run(&mut block, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
        let mut plate = Session::default();
        run(&mut plate, "solid.box", json!({"length": 40, "width": 40, "height": 5, "body_name": "Plate"}));
        run(&mut plate, "solid.cylinder", json!({"diameter": 10, "height": 7, "base": [20, 20, -1], "operation": "cut", "targets": ["Plate"]}));
        let mut rounded = Session::default();
        run(&mut rounded, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Rounded"}));
        run(&mut rounded, "solid.fillet", json!({"edges": [[40, 15, 20]], "radius": 5, "body": "Rounded"}));
        let mut cylinder = Session::default();
        run(&mut cylinder, "solid.cylinder", json!({"diameter": 20, "height": 30, "body_name": "Cylinder"}));
        let mut split = Session::default();
        run(&mut split, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
        run(&mut split, "solid.split_face", json!({"body": "Block", "faces": [[50, 0, 10]], "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}}));
        let mut creased = Session::default();
        run(&mut creased, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        let rise = 50.0 * 0.2_f64.to_radians().det_tan();
        run(&mut creased, "sketch.line", json!({"points": [[0, 0], [50, 0], [100, rise], [100, 30], [0, 30]], "closed": true, "infer": false}));
        run(&mut creased, "sketch.finish", json!({}));
        run(&mut creased, "solid.extrude", json!({"distance": 20, "operation": "new"}));
        for (name, s, view) in [
            ("block", &block, IsoFrontRight),
            ("plate", &plate, Top),
            ("rounded", &rounded, IsoFrontRight),
            ("cylinder", &cylinder, IsoFrontRight),
            ("split", &split, IsoFrontRight),
            ("creased", &creased, IsoFrontRight),
        ] {
            let seen = Some(Visibility::Visible);
            let mut drawn = Vec::new();
            for tangent_edges in [false, true] {
                let (exact, mesh) = both_ways(s, view, tangent_edges);
                assert_eq!((exact.made.exact, exact.made.provenance()), (1, "hidden_lines"), "{name} {tangent_edges}: {:?}", exact.made);
                assert_eq!(edges(&exact, seen), edges(&mesh, seen), "{name}, tangent edges {tangent_edges}");
                assert!(edges(&exact, None).is_subset(&edges(&mesh, None)), "{name}, tangent edges {tangent_edges}");
                drawn.push(edges(&exact, None).len());
            }
            // The view draws only with tangent edges the crease, too slight to see, and the round's
            // two edges, where it meets the top and the side tangentially (#24560).
            let tangent = match name {
                "creased" => 1,
                "rounded" => 2,
                _ => 0,
            };
            assert_eq!(drawn[1] - drawn[0], tangent, "{name}: {drawn:?}");
        }
    }

    /// A tangent edge on the view's outline draws at the visible weight, and one inside it at its own.
    /// A 40 x 30 x 20 box with its top right edge rounded 5, from the top: the round meets the top face
    /// at x 35, where the surface faces the view, and the side at x 40, where it is seen side on and
    /// the edge is the part's outline. A circular round draws exact, a curvature-continuous one from
    /// the mesh.
    #[test]
    fn a_tangent_edge_on_the_outline_draws_at_the_visible_weight() {
        use serde_json::json;
        use solidcraft_geom::drawing_view::NamedView::Top;
        use solidcraft_geom::paper::line::LineWeights;
        for (kind, provenance) in [("constant", "hidden_lines"), ("curvature", "mesh_projection")] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Rounded"}));
            run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 20]], "radius": 5, "body": "Rounded", "type": kind}));
            let (set, frame, request) = asked(&s, Top, true);
            let lines = lines(&s, &set, &frame, &request, &PreparedBodies::default(), "test").unwrap();
            assert_eq!(lines.made.provenance(), provenance, "{kind}: {:?}", lines.made);
            let weights: LineWeights = serde_json::from_value(json!({"visible": 0.5, "tangent": 0.1})).unwrap();
            let group = paper_group(&lines, 7, Pens::new(LineGroup::DEFAULT, weights));
            // The widths of the visible strokes that run up the sheet at x, each from the front to the back.
            let widths = |x: f64| -> Vec<f64> {
                let at = frame.to_paper(Vec3::new(x, 0.0, 0.0)).x;
                let up = |path: &[Seg2]| path.iter().all(|seg| (seg.start().x - at).abs() < 1e-6 && (seg.end().x - at).abs() < 1e-6);
                let stroke = |item: &Item| match item {
                    Item::Stroke { path, width_mm, pattern: None, .. } if up(path) => Some(*width_mm),
                    _ => None,
                };
                group.items.iter().filter_map(stroke).collect()
            };
            assert_eq!(widths(35.0), [0.1], "{kind}: inside the outline");
            assert_eq!(widths(40.0), [0.5], "{kind}: on the outline");
        }
    }

    /// The top edge of a wall drafted by 0.4 degrees is inside the outline, which is at the wall's foot,
    /// so it keeps the tangent weight from the top: a 200 mm high box, its right wall leaning in by the
    /// draft from the base and its top right edge rounded 5, has the edge 1.36 mm inside the foot.
    #[test]
    fn a_tangent_edge_on_a_slightly_drafted_wall_keeps_the_tangent_weight() {
        use serde_json::json;
        use solidcraft_geom::drawing_view::NamedView::Top;
        use solidcraft_geom::paper::line::LineWeights;
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 200, "body_name": "Drafted"}));
        run(&mut s, "solid.draft", json!({"faces": [[40, 15, 100]], "angle": 0.4, "neutral": "XY"}));
        let slope = 0.4_f64.to_radians().det_tan();
        run(&mut s, "solid.fillet", json!({"edges": [[40.0 - 200.0 * slope, 15, 200]], "radius": 5, "body": "Drafted"}));
        let (set, frame, request) = asked(&s, Top, true);
        let lines = lines(&s, &set, &frame, &request, &PreparedBodies::default(), "test").unwrap();
        let weights: LineWeights = serde_json::from_value(json!({"visible": 0.5, "tangent": 0.1})).unwrap();
        let group = paper_group(&lines, 7, Pens::new(LineGroup::DEFAULT, weights));
        // The visible strokes that run up the sheet, as their distance inside the foot and their width.
        let foot = frame.to_paper(Vec3::new(40.0, 0.0, 0.0)).x;
        let scale = frame.scale().factor();
        let up = |item: &Item| match item {
            Item::Stroke { path, width_mm, pattern: None, .. } => {
                let x = path.first()?.start().x;
                let straight = path.iter().all(|seg| (seg.start().x - x).abs() < 1e-6 && (seg.end().x - x).abs() < 1e-6);
                straight.then_some(((foot - x) / scale, *width_mm))
            }
            _ => None,
        };
        let near: Vec<(f64, f64)> = group.items.iter().filter_map(up).filter(|(inside, _)| inside.abs() < 3.0).collect();
        // The round starts about 5 mm below the top, where the wall has leaned in by 195 * tan 0.4 degrees.
        let edge = |inside: f64| (inside - 1.36).abs() < 0.01;
        assert!(near.iter().any(|(inside, width)| edge(*inside) && *width == 0.1), "{near:?}");
        assert!(near.iter().all(|(inside, width)| if edge(*inside) { *width == 0.1 } else { *width == 0.5 }), "{near:?}");
        assert!(near.iter().any(|(inside, width)| inside.abs() < 1e-6 && *width == 0.5), "the foot: {near:?}");
    }

    /// Stretches of one source in any order and either way round join into one run per visibility
    /// that meets end to end, across a gap within the join; a wider gap starts another run.
    #[test]
    fn stretches_join_end_to_end_at_one_visibility() {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let stretches = [
            (p(2.0, 0.0), p(1.0, 0.0), false),
            (p(0.0, 0.0), p(1.0, 0.0), false),
            (p(2.0, 0.0), p(3.0, 1.0), false),
            (p(3.0, 1.0), p(4.0, 1.0), true),
            (p(4.0 + 5e-7, 1.0), p(5.0, 1.0), true),
            (p(9.0, 9.0), p(10.0, 9.0), false),
        ];
        let mut runs = chain(&stretches, 1e-6);
        runs.sort_by(|a, b| a.1.len().cmp(&b.1.len()).then(a.0.cmp(&b.0)));
        let lengths: Vec<(bool, usize)> = runs.iter().map(|(h, pts)| (*h, pts.len())).collect();
        assert_eq!(lengths, vec![(false, 2), (true, 3), (false, 4)]);
        let long = &runs[2].1;
        let ends = [long[0], long[3]];
        assert!(ends.contains(&p(0.0, 0.0)) && ends.contains(&p(3.0, 1.0)), "{long:?}");
    }

    /// A chain line's pattern is Table 3's lengths, started so its first long dash is centred on the
    /// line however long it is: shorter than the dash, one dash, a whole number of periods. A length
    /// that isn't a finite number of 0 or more is taken as a line with no length.
    #[test]
    fn a_chain_line_centres_its_long_dash_on_the_line() {
        for group in [LineGroup::DEFAULT, LineGroup::Mm0_25] {
            for dots in [1, 2] {
                let lengths = chain_dashes_mm(dots, group);
                let (long, period) = (lengths[0], lengths.iter().sum::<f64>());
                for length in [0.0, 0.5 * long, long, 100.0, 7.0 * period, -3.0, f64::NAN] {
                    let dashes = chain_line(dots, group, length);
                    let case = format!("{group:?}, {dots} dots, {length} mm: {dashes:?}");
                    assert_eq!(dashes.lengths_mm, lengths, "{case}");
                    assert!((0.0..period).contains(&dashes.phase_mm), "{case}");
                    // At the line's middle the pattern is halfway along its long dash.
                    let drawn = if length.is_finite() { length.max(0.0) } else { 0.0 };
                    let off = ((dashes.phase_mm + drawn / 2.0).rem_euclid(period) - long / 2.0).abs();
                    assert!(off.min(period - off) < 1e-9, "{case}");
                    let path = vec![Seg2::Line { a: Vec2::ZERO, b: Vec2::new(100.0, 0.0) }];
                    let stroke = Item::Stroke { path, closed: false, width_mm: LineKind::Thin.width_mm(group), pattern: Some(dashes) };
                    let group = Group { object: 1, kind: ObjectKind::View, items: vec![stroke] };
                    solidcraft_geom::paper::Scene::new(Vec2::new(420.0, 297.0), vec![group]).validate().unwrap_or_else(|e| panic!("{case}: {e}"));
                }
            }
        }
    }
    /// One projected edge, split as HLR can leave it after absorbing tiny visibility islands.
    fn fragmented_hidden_edge(count: usize) -> Lines {
        let step_mm = 20.0 / count as f64;
        let pieces = (0..count)
            .map(|index| {
                let a = Vec2::new(2.0 + index as f64 * step_mm, 5.0);
                let b = Vec2::new(2.0 + (index + 1) as f64 * step_mm, 5.0);
                piece(Visibility::Hidden, vec![Seg2::Line { a, b }])
            })
            .collect();
        lines_of(pieces)
    }

    #[test]
    fn hidden_dash_run_continues_across_adjacent_pieces_of_one_edge() {
        let (group, owners) = paper_lines(&fragmented_hidden_edge(200), 7, LineGroup::DEFAULT);
        assert_eq!(owners, vec![Some(0); 200], "each piece keeps its source owner");
        let at_four_mm = group.items.get(40).unwrap();
        let Item::Stroke { pattern: Some(pattern), .. } = at_four_mm else { panic!("a hidden stroke") };
        assert_eq!(pattern.lengths_mm, [3.0, 0.75]);
        assert!((pattern.phase_mm - 0.25).abs() < 1e-10, "4 mm along a 3.75 mm pattern: {pattern:?}");
    }

    #[test]
    fn hidden_dash_runs_share_only_an_eps_join_or_the_same_canonical_paper_cell() {
        let seam_end = Vec2::new(203.0, 149.19087868710398);
        let seam_start = Vec2::new(203.0, 149.19087906243251);
        let neighbor = Vec2::new(203.0, 149.1908796);
        assert!(seam_end.dist(seam_start) > EPS);
        assert_eq!(Grid::NANOMETRE.point(seam_end).unwrap(), Grid::NANOMETRE.point(seam_start).unwrap());
        assert_ne!(Grid::NANOMETRE.point(seam_end).unwrap(), Grid::NANOMETRE.point(neighbor).unwrap());
        // These endpoints straddle a rounding boundary but keep the earlier EPS match.
        let eps_end = Vec2::new(3.0, 5.00000049975);
        let eps_start = Vec2::new(3.0, 5.00000050025);
        assert!(eps_end.dist(eps_start) <= EPS);
        assert_ne!(Grid::NANOMETRE.point(eps_end).unwrap(), Grid::NANOMETRE.point(eps_start).unwrap());
        // Failed grid conversions must not compare equal to one another.
        let outside = Vec2::new(1e10, 1.0);
        assert!(Grid::NANOMETRE.point(outside).is_err());
        for (case, from, end, next, carry) in [
            ("measured tee seam", Vec2::new(203.0, 147.99996820303792), seam_end, seam_start, true),
            ("neighboring paper cell", Vec2::new(203.0, 147.99996820303792), seam_end, neighbor, false),
            ("EPS across a grid boundary", eps_end - Vec2::Y, eps_end, eps_start, true),
            ("failed paper coordinates", outside - Vec2::Y, outside, outside + Vec2::Y, false),
        ] {
            let segments = [Seg2::Line { a: from, b: end }, Seg2::Line { a: next, b: next + Vec2::Y }];
            let lines = lines_of(segments.iter().map(|seg| piece(Visibility::Hidden, vec![*seg])).collect());
            let (group, owners) = paper_lines(&lines, 7, LineGroup::DEFAULT);
            assert_eq!(owners, [Some(0), Some(0)], "{case}");
            assert_eq!(group.items.len(), 2, "{case}");
            for (index, item) in group.items.iter().enumerate() {
                let Item::Stroke { path, pattern: Some(pattern), .. } = item else { panic!("{case}: a hidden stroke") };
                assert_eq!(path.as_slice(), [segments[index]], "{case}: stroke coordinates stay untouched");
                let expected = if index == 1 && carry { end.y - from.y } else { 0.0 };
                assert!((pattern.phase_mm - expected).abs() < 1e-10, "{case}: {pattern:?}");
            }
        }
    }

    #[test]
    fn hidden_dash_runs_reset_at_gaps_visibility_changes_and_other_sources() {
        let line = |a, b| Seg2::Line { a: Vec2::new(a, 5.0), b: Vec2::new(b, 5.0) };
        let mut lines = lines_of(vec![
            piece(Visibility::Hidden, vec![line(0.0, 1.0)]),
            piece(Visibility::Hidden, vec![line(1.0, 2.0)]),
            // Its visible excursion returns to the same point: filtering it out must still end a run.
            piece(Visibility::Visible, vec![line(2.0, 3.0), line(3.0, 2.0)]),
            piece(Visibility::Hidden, vec![line(2.0, 4.0)]),
            piece(Visibility::Hidden, vec![line(5.0, 6.0)]),
        ]);
        lines.lines.push(ViewLine {
            shown: 1,
            reference: false,
            source: Source::Edge { edge: 0, tangent: false },
            outline: false,
            pieces: vec![piece(Visibility::Hidden, vec![line(6.0, 7.0)])],
        });
        lines.lines.push(ViewLine {
            shown: 0,
            reference: true,
            source: Source::Edge { edge: 1, tangent: false },
            outline: false,
            pieces: vec![piece(Visibility::Hidden, vec![line(7.0, 8.0)])],
        });
        let (group, owners) = paper_lines(&lines, 7, LineGroup::DEFAULT);
        assert_eq!(owners, [Some(2), Some(0), Some(0), Some(0), Some(0), Some(1), Some(0)]);
        let phases: Vec<Option<f64>> = group
            .items
            .iter()
            .map(|item| match item {
                Item::Stroke { pattern, .. } => pattern.as_ref().map(|pattern| pattern.phase_mm),
                _ => panic!("only strokes"),
            })
            .collect();
        assert_eq!(phases, [Some(0.0), Some(0.0), Some(1.0), Some(0.0), Some(0.0), Some(0.0), None]);
    }

    #[test]
    fn hidden_dash_run_has_real_gaps_in_svg_and_png() {
        use solidcraft_geom::paper::{NoPictures, Scene};
        use solidcraft_io::paper::{PngColour, PngOptions, paper_png, paper_svg};

        let evidence = std::env::var_os("SOLIDCRAFT_DRAWING_REVIEW_DIR").map(std::path::PathBuf::from);
        if let Some(dir) = &evidence {
            std::fs::create_dir_all(dir).unwrap();
        }
        let export = |group| {
            let scene = Scene::new(Vec2::new(24.0, 10.0), vec![group]);
            let prepared = scene.prepare().unwrap();
            let (svg, _) = paper_svg(&prepared, &NoPictures, 300.0).unwrap();
            let mut png = Vec::new();
            paper_png(&prepared, PngOptions { dpi: 254.0, colour: PngColour::Grey }, &NoPictures, &mut png).unwrap();
            (svg, png)
        };
        let write = |name: &str, svg: &[u8], png: &[u8]| {
            if let Some(dir) = &evidence {
                std::fs::write(dir.join(format!("{name}.svg")), svg).unwrap();
                std::fs::write(dir.join(format!("{name}.png")), png).unwrap();
            }
        };
        for (count, name) in [(200, "segmented-hidden-edge-0p10mm-corrected"), (80, "segmented-hidden-edge-0p25mm-corrected")] {
            let group = paper_group(&fragmented_hidden_edge(count), 7, LineGroup::DEFAULT);
            let (svg, png) = export(group.clone());
            write(name, &svg, &png);
            let svg = String::from_utf8(svg).unwrap();
            assert!(svg.contains("stroke-dasharray=\"2.75 1\""));
            let pixels = image::load_from_memory(&png).unwrap().to_luma8();
            assert!(pixels.get_pixel(30, 50).0[0] < 32, "{count} pieces: 3 mm lies inside the first dash");
            assert!(pixels.get_pixel(53, 50).0[0] > 240, "{count} pieces: the pixel at x = 5.3 mm lies inside the first gap");
            if count == 80 {
                // Synthetic phase-reset control, not the ticket's Y-pipe: each 0.25 mm
                // piece restarts the dash. Round caps bridge the neighbouring pieces,
                // so a point inside the intended gap is painted instead of blank.
                let mut reset = group;
                for item in &mut reset.items {
                    if let Item::Stroke { pattern: Some(pattern), .. } = item {
                        pattern.phase_mm = 0.0;
                    }
                }
                let (svg, png) = export(reset);
                write("synthetic-phase-reset-control-0p25mm", &svg, &png);
                let pixels = image::load_from_memory(&png).unwrap().to_luma8();
                assert!(pixels.get_pixel(53, 50).0[0] < 32, "the synthetic phase-reset control paints inside the intended gap");
            }
        }
    }
}
