//! A section view's hatching (#13046): each body the section cuts has its cut faces hatched on
//! paper with thin parallel lines, or painted solid when they are too thin to hatch.
//!
//! - **The cut faces are read exactly** from the cut body: its planar faces that lie in the cut's
//!   plane and face out of the kept side. A part that only touches the plane, where two parts meet,
//!   was not cut and isn't hatched ([`cut_faces`]). A part cut through, with a face of its own on the
//!   plane too, keeps only the faces the cut made, by the cut's history. Their loops' edges are read
//!   on the view's plane ([`Body::planar_edges`]), so a cut hole's edge bounds its face and nothing is
//!   hatched inside it.
//! - **Which hatch a body takes is the screen's rule** ([`solidcraft_viewport::hatch::hatches`]):
//!   45° or 135°, and bodies whose cut faces touch differ. It is seeded by the body's name, so a body
//!   keeps its hatch across edits. On paper the screen's colour becomes a spacing, the other way
//!   drafting tells touching parts apart.
//! - The base spacing is [`SPACING_LINES`] narrow line widths of the view's line group, so a
//!   heavier line group hatches more openly.
//! - **The lines come from the drawing's hatcher** ([`Pattern::marks`], #7064), one
//!   plain family per body. Most outlines are followed to within [`FLATTEN_MM`] on paper as a
//!   closed polygon, with no more sides along a sampled spline than it needs ([`thinned`]).
//!   Thin-section strokes can also use the hatcher's exact circular boundaries. A body the hatcher
//!   refuses (a budget, an uncertain contact) is drawn unhatched, and the view says which and why.
//! - A cut face narrower than its spacing everywhere would get one line at most, so it is painted
//!   solid by default. A section can opt into clipped lines on these faces.

use std::collections::BTreeMap;
use std::f64::consts::FRAC_PI_4;

use cad_geom::affine::directions_parallel;
use cad_geom::vec_geom::{run_along, side_on};
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_doc::drawing::hatch::Pattern;
use solidcraft_doc::drawing::view::Cut;
use solidcraft_feature_drawing::ops::section_reach::{self as section, JogEdge as Drawn};
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::paper::line::{LineGroup, LineKind};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb2, ArcMap, EPS, Similarity2};
use solidcraft_kernel::api::record::brep::Surface;
use solidcraft_kernel::api::record::profile::line_family::LineFamily;
use solidcraft_kernel::hatch::Mark;
use solidcraft_kernel::history::{EdgeOrigin, EdgeProv, FaceOrigin, History};
use solidcraft_kernel::hlr::{SilhouetteClip, Source};
use solidcraft_kernel::{Body, EdgeCurveKind, PlanarPiece, edge_circle, face_edge_indices};
use solidcraft_viewport::hatch::{CutPart, HATCH_COLOURS, hatches as pick, seed};

use super::{SectionEdges, ShownSet};
use crate::mesh_lines::EdgeClip;

/// Why a body is hatched in doubt ([`CutFaces::InDoubt`]).
const DOUBT: &str = "its own face on the cutting plane may be hatched too: without the cut's history it can't be told from a cut face";
/// The base hatch spacing, in narrow line widths: 2.5 mm in the default 0.5 line group.
const SPACING_LINES: f64 = 10.0;
/// Each screen colour's spacing on paper, as a share of the base spacing.
const SPACINGS: [f64; HATCH_COLOURS] = [1.0, 0.6, 1.6];
/// The cutting tool's place among a section's Boolean operands. The section keeps the
/// intersection's history over the body, then the tool.
const CUTTER: usize = 1;
/// How closely a cut face's curved edges are followed for the hatcher, in paper millimetres.
/// The hatcher's work grows with the square of an outline's points, and its budget refused a
/// 560 mm flange at 1:1 at 0.01 mm. At 0.05 mm an 800 mm flange at 1:1 takes about 60% of it.
/// Where 0.05 mm and 0.01 mm hatch differently, the difference lies within 0.05 mm of the true
/// outline, under the visible line that draws it (0.5 mm wide in the default line group).
pub const FLATTEN_MM: f64 = 0.05;
/// How closely a cut face's outline is followed for the decisions made on it (which parts touch,
/// which are too thin to hatch), in paper millimetres. They have no budget, so they stay fine.
const OUTLINE_MM: f64 = 0.01;
/// Points a free-form edge is sampled at, per control point.
const SPLINE_SAMPLES: usize = 8;
/// The most points one free-form edge is sampled at.
const MAX_SPLINE_SAMPLES: usize = 1024;

/// One body's hatching on paper.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyHatch {
    /// The body's index among the shown set's.
    pub shown: usize,
    /// Its lines' angle on paper, in radians: π/4 or 3π/4.
    pub angle: f64,
    /// Its lines' spacing, in paper millimetres.
    pub spacing_mm: f64,
    /// Painted solid: its cut faces are too thin to hatch.
    pub filled: bool,
    /// Its cut faces, on paper.
    pub regions: Vec<Region2>,
    /// Its hatch lines, on paper: none when it is filled.
    pub strokes: Vec<Seg2>,
}

/// A section's hatching: each body hatched, each body the hatcher refused, and each body hatched in
/// doubt, with why.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hatching {
    /// Material/wall boundaries lost when the Boolean merged coplanar faces. Each curve is local to its cutting plane.
    pub wall_edges: Vec<(Plane, Seg2)>,
    pub bodies: Vec<BodyHatch>,
    /// Bodies with cut faces drawn unhatched: their index among the shown set's, and why.
    pub refused: Vec<(usize, String)>,
    /// Bodies hatched where a face of their own may be hatched too ([`CutFaces::InDoubt`]): their
    /// index among the shown set's, and why.
    pub doubted: Vec<(usize, String)>,
}

/// How a section tells its cut faces among its faces that lie in the plane and face out of the kept
/// side, as `cut_faces` finds by exact geometry and the cut's history.
#[derive(Clone, Debug, PartialEq)]
pub enum CutFaces {
    /// By the cut's history: the faces the cut made alone.
    Traced,
    /// Traced faces, with the original wall trimmed out of each merged cutting face.
    Coplanar(BTreeMap<usize, CoplanarFace>),
    /// A merged cutting face could not be resolved. The view reports the reason.
    Refused(String),
    /// All of them: the body, uncut, had no face of its own there.
    All,
    /// All of them, in doubt: the body had a face of its own there, and the cut kept no history to
    /// tell it from a cut face.
    InDoubt,
}

/// A section face after removing the original coplanar wall, in the leg plane's coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct CoplanarFace {
    plane: Plane,
    material: Vec<Region2>,
    wall_edges: Vec<Seg2>,
}

impl CoplanarFace {
    fn project(&self, edge: &Seg2, basis: &Plane) -> Seg2 {
        let map = |p| basis.to_local(self.plane.to_world(p));
        edge.mapped(map, ArcMap::rigid(map))
    }

    /// Material that reaches a straight jog at `start`, as depth spans on `first`
    /// (solidcore's [`section::spans_at_jog`]). A wall can cover just the upper part of the edge.
    fn spans_at(&self, start: Vec3, first: &Plane, tol: f64) -> Vec<[f64; 2]> {
        section::spans_at_jog(&self.plane, &self.material, start, first, tol)
    }
}

/// The hatching of every body `set` shows that the section `cut` cut, through `frame`, in line
/// `group`: each body whose cut faces read exactly, in the shown set's order. A body is hatched
/// whole or not at all.
pub fn hatches(set: &ShownSet, cut: &Cut, frame: &ViewFrame, group: LineGroup) -> Hatching {
    let Ok(planes) = cut.line.planes(&cut.parent) else {
        return Hatching::default();
    };
    let (basis, map) = (frame.basis(), frame.paper_map());
    let offset = cut.line.kind().cuts_by_region();
    // A half section also cuts by region. Only an offset section needs a common phase across legs.
    let thin_lines = cut.hatch_thin_faces && cut.line.kind() != solidcraft_doc::drawing::cutting_line::SectionKind::Offset;
    let mut out = Hatching::default();
    let mut candidates: Vec<(usize, &solidcraft_doc::ModelBody, &CutFaces)> = Vec::new();
    for (at, shown) in set.bodies.iter().enumerate() {
        let Some((body, telling)) = set.body(shown).filter(|_| !shown.reference).zip(set.cut.get(&shown.index)) else { continue };
        if let CutFaces::Refused(why) = telling {
            out.refused.push((at, why.clone()));
            continue;
        }
        if let CutFaces::Coplanar(parts) = telling {
            out.wall_edges.extend(parts.values().flat_map(|p| p.wall_edges.iter().map(|s| (p.plane, *s))));
        }
        candidates.push((at, body, telling));
    }
    let extracted = solidcraft_kernel::map_on_threads(&candidates, crate::mesh_lines::WORKERS, |&(_, body, telling)| {
        // The planes this body was cut along: an offset line's steps shorter than its tolerance closed.
        let own = if offset { body.section_line(&cut.line).and_then(|line| line.planes(&cut.parent)).ok() } else { None };
        let faces = faces_on(&body.body, telling, own.as_deref().unwrap_or(&planes), &basis)?;
        let regions: Vec<Region2> = faces.iter().map(|r| similar(r, &map)).collect();
        let segs = outline(&regions);
        Ok::<_, String>((regions, segs))
    });
    let mut cut_faces = Vec::new();
    let mut outlines: Vec<Vec<(Vec3, Vec3)>> = Vec::new();
    for ((at, body, telling), result) in candidates.into_iter().zip(extracted) {
        let (regions, segs) = match result {
            Some(Ok(read)) => read,
            Some(Err(why)) => {
                out.refused.push((at, why));
                continue;
            }
            None => {
                out.refused.push((at, "hatch worker failed".into()));
                continue;
            }
        };
        if regions.is_empty() {
            continue;
        }
        if *telling == CutFaces::InDoubt {
            out.doubted.push((at, DOUBT.into()));
        }
        let tolerance_mm = body.body.planar_edges_tolerance() * map.scale();
        cut_faces.push((at, body.name.as_str(), regions, tolerance_mm));
        outlines.push(segs);
    }
    // The screen's rule picks each hatch from the cut faces' outlines on paper, flat on z = 0.
    let parts: Vec<CutPart> = cut_faces.iter().zip(&outlines).map(|((_, name, _, _), segments)| CutPart { seed: seed(name), segments }).collect();
    let picked = pick(&parts, Vec3::Z);
    let base = SPACING_LINES * LineKind::Thin.width_mm(group);
    let jobs: Vec<_> = cut_faces
        .into_iter()
        .zip(picked)
        .map(|((shown, _, regions, tolerance_mm), hatch)| {
            let angle = if hatch.turned() { 3.0 * FRAC_PI_4 } else { FRAC_PI_4 };
            let spacing_mm = base * SPACINGS.get(hatch.colour()).copied().unwrap_or(1.0);
            (shown, regions, angle, spacing_mm, tolerance_mm)
        })
        .collect();
    let hatched = solidcraft_kernel::map_on_threads(&jobs, crate::mesh_lines::WORKERS, |(_, regions, angle, spacing_mm, tolerance_mm)| {
        if thin_lines && regions.iter().any(|region| thin(region, *spacing_mm)) {
            return (false, thin_face_lines(regions, *angle, *spacing_mm, *tolerance_mm));
        }
        let filled = regions.iter().all(|r| thin(r, *spacing_mm));
        let strokes = if filled { Ok(Vec::new()) } else { lines_across(regions, *angle, *spacing_mm, offset) };
        (filled, strokes)
    });
    for ((shown, mut regions, angle, spacing_mm, tolerance_mm), result) in jobs.into_iter().zip(hatched) {
        match result {
            Some((filled, Ok(strokes))) => {
                // Keep the projected source loops closed for callers inspecting the original
                // cut faces, even when the paper renderer receives only clipped strokes.
                if filled || thin_lines {
                    for region in &mut regions {
                        for ring in std::iter::once(&mut region.outer).chain(&mut region.holes) {
                            close_fill_loop(ring, tolerance_mm);
                        }
                    }
                }
                out.bodies.push(BodyHatch { shown, angle, spacing_mm, filled, regions, strokes });
            }
            Some((_, Err(why))) => out.refused.push((shown, why)),
            None => out.refused.push((shown, "hatch worker failed".into())),
        }
    }
    out
}

/// Apply the same gap limit to solid paint and clipped strokes, including each hole.
fn projection_closes(ring: &Loop2, tolerance_mm: f64) -> bool {
    ring.is_closed(if tolerance_mm.is_finite() { tolerance_mm.max(EPS) } else { EPS })
}

/// Independently projected edges can miss at a shared vertex. Join those ends within the
/// body's projection tolerance on paper, leaving any loop with a larger gap for the paper
/// validator to reject.
fn close_fill_loop(ring: &mut Loop2, tolerance_mm: f64) {
    if ring.is_closed(EPS) || !projection_closes(ring, tolerance_mm) {
        return;
    }
    let mut closed = Vec::with_capacity(ring.segs.len());
    for (seg, next) in ring.segs.iter().zip(ring.segs.iter().cycle().skip(1)) {
        closed.push(*seg);
        let (a, b) = (seg.end(), next.start());
        if a.dist(b) > EPS {
            closed.push(Seg2::Line { a, b });
        }
    }
    ring.segs = closed;
}

/// Plain lines at `angle`, `spacing_mm` apart across the cut faces, keeping exact canonical
/// circular regions and circular holes intact while following other curves to [`FLATTEN_MM`].
/// Offset faces of one body share a phase that gives their boundary vertices clearance.
fn lines_across(regions: &[Region2], angle: f64, spacing_mm: f64, offset: bool) -> std::result::Result<Vec<Seg2>, String> {
    let boundaries: Vec<_> = regions.iter().map(|r| circular_boundary(r).unwrap_or_else(|| polygonal(&thinned(r)))).collect();
    let origin = if offset { offset_hatch_origin(&boundaries, angle, spacing_mm) } else { Vec2::ZERO };
    let mut out = Vec::new();
    for (region, boundary) in regions.iter().zip(&boundaries) {
        // Near a sharp tip, or in a sliver, the thinned sides can meet where the full outline's don't;
        // if exact arc clipping still cannot decide a doubtful corner, fall back to the flattened
        // outline for that face so one doubtful contact never costs the whole part its hatching.
        let lines = |boundary: &Region2| clipped_lines(std::slice::from_ref(boundary), angle, spacing_mm, origin);
        out.extend(lines(boundary).or_else(|_| lines(&polygonal(region))).or_else(|_| lines(&flattened(region)))?);
    }
    Ok(out)
}

/// A full turn or one ordered partition of it, keeping the exact stored centre and radius.
fn full_circle(ring: &Loop2) -> Option<(Vec2, f64)> {
    ring.full_circle(EPS)
}

/// Flattening two almost coincident circles independently can make the polygons cross.
/// A full turn has the same boundary at any seam. Give the clipper its canonical encoding
/// for discs, annuli (concentric or eccentric) and circular flanges with circular holes,
/// retaining the original radii and centres exactly.
fn circular_boundary(region: &Region2) -> Option<Region2> {
    let (center, radius) = full_circle(&region.outer)?;
    let mut holes = Vec::with_capacity(region.holes.len());
    for hole in &region.holes {
        let (inner, r) = full_circle(hole)?;
        holes.push(Loop2::circle(inner, r).reversed());
    }
    Some(Region2 { outer: Loop2::circle(center, radius), holes })
}

/// A small island can fit entirely in a gap of the global pattern. Centre
/// the pattern on that island only when no stroke crosses it. Clipping is
/// still done by the regular hatcher, including interior holes.
fn thin_face_lines(regions: &[Region2], angle: f64, spacing_mm: f64, tolerance_mm: f64) -> std::result::Result<Vec<Seg2>, String> {
    let mut all = Vec::new();
    for region in regions {
        if !region.loops().all(|ring| projection_closes(ring, tolerance_mm)) {
            return Err("a thin-section outline exceeds the projection tolerance".into());
        }
        // Loop2::polyline joins each edge directly to the next start. Once the gaps are
        // certified, this closes the polygon without adding tiny overlapping return edges.
        let across = |boundary: &Region2| {
            let mut lines = clipped_lines(std::slice::from_ref(boundary), angle, spacing_mm, Vec2::ZERO)?;
            if lines.is_empty() {
                lines = clipped_lines(std::slice::from_ref(boundary), angle, spacing_mm, boundary.bounds().center())?;
            }
            if lines.is_empty() {
                return Err(String::from("no reliable thin-section hatch could be drawn"));
            }
            Ok(lines)
        };
        all.extend(match circular_boundary(region) {
            Some(boundary) => across(&boundary)?,
            None => across(&polygonal(&thinned(region))).or_else(|_| across(&polygonal(region))).or_else(|_| across(&flattened(region)))?,
        });
    }
    Ok(all)
}

fn clipped_lines(boundaries: &[Region2], angle: f64, spacing_mm: f64, origin: Vec2) -> std::result::Result<Vec<Seg2>, String> {
    let family = LineFamily { angle, origin, delta_x: 0.0, delta_y: spacing_mm, dashes: Vec::new() };
    let pattern = Pattern { name: "SECTION".into(), description: "A section's plain hatch lines".into(), families: vec![family] };
    let mut out = Vec::new();
    for boundary in boundaries {
        let marks = pattern.marks(boundary).map_err(|e| e.to_string())?;
        out.extend(marks.into_iter().filter_map(|mark| match mark {
            Mark::Line { a, b } => Some(Seg2::Line { a, b }),
            Mark::Dot { .. } => None,
        }));
    }
    Ok(out)
}

/// Use the midpoint of the largest gap between vertex heights modulo the spacing. Every face
/// then uses the same hatch lines, separated from near-vertex crossings in the polygon clipper.
fn offset_hatch_origin(polygons: &[Region2], angle: f64, spacing_mm: f64) -> Vec2 {
    let normal = Vec2::from_angle(angle).perp();
    let starts = polygons.iter().flat_map(Region2::loops).flat_map(|ring| &ring.segs).map(|edge| {
        let start = edge.start();
        [start.x, start.y]
    });
    let [x, y] = solidcraft_feature_drawing::ops::section_reach::hatch_origin([normal.x, normal.y], starts, spacing_mm);
    Vec2::new(x, y)
}

/// `region` with each run of straight sides thinned to within [`OUTLINE_MM`]. A spline edge comes as
/// up to [`MAX_SPLINE_SAMPLES`] sides however flat it is, and the hatcher's work grows with the square
/// of their number, so two such edges can use up its budget (#39111).
fn thinned(region: &Region2) -> Region2 {
    let ring = |l: &Loop2| Loop2 { segs: crate::drawing_scene::simplify_stroke_path(&l.segs, OUTLINE_MM) };
    Region2 { outer: ring(&region.outer), holes: region.holes.iter().map(ring).collect() }
}

/// `region` with only spline and higher-order curve segments (`Cubic`, `Conic`, `Bezier`)
/// followed to within [`FLATTEN_MM`] by straight sides. Straight `Seg2::Line` segments,
/// partial `Seg2::Arc` segments, and canonical full-circle loops are kept exact unless a
/// hole's box meets a flattened higher-order curve on `region.outer`.
pub(crate) fn polygonal(region: &Region2) -> Region2 {
    region.flatten_higher_order(FLATTEN_MM, EPS)
}

/// `region` with all non-full-circle loops flattened to within [`FLATTEN_MM`], used as a
/// per-face fallback when exact arc clipping cannot decide a doubtful contact.
pub(crate) fn flattened(region: &Region2) -> Region2 {
    region.flatten_non_circles(FLATTEN_MM, EPS)
}

/// Whether `region` is narrower than `spacing` everywhere: it would get one hatch line at most.
fn thin(region: &Region2, spacing: f64) -> bool {
    2.0 * region.inradius(OUTLINE_MM) < spacing
}

/// How `section` tells its cut faces on the cutting line's parallel legs. The exact box rules
/// out cutting legs the original body only touches. When a leg can have cut through, the
/// Boolean's history distinguishes new cut faces from original faces on the same plane.
pub(super) fn cut_faces(uncut: &Body, section: &Body, planes: &[Plane]) -> Option<CutFaces> {
    let tol = uncut.planar_edges_tolerance();
    let bounds = uncut.exact_bounds().ok();
    let cut_legs = || {
        planes.iter().step_by(2).filter(|plane| {
            bounds.is_none_or(|b| {
                let half = b.size() * 0.5;
                section::box_lowest(plane, b.center(), [half.x, half.y, half.z]) < -tol
            })
        })
    };
    cut_legs().next()?;
    if let Some(history) = traced(section) {
        return Some(match coplanar_faces(uncut, section, planes, history) {
            // A line can cross a round part's box and still miss the part: every face is left
            // and none is the cut's. A removed lump leaves fewer faces and no cut face.
            Ok(parts)
                if parts.is_empty() && section.face_count() == uncut.face_count() && !(0..history.faces.len()).any(|i| made_by_cut(history, i)) =>
            {
                return None;
            }
            Ok(parts) if parts.is_empty() => CutFaces::Traced,
            Ok(parts) => CutFaces::Coplanar(parts),
            Err(why) => CutFaces::Refused(why),
        });
    }
    let own = cut_legs().any(|plane| (0..uncut.face_count()).any(|face| facing_out_on(uncut, face, plane, tol)));
    Some(if own { CutFaces::InDoubt } else { CutFaces::All })
}

/// The Boolean can retain a wall and the cut cap as separate faces sharing real edges
/// even when their planes coincide to tolerance. Their join is the boundary of the hatch.
pub(super) fn shared_wall_edges(body: &Body, planes: &[Plane]) -> Vec<usize> {
    let Some(history) = traced(body) else { return Vec::new() };
    let tol = body.planar_edges_tolerance();
    let from_cap: Vec<_> = history
        .faces
        .iter()
        .enumerate()
        .map(|(i, face)| {
            if made_by_cut(history, i) {
                Some(true)
            } else if !face.origins.is_empty() && face.origins.iter().all(|origin| matches!(origin, FaceOrigin::Face { operand: 0, .. })) {
                Some(false)
            } else {
                None
            }
        })
        .collect();
    // Looking up a surface's outward plane can walk its shell. Only read faces at a
    // cap/wall join, once per face even when several of its edges meet the other face.
    let mut legs = BTreeMap::new();
    let mut leg = |face| {
        *legs.entry(face).or_insert_with(|| {
            let on = body.planar_face(face)?;
            planes.iter().step_by(2).position(|plane| facing_out_on_plane(&on, plane, tol))
        })
    };
    history
        .edges
        .iter()
        .enumerate()
        .filter_map(|(i, edge)| {
            let &[a, b] = edge.faces.as_slice() else { return None };
            let (cap, wall) = match (from_cap.get(a)?, from_cap.get(b)?) {
                (Some(true), Some(false)) => (a, b),
                (Some(false), Some(true)) => (b, a),
                _ => return None,
            };
            let cap_leg = leg(cap)?;
            (leg(wall) == Some(cap_leg)).then_some(i)
        })
        .collect()
}

/// An exact projected span between a jog and a cut leg. Original model edges can provide
/// evidence of material but are never omitted.
struct JogEdge {
    edge: usize,
    faces: [u32; 2],
    line_heights: Option<[f64; 2]>,
    cut_side: Option<bool>,
    material: Vec<[f64; 2]>,
    generated: bool,
}

/// Suppress artificial jog edges only where cut legs cover both sides of their projected span.
/// Faces on the same jog plane can be disconnected by a hole but project onto one line.
pub(super) fn offset_joins(body: &Body, planes: &[Plane], telling: Option<&CutFaces>) -> SectionEdges {
    let mut joins = SectionEdges::default();
    let Some((history, first)) = traced(body).zip(planes.first()) else {
        return joins;
    };
    let topology = body.topology();
    let tolerance = body.tolerance();
    let tol = body.planar_edges_tolerance();
    let corrected = |face: usize| match telling {
        Some(CutFaces::Coplanar(parts)) => parts.get(&face),
        _ => None,
    };
    // The cutter's leg planes have even indices and its jog planes have odd indices.
    let face_planes: Vec<_> = (0..body.face_count())
        .map(|face| {
            if !made_by_cut(history, face) && corrected(face).is_none() {
                return None;
            }
            let on = body.planar_face(face)?;
            planes.iter().position(|plane| facing_out_on_plane(&on, plane, tol))
        })
        .collect();
    let mut boundaries: BTreeMap<usize, Vec<JogEdge>> = BTreeMap::new();
    for (edge, proof) in history.edges.iter().enumerate() {
        let [a, b] = *proof.faces.as_slice() else { continue };
        let plane = |face: usize| face_planes.get(face).copied().flatten();
        let (jog, leg) = match (plane(a), plane(b)) {
            (Some(a), b) if a % 2 == 1 && b.is_none_or(|b| b % 2 == 0) => (a, b),
            (a, Some(b)) if b % 2 == 1 && a.is_none_or(|a| a % 2 == 0) => (b, a),
            _ => continue,
        };
        let Some((jog_plane, next_leg)) = planes.get(jog).zip(planes.get(jog + 1)) else { continue };
        let Some([start, end]) = topology.edge_vertices(edge) else { continue };
        let Some((start, end)) = body.vertex_point(start as usize).zip(body.vertex_point(end as usize)) else { continue };
        // The cutting planes meet in a line. A jog can meet an uncut wall on a curve,
        // whose interior can reach heights beyond its endpoints.
        let line_heights = if leg.is_some() || matches!(body.edge_curve_kind(edge), EdgeCurveKind::Line) {
            // An edge seen end on along the cut's depth draws nothing to omit.
            let Some(span) = section::depth_span(first, start, end, tolerance) else { continue };
            Some(span)
        } else {
            None
        };
        // The leg's position along the jog distinguishes its sides even when the same leg
        // plane occurs more than once in a cutting line, or the jog faces have different orientations.
        let cut_side = leg.map(|_| section::on_next_leg_side(jog_plane, next_leg.origin, start));
        let (Ok(f0), Ok(f1)) = (u32::try_from(a), u32::try_from(b)) else { continue };
        let generated = !proof.origins.iter().any(|origin| matches!(origin, EdgeOrigin::Edge { operand: 0, .. }));
        let material = match (leg, line_heights) {
            (Some(_), Some(span)) => {
                section::edge_material(span, corrected(a).or_else(|| corrected(b)).map(|part| part.spans_at(start, first, tol)), tol)
            }
            _ => Vec::new(),
        };
        boundaries.entry(jog).or_default().push(JogEdge { edge, faces: [f0.min(f1), f0.max(f1)], line_heights, cut_side, material, generated });
    }
    // For curved edges, the body's exact box conservatively bounds every point's height.
    // Keep the box lazy because regular jogs only need their straight edges.
    let curve_span = std::cell::OnceCell::new();
    for (jog, edges) in boundaries {
        let sides = edges.iter().filter_map(|edge| Some(edge.cut_side?).map(|side| edge.material.iter().map(move |&span| (side, span)))).flatten();
        let covered = section::covered_on_both_sides(sides, tolerance);
        if covered.is_empty() {
            continue;
        }
        // A curved face tangent to the jog can still contribute an apparent contour even
        // after its generated edges are omitted. Only clip the silhouette on the jog itself,
        // between the legs and at the heights where both cut material.
        if let Some((plane, next_leg)) = planes.get(jog).zip(planes.get(jog + 1)) {
            let heights = section::depths_from(first, plane, &covered);
            if let Some(clip) = SilhouetteClip::new(plane.origin, next_leg.origin, first.y, heights, tolerance) {
                joins.silhouettes.push(clip);
            }
        }
        // A jog and a hole wall can meet behind the cut, on the same projection as its legs.
        // Suppress that generated line too wherever both legs cut material.
        for edge in edges.iter().filter(|edge| edge.generated) {
            let span = edge.line_heights.unwrap_or_else(|| {
                *curve_span.get_or_init(|| {
                    body.exact_bounds().map_or([f64::NEG_INFINITY, f64::INFINITY], |bounds| {
                        let half = bounds.size() * 0.5;
                        section::box_depths(first, bounds.center(), [half.x, half.y, half.z])
                    })
                })
            });
            match section::jog_edge(span, &covered, tolerance) {
                Drawn::Kept => continue,
                Drawn::Omitted => {
                    joins.omitted.insert(edge.edge);
                }
                Drawn::Clipped(kept) => {
                    joins.partial.insert(edge.edge, EdgeClip { origin: first.origin, axis: first.y, kept, line_heights: edge.line_heights });
                }
            }
            joins.faces.insert(edge.faces);
        }
    }
    joins
}

/// The history of `section` over the body and the cutting tool, when it kept one.
fn traced(section: &Body) -> Option<&History> {
    section.history().filter(|h| h.operands == CUTTER + 1)
}

/// What a section's cut body draws of the part it was cut from, line by line (#33758). The cut is a
/// new body whose edges and faces are numbered afresh, but a pick on the view names the part's own,
/// as every command reads it on the whole part.
#[derive(Debug, Default)]
pub(crate) struct PartNames {
    /// By the cut body's edges: the part's edge each one is a piece of or, seen end-on, is drawn on, or
    /// the curved face of the part whose outline it is where the cut crosses that face.
    edges: Vec<Option<PartLine>>,
    /// By the cut body's faces: the part's face each one is a piece of.
    faces: Vec<Option<usize>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum PartLine {
    Edge(usize),
    Outline(usize),
}

impl PartNames {
    /// What a line of the cut body drawing `source` names on the part: none for a line with nothing
    /// of the part under it (where the cut meets a flat face, the part's edge seen edge-on is drawn
    /// there too, and takes the pick), and none at all without the cut's history. Never another line.
    pub(crate) fn of(&self, source: Source) -> Option<Source> {
        match source {
            Source::Edge { edge, tangent } => match self.edges.get(edge).copied().flatten()? {
                PartLine::Edge(edge) => Some(Source::Edge { edge, tangent }),
                PartLine::Outline(face) => Some(Source::Silhouette { face }),
            },
            Source::Silhouette { face } => self.faces.get(face).copied().flatten().map(|face| Source::Silhouette { face }),
        }
    }
}

/// [`PartNames`] of `section`, cut from `part`, read from its history once, as the cut is made: an edge
/// that is a piece of the part's edge names that edge; an edge the cut made on a curved face of the part names
/// the face's outline where the view sees the face side on there (its normal square to the cut face's,
/// as on a cylinder cut through its axis), so the bore's two walls read as the bore does in any other
/// view; cut straight across, a cylinder names its own round edge, drawn on the same circle
/// ([`round_edge`]). Anything else names nothing.
pub(super) fn part_names(part: &Body, section: &Body) -> std::result::Result<PartNames, solidcraft_kernel::KernelError> {
    #[cfg(test)]
    part_names_made::count();
    let Some(history) = traced(section) else { return Ok(PartNames::default()) };
    let part_face = |cut: usize| {
        let mut faces = history.faces.get(cut)?.origins.iter().map(|origin| match origin {
            FaceOrigin::Face { operand: 0, face } => Some(*face),
            _ => None,
        });
        let first = faces.next()??;
        faces.all(|face| face == Some(first)).then_some(first)
    };
    // The part's edge a cut body's edge is a piece of.
    let piece = |prov: &EdgeProv| {
        prov.origins.iter().find_map(|origin| match origin {
            EdgeOrigin::Edge { operand: 0, edge } => Some(*edge),
            _ => None,
        })
    };
    // The cut body's edges as points, read only if the cut crosses a wall side on.
    let mut points: Option<Vec<Vec<Vec3>>> = None;
    // Lazily index edges by incident face so flat-wall cut edges do not scan `history.edges`
    // linearly ($O(E^2)$ on plates with many polygonal holes or slots).
    let mut edges_by_face: Option<Vec<Vec<usize>>> = None;
    // Cache each face's plane so a cut cap meeting many walls does not re-scan the shell per edge.
    let mut face_planes: BTreeMap<usize, Option<Plane>> = BTreeMap::new();
    let mut curved: Vec<(usize, usize, usize, Vec3, Vec3)> = Vec::new();
    let mut edges: Vec<Option<PartLine>> = vec![None; history.edges.len()];
    for (edge, prov) in history.edges.iter().enumerate() {
        if let Some(part) = piece(prov) {
            if let Some(slot) = edges.get_mut(edge) {
                *slot = Some(PartLine::Edge(part));
            }
            continue;
        }
        let &[a, b] = prov.faces.as_slice() else { continue };
        let (wall, cap) = match (made_by_cut(history, a), made_by_cut(history, b)) {
            (false, true) => (a, b),
            (true, false) => (b, a),
            _ => continue,
        };
        let Some(across) = (*face_planes.entry(cap).or_insert_with(|| section.planar_face(cap))).map(|p| p.normal()) else {
            continue;
        };
        let points = points.get_or_insert_with(|| section.edge_polylines(OUTLINE_MM).unwrap_or_default());
        let Some(line) = points.get(edge) else { continue };
        let flat = *face_planes.entry(wall).or_insert_with(|| section.planar_face(wall));
        let Some(flat) = flat else {
            // Defer curved-wall normals so all curved cut edges share one kernel batch/snapshot.
            if let (Some(&mid), Some(face)) = (line.get(line.len() / 2), part_face(wall)) {
                curved.push((edge, wall, face, mid, across));
            }
            continue;
        };
        if !side_on(flat.normal(), across, SIDE_ON) {
            continue;
        }
        let (Some(&start), Some(&end)) = (line.first(), line.last()) else { continue };
        let by_face = edges_by_face.get_or_insert_with(|| {
            let mut map = vec![Vec::new(); history.faces.len()];
            for (e, p) in history.edges.iter().enumerate() {
                for &f in &p.faces {
                    if let Some(slot) = map.get_mut(f) {
                        slot.push(e);
                    }
                }
            }
            map
        });
        let walls = by_face
            .get(wall)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&other| other != edge)
            .filter_map(|other| Some((other, history.edges.get(other)?)));
        // How far each edge of the wall runs along the cut line.
        let runs = walls.filter_map(|(other, prov)| Some((run_along(start, end, points.get(other)?)?, piece(prov)?)));
        if let Some((_, part)) = runs.filter(|(run, _)| *run > OUTLINE_MM).max_by(|a, b| a.0.total_cmp(&b.0))
            && let Some(slot) = edges.get_mut(edge)
        {
            *slot = Some(PartLine::Edge(part));
        }
    }
    if !curved.is_empty() {
        let queries: Vec<(usize, Vec3)> = curved.iter().map(|&(_, wall, _, mid, _)| (wall, mid)).collect();
        match section.face_normals_at(&queries) {
            Ok(normals) => {
                // Each face's round edge is read once, however many cut edges cross the face.
                let mut round: BTreeMap<usize, Option<(usize, Vec3)>> = BTreeMap::new();
                for (&(edge, _, face, _, across), normal) in curved.iter().zip(normals) {
                    if let Some(normal) = normal
                        && side_on(normal, across, SIDE_ON)
                        && let Some(slot) = edges.get_mut(edge)
                    {
                        let end_on = round
                            .entry(face)
                            .or_insert_with(|| round_edge(part, face))
                            .filter(|(_, axis)| directions_parallel((*axis).into(), across.into(), SIDE_ON));
                        *slot = Some(end_on.map_or(PartLine::Outline(face), |(rim, _)| PartLine::Edge(rim)));
                    }
                }
            }
            Err(e @ solidcraft_kernel::KernelError::Stopped(_)) => return Err(e),
            Err(_) => {}
        }
    }
    let faces = (0..history.faces.len()).map(part_face).collect();
    Ok(PartNames { edges, faces })
}

/// The round edge of `part`'s face `face` that a cut straight across it is drawn on, with its axis:
/// none unless the face is a cylinder. A circle on a cylinder is always square to the cylinder's axis
/// and of its radius, so a cut seen along that axis is drawn on each round edge of the face; the
/// longest is taken, on whichever side of the cut it lies. Reads this face and its edges alone:
/// `face_surface` would also search the whole body for the side the face faces, once per hole.
fn round_edge(part: &Body, face: usize) -> Option<(usize, Vec3)> {
    if !matches!(part.face_exact(face)?.surface, Surface::Cylinder { .. }) {
        return None;
    }
    let circles = face_edge_indices(part, face).into_iter().filter_map(|edge| Some((edge, edge_circle(part, edge)?)));
    circles.max_by(|a, b| a.1.angle.total_cmp(&b.1.angle)).map(|(edge, circle)| (edge, Vec3::from(circle.axis)))
}

/// How far from square to the cut face a wall's normal may be where the cut crosses it, for the line
/// to be the wall's outline as the section sees it: a cosine, a ten-millionth of a radian.
const SIDE_ON: f64 = 1e-7;

#[cfg(test)]
pub(crate) mod part_names_made {
    use std::cell::Cell;

    thread_local! {
        static MADE: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn count() {
        MADE.with(|made| made.set(made.get() + 1));
    }

    /// The [`super::part_names`] read since the last ask.
    pub(crate) fn take() -> usize {
        MADE.with(|made| made.replace(0))
    }
}

/// Whether face `index` of `body` is planar, lies in `plane` (within `tol`) and faces against its
/// normal, out of the side a section keeps.
fn facing_out_on(body: &Body, index: usize, plane: &Plane, tol: f64) -> bool {
    body.planar_face(index).is_some_and(|on| facing_out_on_plane(&on, plane, tol))
}

/// Whether a planar face on `on` lies in `plane` (within `tol`) and faces against its normal:
/// solidcore's [`section::faces_out_of`].
fn facing_out_on_plane(on: &Plane, plane: &Plane, tol: f64) -> bool {
    section::faces_out_of(plane, on, tol)
}

/// One body's cut faces as a view that shows them alone draws them ([`face_outlines`]).
#[derive(Clone, Debug)]
pub(super) struct FaceOutline {
    /// The body's index among the shown set's.
    pub shown: usize,
    /// The edges round its cut faces, by their index in the cut body.
    pub edges: Vec<(usize, EdgeRun)>,
    /// The outline of each cut face that merged with a wall of the body's own, on its cutting plane:
    /// the cut body has no edge between the two, so these name none.
    pub merged: Vec<(Plane, Seg2)>,
    /// The box of them all, on the view's plane.
    pub bounds: Aabb2,
}

/// An edge as it runs on the view's plane, in model millimetres.
#[derive(Clone, Debug)]
pub(super) struct EdgeRun {
    pub segs: Vec<Seg2>,
    /// For a rational spline, which has no segments of its own: a distance the chords through points
    /// along it leave it by at most. `None` when `segs` are the edge itself.
    pub sampled_mm: Option<f64>,
}

/// The outline of the cut faces of every body `set` shows that the section `cut` cut, on the view's
/// plane `basis`, in the shown set's order: every edge round a cut face, but none that has cut faces on
/// both sides. They are the faces [`hatches`] hatches, told by the same rule, so an outline and its
/// hatching never part. A free-form edge with no exact segments is followed to within `chord_mm`.
/// With each body whose cut faces don't read exactly, and why: none of it is drawn.
pub(super) fn face_outlines(set: &ShownSet, cut: &Cut, basis: &Plane, chord_mm: f64) -> (Vec<FaceOutline>, Vec<(usize, String)>) {
    let Ok(planes) = cut.line.planes(&cut.parent) else { return (Vec::new(), Vec::new()) };
    let told: Vec<_> = set
        .bodies
        .iter()
        .enumerate()
        .filter(|(_, shown)| !shown.reference)
        .filter_map(|(at, shown)| Some((at, set.body(shown)?, set.cut.get(&shown.index)?)))
        .collect();
    let read = solidcraft_kernel::map_on_threads(&told, crate::mesh_lines::WORKERS, |&(at, body, telling)| {
        face_outline(at, &body.body, telling, &planes, basis, chord_mm)
    });
    let (mut outlines, mut refused) = (Vec::new(), Vec::new());
    for ((at, ..), read) in told.iter().zip(read) {
        match read {
            Some(Ok(outline)) if outline.bounds.is_empty() => {}
            Some(Ok(outline)) => outlines.push(outline),
            Some(Err(why)) => refused.push((*at, why)),
            None => refused.push((*at, "reading its cut faces failed".into())),
        }
    }
    (outlines, refused)
}

fn face_outline(shown: usize, body: &Body, telling: &CutFaces, planes: &[Plane], basis: &Plane, chord_mm: f64) -> Result<FaceOutline, String> {
    let mut merged = Vec::new();
    let mut bounds = Aabb2::EMPTY;
    let parts = match telling {
        CutFaces::Refused(why) => return Err(why.clone()),
        CutFaces::Coplanar(parts) => Some(parts),
        CutFaces::Traced | CutFaces::All | CutFaces::InDoubt => None,
    };
    for part in parts.into_iter().flat_map(BTreeMap::values) {
        for seg in part.material.iter().flat_map(Region2::loops).flat_map(|ring| &ring.segs) {
            bounds = bounds.union(&part.project(seg, basis).bounds());
            merged.push((part.plane, *seg));
        }
    }
    let tol = body.planar_edges_tolerance();
    let history = traced_faces(body, telling);
    // How many cut faces each edge runs round: two of them share an edge that lies inside the cut.
    let mut round: BTreeMap<usize, usize> = BTreeMap::new();
    let whole = (0..body.face_count()).filter(|face| parts.is_none_or(|parts| !parts.contains_key(face)));
    for face in whole.filter(|face| told_face(body, history, planes, *face, tol)) {
        let loops = body.topology().face_edge_loops(face).ok_or_else(|| unread(tol))?;
        loops.iter().flatten().for_each(|(edge, _)| *round.entry(*edge as usize).or_default() += 1);
    }
    let edges: Vec<usize> = round.into_iter().filter(|(_, faces)| *faces == 1).map(|(edge, _)| edge).collect();
    let mut nets = solidcraft_kernel::projection::NET_WORK;
    let mut runs = Vec::with_capacity(edges.len());
    for (edge, pieces) in edges.iter().copied().zip(body.planar_edges_within(basis, &edges, &mut nets)) {
        let run = pieces.and_then(|pieces| edge_run(&pieces, chord_mm)).ok_or_else(|| unread(tol))?;
        bounds = run.segs.iter().fold(bounds, |all, seg| all.union(&seg.bounds()));
        runs.push((edge, run));
    }
    Ok(FaceOutline { shown, edges: runs, merged, bounds })
}

/// An edge's `pieces` as one run: their own segments, or, for a rational spline with none, chords
/// within `chord_mm` of it.
fn edge_run(pieces: &[PlanarPiece], chord_mm: f64) -> Option<EdgeRun> {
    let mut run = EdgeRun { segs: Vec::new(), sampled_mm: None };
    for piece in pieces {
        if let Some(segs) = piece_segs(piece, true) {
            run.segs.extend(segs);
            continue;
        }
        let PlanarPiece::Spline(spline) = piece else { return None };
        let degree = u8::try_from(spline.degree).ok()?;
        let nurbs = solidcraft_sketch::Nurbs { knots: spline.knots.clone(), weights: spline.weights.clone() };
        let (points, off) = nurbs.chords(&spline.points, degree, chord_mm)?;
        run.segs.extend(points.windows(2).filter_map(|w| Some(Seg2::Line { a: *w.first()?, b: *w.get(1)? })));
        run.sampled_mm = Some(run.sampled_mm.unwrap_or(0.0).max(off));
    }
    Some(run)
}

/// The history a section tells its cut faces by, when `telling` says it does.
fn traced_faces<'a>(body: &'a Body, telling: &CutFaces) -> Option<&'a History> {
    traced(body).filter(|_| matches!(telling, CutFaces::Traced | CutFaces::Coplanar(_)))
}

/// Whether face `index` of `body` is a cut face: in the plane of a leg and facing out of the side the
/// section keeps, and made by the cut where there is a `history` to say.
fn told_face(body: &Body, history: Option<&History>, planes: &[Plane], index: usize, tol: f64) -> bool {
    history.is_none_or(|h| made_by_cut(h, index)) && planes.iter().step_by(2).any(|plane| facing_out_on(body, index, plane, tol))
}

/// Why a body with a cut face that doesn't read exactly is refused.
fn unread(tol: f64) -> String {
    format!("a cut face's outline does not lie on its plane to within this part's precision ({tol:.3e} mm)")
}

/// The cut faces of `body`, a section, told as `telling` says ([`cut_faces`]): its faces that lie in
/// a leg's plane and face against its normal (out of the side the section keeps), each as a region
/// in `basis`'s coordinates ([`region`]). A cut face with an edge that doesn't read exactly is
/// refused, in words: hatching the others, or none, would draw the cut as less than it is.
fn faces_on(body: &Body, telling: impl std::borrow::Borrow<CutFaces>, planes: &[Plane], basis: &Plane) -> Result<Vec<Region2>, String> {
    let telling = telling.borrow();
    let tol = body.planar_edges_tolerance();
    let history = traced_faces(body, telling);
    let mut out = Vec::new();
    // One budget for the big spline nets of every face of the body: its faces share edges and curves.
    let mut nets = solidcraft_kernel::projection::NET_WORK;
    for index in 0..body.face_count() {
        if let CutFaces::Coplanar(parts) = telling
            && let Some(part) = parts.get(&index)
        {
            let ring = |l: &Loop2| Loop2 { segs: l.segs.iter().map(|s| part.project(s, basis)).collect() };
            out.extend(
                part.material
                    .iter()
                    .map(|r| Region2 { outer: ring(&r.outer).ccw(), holes: r.holes.iter().map(|l| ring(l).ccw().reversed()).collect() }),
            );
            continue;
        }
        if !told_face(body, history, planes, index, tol) {
            continue;
        }
        out.push(face_region(body, index, basis, false, &mut nets).ok_or_else(|| unread(tol))?);
    }
    Ok(out)
}

/// Read the trimmed face in plane coordinates. Exact curves are required before a Boolean;
/// a spline sampled for the display hatcher cannot define the material on a jog.
fn face_region(body: &Body, index: usize, basis: &Plane, exact: bool, nets: &mut usize) -> Option<Region2> {
    let loops = body.topology().face_edge_loops(index)?;
    let edges: Vec<usize> = loops.iter().flat_map(|l| l.iter().map(|&(e, _)| e as usize)).collect();
    let read: BTreeMap<usize, Option<Vec<PlanarPiece>>> = edges.iter().copied().zip(body.planar_edges_within(basis, &edges, nets)).collect();
    let rings: Option<Vec<Loop2>> = loops
        .iter()
        .map(|l| {
            let mut segs = Vec::new();
            for &(edge, forward) in l {
                let pieces = read.get(&(edge as usize))?.as_ref()?;
                let mut along: Vec<Seg2> = pieces.iter().map(|piece| piece_segs(piece, exact)).collect::<Option<Vec<_>>>()?.concat();
                if !forward {
                    along = along.iter().rev().map(|s| s.reversed()).collect();
                }
                segs.extend(along);
            }
            Some(Loop2 { segs })
        })
        .collect();
    rings.and_then(region)
}

/// A Boolean can make one face of a cut cap and a coplanar original wall. In that case
/// provenance identifies the original faces, but only their trimmed regions belong to the
/// wall. Subtract those regions from the cap, retaining holes and disconnected cut material.
fn coplanar_faces(uncut: &Body, section: &Body, planes: &[Plane], history: &History) -> Result<BTreeMap<usize, CoplanarFace>, String> {
    let tol = uncut.planar_edges_tolerance();
    let mut parts = BTreeMap::new();
    // One budget for each body's big spline nets, over all the faces read.
    let (mut section_nets, mut uncut_nets) = (solidcraft_kernel::projection::NET_WORK, solidcraft_kernel::projection::NET_WORK);
    for (index, face) in history.faces.iter().enumerate() {
        // A face inherited solely from the body contains no newly cut material. A
        // cutter-only face needs no trimming. Only mixed provenance requires a Boolean.
        if !face.origins.iter().any(|o| matches!(o, FaceOrigin::Face { operand: CUTTER, .. }))
            || !face.origins.iter().any(|o| matches!(o, FaceOrigin::Face { operand: 0, .. }))
        {
            continue;
        }
        let Some(on) = section.planar_face(index) else { continue };
        let Some(plane) = planes.iter().step_by(2).find(|p| facing_out_on_plane(&on, p, tol)) else { continue };
        let own: Vec<_> = face
            .origins
            .iter()
            .filter_map(|origin| match *origin {
                FaceOrigin::Face { operand: 0, face } if facing_out_on(uncut, face, plane, tol) => Some(face),
                _ => None,
            })
            .collect();
        if own.is_empty() {
            continue;
        }
        let read = |body: &Body, face, nets: &mut usize| {
            face_region(body, face, plane, true, nets).ok_or_else(|| "a coplanar section face has an outline that cannot be read exactly".to_owned())
        };
        let cap = read(section, index, &mut section_nets)?;
        let walls = own.into_iter().map(|face| read(uncut, face, &mut uncut_nets)).collect::<Result<Vec<_>, _>>()?;
        let material =
            solidcraft_kernel::planar_regions_boolean(std::slice::from_ref(&cap), &walls, solidcraft_kernel::BoolOp::Cut, tol.clamp(1e-9, 1.0))
                .map_err(|e| format!("the original wall could not be separated from the cut face: {e}"))?;
        // After trimming, each edge either follows the cap's boundary (already drawn by HLR)
        // or separates cut material from the coincident wall inside the cap.
        let wall_edges = material
            .iter()
            .flat_map(Region2::loops)
            .flat_map(|l| &l.segs)
            .filter(|edge| {
                let mid = edge.point_at(0.5);
                !cap.loops().flat_map(|l| &l.segs).any(|s| s.point_at(s.closest_param(mid)).dist(mid) <= tol)
            })
            .copied()
            .collect();
        parts.insert(index, CoplanarFace { plane: *plane, material, wall_edges });
    }
    Ok(parts)
}

/// Whether face `index` of a section came from the cut alone: from the half-space box and from no
/// face of the body. A face of the body's own that lies on the plane (where two parts meet) came
/// from the body too: the boolean joins a face found lying on another into that face's origins.
fn made_by_cut(history: &History, index: usize) -> bool {
    let from_cutter = |origin: &FaceOrigin| matches!(origin, FaceOrigin::Face { operand: CUTTER, .. });
    history.faces.get(index).is_some_and(|face| !face.origins.is_empty() && face.origins.iter().all(from_cutter))
}

/// A face's rings on the view's plane as a region, each turned the region's way: the outline, the
/// ring round the others, is the one with the largest area, and the others are holes. The record
/// tells them apart by orientation, not order (truck lists some holes first), and the view's plane
/// may see the face from behind. `None` for no rings.
fn region(mut rings: Vec<Loop2>) -> Option<Region2> {
    let area = |ring: &Loop2| ring.signed_area().abs();
    let outline = rings.iter().enumerate().max_by(|(_, a), (_, b)| area(a).total_cmp(&area(b))).map(|(at, _)| at)?;
    let outer = rings.remove(outline).ccw();
    Some(Region2 { outer, holes: rings.into_iter().map(|h| h.ccw().reversed()).collect() })
}

/// A piece of an edge as segments: itself, or a free-form curve of several spans as a polyline
/// through points along it (hatching only needs the outline drawn to within a line's width).
pub(super) fn piece_segs(piece: &PlanarPiece, exact: bool) -> Option<Vec<Seg2>> {
    match piece {
        PlanarPiece::Seg(s) => Some(vec![*s]),
        PlanarPiece::Spline(s) => {
            let degree = u8::try_from(s.degree).ok()?;
            let nurbs = solidcraft_sketch::Nurbs { knots: s.knots.clone(), weights: s.weights.clone() };
            if exact {
                return nurbs.segs(&s.points, degree);
            }
            let n = (s.points.len() * SPLINE_SAMPLES).clamp(2, MAX_SPLINE_SAMPLES);
            let points: Vec<Vec2> = (0..=n).map(|i| nurbs.point(&s.points, degree, i as f64 / n as f64)).collect::<Option<_>>()?;
            Some(points.windows(2).filter_map(|w| Some(Seg2::Line { a: *w.first()?, b: *w.get(1)? })).collect())
        }
    }
}

/// `region` through the paper map `map`, flattening any arc whose centre or radius lies past the
/// paper scene's coordinate bound into chords (#34580).
fn similar(region: &Region2, map: &Similarity2) -> Region2 {
    let ring = |l: &Loop2| Loop2 {
        segs: l
            .segs
            .iter()
            .flat_map(|s| {
                let s = s.similar(map);
                if super::lines::paper_arc_fits(&s) {
                    vec![s]
                } else {
                    let mut chords = Vec::new();
                    super::lines::flatten_paper_arc(s, OUTLINE_MM, &mut chords);
                    chords
                }
            })
            .collect(),
    };
    Region2 { outer: ring(&region.outer), holes: region.holes.iter().map(ring).collect() }
}

/// `regions`' outlines as segments on z = 0, for the screen's rule.
fn outline(regions: &[Region2]) -> Vec<(Vec3, Vec3)> {
    let flat = |p: &Vec2| Vec3::new(p.x, p.y, 0.0);
    let rings = regions.iter().flat_map(|r| r.loops()).map(|l| l.polyline(OUTLINE_MM));
    rings.flat_map(|ring| ring.edges().map(|(a, b)| (flat(a), flat(b))).collect::<Vec<_>>()).collect()
}

#[cfg(test)]
mod tests {
    use solidcraft_kernel::history::{Change, FaceProv};
    use solidcraft_kernel::{BoolOp, boolean, box_solid, half_space};

    use super::*;

    /// A rational spline with a knot span a millionth of its length, a loop 30 mm high there: the run
    /// goes round it, and says how far it leaves the curve at most.
    #[test]
    fn an_edges_run_follows_a_short_knot_span() {
        let at = |x: f64, y: f64| Vec2::new(x, y);
        let spline = solidcraft_kernel::PlanarSpline {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 0.5, 0.5, 0.500_001, 0.500_001, 1.0, 1.0, 1.0],
            points: vec![at(0.0, 0.0), at(5.0, 1.0), at(10.0, 0.0), at(15.0, 40.0), at(20.0, 0.0), at(25.0, 1.0), at(30.0, 0.0)],
            weights: vec![1.0, 2.0, 1.0, 3.0, 1.0, 2.0, 1.0],
        };
        // Read as conics it is exact; raised off them by one weight it has no pieces of its own.
        let raised = solidcraft_kernel::PlanarSpline {
            degree: 3,
            knots: vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 0.500_001, 0.500_001, 0.500_001, 1.0, 1.0, 1.0, 1.0],
            points: vec![
                at(0.0, 0.0),
                at(3.0, 1.0),
                at(7.0, 1.0),
                at(10.0, 0.0),
                at(13.0, 40.0),
                at(17.0, 40.0),
                at(20.0, 0.0),
                at(23.0, 1.0),
                at(27.0, 1.0),
                at(30.0, 0.0),
            ],
            weights: vec![1.0, 2.0, 1.0, 1.0, 3.0, 1.0, 1.0, 2.0, 1.0, 1.0],
        };
        let high = |run: &EdgeRun| run.segs.iter().fold(Aabb2::EMPTY, |all, seg| all.union(&seg.bounds())).max.y;
        let exact = edge_run(&[PlanarPiece::Spline(spline)], 0.01).unwrap();
        assert!(exact.sampled_mm.is_none() && (high(&exact) - 30.0).abs() < 1e-6, "{exact:?}");
        let run = edge_run(&[PlanarPiece::Spline(raised)], 0.01).unwrap();
        let left = run.sampled_mm.unwrap();
        assert!(left > 0.0 && left <= 0.01, "{left}");
        assert!(high(&run) > 30.0, "{}", high(&run));
        assert!(run.segs.windows(2).all(|w| w[0].end().dist(w[1].start()) < 1e-9), "one run");
    }

    #[test]
    fn thin_section_hatches_cross_strips_and_small_islands() {
        let region = |x, y, w, h| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x, y), Vec2::new(x + w, y), Vec2::new(x + w, y + h), Vec2::new(x, y + h)]),
            holes: Vec::new(),
        };
        let strip = region(0.0, 0.0, 0.8, 18.0);
        let island = region(7.0, 1.0, 0.35, 0.35);
        assert!(thin(&strip, 2.5) && thin(&island, 2.5));
        let lines = thin_face_lines(&[strip, island], std::f64::consts::FRAC_PI_4, 2.5, EPS).unwrap();
        assert!(lines.iter().filter(|s| s.start().x < 1.0).count() >= 4);
        assert!(lines.iter().any(|s| s.start().x > 6.9 && s.end().x > 6.9));
        assert!(lines.iter().all(|s| s.start().dist(s.end()) > EPS));
    }

    #[test]
    fn thin_section_hatches_close_only_tolerated_outer_and_hole_gaps() {
        let face = |outer_gap, hole_gap| {
            let ring = |x: f64, y: f64, gap: f64| {
                let mut ring = Loop2::polygon(&[Vec2::new(-x, -y), Vec2::new(x, -y), Vec2::new(x, y), Vec2::new(-x, y)]);
                ring.segs[3] = Seg2::Line { a: Vec2::new(-x, y), b: Vec2::new(-x, -y + gap) };
                ring
            };
            Region2 { outer: ring(5.0, 0.5, outer_gap), holes: vec![ring(2.0, 0.25, hole_gap).reversed()] }
        };
        let lines = thin_face_lines(&[face(4.8e-5, 4.8e-5)], 0.0, 2.5, 5e-5).unwrap();
        // The only member at this spacing is y = 0. It crosses material on [-5,-2] and [2,5].
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().any(|s| (s.start().x + 5.0).abs() < EPS && (s.end().x + 2.0).abs() < EPS));
        assert!(lines.iter().any(|s| (s.start().x - 2.0).abs() < EPS && (s.end().x - 5.0).abs() < EPS));
        for open in [face(5.1e-5, 0.0), face(0.0, 5.1e-5)] {
            let why = thin_face_lines(&[open], 0.0, 2.5, 5e-5).unwrap_err();
            assert!(why.contains("projection tolerance"));
        }
    }

    #[test]
    fn thin_section_hatches_keep_the_exact_annular_gap() {
        // At 0.05 mm flattening, the 11-gon for R=1.03 has apothem 1.03 cos(pi/11)
        // below the hole's R=1.00. Its left edge crosses the 10-gon's left vertex.
        for seam in [0.0, 0.3] {
            let annulus =
                Region2 { outer: Loop2::circle_from(Vec2::ZERO, 1.03, seam), holes: vec![Loop2::circle_from(Vec2::ZERO, 1.0, seam).reversed()] };
            assert!(thin(&annulus, 2.5));
            let lines = thin_face_lines(&[annulus], 0.0, 2.5, EPS).unwrap();
            assert_eq!(lines.len(), 2);
            assert!(lines.iter().any(|s| (s.start().x + 1.03).abs() < EPS && (s.end().x + 1.0).abs() < EPS));
            assert!(lines.iter().any(|s| (s.start().x - 1.0).abs() < EPS && (s.end().x - 1.03).abs() < EPS));
        }
    }

    #[test]
    fn thin_section_hatches_recognise_only_a_single_continuous_turn() {
        use std::f64::consts::{FRAC_PI_2, PI, TAU};

        let arc = |radius, start, sweep| Seg2::Arc { center: Vec2::ZERO, radius, start, sweep };
        let half = |radius| Loop2 { segs: vec![arc(radius, 0.0, PI), arc(radius, PI, PI)] };
        let quarters = Loop2 { segs: (0..4).map(|i| arc(1.03, 0.3 + f64::from(i) * FRAC_PI_2, FRAC_PI_2)).collect() };
        for outer in [half(1.03), quarters] {
            let annulus = Region2 { outer, holes: vec![half(1.0).reversed()] };
            let lines = thin_face_lines(&[annulus], 0.0, 2.5, EPS).unwrap();
            assert_eq!(lines.len(), 2);
            assert!(lines.iter().any(|s| (s.start().x + 1.03).abs() < EPS && (s.end().x + 1.0).abs() < EPS));
            assert!(lines.iter().any(|s| (s.start().x - 1.0).abs() < EPS && (s.end().x - 1.03).abs() < EPS));
        }

        let first = arc(1.0, 0.0, PI);
        for other in [
            first,
            arc(1.0, PI, -PI),
            arc(1.0, PI, PI + TAU),
            arc(1.0, PI, PI - 1e-6),
            arc(1.0 + 1e-12, PI, PI),
            Seg2::Arc { center: Vec2::new(1e-12, 0.0), radius: 1.0, start: PI, sweep: PI },
            Seg2::Line { a: first.end(), b: first.start() },
        ] {
            assert!(full_circle(&Loop2 { segs: vec![first, other] }).is_none(), "{other:?}");
        }
        let twice = Loop2 { segs: half(1.0).segs.repeat(2) };
        assert!(full_circle(&twice).is_none());
    }

    #[test]
    fn a_solid_hatch_closes_only_gaps_within_the_projection_tolerance() {
        let gap = 4.8e-5;
        let a = Vec2::ZERO;
        let b = Vec2::new(10.0, 0.0);
        let c = Vec2::new(10.0, 1.0);
        let open = Loop2 {
            segs: vec![Seg2::Line { a, b }, Seg2::Line { a: b + Vec2::new(0.0, gap / 2.0), b: c }, Seg2::Line { a: c, b: a + Vec2::new(gap, 0.0) }],
        };
        let mut closed = open.clone();
        close_fill_loop(&mut closed, 5e-5);
        assert!(closed.is_closed(EPS));
        assert_eq!(closed.segs.len(), 5, "join both gaps, including the last to the first");

        let mut refused = open.clone();
        close_fill_loop(&mut refused, 4e-5);
        assert_eq!(refused, open);
        assert!(!refused.is_closed(EPS));
    }

    /// A face whose record lists its hole first (truck does; the record tells the loops apart by
    /// orientation, not order), seen from either side: the region is the 10 mm square less the
    /// Ø4 hole, its outline the square's ring.
    #[test]
    fn a_face_whose_hole_comes_first_keeps_its_outline() {
        let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]);
        let hole = Loop2::circle(Vec2::new(5.0, 5.0), 2.0).reversed();
        for (outline, hole) in [(square.clone(), hole.clone()), (square.reversed(), hole.reversed())] {
            let region = region(vec![hole, outline]).unwrap();
            assert!((region.outer.signed_area() - 100.0).abs() < 1e-9, "{region:?}");
            assert_eq!(region.holes.len(), 1, "{region:?}");
            assert!((region.holes[0].signed_area() + 4.0 * std::f64::consts::PI).abs() < 1e-9, "{region:?}");
        }
    }

    /// A face on the plane is the cut's when every face it came from is the half-space box's: the cap
    /// alone, not a part's own face found lying on the cap (whose origins name both).
    #[test]
    fn a_face_is_the_cuts_when_all_its_origins_are_the_boxs() {
        let face = |origins: Vec<FaceOrigin>, change| FaceProv { origins, change };
        let (own, cap) = (FaceOrigin::Face { operand: 0, face: 3 }, FaceOrigin::Face { operand: CUTTER, face: 0 });
        let history = History {
            operands: 2,
            faces: vec![
                face(vec![cap], Change::Modified),
                face(vec![own, cap], Change::Merged),
                face(vec![own], Change::Kept),
                face(vec![], Change::Generated),
            ],
            edges: vec![],
        };
        let made: Vec<bool> = (0..5).map(|index| made_by_cut(&history, index)).collect();
        assert_eq!(made, [true, false, false, false, false]);
    }

    /// Which faces a section takes as cut, by the uncut body: none of a block only touching the plane
    /// from the kept side; by the cut's history for a section that kept one; without history, every
    /// face on the plane for a block cut through, and the same in doubt for a stepped block whose step
    /// lies on the plane. The plane is x = 0, keeping x ≥ 0.
    #[test]
    fn a_section_tells_its_cut_faces_by_the_uncut_body() {
        let plane = Plane::from_normal(Vec3::ZERO, Vec3::X).unwrap();
        let block = |x0: f64, x1: f64, z1: f64| box_solid(Vec3::new(x0, 0.0, 0.0), Vec3::new(x1, 10.0, z1)).unwrap();
        // A body with no history over a body and a box stands for a section that kept none.
        let untraced = block(0.0, 10.0, 10.0);
        assert!(traced(&untraced).is_none());
        assert_eq!(cut_faces(&block(0.0, 10.0, 10.0), &untraced, &[plane]), None, "touching from the kept side");
        let through = block(-10.0, 10.0, 10.0);
        assert_eq!(cut_faces(&through, &untraced, &[plane]), Some(CutFaces::All));
        let (kept, _) = half_space(&through, &plane, true).unwrap();
        assert_eq!(cut_faces(&through, &kept.unwrap(), &[plane]), Some(CutFaces::Traced));
        // A step at x = 0: the part below z = 5 crosses the plane, the face above it lies on it.
        let stepped = boolean(&block(-10.0, 10.0, 5.0), &block(0.0, 10.0, 10.0), BoolOp::Union).unwrap().unwrap();
        assert_eq!(cut_faces(&stepped, &untraced, &[plane]), Some(CutFaces::InDoubt));
        // In doubt, the faces on the plane are hatched as before: the section's face there.
        let faces = faces_on(&untraced, CutFaces::InDoubt, &[plane], &plane).unwrap();
        assert!(faces.len() == 1 && (faces[0].area() - 100.0).abs() < 1e-9, "{faces:?}");
    }

    /// Parallel hatching across many cut bodies (both hatched and solid-filled thin parts)
    /// matches serial execution in exact body order, angles, spacings, regions and strokes.
    #[test]
    fn parallel_hatches_match_serial_across_many_cut_bodies() {
        use std::sync::Arc;

        use solidcraft_doc::drawing::cutting_line::{ArrowSide, CuttingLine, SectionKind};
        use solidcraft_doc::{ModelBody, ModelState};
        use solidcraft_geom::drawing_view::NamedView;

        use crate::drawing_view::Shown;

        let parent = NamedView::Front.basis();
        let line = CuttingLine::new(SectionKind::Full, vec![Vec2::new(-10.0, 10.0), Vec2::new(320.0, 10.0)], ArrowSide::Left).unwrap();
        let mut cut = Cut { parent, line, hatch_thin_faces: false, faces_only: None };
        let plane = cut.line.planes(&cut.parent).unwrap().into_iter().next().unwrap();

        let mut model_bodies = Vec::new();
        let mut shown_bodies = Vec::new();
        let mut cut_map = BTreeMap::new();
        for i in 0..10 {
            let x0 = (i * 30) as f64;
            // The three 0.8 mm strips are filled by default. The other seven are always hatched.
            let width = if i % 4 == 0 { 0.8 } else { 20.0 };
            let raw = box_solid(Vec3::new(x0, 0.0, 0.0), Vec3::new(x0 + width, 20.0, 20.0)).unwrap();
            let (kept, _) = half_space(&raw, &plane, true).unwrap();
            let section = kept.unwrap();
            let telling = cut_faces(&raw, &section, std::slice::from_ref(&plane)).unwrap();
            let name = format!("Part {i}");
            model_bodies.push(ModelBody::new(name.clone(), section, i as u64 + 1));
            shown_bodies.push(Shown { index: i, path: Vec::new(), body: name, reference: false, edgeless: false });
            cut_map.insert(i, telling);
        }
        let mut state = ModelState::default();
        state.bodies = model_bodies.into();
        let state = Arc::new(state);
        let set = ShownSet {
            state,
            bodies: shown_bodies,
            uncut: None,
            uncut_placements: Vec::new(),
            closed: None,
            cut: cut_map,
            section_edges: BTreeMap::new(),
            part_names: Default::default(),
        };
        let frame = ViewFrame::new(plane, "1:1".parse().unwrap(), Vec2::new(150.0, 10.0), Vec2::new(200.0, 150.0)).unwrap();

        let parallel = hatches(&set, &cut, &frame, LineGroup::DEFAULT);

        // Serial reference matching the exact single-threaded algorithm.
        let (basis, map) = (frame.basis(), frame.paper_map());
        let mut serial = Hatching::default();
        let mut serial_faces: Vec<(usize, &str, Vec<Region2>)> = Vec::new();
        for (at, shown) in set.bodies.iter().enumerate() {
            let Some((body, telling)) = set.body(shown).filter(|_| !shown.reference).zip(set.cut.get(&shown.index)) else { continue };
            let faces = faces_on(&body.body, telling, std::slice::from_ref(&plane), &basis).unwrap();
            if faces.is_empty() {
                continue;
            }
            if *telling == CutFaces::InDoubt {
                serial.doubted.push((at, DOUBT.into()));
            }
            serial_faces.push((at, body.name.as_str(), faces.iter().map(|r| similar(r, &map)).collect()));
        }
        let outlines: Vec<Vec<(Vec3, Vec3)>> = serial_faces.iter().map(|(_, _, regions)| outline(regions)).collect();
        let parts: Vec<CutPart> = serial_faces.iter().zip(&outlines).map(|((_, name, _), segments)| CutPart { seed: seed(name), segments }).collect();
        let picked = pick(&parts, Vec3::Z);
        let base = SPACING_LINES * LineKind::Thin.width_mm(LineGroup::DEFAULT);
        for ((shown, _, regions), hatch) in serial_faces.into_iter().zip(picked) {
            let angle = if hatch.turned() { 3.0 * FRAC_PI_4 } else { FRAC_PI_4 };
            let spacing_mm = base * SPACINGS.get(hatch.colour()).copied().unwrap_or(1.0);
            let filled = regions.iter().all(|r| thin(r, spacing_mm));
            let strokes = if filled { Ok(Vec::new()) } else { lines_across(&regions, angle, spacing_mm, false) };
            match strokes {
                Ok(strokes) => serial.bodies.push(BodyHatch { shown, angle, spacing_mm, filled, regions, strokes }),
                Err(why) => serial.refused.push((shown, why)),
            }
        }

        assert_eq!(parallel, serial);
        assert_eq!(parallel.bodies.len() + parallel.refused.len(), 10);
        assert!(parallel.bodies.len() >= 8, "refused={:?}", parallel.refused);
        assert!(parallel.bodies.iter().any(|b| b.filled));
        assert!(parallel.bodies.iter().any(|b| !b.filled && !b.strokes.is_empty()));

        // Every long strip crosses the unshifted family. Its serial reference can use
        // ordinary clipping directly, independent of the thin-face phase selection.
        for body in serial.bodies.iter_mut().filter(|b| b.filled) {
            body.filled = false;
            body.strokes = lines_across(&body.regions, body.angle, body.spacing_mm, false).unwrap();
            assert!(!body.strokes.is_empty());
        }
        cut.hatch_thin_faces = true;
        let opted_in = hatches(&set, &cut, &frame, LineGroup::DEFAULT);
        assert_eq!(opted_in, serial);
        assert!(opted_in.bodies.iter().all(|b| !b.filled && !b.strokes.is_empty()));
    }

    /// Batched curved-wall normal lookups and cached cap planes in `part_names` map every
    /// through-hole cut edge on a multi-hole plate: cut straight across, to a round edge of its
    /// cylindrical wall, and cut through a row's axes, to the walls' silhouettes. Every outer
    /// side-wall cut edge maps to the part's edge.
    #[test]
    fn part_names_maps_curved_and_flat_cut_walls_on_a_multi_hole_plate() {
        let mut plate = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let mut tools = Vec::new();
        for ix in 0..4 {
            for iy in 0..3 {
                let cx = 10.0 + ix as f64 * 12.0;
                let cy = 8.0 + iy as f64 * 12.0;
                tools.push(solidcraft_kernel::cylinder(Vec3::new(cx, cy, -2.0), Vec3::Z, 2.0, 14.0).unwrap());
            }
        }
        let tool_refs: Vec<&Body> = tools.iter().collect();
        let holes = solidcraft_kernel::union_all(&tool_refs).unwrap();
        plate = boolean(&plate, &holes, BoolOp::Cut).unwrap().unwrap();
        let across = Plane::from_normal(Vec3::new(0.0, 0.0, 5.0), Vec3::Z).unwrap();
        let through = Plane::from_normal(Vec3::new(0.0, 8.0, 0.0), Vec3::Y).unwrap();
        let distinct = |named: &[usize]| named.iter().collect::<std::collections::BTreeSet<_>>().len();

        let [silhouettes, rounds, flats] = named_by_cut_edges(&plate, &across);
        assert!(silhouettes.is_empty(), "a hole cut straight across has no outline: {silhouettes:?}");
        assert!(rounds.len() >= 12, "expected at least 12 round hole cut edges, got {}", rounds.len());
        assert_eq!(distinct(&rounds), 12, "expected all 12 distinct cylindrical hole faces");
        assert_eq!(flats.len(), 4, "expected 4 outer side-wall cut edges");
        assert_eq!(distinct(&flats), 4, "expected 4 distinct outer wall part edges");

        let [silhouettes, rounds, _] = named_by_cut_edges(&plate, &through);
        assert_eq!(silhouettes.len(), 8, "expected two walls of each of the row's 4 holes");
        assert_eq!(distinct(&silhouettes), 4, "expected the row's 4 distinct cylindrical hole faces");
        assert!(rounds.is_empty(), "a hole cut through its axis shows no round edge there: {rounds:?}");
    }

    /// What the edges a cut of `plate` by `plane` makes name on the plate, each checked to be of its own
    /// wall: the curved walls named by their silhouette, the curved walls named by a round edge, and
    /// the flat walls' edges.
    fn named_by_cut_edges(plate: &Body, plane: &Plane) -> [Vec<usize>; 3] {
        let (kept, _) = half_space(plate, plane, true).unwrap();
        let section = kept.unwrap();

        let names = part_names(plate, &section).unwrap();
        let history = traced(&section).unwrap();
        let [mut silhouettes, mut rounds, mut flats] = [const { Vec::new() }; 3];
        for (edge, prov) in history.edges.iter().enumerate() {
            if prov.origins.iter().any(|o| matches!(o, EdgeOrigin::Edge { operand: 0, .. })) {
                continue;
            }
            let &[a, b] = prov.faces.as_slice() else { continue };
            let wall = match (made_by_cut(history, a), made_by_cut(history, b)) {
                (false, true) => a,
                (true, false) => b,
                _ => continue,
            };
            let expected_wall_face = history.faces[wall].origins.iter().find_map(|o| match o {
                FaceOrigin::Face { operand: 0, face } => Some(*face),
                _ => None,
            });
            match names.of(Source::Edge { edge, tangent: false }) {
                Some(Source::Silhouette { face }) => {
                    assert_eq!(Some(face), expected_wall_face, "cut edge {edge} mapped to wrong curved wall face");
                    assert!(plate.planar_face(face).is_none(), "expected cylindrical wall face {face}");
                    silhouettes.push(face);
                }
                Some(Source::Edge { edge: part_edge, .. }) => {
                    let wall_face = expected_wall_face.expect("the cut wall has an operand-0 face");
                    assert!(
                        plate
                            .topology()
                            .face_edge_loops(wall_face)
                            .is_some_and(|loops| loops.iter().flatten().any(|&(e, _)| e as usize == part_edge)),
                        "cut edge {edge} mapped to edge {part_edge} not on wall face {wall_face}"
                    );
                    if plate.planar_face(wall_face).is_some() {
                        flats.push(part_edge);
                    } else {
                        let circle = edge_circle(plate, part_edge).expect("a hole's round edge");
                        assert!((circle.radius - 2.0).abs() < 1e-9, "cut edge {edge} mapped to a circle of radius {}", circle.radius);
                        rounds.push(wall_face);
                    }
                }
                None => {}
            }
        }
        [silhouettes, rounds, flats]
    }

    /// A sectioned plate with many square through-holes maps every flat hole wall's cut line
    /// segment (and all four outer walls) to an edge of that exact wall face without scanning
    /// `history.edges` quadratically.
    #[test]
    fn part_names_maps_flat_wall_line_segments_on_a_multi_square_hole_plate() {
        let mut plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 50.0, 10.0)).unwrap();
        let mut tools = Vec::new();
        for ix in 0..4 {
            for iy in 0..3 {
                let x0 = 6.0 + ix as f64 * 12.0;
                let y0 = 6.0 + iy as f64 * 12.0;
                tools.push(box_solid(Vec3::new(x0, y0, -2.0), Vec3::new(x0 + 4.0, y0 + 4.0, 12.0)).unwrap());
            }
        }
        let tool_refs: Vec<&Body> = tools.iter().collect();
        let holes = solidcraft_kernel::union_all(&tool_refs).unwrap();
        plate = boolean(&plate, &holes, BoolOp::Cut).unwrap().unwrap();
        let plane = Plane::from_normal(Vec3::new(0.0, 0.0, 5.0), Vec3::Z).unwrap();
        let (kept, _) = half_space(&plate, &plane, true).unwrap();
        let section = kept.unwrap();

        let names = part_names(&plate, &section).unwrap();
        let history = traced(&section).unwrap();
        let mut flat_cut_edges = 0usize;
        let mut flat_wall_faces = std::collections::BTreeSet::new();
        let mut flat_part_edges = std::collections::BTreeSet::new();
        for (edge, prov) in history.edges.iter().enumerate() {
            if prov.origins.iter().any(|o| matches!(o, EdgeOrigin::Edge { operand: 0, .. })) {
                continue;
            }
            let &[a, b] = prov.faces.as_slice() else { continue };
            let wall = match (made_by_cut(history, a), made_by_cut(history, b)) {
                (false, true) => a,
                (true, false) => b,
                _ => continue,
            };
            let wall_face = history.faces[wall]
                .origins
                .iter()
                .find_map(|o| match o {
                    FaceOrigin::Face { operand: 0, face } => Some(*face),
                    _ => None,
                })
                .expect("flat cut wall has an operand-0 face");
            match names.of(Source::Edge { edge, tangent: false }) {
                Some(Source::Edge { edge: part_edge, .. }) => {
                    assert!(plate.planar_face(wall_face).is_some(), "expected planar wall face {wall_face}");
                    assert!(
                        plate
                            .topology()
                            .face_edge_loops(wall_face)
                            .is_some_and(|loops| loops.iter().flatten().any(|&(e, _)| e as usize == part_edge)),
                        "cut edge {edge} mapped to edge {part_edge} not on wall face {wall_face}"
                    );
                    flat_wall_faces.insert(wall_face);
                    flat_part_edges.insert(part_edge);
                    flat_cut_edges += 1;
                }
                other => panic!("expected Source::Edge for flat wall cut edge {edge} (wall {wall_face}), got {other:?}"),
            }
        }
        // 12 square holes * 4 flat walls + 4 outer walls = 52 flat side-wall cut line segments.
        assert_eq!(flat_cut_edges, 52, "expected 52 flat side-wall cut edges, got {flat_cut_edges}");
        assert_eq!(flat_wall_faces.len(), 52, "expected 52 distinct flat wall faces");
        assert_eq!(flat_part_edges.len(), 52, "expected 52 distinct flat wall part edges");
    }

    #[test]
    fn thin_eccentric_annulus_and_filleted_plate_holes_hatch_consistently() {
        // Outer circle R=10 at (0,0) and inner circle R=9.98 at (0.005,0): wall thickness
        // is 0.015 mm (< FLATTEN_MM = 0.05 mm). `circular_boundary` keeps both circles exact
        // and `thin_face_lines` hatches the eccentric annulus analytically with zero flattening.
        let eccentric = Region2 { outer: Loop2::circle(Vec2::ZERO, 10.0), holes: vec![Loop2::circle(Vec2::new(0.005, 0.0), 9.98).reversed()] };
        assert!(circular_boundary(&eccentric).is_some());
        let strokes = thin_face_lines(std::slice::from_ref(&eccentric), FRAC_PI_4, 2.5, EPS).expect("eccentric annulus must hatch analytically");
        assert!(!strokes.is_empty());

        // Filleted rectangle (straight sides + one R=5 corner arc at top-right):
        // the outer corner arc and both circular holes stay exact `Seg2::Arc`.
        let filleted_outer = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(40.0, 0.0) },
                Seg2::Line { a: Vec2::new(40.0, 0.0), b: Vec2::new(40.0, 35.0) },
                Seg2::Arc { center: Vec2::new(35.0, 35.0), radius: 5.0, start: 0.0, sweep: std::f64::consts::FRAC_PI_2 },
                Seg2::Line { a: Vec2::new(35.0, 40.0), b: Vec2::new(0.0, 40.0) },
                Seg2::Line { a: Vec2::new(0.0, 40.0), b: Vec2::new(0.0, 0.0) },
            ],
        };
        let filleted_plate = Region2 {
            outer: filleted_outer,
            holes: vec![Loop2::circle(Vec2::new(15.0, 15.0), 3.0).reversed(), Loop2::circle(Vec2::new(35.0, 35.0), 3.0).reversed()],
        };
        let converted = polygonal(&filleted_plate);
        assert!(converted.outer.segs.iter().any(|s| matches!(s, Seg2::Arc { .. })));
        assert!(matches!(converted.holes[0].segs.first(), Some(Seg2::Arc { .. })));
        assert!(matches!(converted.holes[1].segs.first(), Some(Seg2::Arc { .. })));
        let strokes = lines_across(std::slice::from_ref(&filleted_plate), FRAC_PI_4, 2.5, false)
            .expect("filleted plate with interior and corner-adjacent circular holes must hatch");
        assert!(!strokes.is_empty());

        // Spline/cubic outer still flattens only the cubic and any circular hole whose box meets it.
        let cubic_outer = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(40.0, 0.0) },
                Seg2::Cubic { p0: Vec2::new(40.0, 0.0), p1: Vec2::new(42.0, 13.0), p2: Vec2::new(42.0, 27.0), p3: Vec2::new(40.0, 40.0) },
                Seg2::Line { a: Vec2::new(40.0, 40.0), b: Vec2::new(0.0, 40.0) },
                Seg2::Line { a: Vec2::new(0.0, 40.0), b: Vec2::new(0.0, 0.0) },
            ],
        };
        let cubic_plate = Region2 {
            outer: cubic_outer,
            holes: vec![Loop2::circle(Vec2::new(15.0, 20.0), 3.0).reversed(), Loop2::circle(Vec2::new(38.6, 20.0), 1.5).reversed()],
        };
        let converted_cubic = polygonal(&cubic_plate);
        assert!(matches!(converted_cubic.holes[0].segs.first(), Some(Seg2::Arc { .. })));
        assert!(matches!(converted_cubic.holes[1].segs.first(), Some(Seg2::Line { .. })));
        let cubic_strokes =
            lines_across(std::slice::from_ref(&cubic_plate), FRAC_PI_4, 2.5, false).expect("cubic-sided plate with circular holes must hatch");
        assert!(!cubic_strokes.is_empty());
    }

    #[test]
    fn semicircle_wedge_and_slot_hatch_to_exact_arc_endpoints() {
        // Semicircle (R = 10, center = (0, 0), y >= 0): horizontal line at y = 5 ends at x = +/- sqrt(75).
        let semi = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: std::f64::consts::PI },
                    Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
                ],
            },
            holes: Vec::new(),
        };
        let strokes = lines_across(std::slice::from_ref(&semi), 0.0, 2.5, false).expect("semicircle must hatch analytically");
        let expected_x = 75.0_f64.sqrt();
        let exact_semi = strokes.iter().any(|s| match *s {
            Seg2::Line { a, b } => (a.y - 5.0).abs() < 1e-9 && (a.x + expected_x).abs() < 1e-9 && (b.x - expected_x).abs() < 1e-9,
            _ => false,
        });
        assert!(exact_semi, "expected semicircle stroke at y=5 to span [-sqrt(75), +sqrt(75)], got {strokes:?}");

        // 90-degree pie wedge (R = 10, first quadrant): horizontal line at y = 5 spans [0, sqrt(75)].
        let wedge = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a: Vec2::ZERO, b: Vec2::new(10.0, 0.0) },
                    Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: std::f64::consts::FRAC_PI_2 },
                    Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::ZERO },
                ],
            },
            holes: Vec::new(),
        };
        let wedge_strokes = lines_across(std::slice::from_ref(&wedge), 0.0, 2.5, false).expect("wedge must hatch analytically");
        let exact_wedge = wedge_strokes.iter().any(|s| match *s {
            Seg2::Line { a, b } => (a.y - 5.0).abs() < 1e-9 && a.x.abs() < 1e-9 && (b.x - expected_x).abs() < 1e-9,
            _ => false,
        });
        assert!(exact_wedge, "expected wedge stroke at y=5 to span [0, sqrt(75)], got {wedge_strokes:?}");
    }

    #[test]
    fn perforated_sheet_with_500_circular_holes_hatches_to_exact_circle_endpoints() {
        // 20 x 25 = 500 circular holes (R = 3 mm, 10 mm pitch) exceeds the ~455-hole
        // ceiling of 18-gon flattening (500 * 18 = 9,000 > MAX_INPUT_PIECES = 8,192).
        let mut holes = Vec::with_capacity(500);
        for row in 0..25 {
            for col in 0..20 {
                let c = Vec2::new(10.0 + f64::from(col) * 10.0, 10.0 + f64::from(row) * 10.0);
                holes.push(Loop2::circle(c, 3.0).reversed());
            }
        }
        let plate =
            Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(210.0, 0.0), Vec2::new(210.0, 260.0), Vec2::new(0.0, 260.0)]), holes };
        let strokes =
            lines_across(std::slice::from_ref(&plate), 0.0, 2.5, false).expect("500-hole perforated sheet must hatch through drawing_view_hatch");
        // Each of the 25 rows is crossed by 3 horizontal lines (y_c - 2.5, y_c, y_c + 2.5),
        // each crossing 20 holes -> 21 strokes per crossing line, plus uncrossed lines.
        assert!(strokes.len() > 1500, "expected >1500 clipped strokes, got {}", strokes.len());
        // Line y = 12.5 lies 2.5 mm above row 0's centres (y_c = 10.0, R = 3.0), so the
        // first hole at (10.0, 10.0) cuts it at x = 10.0 - sqrt(3.0^2 - 2.5^2) = 10.0 - sqrt(2.75).
        let expected_x = 10.0 - (3.0_f64 * 3.0 - 2.5 * 2.5).sqrt();
        let hits_exact_circle = strokes.iter().any(|seg| match *seg {
            Seg2::Line { a, b } => (a.y - 12.5).abs() < 1e-9 && (b.y - 12.5).abs() < 1e-9 && (b.x - expected_x).abs() < 1e-9,
            _ => false,
        });
        assert!(hits_exact_circle, "expected a horizontal hatch stroke at y=12.5 ending on the exact circle at x={expected_x}");

        // Circular outer with a polygonal (rectangular) hole falls back cleanly to polygonal().
        let circ_with_rect_hole = Region2 {
            outer: Loop2::circle(Vec2::ZERO, 20.0),
            holes: vec![Loop2::polygon(&[Vec2::new(-5.0, -5.0), Vec2::new(-5.0, 5.0), Vec2::new(5.0, 5.0), Vec2::new(5.0, -5.0)])],
        };
        assert!(circular_boundary(&circ_with_rect_hole).is_none());
        let mixed_strokes = lines_across(std::slice::from_ref(&circ_with_rect_hole), FRAC_PI_4, 2.5, false)
            .expect("circular outer with polygonal hole must hatch cleanly");
        assert!(!mixed_strokes.is_empty());

        // Partial-arc D-shaped hole close to a cubic outer edge must also be flattened
        // when its box meets the flattened outer cubic, so the cubic chord cannot cross
        // a retained hole arc.
        let cubic_with_d_hole = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(40.0, 0.0) },
                    Seg2::Cubic { p0: Vec2::new(40.0, 0.0), p1: Vec2::new(42.0, 13.0), p2: Vec2::new(42.0, 27.0), p3: Vec2::new(40.0, 40.0) },
                    Seg2::Line { a: Vec2::new(40.0, 40.0), b: Vec2::new(0.0, 40.0) },
                    Seg2::Line { a: Vec2::new(0.0, 40.0), b: Vec2::new(0.0, 0.0) },
                ],
            },
            holes: vec![Loop2 {
                segs: vec![
                    Seg2::Arc { center: Vec2::new(38.44, 16.6), radius: 3.0, start: -std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::PI },
                    Seg2::Line { a: Vec2::new(38.44, 19.6), b: Vec2::new(38.44, 13.6) },
                ],
            }],
        };
        let d_strokes = lines_across(std::slice::from_ref(&cubic_with_d_hole), FRAC_PI_4, 2.5, false)
            .expect("cubic outer with near-boundary D-shaped hole must hatch without crossing");
        assert!(!d_strokes.is_empty());
    }

    #[test]
    fn round_plate_with_half_round_hole_and_slotted_plate_hatch_with_verified_strokes() {
        use std::f64::consts::{FRAC_PI_2, PI};

        // Plate 1: Round plate R=55 at (55, 55) with a half-round hole R=6 at (52, 52),
        // arc from (58, 52) over (52, 58) to (46, 52), closed by straight line y = 52.
        let round_plate = Region2 {
            outer: Loop2::circle(Vec2::new(55.0, 55.0), 55.0),
            holes: vec![Loop2 {
                segs: vec![
                    Seg2::Arc { center: Vec2::new(52.0, 52.0), radius: 6.0, start: 0.0, sweep: PI },
                    Seg2::Line { a: Vec2::new(46.0, 52.0), b: Vec2::new(58.0, 52.0) },
                ],
            }],
        };
        let outer_c = Vec2::new(55.0, 55.0);
        let hole_c = Vec2::new(52.0, 52.0);
        for angle in [FRAC_PI_4, 3.0 * FRAC_PI_4] {
            for spacing in [1.5, 2.5, 4.0] {
                let strokes =
                    lines_across(std::slice::from_ref(&round_plate), angle, spacing, true).expect("round plate with half-round hole must hatch");
                assert!(strokes.len() >= 25, "expected >=25 strokes at angle={angle} spacing={spacing}, got {}", strokes.len());
                let mut hit_hole_arc = 0usize;
                let mut hit_hole_flat = 0usize;
                for seg in &strokes {
                    let Seg2::Line { a, b } = *seg else { panic!("expected line stroke") };
                    let mid = (a + b) * 0.5;
                    assert!(mid.dist(outer_c) <= 55.0 + 1e-9, "stroke midpoint {mid:?} outside round plate");
                    let inside_half_round = mid.y > 52.0 + 1e-9 && mid.dist(hole_c) < 6.0 - 1e-9;
                    assert!(!inside_half_round, "stroke midpoint {mid:?} entered half-round hole");
                    for pt in [a, b] {
                        let on_outer = (pt.dist(outer_c) - 55.0).abs() <= 1e-6;
                        let on_arc = pt.y >= 52.0 - 1e-6 && (pt.dist(hole_c) - 6.0).abs() <= 1e-6;
                        let on_flat = (pt.y - 52.0).abs() <= 1e-6 && pt.x >= 46.0 - 1e-6 && pt.x <= 58.0 + 1e-6;
                        assert!(on_outer || on_arc || on_flat, "stroke endpoint {pt:?} not on exact plate or half-round hole boundary");
                        if on_arc && !on_flat {
                            hit_hole_arc += 1;
                        }
                        if on_flat && !on_arc {
                            hit_hole_flat += 1;
                        }
                    }
                }
                assert!(hit_hole_arc > 0 && hit_hole_flat > 0, "expected strokes to terminate on both arc and flat sides of half-round hole");
            }
        }

        // Plate 2: 110 x 90 mm plate with a slot: two semicircles R=2 about (30, 72) and (34, 72),
        // joined by y = 70 and y = 74.
        let slotted_plate = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(110.0, 0.0), Vec2::new(110.0, 90.0), Vec2::new(0.0, 90.0)]),
            holes: vec![Loop2 {
                segs: vec![
                    Seg2::Line { a: Vec2::new(30.0, 74.0), b: Vec2::new(34.0, 74.0) },
                    Seg2::Arc { center: Vec2::new(34.0, 72.0), radius: 2.0, start: FRAC_PI_2, sweep: -PI },
                    Seg2::Line { a: Vec2::new(34.0, 70.0), b: Vec2::new(30.0, 70.0) },
                    Seg2::Arc { center: Vec2::new(30.0, 72.0), radius: 2.0, start: -FRAC_PI_2, sweep: -PI },
                ],
            }],
        };
        let slot_dist = |pt: Vec2| {
            let clamped_x = pt.x.clamp(30.0, 34.0);
            pt.dist(Vec2::new(clamped_x, 72.0))
        };
        for angle in [FRAC_PI_4, 3.0 * FRAC_PI_4] {
            for spacing in [1.5, 2.5, 4.0] {
                let strokes = lines_across(std::slice::from_ref(&slotted_plate), angle, spacing, true).expect("slotted plate must hatch");
                assert!(strokes.len() >= 30, "expected >=30 strokes at angle={angle} spacing={spacing}, got {}", strokes.len());
                let mut hit_slot = 0usize;
                for seg in &strokes {
                    let Seg2::Line { a, b } = *seg else { panic!("expected line stroke") };
                    let mid = (a + b) * 0.5;
                    assert!(mid.x > 0.0 && mid.x < 110.0 && mid.y > 0.0 && mid.y < 90.0, "stroke midpoint {mid:?} outside plate");
                    assert!(slot_dist(mid) > 2.0 - 1e-6, "stroke midpoint {mid:?} entered slot hole");
                    for pt in [a, b] {
                        let on_outer = pt.x.abs() <= 1e-6 || (pt.x - 110.0).abs() <= 1e-6 || pt.y.abs() <= 1e-6 || (pt.y - 90.0).abs() <= 1e-6;
                        let on_slot = (slot_dist(pt) - 2.0).abs() <= 1e-6;
                        assert!(on_outer || on_slot, "stroke endpoint {pt:?} not on exact outer rectangle or slot boundary");
                        if on_slot {
                            hit_slot += 1;
                        }
                    }
                }
                assert!(hit_slot >= 2, "expected strokes to split cleanly on slot boundary at angle={angle} spacing={spacing}");
            }
        }
    }

    #[test]
    fn round_plate_half_round_hole_and_slotted_plate_3d_sections_hatch() {
        use serde_json::json;
        let mut s = crate::Session::default();
        for (cmd, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "Plate1"})),
            ("sketch.circle.center", json!({"center": [55, 55], "radius": 55, "connect": false})),
            ("sketch.arc.center_point", json!({"center": [52, 52], "start": [58, 52], "sweep": 180, "connect": false})),
            ("sketch.line", json!({"points": [[46, 52], [58, 52]], "connect": false})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance": 10, "body_name": "Body1", "profiles": [{"point": [20, 55]}]})),
            ("drawing.create", json!({"name": "D1", "standard_views": false})),
        ] {
            s.execute(cmd, &params).unwrap_or_else(|e| panic!("{cmd} failed: {e}"));
        }
        let base = s.execute("drawing.view.base", &json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1"})).unwrap();
        let base_id = base["view"].as_str().unwrap();
        s.execute("drawing.view.section", &json!({"parent": base_id, "line": {"kind": "full", "points": [[-5, 5], [115, 5]], "arrows": "right"}}))
            .unwrap();
        let exp = s.execute("drawing.export", &json!({"sheet": "Sheet 1", "format": "svg"})).unwrap();
        let views = exp["views"].as_array().expect("views array");
        let sec = views.iter().find(|v| v.get("hatches").is_some()).expect("Plate 1 section view must hatch");
        let strokes = sec["hatches"][0]["strokes"].as_u64().unwrap_or(0);
        assert!(strokes >= 50, "expected >=50 hatch strokes on Plate 1, got {strokes}");

        let mut s2 = crate::Session::default();
        for (cmd, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "Plate2"})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [110, 90]})),
            ("sketch.slot.center_point", json!({"center": [32, 72], "end": [34, 72], "width": 4, "connect": false})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance": 10, "body_name": "A", "profiles": [{"point": [10, 10]}]})),
            ("drawing.create", json!({"name": "D2", "standard_views": false})),
        ] {
            s2.execute(cmd, &params).unwrap_or_else(|e| panic!("{cmd} failed: {e}"));
        }
        let base2 = s2.execute("drawing.view.base", &json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1"})).unwrap();
        let base_id2 = base2["view"].as_str().unwrap();
        s2.execute("drawing.view.section", &json!({"parent": base_id2, "line": {"kind": "full", "points": [[-5, 5], [115, 5]], "arrows": "left"}}))
            .unwrap();
        let exp2 = s2.execute("drawing.export", &json!({"sheet": "Sheet 1", "format": "svg"})).unwrap();
        let views2 = exp2["views"].as_array().expect("views array");
        let sec2 = views2.iter().find(|v| v.get("hatches").is_some()).expect("Plate 2 section view must hatch");
        let strokes2 = sec2["hatches"][0]["strokes"].as_u64().unwrap_or(0);
        assert!(strokes2 >= 50, "expected >=50 hatch strokes on Plate 2, got {strokes2}");
    }
}
