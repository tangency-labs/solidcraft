//! Convert to Sheet Metal (#6748): a body's faces as a sheet of panels, rolls
//! among them, laid out flat by `solidcraft-feature-sheet-metal`. No face is fixed: every face of the sheet
//! is a panel like any other, and the flat is drawn in the largest one's plane.
//!
//! Convert takes every face of the body, a solid's or a surface body's, less the faces the user
//! skips (or the faces picked, and every face a bend joins to them): each is a panel, however thin
//! the body. A thin plate converts to six panels parted by rips, never to one sheet; nothing about
//! the body's thickness is read. Its material is the rule's thickness on the faces' side the
//! conversion's `direction` says, and panels whose material would overlap (a thin block's two
//! sides, each the rule's thickness in) are refused, naming them: their folded pieces are
//! intersected exactly. So is a panel its rips leave no material (the mitres from its edges
//! passing each other), from the outline the development draws for it. A face the user picks to
//! engrave is no panel: its recess is kept on the panel round it, as deep as its floor lies
//! behind that panel's face. Recognize reads a body that is sheet metal already
//! (`SheetFaces::Sheet`): its larger side, every face of which has its other side one thickness
//! behind it, the shell's or the plate's own recesses and countersinks kept, from whichever side
//! they open. The sheet
//! is the rule's, as the tooling makes it: the rule's thickness, taken into the material from
//! that side whatever the body's, and its bends at the rule's radius (or, where the user keeps
//! them, each modelled bend at its own). A cylinder modelled between
//! two planes, its inside radius short of `ROLL_FROM` (10^0.7, about 5) thicknesses, is a bend at
//! the planes' virtual sharp; any other cylinder or cone is a roll that keeps its modeled radius,
//! joined by seams where the sheet runs on smoothly. Those thicknesses are the body's own where
//! Recognize reads one, else the rule's. Every sharp edge between two faces
//! of the sheet is cut open, half the rule's gap from the plane halfway between the two faces as
//! `sheet.convert` cuts it, unless the user picks it as a bend. A ring of bends and seams that
//! doesn't close (a tube's walls round to the first) is refused, naming its edges; one that does
//! (strips side by side between two panels, bent alike) lies flat as a tree of panels does. A
//! solid's material lies inside its faces, or outside them.
//!
//! No panel comes first, and nothing depends on which way a joint runs. Two bends standing on one
//! panel and meeting at a corner of it end where their tangent lines on it cross, with the
//! rule's corner relief: a notch; a round or a square relief, which belongs to the corner and is
//! cut from every piece of the flat it reaches; or a tear, the bends' ends running tight against
//! the plane of the rip that parts their other panels. A bend that a rip cuts beside ends where
//! its metal reaches the rip's plane, and a panel that runs on past a bend's end gets the rule's
//! bend relief there. A wall standing on part of another panel's edge bends only where it
//! stands. Two walls standing round an opening that meet at a corner of it (a collar's walls)
//! are cut on the corner's diagonal, as their flat needs (see `cut_opening_corners`): the panel
//! is slit along the corner's bisector, each bend ends at the slit's side, and each wall's end is
//! cut along that side's line; a note says what that takes off.
//!
//! Everything is read from the body's B-rep record, exactly: each face's surface and loops, each
//! edge's curve. Recognizing, a shell's or a plate's other side is, of the faces level with each
//! face and facing back at it, the one it meets first over the most of its area; what a hole of a
//! face opens onto (a hole through, a recess, a boss) is found by following the faces round it.
//! Converting, no face has another side. A roll's edges are read into its
//! chart at points, as lines where they run straight there and splines through the points
//! elsewhere. A roll that closes round its axis opens along its own seam.
//!
//! Not converted yet: a free-form face (its flat has no closed form, #15743), a sphere or a torus
//! (neither is developable), a bend on the edge of a roll, and a shell's face that meets the
//! sheet at a sharp edge but is not a plane (it is left out).

use cad_geom::bend_clearance::{BendSweep, Obstacle, clear_from, clear_start};
use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::topology::TopoLoop;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_feature_sheet_metal::{
    Anchor, Bend, Corner, CornerRelief, Cut, Datum, Development, Fold, Joint, JointKind, Lap, Panel, Query, Relief, Rigid2, Rigid3, Rip, Sheet,
    Surface, Tail, ZoneEnds, anchor_past_outer_sharp, curve_through, develop, fold, tear_slit,
};
use solidcraft_feature_sheet_metal::{DevelopError, JointRefusal, joint_words};
use solidcraft_kernel::api::record::brep::history::{Change, FaceOrigin};
use solidcraft_kernel::{Body, FaceSurface, KernelError, face_surface};

use crate::sheet::FlatWork;

use crate::sheet::{BendReliefShape, ReliefShape};
use crate::sheet_surface::{ConvertedEdge, ON_LINE, Piece, PieceSource, Pieces, RegionOrigins, Regions, charge_sources, entry, split_sources};
use crate::{DocError, ModelBody, Result};

/// Normals closer than this (radians) meet smoothly: the sheet runs on across their edge.
const SMOOTH: f64 = 1e-6;

/// The widest angle (radians) between the normals of a round and a face it runs into that can still
/// be a hair's miss (see `smooth` and `tangent` in [`read_surfaces`]).
const HAIR_TURN: f64 = 1e-2;

/// How far (mm) the line where a wide round would touch a wall, or another wide round, may lie from
/// the edge they share. A section drawn through points rounded to three decimals has each up to
/// 0.0007 mm off, and an arc through three such points misses its walls by up to 14 times that (a 30°
/// arc; less for a longer one).
const WIDE_MISS: f64 = 0.01;

/// A round, picked as a roll or of a sheet recognized, that meets a face at less than this (radians),
/// but not smoothly, was meant to run into it: refused, as the face would otherwise be left out of
/// the sheet.
const NEARLY: f64 = 0.1;

/// The rule's values Convert works with.
#[derive(Clone, Copy, Debug)]
pub struct ConvertRule {
    pub thickness: f64,
    pub k_factor: f64,
    pub bend_radius: f64,
    /// What a rip leaves between the panels it cuts apart.
    pub gap: f64,
    /// What is cut where two bends on one base meet at a corner of it, and how big.
    pub corner_relief: ReliefShape,
    pub corner_relief_size: f64,
    /// The bend relief where a bend ends beside more of its base: how wide along the bend, and
    /// how far inside the base's tangent line it is cut from.
    pub relief_width: f64,
    pub relief_depth: f64,
    /// The bend relief's shape.
    pub bend_relief: BendReliefShape,
}

/// What a sheet's bends end with (see [`settle`]): the gap a rip leaves between its panels, the
/// relief at a corner where two bends meet and its size, and the bend relief where a bend ends
/// beside more of its panel (how wide along the bend, and how far inside the panel's tangent
/// line it is cut from).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Reliefs {
    pub gap: f64,
    pub corner: CornerRelief,
    pub corner_size: f64,
    pub width: f64,
    pub depth: f64,
    /// The bend relief's shape: a sheet saved before it could be chosen cuts the slot.
    #[serde(default, skip_serializing_if = "BendReliefShape::is_rectangular")]
    pub shape: BendReliefShape,
}

impl Reliefs {
    pub fn of(rule: &ConvertRule) -> Reliefs {
        Reliefs {
            gap: rule.gap,
            corner: corner_relief(rule.corner_relief),
            corner_size: rule.corner_relief_size,
            width: rule.relief_width,
            depth: rule.relief_depth,
            shape: rule.bend_relief,
        }
    }

    /// The relief at a free end of a bend that a panel runs on past: the rule's bend relief, a
    /// slot `width` wide cut from `depth` inside the panel's tangent line. The joint holds it (see
    /// [`settle`]); a feature that ends a bend short of its edge cuts nothing itself.
    pub fn bend_end(&self) -> Relief {
        self.bend_end_as(self.shape)
    }

    /// The bend relief of `shape` at a free end of a bend that a panel runs on past (see
    /// [`Reliefs::bend_end`]): the slot, the slot with a round inner end, or nothing cut, so that
    /// the panel is torn from the bend along the end.
    pub fn bend_end_as(&self, shape: BendReliefShape) -> Relief {
        match shape {
            BendReliefShape::Rectangular => Relief::Slot { width: self.width, depth: self.depth },
            BendReliefShape::Obround => Relief::Obround { width: self.width, depth: self.depth },
            BendReliefShape::Tear => Relief::None,
        }
    }
}

/// A rule's corner relief as a sheet's corner has it.
pub fn corner_relief(shape: ReliefShape) -> CornerRelief {
    match shape {
        ReliefShape::Notch => CornerRelief::Notch,
        ReliefShape::Tear => CornerRelief::Tear,
        ReliefShape::Round => CornerRelief::Round,
        ReliefShape::Rectangular => CornerRelief::Square,
    }
}

/// A rip whose edge leaves a bend's end this near the bend's own way (the cosine between them)
/// carries on along the bend: both ways are exact, to a rounding.
const ALONGSIDE: f64 = 1.0 - 1e-9;

/// A rip runs away from a bend where the cosine between its way out of the corner and the bend's
/// own way from it is below minus this: a rip square to the bend does not, however it rounds.
const RUNS_AWAY: f64 = 1e-6;

/// How far (mm) the chords a panel's round edge is read by may stray from it, when a bend is kept
/// off the panel: as much is added to the gap.
const PANEL_CHORD: f64 = 0.01;

/// Relief sizes below this (mm) are not cut, as on a flanged sheet.
pub(crate) const MIN_RELIEF: f64 = 0.01;

/// A body converted to sheet metal: its sheet of panels and joints and their development, the body's face each panel
/// is and where that face puts the panel's frame in space, a point on the edge of each joint,
/// the sheet's thickness (a shell's own), and why any relief the rule asks for was not cut.
#[derive(Clone, Debug)]
pub struct SurfaceConversion {
    pub sheet: Sheet,
    pub development: Development,
    pub faces: Vec<usize>,
    pub places: Vec<Rigid3>,
    /// Where the body has each panel's face, where the sheet has some a hair off it: Recognize
    /// joined a round smoothly to walls it meets a hair off (#40049).
    pub drawn_places: Option<Vec<Rigid3>>,
    pub edges: Vec<Vec3>,
    pub thickness: f64,
    pub notes: Vec<String>,
    pub reliefs: Reliefs,
    /// The body's own thickness, where Recognize read one (a shell's or a plate's): its faces'
    /// recesses are read there and kept on the sheet, which takes the rule's. Convert reads none.
    pub own_thickness: Option<f64>,
    /// The engravings Convert keeps, of the faces the user picked to engrave: each a recess of its
    /// panel from the sheet's surface, as deep as its floor lies behind the panel's face.
    pub recesses: Vec<crate::Recess>,
    /// Each bend modelled with its radius: its joint and the inside radius the body has there.
    pub modelled_radii: Vec<(usize, f64)>,
    /// The widest gap (mm) the rule can have at the body's corners where two flanges stand apart
    /// and close, without cutting the body's flanges back: the least over those corners, where the
    /// body's flanges lie within it of the corner's mitre line (see [`solidcraft_feature_sheet_metal::flat::rip_gap_limit`]). None where
    /// no corner closed, or one's flanges are not straight-sided.
    pub own_gap: Option<f64>,
    /// Where Recognize cut flanges back, each as `at` shows it: the corners whose flanges stand
    /// closer than the rule's gap lets them.
    pub cut_corners: Vec<String>,
    /// The bend ends Recognize keeps where the body has them, set back from the corner they would
    /// close (see [`set_back_ends`]): the joint and the end, as [`SurfaceSheet::kept_ends`] has them.
    pub kept_ends: Vec<(usize, bool)>,
    /// Where the sheet leaves the body on purpose, beside those ends.
    pub(crate) departures: Departures,
    /// Whether walls round an opening were cut on its corners' diagonals, as a note says with the
    /// volume they gave up.
    pub diagonals: bool,
    /// The flat's pieces, cut once for both the flat and the folded solid.
    pieces: std::sync::OnceLock<Pieces>,
    origins: Vec<RegionOrigins>,
    seam_drills: Vec<SeamDrill>,
    /// Its bends end as near a corner as their neighbouring panels allow (see `settle`).
    pub(crate) panel_clearance: bool,
}

/// Where a recognized sheet leaves its body on purpose: at the body's sharp edges, which the sheet
/// bends at the rule's radius or cuts open. And where its kept bend ends stand (see
/// [`set_back_ends`]), where two flanges can meet though set back.
#[derive(Clone, Debug, Default)]
pub(crate) struct Departures {
    /// Each sharp edge, by points along it, whether it is an edge of a flange whose bend's end is
    /// kept, and how far from it its own bend or gap reaches. Their reliefs start within that.
    pub sharp: Vec<(Vec<Vec3>, bool, f64)>,
    /// Each kept end, on the bend's sharp, and how far from it that bend and its relief reach.
    pub kept: Vec<(Vec3, f64)>,
}

impl Departures {
    /// Of the sheet `model` with the bend ends `kept_ends`, its `sharp` edges by their joints. The
    /// `body` is so thick and has these inside radii modelled, by their joints: a bend reaches as
    /// far as the larger of the two takes it.
    fn of(
        model: &Sheet,
        places: &[Rigid3],
        kept_ends: &[(usize, bool)],
        sharp: Vec<(usize, Vec<Vec3>)>,
        reliefs: &Reliefs,
        body: (f64, &[(usize, f64)]),
    ) -> Departures {
        let t = model.thickness.max(body.0);
        let sides = |j: usize| model.joints.get(j).map(|x| [x.a.panel, x.b.panel]);
        let joints: BTreeSet<usize> = kept_ends.iter().map(|(j, _)| *j).collect();
        // The panel two such bends stand on is the plate between their flanges, no flange.
        let mut stands: BTreeMap<usize, usize> = BTreeMap::new();
        for panel in joints.iter().filter_map(|j| sides(*j)).flatten() {
            *stands.entry(panel).or_insert(0) += 1;
        }
        let flange = |panel: usize| stands.get(&panel) == Some(&1);
        let relief = [reliefs.width, reliefs.depth, reliefs.corner_size].into_iter().fold(0.0, f64::max);
        let own = |j: usize| {
            let bend = model.joints.get(j).map_or(0.0, |x| {
                let JointKind::Bend(b) = &x.kind else { return 0.0 };
                let radius = body.1.iter().filter(|(k, _)| *k == j).map(|(_, r)| *r).fold(b.radius, f64::max);
                Bend { radius, ..b.clone() }.setback(t)
            });
            bend + reliefs.gap.max(0.0) + t
        };
        let sharp = sharp.into_iter().map(|(j, points)| (points, sides(j).is_some_and(|s| s.into_iter().any(flange)), own(j))).collect();
        let kept = kept_ends
            .iter()
            .filter_map(|&(j, at_end)| {
                let joint = model.joints.get(j)?;
                let JointKind::Bend(bend) = &joint.kind else { return None };
                let along = if at_end { bend.length } else { 0.0 };
                Some((places.get(joint.a.panel)?.point((joint.a.origin + joint.a.dir * along).extend(0.0)), own(j) + relief))
            })
            .collect();
        Departures { sharp, kept }
    }
}

fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(DocError::Invalid(msg.into()))
}

fn at(p: Vec3) -> String {
    format!("({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)
}

/// What a face of the body is as a panel, and how its points map to the surface's parameters,
/// which run with `u x v` toward the material (opposite the face's outward normal).
#[derive(Clone, Copy, Debug)]
enum Shape {
    Plane { plane: Plane, out: Vec3 },
    Cylinder { origin: Vec3, axis: Vec3, e1: Vec3, e2: Vec3, radius: f64, inward: bool },
    Cone { apex: Vec3, axis: Vec3, e1: Vec3, e2: Vec3, half: f64, inward: bool },
}

impl Shape {
    /// Face `f`'s shape. A plane's outward normal, and whether a cylinder's or cone's material
    /// lies toward its axis, are the face's own side as its shell uses it (from the record, at a
    /// point of the face within `accept` mm); `flip` puts the material outside the body instead.
    fn of(b: &Body, q: &Query, f: usize, flip: bool, accept: f64) -> std::result::Result<Shape, &'static str> {
        let frame = |axis: Vec3| {
            let pick = if axis.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
            let e1 = (pick - axis * pick.dot(axis)).normalized().unwrap_or(Vec3::X);
            (e1, axis.cross(e1))
        };
        let side = || -> Option<(Vec3, Vec3)> {
            let p = face_point(q, f)?;
            Some((p, q.face_normal(f, q.face_uv(f, p, accept)?)?))
        };
        match face_surface(b, f) {
            Some(FaceSurface::Plane { normal, point }) => {
                let normal: Vec3 = *normal;
                let normal = side().map_or(normal, |(_, n)| if n.dot(normal) < 0.0 { -normal } else { normal });
                let out = if flip { -normal } else { normal };
                Plane::from_normal(point, -out).map(|plane| Shape::Plane { plane, out }).ok_or("a face of the body has no plane")
            }
            Some(FaceSurface::Cylinder { origin, axis, radius }) => {
                let axis = *axis;
                let (e1, e2) = frame(axis);
                let (p, n) = side().ok_or("a face of the body has no side")?;
                let inward = (n.dot((p - origin) - axis * (p - origin).dot(axis)) > 0.0) != flip;
                Ok(Shape::Cylinder { origin, axis, e1, e2, radius, inward })
            }
            Some(FaceSurface::Cone { apex, axis, half_angle }) => {
                let axis = *axis;
                let (e1, e2) = frame(axis);
                let (p, n) = side().ok_or("a face of the body has no side")?;
                let inward = (n.dot((p - apex) - axis * (p - apex).dot(axis)) > 0.0) != flip;
                Ok(Shape::Cone { apex, axis, e1, e2, half: half_angle, inward })
            }
            Some(FaceSurface::Sphere { .. } | FaceSurface::Torus { .. }) => Err("a sphere or a torus is not developable"),
            None => Err("not supported yet: a free-form face, whose flat has no closed form (#15743)"),
        }
    }

    fn surface(&self) -> Surface {
        match *self {
            Shape::Plane { .. } => Surface::Plane,
            // The panel's radius is the face's; with the material outward the face is the inside.
            Shape::Cylinder { radius, inward, .. } => Surface::Cylinder { radius, material_inward: inward },
            Shape::Cone { half, inward, .. } => Surface::Cone { half_angle: half, material_inward: inward },
        }
    }

    /// The parameters of a point of the face, its angle not yet unwrapped.
    fn params(&self, p: Vec3) -> Vec2 {
        let turn = |w: Vec3, e1: Vec3, e2: Vec3, inward: bool| w.dot(e2).det_atan2(w.dot(e1)) * if inward { 1.0 } else { -1.0 };
        match *self {
            Shape::Plane { plane, .. } => plane.to_local(p),
            Shape::Cylinder { origin, axis, e1, e2, inward, .. } => Vec2::new((p - origin).dot(axis), turn(p - origin, e1, e2, inward)),
            Shape::Cone { apex, e1, e2, inward, .. } => Vec2::new((p - apex).len(), turn(p - apex, e1, e2, inward)),
        }
    }

    fn angular(&self) -> bool {
        !matches!(self, Shape::Plane { .. })
    }

    /// Where the face puts its panel's frame (see `solidcraft_feature_sheet_metal::fold`): a plane's
    /// parameters are its frame's x and y, toward the material its z; a cylinder's or a cone's
    /// axis is its frame's z, its angle measured from x.
    fn frame(&self) -> Option<Rigid3> {
        match *self {
            Shape::Plane { plane, .. } => Rigid3::frame(plane.origin, plane.x, plane.y),
            Shape::Cylinder { origin, e1, e2, .. } => Rigid3::frame(origin, e1, e2),
            Shape::Cone { apex, e1, e2, .. } => Rigid3::frame(apex, e1, e2),
        }
    }

    /// The outward unit normal at a point of the face.
    fn out(&self, p: Vec3) -> Vec3 {
        let side = |inward: bool| if inward { 1.0 } else { -1.0 };
        match *self {
            Shape::Plane { out, .. } => out,
            Shape::Cylinder { origin, axis, inward, .. } => {
                ((p - origin) - axis * (p - origin).dot(axis)).normalized().unwrap_or(axis) * side(inward)
            }
            Shape::Cone { apex, axis, half, inward, .. } => {
                let c = ((p - apex) - axis * (p - apex).dot(axis)).normalized().unwrap_or(axis);
                (c * half.det_cos() - axis * half.det_sin()) * side(inward)
            }
        }
    }
}

/// One use of an edge by a face's loop: the edge's parameters and points, run as the loop runs,
/// and their places in the face's chart, the angle round a roll unwrapped as the loop runs.
#[derive(Clone)]
struct UseChart {
    edge: usize,
    /// Actual output segment slots for this use, after final loop reorientation.
    loop_index: usize,
    segments: Vec<usize>,
    forward: bool,
    ts: Vec<f64>,
    points: Vec<Vec3>,
    chart: Vec<Vec2>,
}

impl UseChart {
    /// Points, chart places and parameters in the edge's own order, from its start to its end.
    fn along(&self) -> (Vec<Vec3>, Vec<Vec2>, Vec<f64>) {
        let (mut p, mut c, mut t) = (self.points.clone(), self.chart.clone(), self.ts.clone());
        if !self.forward {
            p.reverse();
            c.reverse();
            t.reverse();
        }
        (p, c, t)
    }
}

/// Face `f` as a panel in `shape`'s chart, from the body's record: its region, and each use of
/// an edge by its loops. A plane's edges are its own exactly (lines, arcs, the spans of free-form
/// curves); a roll's are straight in its parameters where the edge runs along a ruling or round
/// the axis, and elsewhere a cubic spline through the edge's points read within `sag` mm.
fn face_chart(b: &Body, q: &Query, shape: &Shape, f: usize, sag: f64, tol: f64) -> std::result::Result<(Region2, Vec<UseChart>), String> {
    let tau = std::f64::consts::TAU;
    // The face's loops from the body's topology: no record made of a body another kernel holds.
    let face = q.face_loops(f).ok_or("a face the body does not have")?;
    let mut loops: Vec<(Loop2, Vec<UseChart>)> = Vec::new();
    for l in &face {
        let TopoLoop::Edges(edges) = l else { continue };
        let (mut segs, mut uses): (Vec<Seg2>, Vec<UseChart>) = (Vec::new(), Vec::new());
        for &(edge, forward) in edges {
            let e = edge as usize;
            let mut read = q.edge_points(e, sag).ok_or("an edge of the face can't be read")?;
            if !forward {
                read.reverse();
            }
            let (ts, points): (Vec<f64>, Vec<Vec3>) = read.into_iter().unzip();
            let mut chart: Vec<Vec2> = points.iter().map(|p| shape.params(*p)).collect();
            if shape.angular() {
                // Unwrapped along the edge, then onto the turn the loop is on so far.
                for k in 1..chart.len() {
                    let (Some(prev), Some(cur)) = (chart.get(k - 1).copied(), chart.get_mut(k)) else { continue };
                    cur.y += ((prev.y - cur.y) / tau).round() * tau;
                }
                let so_far = uses.last().and_then(|u: &UseChart| u.chart.last()).map(|p| p.y);
                if let (Some(r), Some(first)) = (so_far, chart.first().map(|p| p.y)) {
                    let shift = ((r - first) / tau).round() * tau;
                    for c in &mut chart {
                        c.y += shift;
                    }
                }
            }
            let exact = exact_edge(b, shape, e, &chart, tol);
            let start = segs.len();
            segs.extend(if !exact.is_empty() {
                exact
            } else if let Some(line) =
                helix_line(shape, &chart).filter(|_| q.edge_faces(e).into_iter().any(|g| g != f && face_surface(b, g).is_none()))
            {
                vec![line]
            } else {
                curve_through(&chart)
            });
            uses.push(UseChart { edge: e, loop_index: 0, segments: (start..segs.len()).collect(), forward, ts, points, chart });
        }
        let ends = uses.first().and_then(|u| u.chart.first()).zip(uses.last().and_then(|u| u.chart.last()));
        let Some((first, last)) = ends else { continue };
        let closes = if shape.angular() {
            (first.x - last.x).abs() <= tol * 10.0 && (first.y - last.y).abs() <= 1e-6
        } else {
            first.dist(*last) <= tol * 10.0
        };
        if !closes {
            return Err("an outline of the face does not close round it".into());
        }
        loops.push((Loop2 { segs }, uses));
    }
    let area = |l: &Loop2| l.signed_area().abs();
    loops.sort_by(|x, y| area(&y.0).total_cmp(&area(&x.0)));
    let mut it = loops.into_iter();
    let Some((outer, mut uses)) = it.next() else { return Err("a face of the body has no edges".into()) };
    let outer_reversed = !outer.is_ccw();
    for u in &mut uses {
        if outer_reversed {
            for k in &mut u.segments {
                *k = outer.segs.len() - 1 - *k;
            }
        }
    }
    let mut holes = Vec::new();
    for (mut hole, mut hole_uses) in it {
        if shape.angular() {
            // A hole is unwrapped on its own: bring it to the turn the outline is on.
            let mean = |l: &Loop2| l.segs.iter().map(|s| s.start().y).sum::<f64>() / l.segs.len().max(1) as f64;
            let shift = ((mean(&outer) - mean(&hole)) / tau).round() * tau;
            if shift != 0.0 {
                hole = solidcraft_feature_sheet_metal::Rigid2::shifted(Vec2::new(0.0, shift)).loop2(&hole);
                for u in &mut hole_uses {
                    for c in &mut u.chart {
                        c.y += shift;
                    }
                }
            }
        }
        let hole_reversed = hole.is_ccw();
        for u in &mut hole_uses {
            u.loop_index = holes.len() + 1;
            if hole_reversed {
                for k in &mut u.segments {
                    *k = hole.segs.len() - 1 - *k;
                }
            }
        }
        holes.push(hole);
        uses.extend(hole_uses);
    }
    Ok((Region2 { outer: outer.ccw(), holes: holes.iter().map(|h| h.ccw().reversed()).collect() }, uses))
}

/// The normal of the plane halfway between panels `x` and `y` through the edge between them,
/// toward `x`'s side. `e` runs along the edge with `x` on its left seen from outside; normals are
/// outward.
fn rip_plane(nx: Vec3, ny: Vec3, e: Vec3) -> Option<Vec3> {
    let (wx, wy) = (nx.cross(e), e.cross(ny));
    (wx - wy).normalized().filter(|m| wx.dot(*m) > 1e-9)
}

/// A rip as the corners see it: its joint, its edge's two ends, and at each the plane halfway
/// between its faces there (normal toward its `a` face).
/// The edge's way at each end, along the edge from its start to its end, comes last.
type RipEnds = (usize, [Vec3; 2], [Option<Vec3>; 2], [Vec3; 2]);

/// An edge read exactly in a plane as segments, one per Bezier span: a free-form curve of several
/// spans split at its knots (exact: knot insertion on its homogeneous points). None for a rational
/// span above degree two, which no segment holds. A span whose control points all lie within `tol`
/// of its start (a knot a hair inside the edge's ends, as an arc read from its circle's seam has)
/// is no segment: its neighbour runs on to where it ends, moving a control point less than `tol`.
/// An edge all of whose spans are that short keeps them.
fn segments(pieces: &[solidcraft_kernel::PlanarPiece], tol: f64) -> Option<Vec<Seg2>> {
    use solidcraft_geom::bspline::HPoint;
    use solidcraft_geom::spline_space::{Space, embed};
    let mut out = Vec::new();
    for piece in pieces {
        let s = match piece {
            solidcraft_kernel::PlanarPiece::Seg(seg) => {
                out.push(*seg);
                continue;
            }
            solidcraft_kernel::PlanarPiece::Spline(s) => s,
        };
        let d = s.degree;
        if d == 0 {
            return None;
        }
        let weight = |i: usize| s.weights.get(i).copied().unwrap_or(1.0);
        let ctrl: Vec<HPoint> = s.points.iter().enumerate().map(|(i, p)| HPoint::weighted(Vec3::new(p.x, p.y, 0.0), weight(i))).collect();
        let from = Space::new(d, s.knots.clone()).ok()?;
        let [lo, hi] = from.domain();
        let mut breaks = s.knots.clone();
        breaks.dedup();
        let mut knots = vec![lo; d + 1];
        for &k in breaks.iter().filter(|&&k| k > lo && k < hi) {
            knots.extend(std::iter::repeat_n(k, d));
        }
        knots.extend(std::iter::repeat_n(hi, d + 1));
        let spans = embed(&from, &ctrl, &Space::new(d, knots).ok()?).ok()?;
        let rational = s.weights.windows(2).any(|w| w[0] != w[1]);
        // Clamped, every inner knot of multiplicity d: span i is control points i d ..= i d + d.
        let mut read: Vec<(Vec<Vec2>, Option<f64>)> = Vec::new();
        for span in (0..(spans.len() - 1) / d).filter_map(|i| spans.get(i * d..=i * d + d)) {
            let pts: Vec<Vec2> = span.iter().map(|h| h.project().map(|p| Vec2::new(p.x, p.y))).collect::<Option<_>>()?;
            let w = match (rational, span) {
                (true, [h0, h1, h2]) => Some(h1.w / (h0.w * h2.w).sqrt()),
                (true, _) => return None,
                (false, _) => None,
            };
            read.push((pts, w));
        }
        let short = |pts: &[Vec2]| pts.first().is_some_and(|a| pts.iter().all(|p| p.dist(*a) <= tol));
        if read.iter().any(|(pts, _)| !short(pts)) {
            let mut kept: Vec<(Vec<Vec2>, Option<f64>)> = Vec::with_capacity(read.len());
            let mut from: Option<Vec2> = None;
            for (mut pts, w) in read {
                if short(&pts) {
                    match kept.last_mut().and_then(|(k, _)| k.last_mut()) {
                        Some(end) => *end = pts.last().copied().unwrap_or(*end),
                        None => from = from.or(pts.first().copied()),
                    }
                    continue;
                }
                if let (Some(p), Some(first)) = (from.take(), pts.first_mut()) {
                    *first = p;
                }
                kept.push((pts, w));
            }
            read = kept;
        }
        for (pts, w) in read {
            out.push(match (w, pts.as_slice()) {
                (None, _) => solidcraft_geom::bezier(&pts)?,
                (Some(w), &[a, apex, b]) => Seg2::Conic { a, apex, b, w },
                _ => return None,
            });
        }
    }
    Some(out)
}

/// How far (mm) a roll's edge may lie off a helix and still unroll to the straight line a helix
/// unrolls to: the most the kernel's screw sweep leaves between a coil's wall and its true screw
/// surface (`smlib_sweeps::screw`: a ten-thousandth of the pitch, 0.01 mm at most). An edge a
/// coil cuts in a roll is a helix to that and no nearer, and a curve through its points gave the
/// flat pattern a chain of arcs with radii of metres to kilometres (#32628).
const HELIX_TOL: f64 = 1e-2;

/// The straight line a roll's edge unrolls to where its points `chart` lie on one within
/// [`HELIX_TOL`] on the cylinder: a helix, a ruling or a rim. None on a plane or a cone (a cone's
/// chart is no unrolling), or for an edge off the line. [`face_chart`] takes it only for an edge
/// the roll shares with a free-form face, as a coil's swept wall is: the band is that wall's
/// error, and an edge a plane, cylinder or cone cuts keeps the curve through its points.
fn helix_line(shape: &Shape, chart: &[Vec2]) -> Option<Seg2> {
    let Shape::Cylinder { radius, .. } = *shape else { return None };
    let (a, b) = (*chart.first()?, *chart.last()?);
    (cad_geom::vec_geom::off_unrolled_chord(chart, radius)? <= HELIX_TOL).then_some(Seg2::Line { a, b })
}

/// Edge `e` of the body exactly in a planar face's parameters (lines, circular arcs, free-form
/// spans), run the way its points `path` there run; empty on a roll, and where the body's edge
/// doesn't end where the points do.
fn exact_edge(b: &Body, shape: &Shape, e: usize, path: &[Vec2], tol: f64) -> Vec<Seg2> {
    let Shape::Plane { plane, .. } = shape else { return Vec::new() };
    let (Some(first), Some(last)) = (path.first(), path.last()) else { return Vec::new() };
    let Some(Some(pieces)) = b.planar_edges_within(plane, &[e], &mut 0).into_iter().next() else { return Vec::new() };
    let Some(curve) = segments(&pieces, tol) else { return Vec::new() };
    let Some((p, q)) = curve.first().zip(curve.last()).map(|(p, q)| (p.start(), q.end())) else { return Vec::new() };
    // A closed edge (a whole circle) ends where it starts: it runs the path's way where it
    // leaves its start toward the path's second point.
    let closed = first.dist(*last) <= tol;
    let leaves = path.get(1).zip(curve.first()).is_some_and(|(next, s)| s.start_tangent().dot(*next - *first) > 0.0);
    if p.dist(*first) <= tol && q.dist(*last) <= tol && (!closed || leaves) {
        curve
    } else if q.dist(*first) <= tol && p.dist(*last) <= tol {
        curve.iter().rev().map(Seg2::reversed).collect()
    } else {
        Vec::new()
    }
}

/// How far a bend is cut back square along its edge from the corner `v` so that none of its
/// metal comes nearer than half the gap to a rip's plane through `v` (normal `m`, toward the side
/// the bend keeps), as the rip cuts the panels beside it. `d` runs along the edge from `v`; `na`
/// and `nb` are the two panels' normals away from their material. The bend's metal is the ring
/// sector between radii `r` and `r + t` round its axis, which lies `r + t` inside both faces
/// where it turns toward the material (the faces are its outside) and `r` outside them where it
/// turns away (they are its inside). None where running along the edge leads no further from the
/// plane.
pub(crate) fn bend_cut(v: Vec3, d: Vec3, m: Vec3, normals: (Vec3, Vec3), toward: bool, r: f64, t: f64, gap: f64) -> Option<f64> {
    let away = d.dot(m);
    if away <= 1e-9 {
        return None;
    }
    let (axis, ua, across, theta) = bend_section(v, normals, toward, r, t)?;
    let (cu, cv) = (ua.dot(m), across.dot(m));
    let lowest = (-cv).det_atan2(-cu).rem_euclid(std::f64::consts::TAU);
    let turns = [0.0, theta, if lowest <= theta { lowest } else { 0.0 }];
    let nearest = turns
        .iter()
        .flat_map(|a| [r, r + t].map(|radius| (axis - v).dot(m) + radius * (a.det_cos() * cu + a.det_sin() * cv)))
        .fold(f64::INFINITY, f64::min);
    Some(((gap / 2.0 - nearest) / away).max(0.0))
}

/// A bend as its ends are worked out: its joint, its edge's ends (its `a` panel's material on the
/// left running from the first), its panels' normals `(a, b)` away from their material, whether
/// it turns toward the material, its edge's length, its anchors, how far each anchor lies from
/// its tangent line, and its inside radius.
struct BendEdge {
    joint: usize,
    ends: [Vec3; 2],
    normals: (Vec3, Vec3),
    toward: bool,
    len: f64,
    a: Anchor,
    b: Anchor,
    setback: f64,
    radius: f64,
}

impl BendEdge {
    /// The bend's anchor on panel `p`, and the side of it the panel's material lies on (1 on
    /// the left, the `a` anchor's; -1 on the right, the `b` one's).
    fn on(&self, p: usize) -> Option<(Anchor, f64)> {
        if self.a.panel == p {
            Some((self.a, 1.0))
        } else if self.b.panel == p {
            Some((self.b, -1.0))
        } else {
            None
        }
    }

    /// The bend's anchor on its panel other than `p`, and the side of it that panel's material
    /// lies on.
    fn other(&self, p: usize) -> Option<(Anchor, f64)> {
        self.on(if self.a.panel == p { self.b.panel } else { self.a.panel })
    }

    /// The bend's tangent line on its panel at anchor `at` (`side` as from [`BendEdge::on`]).
    fn tangent(&self, (at, side): (Anchor, f64)) -> (Vec2, Vec2) {
        (at.origin + at.dir.perp() * (side * self.setback), at.dir)
    }
}

/// Two bends meeting at a corner of a panel both stand on: each one's end there (the bend, and
/// 0 for its start or 1 for its end), the corner of their edges, the panel, and how far along
/// each bend their tangent lines on the panel cross. Neither panel round the corner comes first:
/// the bends end alike whichever way their joints run.
struct BendCorner {
    ends: [(usize, usize); 2],
    v: Vec3,
    panel: usize,
    at: [f64; 2],
}

/// Region `r` run on past its edge from `a` to `z` (a line of its outline, or of one of its holes:
/// a tongue bent up from the edge of an opening) by `by`, square across it, out to a modelled
/// bend's sharp. At each end, the line before or after the edge is carried on to the sharp where
/// it heads out across the edge; elsewhere (it runs on along the edge's line, or is round) the end
/// steps out square to the edge, a step the bend's setback takes up again.
fn to_sharp(r: &Region2, source: &RegionOrigins, (a, z): (Vec2, Vec2), by: f64, tol: f64) -> std::result::Result<(Region2, RegionOrigins), String> {
    let near = tol * 100.0;
    // The line of the outline the edge lies along (the outline may run on along it past the
    // edge's ends), and the edge's ends in the line's own order.
    let along = |s: &Seg2, x: Vec2| -> Option<f64> {
        let Seg2::Line { a: p, b: q } = *s else { return None };
        let d = (q - p).normalized()?;
        let u = (x - p).dot(d);
        ((x - p - d * u).len() <= near && u >= -near && u <= p.dist(q) + near).then_some(u)
    };
    // The outline first, then the holes: loop `li` (0 the outline) and its line `k`.
    let (li, segs, k, line, ua, uz) = std::iter::once(&r.outer)
        .chain(&r.holes)
        .enumerate()
        .find_map(|(li, l)| l.segs.iter().enumerate().find_map(|(k, s)| Some((li, &l.segs, k, s, along(s, a)?, along(s, z)?))))
        .ok_or("meets a modelled bend along an edge that is not on a line of its outline or of a hole")?;
    let n = segs.len();
    let (p, q) = if ua <= uz { (a, z) } else { (z, a) };
    let d = (q - p).normalized().ok_or("meets a modelled bend along an edge with no length")?;
    let extent = crate::sheet_surface_cuts::loop_box(&r.outer).size().len().max(1e-9);
    let out = if crate::sheet_surface_cuts::region_holds(r, p.lerp(q, 0.5) + d.perp() * (extent * 1e-4)) { -d.perp() } else { d.perp() };
    // Where the edge ends at an end of the line, the line before or after it may carry on.
    let (p_end, q_end) = (p.dist(line.start()) <= near, q.dist(line.end()) <= near);
    // The line `s`, from `from` to the end `at`, carried on past `at` to the sharp, where it
    // heads out across the edge.
    let carried = |s: &Seg2, at: Vec2, from: Vec2| -> Option<Vec2> {
        let Seg2::Line { .. } = s else { return None };
        let w = (at - from).normalized()?;
        (w.dot(out) > 1e-6 && w.cross(d).abs() > 1e-6).then(|| at + w * (by / w.dot(out)))
    };
    // `segs` holds `line`, at `k`, so `n` > 0.
    let neighbour = |i: usize| entry(segs, i, "segment of the outline").map_err(|e| e.to_string());
    let (before, after) = (neighbour((k + n - 1) % n)?, neighbour((k + 1) % n)?);
    let p_out = carried(before, p, before.start()).filter(|_| p_end).unwrap_or(p + out * by);
    let q_out = carried(after, q, after.end()).filter(|_| q_end).unwrap_or(q + out * by);
    let band_loop = Loop2::polygon(&[p, q, q_out, p_out]);
    // p..q may be only part of the current outline segment, especially after earlier joins.
    // Without contributor intervals, only a singleton parent can certify either new edge.
    let mut observer = FlatWork::new();
    let parent = source.loop_at(li).and_then(|l| l.get(k)).unwrap_or(&None);
    let tag = if matches!(parent.as_deref(), Some([_])) && charge_sources(&mut observer, std::iter::once(parent), 4, false) {
        split_sources(parent)
    } else {
        None
    };
    let mut tags = vec![tag.clone(), None, tag, None];
    if !band_loop.is_ccw() {
        tags.reverse();
    }
    let band = Region2 { outer: band_loop.ccw(), holes: Vec::new() };
    let band_source = RegionOrigins { outer: tags, holes: Vec::new() };
    let joined = solidcraft_kernel::planar_regions_boolean_with_history(
        std::slice::from_ref(r),
        std::slice::from_ref(&band),
        solidcraft_kernel::BoolOp::Union,
        tol,
    )
    .map_err(|e| e.to_string())?;
    let joined = crate::sheet_surface::compose_regions(joined, std::slice::from_ref(source), &[band_source], &mut observer);
    let Regions { geometry, mut origins } = joined;
    match <[Region2; 1]>::try_from(geometry) {
        Ok([one]) => {
            let source = origins.pop().unwrap_or_else(|| RegionOrigins::unknown(&one));
            Ok((one, source))
        }
        Err(_) => Err("run on to a modelled bend's sharp is not one piece".into()),
    }
}

/// Each roll's lines in the flat (see [`RollLine`]): its rulings where its angle is least and
/// greatest, and halfway between, each across the roll's region and then where the flat
/// `regions` have material, folded flat by `fold`.
fn roll_lines(sheet: &Sheet, fold: &Fold, regions: &[Region2]) -> Vec<RollLine> {
    let mut out = Vec::new();
    for (i, p) in sheet.panels.iter().enumerate() {
        if p.surface == Surface::Plane {
            continue;
        }
        let bounds = crate::sheet_surface_cuts::loop_box(&p.region.outer);
        let (lo, hi, left) = (bounds.min.y, bounds.max.y, bounds.min.x);
        if !(hi > lo && left.is_finite()) {
            continue;
        }
        // The rulings at its least and greatest angle are read a hair inside it.
        let hair = (hi - lo) * 1e-6;
        for (kind, at, read) in
            [(RollEdge::Start, lo, lo + hair), (RollEdge::End, hi, hi - hair), (RollEdge::Middle, 0.5 * (lo + hi), 0.5 * (lo + hi))]
        {
            let Some((a, b)) = extent_across(&p.region, (Vec2::new(left, read), Vec2::X)) else { continue };
            let (Some(s), Some(e)) = (fold.flat_point(i, Vec2::new(left + a, at)), fold.flat_point(i, Vec2::new(left + b, at))) else { continue };
            out.extend(on_material(s, e, regions).into_iter().map(|(start, end)| RollLine { panel: i, kind, start, end }));
        }
    }
    out
}

/// The pieces of the line from `s` to `e` where `regions` have material: cut where it crosses
/// their outlines, each piece kept where the material lies beside its middle.
fn on_material(s: Vec2, e: Vec2, regions: &[Region2]) -> Vec<(Vec2, Vec2)> {
    let line = [Seg2::Line { a: s, b: e }];
    let mut cuts: Vec<f64> = vec![0.0, 1.0];
    for r in regions {
        for l in std::iter::once(&r.outer).chain(&r.holes) {
            cuts.extend(solidcraft_feature_sheet_metal::crossings(&line, &l.segs).iter().map(|c| c.1));
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|x, y| (*x - *y).abs() <= 1e-12);
    let Some(d) = (e - s).normalized() else { return Vec::new() };
    let hair = s.dist(e) * 1e-6;
    cuts.windows(2)
        .map(|w| (s.lerp(e, w[0]), s.lerp(e, w[1])))
        .filter(|(a, b)| a.dist(*b) > 1e-9)
        .filter(|(a, b)| {
            let mid = a.lerp(*b, 0.5);
            [mid, mid + d.perp() * hair, mid - d.perp() * hair].iter().any(|m| regions.iter().any(|r| crate::sheet_surface_cuts::region_holds(r, *m)))
        })
        .collect()
}

/// Where a region's outline crosses a line (a point and a unit direction), as lengths along the
/// line from its point: the least and the greatest. `None` where it doesn't. See
/// [`crossings_across`].
pub(crate) fn extent_across(r: &Region2, line: (Vec2, Vec2)) -> Option<(f64, f64)> {
    let at = crossings_across(r, line);
    at.first().copied().zip(at.last().copied())
}

/// Where a region's outline crosses a line (a point and a unit direction), as lengths along the
/// line from its point, in order: the line runs inside the region from the first to the second,
/// from the third to the fourth, and so on. Read off the curves
/// themselves: an outline crosses where it passes from the line's left to its right or back, a
/// point on the line counted with its right, and each segment ending where the next one starts
/// (see [`crate::sheet_surface_cuts::holds`]). A line's crossing is found in closed form, and an
/// arc's, in pieces between its circle's points furthest to either side of the line, along each
/// of which it only nears the line or only leaves it; any other curve's by
/// [`solidcraft_feature_sheet_metal::crossings`], each crossing of its chords followed onto the curve itself.
pub(crate) fn crossings_across(r: &Region2, (p, u): (Vec2, Vec2)) -> Vec<f64> {
    use std::f64::consts::PI;
    let n = u.perp();
    let side = |q: Vec2| (q - p).dot(n);
    let mut out: Vec<f64> = Vec::new();
    let mut take = |along: f64| out.push(along);
    for l in std::iter::once(&r.outer).chain(&r.holes) {
        let ends = l.segs.iter().skip(1).chain(l.segs.first()).map(Seg2::start);
        for (s, end) in l.segs.iter().zip(ends) {
            match *s {
                Seg2::Line { a, .. } => {
                    let (sa, sb) = (side(a), side(end));
                    if (sa > 0.0) != (sb > 0.0) {
                        take((a + (end - a) * (sa / (sa - sb)) - p).dot(u));
                    }
                }
                Seg2::Arc { center, radius, start, sweep } => {
                    // Pieces between the arc's ends and its circle's points furthest along `n` and
                    // against it.
                    let toward = n.y.det_atan2(n.x);
                    let (lo, hi) = (start.min(start + sweep), start.max(start + sweep));
                    let mut stops = vec![0.0];
                    let mut turn = toward + PI * ((lo - toward) / PI).ceil();
                    while turn < hi {
                        if turn > lo {
                            stops.push((turn - start) / sweep);
                        }
                        turn += PI;
                    }
                    stops.push(1.0);
                    stops.sort_by(f64::total_cmp);
                    let at = |t: f64| match t {
                        t if t <= 0.0 => s.start(),
                        t if t >= 1.0 => end,
                        t => center + Vec2::new((start + sweep * t).det_cos(), (start + sweep * t).det_sin()) * radius,
                    };
                    // The circle meets the line `half` either way along it from the center's foot.
                    let h = side(center);
                    let half = (radius * radius - h * h).max(0.0).sqrt();
                    for w in stops.windows(2) {
                        let &[t0, t1] = w else { continue };
                        if (side(at(t0)) > 0.0) != (side(at(t1)) > 0.0) {
                            // Along a piece the way from the center keeps its side along the
                            // line: the crossing is the one on that side.
                            let m = start + sweep * 0.5 * (t0 + t1);
                            let way = Vec2::new(m.det_cos(), m.det_sin()).dot(u).signum();
                            take((center - p).dot(u) + way * half);
                        }
                    }
                }
                _ => {
                    // A line along this one, far enough past the curve, by a box that holds it
                    // (see [`crate::sheet_surface_cuts::seg_box`]).
                    let (lo, hi) = crate::sheet_surface_cuts::seg_box(s);
                    let far = (lo - p).len() + (hi - lo).len() + 1.0;
                    let line = [Seg2::Line { a: p - u * far, b: p + u * far }];
                    for c in solidcraft_feature_sheet_metal::crossings(&line, std::slice::from_ref(s)) {
                        take((c.4 - p).dot(u));
                    }
                }
            }
        }
    }
    out.sort_by(f64::total_cmp);
    out
}

/// The stretches of a joint's anchor `an`, `length` long, that none of `cuts` (in its panel's
/// chart) takes, as lengths along it from its origin: what a cut across a bend leaves of it. A
/// stretch no longer than `tol` is none.
pub(crate) fn left_along(an: &Anchor, length: f64, cuts: &[Region2], tol: f64) -> Vec<(f64, f64)> {
    let mut left: Vec<(f64, f64)> = vec![(0.0, length)];
    for c in cuts {
        let inside = crossings_across(c, (an.origin, an.dir));
        for &[lo, hi] in inside.as_chunks::<2>().0 {
            left = left.into_iter().flat_map(|(a, b)| [(a, b.min(lo)), (a.max(hi), b)]).filter(|(a, b)| b - a > tol).collect();
        }
    }
    left
}

/// The point where two lines, each a point and a direction, cross.
fn crossing((p, u): (Vec2, Vec2), (q, w): (Vec2, Vec2)) -> Option<Vec2> {
    let cross = u.cross(w);
    (cross.abs() > 1e-12).then(|| p + u * ((q - p).cross(w) / cross))
}

/// The corners where two bends standing on one panel meet (see [`BendCorner`]): every such pair
/// of bend ends, so that a bend's end where three bends meet (a face's two sides at an
/// icosahedron's corner, a flange on a wall's end edge) is in each corner it makes, whatever
/// order the bends were made in.
fn bend_corners(bent: &[BendEdge], near: impl Fn(Vec3, Vec3) -> bool) -> Vec<BendCorner> {
    let ends: Vec<(usize, usize, &BendEdge, Vec3)> =
        bent.iter().enumerate().flat_map(|(i, b)| b.ends.iter().enumerate().map(move |(e, p)| (i, e, b, *p))).collect();
    let shared = |x: &BendEdge, y: &BendEdge| [x.a.panel, x.b.panel].into_iter().find(|p| y.on(*p).is_some());
    let mut out = Vec::new();
    for (n, &(i, e, bi, v)) in ends.iter().enumerate() {
        for &(k, f, bk, p) in ends.iter().skip(n + 1) {
            if k == i || !near(p, v) {
                continue;
            }
            let Some(panel) = shared(bi, bk) else { continue };
            let (Some(ai), Some(ak)) = (bi.on(panel), bk.on(panel)) else { continue };
            let into = |(at, _): (Anchor, f64), end: usize| if end == 0 { at.dir } else { -at.dir };
            let (di, dk) = (into(ai, e), into(ak, f));
            // A convex corner: each bend runs off into the panel's side of the other.
            if !(dk.dot(ai.0.dir.perp() * ai.1) > 1e-9 && di.dot(ak.0.dir.perp() * ak.1) > 1e-9) {
                continue;
            }
            let Some(c) = crossing(bi.tangent(ai), bk.tangent(ak)) else { continue };
            out.push(BendCorner { ends: [(i, e), (k, f)], v, panel, at: [(c - ai.0.origin).dot(ai.0.dir), (c - ak.0.origin).dot(ak.0.dir)] });
        }
    }
    out
}

/// A tear at corner `k`, where a rip parts the bends' other panels: each bend's ends there, on
/// its `a` and `b` sides, and the tear. On the panel the bends share, the bend ends where their
/// tangent lines cross; on its other panel, where that panel's material, cut back by the rip,
/// meets its tangent line; and between, it runs tight against the rip's plane. `None` at an open
/// corner, where no rip parts the two panels.
#[allow(clippy::too_many_arguments)]
fn tear(
    bent: &[BendEdge],
    joints: &[Joint],
    rips: &[RipEnds],
    places: &[Rigid3],
    k: &BendCorner,
    t: f64,
    near: impl Fn(Vec3, Vec3) -> bool,
) -> std::result::Result<Option<[(f64, f64, Relief); 2]>, String> {
    let [(i, _), (j, _)] = k.ends;
    let (Some(bi), Some(bj)) = (bent.get(i), bent.get(j)) else { return Ok(None) };
    let (Some(wi), Some(wj)) = (bi.other(k.panel), bj.other(k.panel)) else { return Ok(None) };
    let walls = [wi.0.panel, wj.0.panel];
    let rip = rips.iter().find_map(|(r, ends, planes, _)| {
        let jr = joints.get(*r)?;
        let pair = [jr.a.panel, jr.b.panel];
        let [wa, wb] = walls;
        let end = ends.iter().position(|p| near(*p, k.v))?;
        (pair == [wa, wb] || pair == [wb, wa]).then_some((jr, end, planes.get(end).copied().flatten()?))
    });
    let Some((joint, end, m)) = rip else { return Ok(None) };
    let JointKind::Rip(rip) = &joint.kind else { return Ok(None) };
    let at_end = |v: &[Vec2]| {
        if end == 0 { v.first().zip(v.get(1)).map(|(p, q)| (*p, *q - *p)) } else { v.last().zip(v.iter().rev().nth(1)).map(|(p, q)| (*p, *p - *q)) }
    };
    let turn = if end == 0 { rip.turns.first() } else { rip.turns.last() };
    let cut = rip.lap.cuts(turn.copied().unwrap_or_default(), t);
    let mut out = [(0.0, 0.0, Relief::None); 2];
    for ((slot, (b, wall)), corner_at) in out.iter_mut().zip([(bi, wi), (bj, wj)]).zip(k.at) {
        // The wall's edge at the corner, cut back into its material (on the left of the rip's
        // way on its `a` panel, on the right on its `b` one), and the bend's tangent line on the
        // wall.
        let (edge, back) = if joint.a.panel == wall.0.panel { (&rip.edges.0, cut.0) } else { (&rip.edges.1, -cut.1) };
        let Some((point, way)) = at_end(edge) else { return Err("a rip has no edge".into()) };
        let Some(wall_at) = cad_geom::sheet_tear::rip_tangent_at(wall.0.origin, wall.0.dir, b.tangent(wall).0, point, way, back) else {
            return Err("a bend runs along the rip".into());
        };
        // The rip's plane through the corner, toward the bend's own wall, in the bend's frame
        // at its `a` anchor.
        let own = if joint.a.panel == wall.0.panel { m } else { -m };
        let Some((normal, offset)) = anchor_plane(places, b.a, own, k.v) else { return Err("a bend's panel has no place".into()) };
        let (near_at, far_at) = if b.a.panel == k.panel { (corner_at, wall_at) } else { (wall_at, corner_at) };
        *slot = (near_at, far_at, Relief::Tear { normal, offset });
    }
    Ok(Some(out))
}

/// Tears bend `b`'s end `e` (0 at its start, 1 at its length) tight against the rip plane that
/// parts its panels from the neighbouring wall or flange at `b.ends[e]`, when the rip runs across
/// the bend rather than alongside it. Each panel (`a` and `b`) ends where its own tangent line
/// meets its rip's cut-back edge (falling back to the corner plane's intersection on the other
/// side when only one panel has a rip ending there). `None` if no qualifying rip ends there.
#[allow(clippy::too_many_arguments)]
fn tear_rip(
    b: &BendEdge,
    bend: &Bend,
    e: usize,
    joints: &[Joint],
    rips: &[RipEnds],
    places: &[Rigid3],
    t: f64,
    near: impl Fn(Vec3, Vec3) -> bool,
) -> Option<(f64, f64, Relief)> {
    let v = if e == 0 { b.ends[0] } else { b.ends[1] };
    let at_end = |pts: &[Vec2], end: usize| {
        if end == 0 {
            pts.first().zip(pts.get(1)).map(|(p, q)| (*p, *q - *p))
        } else {
            pts.last().zip(pts.iter().rev().nth(1)).map(|(p, q)| (*p, *p - *q))
        }
    };
    let mut hits: [Option<(f64, Vec3)>; 2] = [None, None];
    for (r, ends, planes, ways) in rips {
        let Some(end) = ends.iter().position(|p| near(*p, v)) else { continue };
        if cad_geom::sheet_tear::bend_end_alongside(b.ends[0], b.ends[1], e == 1, ways.get(end).copied(), ALONGSIDE)? {
            continue;
        }
        let Some(m) = planes.get(end).copied().flatten() else { continue };
        let Some(joint) = joints.get(*r) else { continue };
        let JointKind::Rip(rip) = &joint.kind else { continue };
        let turn = if end == 0 { rip.turns.first() } else { rip.turns.last() };
        let cut = rip.lap.cuts(turn.copied().unwrap_or_default(), t);
        for (slot, (an, side)) in hits.iter_mut().zip([(b.a, 1.0), (b.b, -1.0)]) {
            let (edge, back, own) = if joint.a.panel == an.panel {
                (&rip.edges.0, cut.0, m)
            } else if joint.b.panel == an.panel {
                (&rip.edges.1, -cut.1, -m)
            } else {
                continue;
            };
            let Some((point, way)) = at_end(edge, end) else { continue };
            let Some(at) = cad_geom::sheet_tear::rip_tangent_at(an.origin, an.dir, b.tangent((an, side)).0, point, way, back) else {
                continue;
            };
            if slot.is_none_or(|(prev, _)| if e == 0 { at > prev } else { at < prev }) {
                *slot = Some((at, own));
            }
        }
    }
    let own = hits[0].or(hits[1])?.1;
    let (normal, offset) = anchor_plane(places, b.a, own, v)?;
    let (sin, cos) = bend.angle.det_sin_cos();
    let sign = if b.toward { 1.0 } else { -1.0 };
    let sheet = if b.toward { b.radius + t } else { b.radius };
    let near_at = hits[0].map(|(n, _)| n).or_else(|| cad_geom::sheet_tear::plane_along_at(normal, offset, 0.0, -b.setback))?;
    let far_at = hits[1]
        .map(|(f, _)| f)
        .or_else(|| cad_geom::sheet_tear::plane_along_at(normal, offset, sign * (sheet - sheet * cos), sheet * sin - b.setback))?;
    Some((near_at, far_at, Relief::Tear { normal, offset }))
}

/// Which way the side of a panel runs at a bend's end, from the end of the panel's edge along its
/// anchor (see [`outline_ends`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SideWay {
    /// On across the panel's tangent line, its far end clear past it: the panel's outline leaves the
    /// bend's band there, and all of the panel that lies past the zone's end in the band is the
    /// corner the side cuts off between its tangent line and its anchor.
    Across,
    /// Beside a part of the panel that runs on past the bend's end: the side runs away from the bend
    /// (an inside corner of the outline, such as a leg beside the edge), or steps back short of the
    /// tangent line to an edge that runs on along the anchor.
    BesideMore,
    /// Neither: the panel has nothing past the end that the bend is to part from.
    Ends,
}

/// Where a bend's free end at `end` along its anchors meets each panel's tangent line, `(a, b)`,
/// for a panel whose outline ends there: the side beside the end of the panel's edge along its
/// anchor nearest the bend's end, or, for a panel with no edge on its anchor (its sharp drawn
/// inside its edge), the edge whose line, laid out with the bend in the flat, passes through the
/// end on the anchor's line and reaches the band between that and the tangent line. The zone then
/// carries on that side, as the blank does: a flange on a slanted edge continues the plate's
/// edges beside it. `None` for a panel that runs on past the end, or ends square to it otherwise.
/// With each, which way that side runs from the end of the panel's edge along its anchor (see
/// [`SideWay`]).
fn outline_ends(sheet: &Sheet, b: &BendEdge, bend: &Bend, end: f64, tol: f64) -> (Option<(f64, SideWay)>, Option<(f64, SideWay)>) {
    let t = sheet.thickness;
    let (width, setback) = (bend.allowance(t, sheet.k_factor), bend.setback(t));
    let reach = (width.abs() + setback + t) * 4.0;
    // Across the joint in the flat, out from the `a` anchor: each panel's points, its anchor's
    // line (`base`) and its tangent line. The `a` panel's material lies left of its anchor, the
    // `b` panel's right of its own, which lies `width - 2·setback` out.
    // A profile flange's leaning side leaves the bend's end on the outer sharp, this far in from
    // the `b` anchor where the bend turns away from the material.
    let past = anchor_past_outer_sharp(bend.toward_material, bend.angle, t);
    let inward = if end < b.len / 2.0 { 1.0 } else { -1.0 };
    let side = |an: &Anchor, into: Vec2, base: f64, sign: f64, tangent: f64, past: f64| -> Option<(f64, SideWay)> {
        let region = &sheet.panels.get(an.panel)?.region;
        let flat = |p: Vec2| ((p - an.origin).dot(an.dir), base + sign * (p - an.origin).dot(into));
        // Each loop's segments in order, its lines laid out (a curve, `None`, has no line to
        // carry on, and keeps its place: the side beside an edge is its neighbour in the loop).
        // Pieces of one straight side are one line: a cut-out with a corner on the side splits it
        // there, which is no corner of the outline.
        let lines: Vec<Vec<Option<((f64, f64), (f64, f64))>>> = std::iter::once(&region.outer)
            .chain(&region.holes)
            .map(|l| {
                let mut out: Vec<Option<((f64, f64), (f64, f64))>> = Vec::new();
                for g in &l.segs {
                    let next = if let Seg2::Line { a: p, b: q } = *g { Some((flat(p), flat(q))) } else { None };
                    if let (Some(Some((a, b))), Some((c, d))) = (out.last().copied(), next) {
                        let (u, v) = ((b.0 - a.0, b.1 - a.1), (d.0 - c.0, d.1 - c.1));
                        let len = (u.0.det_hypot(u.1)).max(v.0.det_hypot(v.1));
                        let on = (b.0 - c.0).det_hypot(b.1 - c.1) <= tol;
                        if on && u.0 * v.0 + u.1 * v.1 > 0.0 && (u.0 * v.1 - u.1 * v.0).abs() <= tol * len {
                            if let Some(last) = out.last_mut() {
                                *last = Some((a, d));
                            }
                            continue;
                        }
                    }
                    out.push(next);
                }
                // The side may be split where the loop starts: its last piece runs on into its first.
                if out.len() > 2
                    && let (Some(Some((a, b))), Some(Some((c, d)))) = (out.last().copied(), out.first().copied())
                {
                    let (u, v) = ((b.0 - a.0, b.1 - a.1), (d.0 - c.0, d.1 - c.1));
                    let len = (u.0.det_hypot(u.1)).max(v.0.det_hypot(v.1));
                    if (b.0 - c.0).det_hypot(b.1 - c.1) <= tol && u.0 * v.0 + u.1 * v.1 > 0.0 && (u.0 * v.1 - u.1 * v.0).abs() <= tol * len {
                        out.pop();
                        if let Some(first) = out.first_mut() {
                            *first = Some((a, d));
                        }
                    }
                }
                out
            })
            .collect();
        let out = (base - tangent).signum();
        // Where a line meets the tangent line, near the end. A slanted side that runs from the
        // anchor toward the tangent line and stops short of it (such as a small corner chamfer,
        // #40695) is not carried on past its far end. One that runs away from the bend (a leg beside
        // the edge) or a square step is: it says what stands beside the end (see [`SideWay`]).
        let meets = |(p, q): ((f64, f64), (f64, f64))| -> Option<f64> {
            let (ds, dy) = (q.0 - p.0, q.1 - p.1);
            if dy.abs() <= 1e-9 * (ds.abs() + dy.abs()) {
                return None;
            }
            let left = ((p.1 - tangent) * out).min((q.1 - tangent) * out);
            if ds.abs() > tol && left > tol && left < (base - tangent) * out - tol {
                return None;
            }
            let s = p.0 + ds * (tangent - p.1) / dy;
            ((s - end).abs() <= reach).then_some(s)
        };
        let on_anchor = |p: (f64, f64)| (p.1 - base).abs() <= tol;
        // A side's ends lie either side of the tangent line, each clear of it: the side crosses
        // it, rather than stopping on it (a step out to the tangent line, beyond which the panel
        // runs on along it) or short of it.
        let crosses = |(g0, g1): ((f64, f64), (f64, f64))| {
            let (h0, h1) = (g0.1 - tangent, g1.1 - tangent);
            (h0 < 0.0) != (h1 < 0.0) && h0.abs() > tol && h1.abs() > tol
        };
        let way = |across: bool| if across { SideWay::Across } else { SideWay::Ends };
        // Whether the side from the anchor to `to` has more of the panel past the bend's end beside
        // it: it runs away from the bend, or stops short of the tangent line where the outline's
        // next line, to `then`, runs on past the end along the anchor.
        let beside_more = |to: (f64, f64), then: Option<(f64, f64)>| {
            (to.1 - base) * out > tol
                || (to.1 - tangent) * out > tol && then.is_some_and(|then| (then.1 - to.1).abs() <= tol && (to.0 - then.0) * inward > tol)
        };
        let mut beside: Option<(f64, f64, SideWay)> = None;
        for segs in &lines {
            let n = segs.len();
            for (k, &(p, q)) in segs.iter().enumerate().filter_map(|(k, s)| s.as_ref().map(|s| (k, s))) {
                if !(on_anchor(p) && on_anchor(q)) {
                    continue;
                }
                let line = |i: usize| segs.get(i % n).copied().flatten();
                let before = (line(k + n - 1).map(|(g0, _)| g0), line(k + 2 * n - 2).map(|(g0, _)| g0));
                let after = (line(k + 1).map(|(_, g1)| g1), line(k + 2).map(|(_, g1)| g1));
                for (corner, next, (to, then)) in [(p, segs.get((k + n - 1) % n), before), (q, segs.get((k + 1) % n), after)] {
                    // At the end: on it, or as far off it as the side's slant carries it from
                    // the `a` anchor's line to this one (a side laid on in the flat).
                    let Some(&Some((g0, g1))) = next else { continue };
                    let (ds, dy) = (g1.0 - g0.0, g1.1 - g0.1);
                    let slant = if dy.abs() > 1e-9 * (ds.abs() + dy.abs()) { (ds / dy * base).abs() } else { 0.0 };
                    let off = (corner.0 - end).abs();
                    if off <= slant + tol
                        && beside.is_none_or(|(o, ..)| off < o)
                        && let Some(s) = meets((g0, g1))
                    {
                        let more = to.is_some_and(|to| beside_more(to, then));
                        beside = Some((off, s, if more { SideWay::BesideMore } else { way(crosses((g0, g1))) }));
                    }
                }
            }
        }
        if let Some((_, s, way)) = beside {
            return Some((s, way));
        }
        // Where the panel's edge runs on along its anchor either side of the end, no side of the
        // panel ends there on the anchor. A cut-out that only touches the edge at the end (one drawn
        // from the corner of a tear relief's slit) has sides through it, and bounds nothing of the
        // bend (#36777).
        let runs_on = |(p, q): ((f64, f64), (f64, f64))| on_anchor(p) && on_anchor(q) && p.0.min(q.0) < end - tol && p.0.max(q.0) > end + tol;
        // Whether the panel's edge along its anchor comes from the bend and ends at `s`: a side of the
        // panel stands there. A cut-out beside the bend has the panel on its far side.
        let ends_at = |s: f64| {
            lines.iter().flatten().flatten().any(|&(p, q)| {
                on_anchor(p) && on_anchor(q) && [(p, q), (q, p)].iter().any(|(at, other)| (at.0 - s).abs() <= tol && (other.0 - s) * inward > tol)
            })
        };
        // The line that runs through the end `level` across the joint; `leaning`: only a side of the
        // panel ([`ends_at`]).
        let through_at = |level: f64, leaning: bool| -> Option<(f64, bool)> {
            let mut found = None;
            for &(p, q) in lines.iter().flatten().flatten() {
                let (ds, dy) = (q.0 - p.0, q.1 - p.1);
                if dy.abs() <= 1e-9 * (ds.abs() + dy.abs()) {
                    continue;
                }
                let through = p.0 + ds * (level - p.1) / dy;
                let (lo, hi) = (p.1.min(q.1), p.1.max(q.1));
                if leaning && !ends_at(p.0 + ds * (base - p.1) / dy) {
                    continue;
                }
                if (through - end).abs() > tol || hi < tangent.min(base) - tol || lo > tangent.max(base) + tol {
                    continue;
                }
                // A side that crosses the tangent line wins over a line that only touches it there
                // (the edge of a cut-out with a corner on the crossing).
                if let Some(s) = meets((p, q)) {
                    let across = crosses((p, q));
                    if across || !found.is_some_and(|(_, c)| c) {
                        found = Some((s, across));
                    }
                }
            }
            found
        };
        // With no edge on its anchor (its sharp drawn inside its edge, the band taking what lies
        // past it), the side through the end bounds the panel there all the same: it crosses
        // the tangent line where it runs on across it.
        let on_the_anchor = if lines.iter().flatten().flatten().any(|&l| runs_on(l)) { None } else { through_at(base, false) };
        let through = on_the_anchor.or_else(|| if past > 0.0 { through_at(base - past, true) } else { None });
        through.map(|(s, across)| (s, way(across)))
    };
    (side(&b.a, b.a.dir.perp(), 0.0, -1.0, -setback, 0.0), side(&b.b, -b.b.dir.perp(), width - 2.0 * setback, 1.0, width - setback, past))
}

/// The plane through `v` with normal `m`, in a bend's frame at its `a` anchor `a` (`x` along the
/// joint, `y` toward the material, `z` toward the `b` panel): its normal there and its offset.
fn anchor_plane(places: &[Rigid3], a: Anchor, m: Vec3, v: Vec3) -> Option<(Vec3, f64)> {
    let place = places.get(a.panel)?;
    let (o, x, y) = (place.point(a.origin.extend(0.0)), place.vector(a.dir.extend(0.0)), place.z);
    let z = x.cross(y);
    Some((Vec3::new(m.dot(x), m.dot(y), m.dot(z)), (v - o).dot(m)))
}

/// A bend's section at the corner `v` of its edge: its axis there, the unit radius toward its
/// `a` face and the one square to it toward its `b` face, and how far it turns. `na` and `nb`
/// are the faces' normals away from their material. The bend's metal is the ring sector between
/// radii `r` and `r + t` round its axis, which lies `r + t` inside both faces where the bend
/// turns toward the material (the faces are its outside) and `r` outside them where it turns
/// away (they are its inside). None where the faces lie flat or fold onto each other.
fn bend_section(v: Vec3, (na, nb): (Vec3, Vec3), toward: bool, r: f64, t: f64) -> Option<(Vec3, Vec3, Vec3, f64)> {
    let cos = na.dot(nb).clamp(-1.0, 1.0);
    if 1.0 + cos <= 1e-9 {
        return None;
    }
    let depth = if toward { -(r + t) } else { r };
    let axis = v + (na + nb) * (depth / (1.0 + cos));
    let (ua, ub) = if toward { (na, nb) } else { (-na, -nb) };
    let across = (ub - ua * ub.dot(ua)).normalized()?;
    Some((axis, ua, across, cos.det_acos()))
}

/// Where face shape `g` lies against face shape `f` when it is level with it: a parallel plane,
/// or a roll on the same axis (a cone opening the same way at the same angle). How deep behind
/// `f` it lies, into `f`'s material (negative in front of it), and whether it faces the way `f`
/// does.
fn level_of(f: &Shape, g: &Shape, tol: f64) -> Option<(f64, bool)> {
    let side = |inward: bool| if inward { 1.0 } else { -1.0 };
    match (*f, *g) {
        (Shape::Plane { plane: pf, out: of }, Shape::Plane { plane: pg, out: og }) => {
            (of.cross(og).len() <= 1e-9).then(|| ((pf.origin - pg.origin).dot(of), of.dot(og) > 0.0))
        }
        (Shape::Cylinder { origin: a, axis: u, radius: r, inward: i, .. }, Shape::Cylinder { origin: c, axis: w, radius: k, inward: j, .. }) => {
            let off = (c - a) - u * (c - a).dot(u);
            (u.cross(w).len() <= 1e-9 && off.len() <= tol * 10.0).then(|| ((r - k) * side(i), i == j))
        }
        (Shape::Cone { apex: a, axis: u, half: h, inward: i, .. }, Shape::Cone { apex: c, axis: w, half: k, inward: j, .. }) => {
            let off = (c - a) - u * (c - a).dot(u);
            (u.dot(w) >= 1.0 - 1e-9 && (h - k).abs() <= 1e-9 && off.len() <= tol * 10.0).then(|| ((c - a).dot(u) * h.det_sin() * side(i), i == j))
        }
        _ => None,
    }
}

/// Recognizing, the steps that are a strip of a larger face, among a plane face's edges (`meets`,
/// each with the face across it), as `(e1, g1, e2, g2)` in the order the pairs come: two edges to
/// faces `level` with the face and `beside` each other, not already `joined` by a step, whose
/// points (`along`) all lie `low` on the first face's plane, `e1` lying `on` `e2`.
///
/// Each test is pure, so the cheap ones go first and an edge's points are read last, once, the
/// first time a pair needs them: the pairs kept, their order and each test's answer are those
/// of testing everything for every pair.
fn strip_steps<P>(
    meets: &[(usize, usize)],
    level: impl Fn(usize) -> Option<P>,
    joined: impl Fn(usize, usize) -> bool,
    beside: impl Fn(usize, usize) -> bool,
    along: impl Fn(usize) -> Option<Vec<Vec3>>,
    low: impl Fn(&P, &Vec3) -> bool,
    on: impl Fn(usize, &[Vec3]) -> bool,
) -> Vec<(usize, usize, usize, usize)> {
    let read: Vec<std::cell::OnceCell<Option<Vec<Vec3>>>> = meets.iter().map(|_| std::cell::OnceCell::new()).collect();
    let mut found = Vec::new();
    for (i, (&(ex, gx), rx)) in meets.iter().zip(&read).enumerate() {
        for (&(ey, gy), ry) in meets.iter().zip(&read).skip(i + 1) {
            let (Some(plane), Some(_)) = (level(gx), level(gy)) else { continue };
            if joined(gx, gy) || !beside(gx, gy) {
                continue;
            }
            let (Some(px), Some(py)) = (rx.get_or_init(|| along(ex)).as_deref(), ry.get_or_init(|| along(ey)).as_deref()) else { continue };
            if !px.iter().chain(py).all(|p| low(&plane, p)) {
                continue;
            }
            if on(ex, py) {
                found.push((ex, gx, ey, gy));
            } else if on(ey, px) {
                found.push((ey, gy, ex, gx));
            }
        }
    }
    found
}

/// How to chart a face on shape `g`, level with `f` (see [`level_of`]), in `f`'s parameters, each
/// point where the normal through it meets `f`: the shape to chart it with, and the shift that
/// then puts it in `f`'s chart.
fn charted_on(f: &Shape, g: &Shape) -> Option<(Shape, Vec2)> {
    match (*f, *g) {
        (Shape::Plane { plane: pf, .. }, Shape::Plane { plane: pg, out }) => {
            let n = pf.normal();
            let plane = Plane::new(pf.origin + n * (pg.origin - pf.origin).dot(n), pf.x, pf.y)?;
            Some((Shape::Plane { plane, out }, Vec2::ZERO))
        }
        (Shape::Cylinder { origin, axis, e1, e2, inward, .. }, Shape::Cylinder { radius, .. }) => {
            Some((Shape::Cylinder { origin, axis, e1, e2, radius, inward }, Vec2::ZERO))
        }
        (Shape::Cone { apex: a, axis, e1, e2, half, inward }, Shape::Cone { apex: c, .. }) => {
            Some((Shape::Cone { apex: c, axis, e1, e2, half, inward }, Vec2::new((c - a).dot(axis) * half.det_cos(), 0.0)))
        }
        _ => None,
    }
}

/// What a loop of a shell's or a plate's face opens onto, followed across the faces round it to
/// the first faces level with the face: material standing on the face (a boss, at that face, and
/// the boss's faces: its walls and the faces level with the face in front of it; walls of the
/// sheet bent up from the face, whose faces in front are only their ends, are none); a floor facing
/// the way the face does behind it (a recess: its walls and floors, a hole through its floor or
/// not); the face's other side, or a floor facing away (a hole through: its walls); or none of
/// these.
enum Opening {
    Raised(usize, BTreeSet<usize>),
    Recess(BTreeSet<usize>),
    Through(BTreeSet<usize>),
    Open,
}

/// What an edge between two faces of the sheet is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    Seam,
    Bend,
    Rip,
}

/// The inside radius, in thicknesses, from which a cylinder modelled between two planes is a
/// roll, not a bend: 10^0.7, the ratio at which DIN 6935's correction k(R/T) = 0.65 + 0.5 lg(R/T)
/// reaches 1, the standard's line between a bend whose neutral fiber moves toward the inside and
/// one gentle enough that it stays halfway through. Here the ratio only sorts a modeled cylinder:
/// short of it, a bend at the planes' virtual sharp with the rule's radius, whatever radius the
/// body has; from it on, a roll that keeps the modeled radius. A bend is developed with the rule's
/// K-factor (`Bend::allowance`), its press brake's; a roll with its neutral fiber at mid-thickness
/// (K 0.5, solidcore's `ROLL_K`), where DIN 6935 puts it from this ratio on. The thicknesses are
/// the sheet's, the rule's, as the sheet is made at it; the
/// inside radius is read from the body as modelled (`modelled_t`, see `read_surfaces`).
const ROLL_FROM: f64 = 5.011_872_336_272_722;

/// The most an arc drawn between two lines of a contour turns (radians, 150 degrees) and is still a
/// bend drawn in. In a tighter turn the arc says how far apart its two sides lie, as in a half turn,
/// whose sides never meet: it is part of the shape, and stays a roll. A bend there would run the sides
/// on by (inside radius - the rule's) x tan(turn / 2): 11 times the difference at 170 degrees.
const DRAWN_BEND_TURNS: f64 = 150.0 * std::f64::consts::PI / 180.0;

/// A bend modelled with its radius: a cylinder of the sheet between two of its planes, each
/// tangent to it along a straight edge parallel to its axis. The cylinder is no panel; the two
/// planes run on to where they cross, the bend's virtual sharp, and bend there with the rule's
/// radius, the tooling's, whatever the model's.
struct Modelled {
    /// The cylinder's faces: one, or the pieces cut-outs across the bend parted it into (a bend
    /// split by cut-outs across it is one bend).
    rolls: Vec<usize>,
    /// Each plane, the edges it meets the cylinder along (one for each piece, in the order of
    /// `rolls`), and how far it runs on past them, square across, to the sharp.
    sides: [(usize, Vec<usize>, f64); 2],
    /// The sharp's ends, square across from the cylinder's ends.
    sharp: (Vec3, Vec3),
    /// The cylinder's inside radius, as modelled.
    inside: f64,
    /// A point of the cylinder's axis.
    center: Vec3,
}

impl Modelled {
    /// Takes in `piece`, another face of the same cylinder between the same two planes: its
    /// faces and edges, and the sharp run on as far as either reaches.
    fn join(&mut self, piece: Modelled) {
        let Some(d) = (self.sharp.1 - self.sharp.0).normalized() else { return };
        let o = self.sharp.0;
        let ends = [self.sharp.0, self.sharp.1, piece.sharp.0, piece.sharp.1];
        let along = |p: &&Vec3| (**p - o).dot(d);
        let lo = ends.iter().min_by(|x, y| along(x).total_cmp(&along(y)));
        let hi = ends.iter().max_by(|x, y| along(x).total_cmp(&along(y)));
        if let (Some(lo), Some(hi)) = (lo, hi) {
            self.sharp = (*lo, *hi);
        }
        self.rolls.extend(piece.rolls);
        for (mine, theirs) in self.sides.iter_mut().zip(piece.sides) {
            mine.1.extend(theirs.1);
        }
    }
}

/// The faces of a body that become the sheet.
#[derive(Clone, Copy, Debug)]
pub enum SheetFaces<'a> {
    /// Convert: every face of the body, however thin, less the faces at these points.
    AllBut(&'a [Vec3]),
    /// Convert: the faces at these points, and every face a bend joins to them.
    Picked(&'a [Vec3]),
    /// Recognize: every face of one side of a body that is sheet metal already (a shell, a plate,
    /// an imported part), the side of the face at `face` or else of the body's largest face, less
    /// the faces at `skip`. Every face of that side has its other side one thickness behind it.
    /// `keep_radii`: each bend modelled with its radius keeps it, in place of the rule's.
    Sheet { face: Option<Vec3>, skip: &'a [Vec3], keep_radii: bool },
}

/// What Recognize reads of a body that is sheet metal already (#6748), before any rule applies:
/// its own thickness, the inside radius of each bend modelled with its radius, and a point on a
/// face of the side that is the sheet's surface (where `to_world` puts it).
#[derive(Clone, Debug, PartialEq)]
pub struct SheetMeasure {
    pub thickness: f64,
    pub radii: Vec<f64>,
    /// It is bent out of a flat sheet: it has bends modelled with their radius, and they join its
    /// faces in no ring, as a tube's or a cast box's round corners do.
    pub folded: bool,
    pub surface: Vec3,
}

/// Whether bends between these pairs of faces open out flat: there are some, and no ring of them.
fn opens_flat(bends: impl Iterator<Item = (usize, usize)>) -> bool {
    let mut joined: BTreeMap<usize, usize> = BTreeMap::new();
    for (x, y) in bends {
        let (a, b) = (*joined.entry(x).or_insert(x), *joined.entry(y).or_insert(y));
        if a == b {
            return false;
        }
        joined.values_mut().filter(|k| **k == b).for_each(|k| *k = a);
    }
    !joined.is_empty()
}

/// What [`read_surfaces`] gives: the conversion, or with no rule, the body measured.
enum Reading {
    Converted(Box<SurfaceConversion>),
    Measured(SheetMeasure),
}

/// Measures `mb` for Recognize (#6748), as [`convert_surfaces`] reads it with
/// [`SheetFaces::Sheet`]: its own thickness, its modelled bends' inside radii and its surface
/// side, the side of the face at `face` or else of its largest face. A body that is no sheet of
/// one thickness is refused, naming the thicknesses found. A fold Recognize can't lay flat is no
/// part of what it reads: see [`measure_sheet_to_recognize`].
pub fn measure_sheet_body(mb: &ModelBody, face: Option<Vec3>, skip: &[Vec3], to_world: &crate::Mat) -> Result<SheetMeasure> {
    measure_sheet(mb, face, skip, to_world, false)
}

/// [`measure_sheet_body`] for a body a sheet or a rule is about to be made from: refused, as
/// Recognize refuses it, where the sheet would leave out a fold that can't be laid flat (#36249).
pub fn measure_sheet_to_recognize(mb: &ModelBody, face: Option<Vec3>, skip: &[Vec3], to_world: &crate::Mat) -> Result<SheetMeasure> {
    measure_sheet(mb, face, skip, to_world, true)
}

fn measure_sheet(mb: &ModelBody, face: Option<Vec3>, skip: &[Vec3], to_world: &crate::Mat, require_all: bool) -> Result<SheetMeasure> {
    let plain = crate::sheet_plain_threads::plain_threads(mb);
    let read = read_surfaces(
        plain.as_ref().map_or(mb, |(p, _)| p),
        None,
        &[],
        SheetFaces::Sheet { face, skip, keep_radii: false },
        &[],
        false,
        to_world,
        require_all,
        false,
        false,
    );
    crate::progress::not_stopped("sheet metal")?;
    match read? {
        Reading::Measured(m) => Ok(m),
        Reading::Converted(_) => err("the body was converted, not measured"),
    }
}

/// Whether [`measure_sheet_body`] can give `mb` neither a bend nor a thickness under `thick`, told from its faces alone: every one
/// is a plane, and none faces back at another nearer than that behind it. False where that is not known. Measuring lays the faces
/// over each other by some kernel booleans; a weld asks this of every part it is picked on, most of them thick plates.
pub fn flat_and_thick(mb: &ModelBody, thick: f64) -> bool {
    let b = &mb.body;
    if b.is_mesh() {
        return false;
    }
    let (q, size) = (Query::of(b), b.size());
    if !(size.is_finite() && size > 0.0) {
        return false;
    }
    let tol = (size * 1e-6).max(1e-6);
    let plane = |f: usize| Shape::of(b, &q, f, false, tol).ok().filter(|shape| matches!(shape, Shape::Plane { .. }));
    let Some(planes) = (0..q.record().faces.len()).map(plane).collect::<Option<Vec<Shape>>>() else { return false };
    let thin = |f: &Shape, g: &Shape| level_of(f, g, tol).is_some_and(|(depth, same)| !same && depth > 0.0 && depth < thick + tol);
    !planes.iter().any(|f| planes.iter().any(|g| thin(f, g)))
}

/// The gap `rule` can have where `mb`'s flanges stand apart at a corner without cutting them back
/// (#24293): the least over the corners Recognize closes, read as [`convert_surfaces`] closes them
/// (see [`SurfaceConversion::own_gap`]). `None` where it closes none, or the body does not convert
/// under `rule`.
pub fn recognized_gap(mb: &ModelBody, face: Option<Vec3>, skip: &[Vec3], rule: ConvertRule, to_world: &crate::Mat) -> Option<f64> {
    let plain = crate::sheet_plain_threads::plain_threads(mb);
    let source = plain.as_ref().map_or(mb, |(p, _)| p);
    let faces = SheetFaces::Sheet { face, skip, keep_radii: false };
    match read_surfaces(source, Some(&|_| Ok(rule)), &[], faces, &[], false, to_world, true, false, false) {
        Ok(Reading::Converted(c)) => c.own_gap,
        _ => None,
    }
}

/// Converts `mb` to sheet metal from its `faces`, bending at the `bends` and cutting every other
/// sharp edge between two faces of the sheet open. A bend is picked on its edge, or, where it is
/// modelled with its radius, on its roll: the roll and the faces it runs smoothly into join the
/// sheet. A solid's material lies inside its faces, or outside them when `outward`. The sheet is
/// the rule's, as the tooling makes it: its thickness and its bends' radius are the rule's
/// (`rule(None)`), whatever the body's. Converting, every face is a panel and the faces at
/// `engrave` are engravings of the panels round them; recognizing, a shell's or a plate's own
/// thickness only tells its sides apart and how a modelled corner is rounded. Points are the
/// body's own; what it says gives them where `to_world` puts them.
pub fn convert_surfaces(
    mb: &ModelBody,
    rule: &dyn Fn(Option<f64>) -> Result<ConvertRule>,
    bends: &[Vec3],
    faces: SheetFaces,
    engrave: &[Vec3],
    outward: bool,
    to_world: &crate::Mat,
) -> Result<SurfaceConversion> {
    convert_surfaces_checked(mb, rule, bends, faces, engrave, outward, to_world, true, true)
}

/// [`convert_surfaces`] as a saved step says. Recognition steps without the face-accounting marker
/// (`require_all`) retain their result and warn. A conversion saved before
/// `format/pending/convert-panel-clearance.rs` (no `panel_clearance`) ends a bend beside a rip
/// clear of the rip's whole plane, however far the panel past the rip reaches.
#[allow(clippy::too_many_arguments)]
pub(crate) fn convert_surfaces_checked(
    mb: &ModelBody,
    rule: &dyn Fn(Option<f64>) -> Result<ConvertRule>,
    bends: &[Vec3],
    faces: SheetFaces,
    engrave: &[Vec3],
    outward: bool,
    to_world: &crate::Mat,
    require_all: bool,
    panel_clearance: bool,
) -> Result<SurfaceConversion> {
    let read = read_surfaces(mb, Some(rule), bends, faces, engrave, outward, to_world, require_all, panel_clearance, true);
    // Read or refused, what the kernel answered after a stop says nothing of the body.
    crate::progress::not_stopped("sheet metal")?;
    match read? {
        Reading::Converted(c) => Ok(*c),
        Reading::Measured(_) => err("the body was measured, not converted"),
    }
}

/// [`convert_surfaces`] recognizing, each countersink on the sheet's surface left a hole as wide as
/// it opens and named in the notes: for a sheet that can't be made with them (#38751).
pub(crate) fn recognize_without_countersinks(
    mb: &ModelBody,
    rule: &dyn Fn(Option<f64>) -> Result<ConvertRule>,
    bends: &[Vec3],
    faces: SheetFaces,
    to_world: &crate::Mat,
    require_all: bool,
) -> Result<SurfaceConversion> {
    let read = read_surfaces(mb, Some(rule), bends, faces, &[], false, to_world, require_all, false, false);
    // Read or refused, what the kernel answered after a stop says nothing of the body.
    crate::progress::not_stopped("sheet metal")?;
    match read? {
        Reading::Converted(c) => Ok(*c),
        Reading::Measured(_) => err("the body was measured, not converted"),
    }
}

/// [`convert_surfaces`]; with no rule, the body measured (see [`measure_sheet_body`]) once its
/// sheet's faces and modelled bends are read. Recognizing, the panels keep the material behind the
/// `countersinks` that open from the sheet's surface, or don't. `panel_clearance` as
/// [`convert_surfaces_checked`] takes it.
#[allow(clippy::too_many_arguments)]
fn read_surfaces(
    mb: &ModelBody,
    rule: Option<&dyn Fn(Option<f64>) -> Result<ConvertRule>>,
    bends: &[Vec3],
    faces: SheetFaces,
    engrave: &[Vec3],
    outward: bool,
    to_world: &crate::Mat,
    require_all: bool,
    panel_clearance: bool,
    countersinks: bool,
) -> Result<Reading> {
    let at = |p: Vec3| at(crate::apply_point(to_world, p));
    // Asked in each loop over the body's faces or edges: what they ask of the kernel is too short
    // to stop by itself.
    let not_stopped = || crate::progress::not_stopped("sheet metal");
    let b = &mb.body;
    if b.is_mesh() {
        return err("a mesh body has no faces to convert: make it a solid first");
    }
    let q = Query::of(b);
    let face_names = crate::naming::face_names(mb);
    let size = b.size();
    if !(size.is_finite() && size > 0.0) {
        return err("the body has no size");
    }
    let (tol, near) = ((size * 1e-6).max(1e-6), (size * 2e-3).max(1e-3));
    // How far an edge's curve may stray from the chord between two of the points it is read at.
    let sag = (size * 1e-4).max(1e-4);
    let (count, edge_count) = (b.face_count(), b.edge_count());
    let middle_of = |e: usize| q.edge_interval(e).and_then(|[t0, t1]| q.edge_at(e, 0.5 * (t0 + t1))).map(|d| d.0);
    let on_edge = |p: Vec3, e: usize| q.edge_distance(e, p, sag).is_some_and(|d| d <= near);
    let picked = |picks: &[Vec3], e: usize| picks.iter().any(|p| on_edge(*p, e));
    let face_at = |p: Vec3, what: &str| -> Result<usize> {
        match q.faces_at(p, near).first() {
            Some(&(_, g)) => Ok(g),
            None => err(format!("no face of the body at the {what} point {}", at(p))),
        }
    };
    // A bend picked off every edge is one modelled with its radius, picked on its roll.
    let is_roll = |g: usize| matches!(face_surface(b, g), Some(FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. }));
    let mut rolled = BTreeSet::new();
    for p in bends {
        not_stopped()?;
        if (0..edge_count).any(|e| on_edge(*p, e)) {
            continue;
        }
        match q.faces_at(*p, near).first() {
            Some(&(_, g)) if is_roll(g) => {
                rolled.insert(g);
            }
            Some(_) => return err(format!("the bend at {} is on a face, not an edge: pick the edge it bends at", at(*p))),
            None => return err(format!("no edge of the body at the bend point {}", at(*p))),
        }
    }
    let (skip, chosen) = match faces {
        SheetFaces::AllBut(points) => (points, None),
        SheetFaces::Picked(points) => (&[][..], Some(points.iter().map(|p| face_at(*p, "picked face")).collect::<Result<BTreeSet<usize>>>()?)),
        SheetFaces::Sheet { skip, .. } => (skip, None),
    };
    // The face picked first (`face`), as the user gave it.
    let first_pick = match faces {
        SheetFaces::Picked(points) => points.first().map(|p| face_at(*p, "picked face")).transpose()?,
        _ => None,
    };
    let mut skipped = BTreeSet::new();
    for p in skip {
        skipped.insert(face_at(*p, "skipped face")?);
    }
    // Recognize alone reads a body as sheet metal (#6748): a shell's or a plate's other side, its
    // rims, and its recesses, which it keeps. Convert reads none of these: every face it takes is a
    // panel, and a recess is an engraving only where the user picks its faces to engrave.
    let recognizing = matches!(faces, SheetFaces::Sheet { .. });
    let keep_radii = matches!(faces, SheetFaces::Sheet { keep_radii: true, .. });
    if recognizing && !engrave.is_empty() {
        return err("Recognize keeps a body's recesses as they are: faces to engrave are Convert's");
    }
    let mut engraved = BTreeSet::new();
    for p in engrave {
        let g = face_at(*p, "engraved face")?;
        if skipped.contains(&g) {
            return err(format!("the face at {} is picked both to skip and to engrave", at(*p)));
        }
        if chosen.as_ref().is_some_and(|c| c.contains(&g)) {
            return err(format!("the face at {} is picked both for the sheet and to engrave", at(*p)));
        }
        engraved.insert(g);
    }
    // Each face as modelled, in its chart: a point inside it with its outward normal there, and
    // how far it spans. Only needed when recognizing a solid sheet or reading picked engravings.
    let surface = mb.is_surface();
    let modelled: Vec<Option<Shape>> = (0..count).map(|f| not_stopped().map(|()| Shape::of(b, &q, f, false, tol).ok())).collect::<Result<_>>()?;
    let probe = |f: usize| modelled.get(f).copied().flatten();
    let faces_of = |e: usize| match q.edge_faces(e).as_slice() {
        [x, y] => Some((*x, *y)),
        _ => None,
    };
    // Recognizing, a step: a plane face between two faces level with each other, within ten
    // tolerances, that stands no farther than that off their plane (a pad drawn a hair off the face
    // it widens). The sheet runs on across it: its edge to the first of the two joins them, and
    // the second's edge to it (below) is that joint's on the second; its other edges join
    // nothing. A step that is a strip of a larger face (a wall's end, where a pad a hair off the
    // wall widens it) is found by its two edges to the level faces, one lying along the other
    // within ten tolerances: the one lying along the other joins the two faces, read on the
    // other's face too, and the other still joins the larger face to its own.
    let (mut stepped, mut unjoined): (BTreeMap<usize, (usize, usize, usize)>, BTreeSet<usize>) = (BTreeMap::new(), BTreeSet::new());
    let mut partial: BTreeSet<usize> = BTreeSet::new();
    if recognizing && !surface {
        let mut around: Vec<Vec<(usize, usize)>> = vec![Vec::new(); count];
        for e in 0..edge_count {
            let Some((x, y)) = faces_of(e).filter(|(x, y)| x != y) else { continue };
            if let Some(a) = around.get_mut(x) {
                a.push((e, y));
            }
            if let Some(a) = around.get_mut(y) {
                a.push((e, x));
            }
        }
        let level = |r: usize, g: usize| match (probe(r), probe(g)) {
            (Some(Shape::Plane { out: nr, .. }), Some(Shape::Plane { plane, out })) if out.cross(nr).len() > 1e-9 => Some((plane, out)),
            _ => None,
        };
        let beside = |gx: usize, gy: usize| match (probe(gx), probe(gy)) {
            (Some(sx), Some(sy)) => matches!(level_of(&sx, &sy, tol), Some((depth, true)) if gx != gy && depth.abs() <= tol * 10.0),
            _ => false,
        };
        let mut risers = BTreeSet::new();
        for (r, meets) in around.iter().enumerate() {
            not_stopped()?;
            if !matches!(probe(r), Some(Shape::Plane { .. })) {
                continue;
            }
            let points: Vec<Vec3> = meets.iter().filter_map(|(e, _)| q.edge_points(*e, sag)).flatten().map(|(_, p)| p).collect();
            let mut found = Vec::new();
            for (i, &(e1, g1)) in meets.iter().enumerate() {
                not_stopped()?;
                for &(e2, g2) in meets.iter().skip(i + 1) {
                    let (Some((p1, n1)), Some(_)) = (level(r, g1), level(r, g2)) else { continue };
                    let low = points.iter().all(|p| (*p - p1.origin).dot(n1).abs() <= tol * 10.0);
                    if beside(g1, g2) && low {
                        found.push((e1, g1, e2, g2));
                    }
                }
            }
            if !found.is_empty() {
                risers.insert(r);
            }
            let [(e1, g1, e2, g2)] = found.as_slice() else { continue };
            if meets.iter().filter(|(_, g)| g == g1 || g == g2).count() != 2 {
                continue;
            }
            stepped.insert(*e1, (*g1, *g2, *e2));
            unjoined.extend(meets.iter().map(|(e, _)| *e).filter(|e| e != e1));
        }
        let along = |e: usize| q.edge_points(e, sag).map(|v| v.into_iter().map(|(_, p)| p).collect::<Vec<Vec3>>());
        let on = |e: usize, ps: &[Vec3]| ps.iter().all(|p| q.edge_distance(e, *p, sag).is_some_and(|d| d <= tol * 10.0));
        let low = |(plane, out): &(Plane, Vec3), p: &Vec3| (*p - plane.origin).dot(*out).abs() <= tol * 10.0;
        for (r, meets) in around.iter().enumerate() {
            not_stopped()?;
            if risers.contains(&r) || !matches!(probe(r), Some(Shape::Plane { .. })) {
                continue;
            }
            let joined = |gx: usize, gy: usize| stepped.values().any(|&(a, b, _)| (a, b) == (gx, gy) || (a, b) == (gy, gx));
            // Every two of a face's edges: once cancelled, no pair is looked at, and the next
            // question stops the reading.
            let level = |g: usize| if crate::progress::cancelled() { None } else { level(r, g) };
            let found = strip_steps(meets, level, joined, beside, along, low, on);
            let [(e1, g1, e2, g2)] = found.as_slice() else { continue };
            if meets.iter().filter(|(_, g)| g == g1 || g == g2).count() != 2 {
                continue;
            }
            stepped.insert(*e2, (*g2, *g1, *e1));
            partial.insert(*e2);
        }
    }
    // The faces a step joins are one face of the sheet's side: each takes the lowest of them.
    let mut one_face: Vec<usize> = (0..count).collect();
    let mut joining = true;
    while joining {
        not_stopped()?;
        joining = false;
        for &(g1, g2, _) in stepped.values() {
            if let (Some(&x), Some(&y)) = (one_face.get(g1), one_face.get(g2))
                && x != y
            {
                one_face.iter_mut().filter(|k| **k == x.max(y)).for_each(|k| *k = x.min(y));
                joining = true;
            }
        }
    }
    // The two faces each edge is between (one face twice for a roll's own seam), per-face
    // incident edges in ascending edge order, and which faces meet at an edge.
    let mut edge_pair: Vec<Option<(usize, usize)>> = Vec::with_capacity(edge_count);
    let mut face_edges: Vec<Vec<(usize, usize)>> = vec![Vec::new(); count];
    let mut meeting: BTreeSet<(usize, usize)> = BTreeSet::new();
    for e in 0..edge_count {
        let p = match stepped.get(&e) {
            Some(&(g1, g2, _)) => Some((g1, g2)),
            None if unjoined.contains(&e) => None,
            None => faces_of(e),
        };
        edge_pair.push(p);
        if let Some((x, y)) = p {
            meeting.insert((x, y));
            meeting.insert((y, x));
            if let Some(fe) = face_edges.get_mut(x) {
                fe.push((e, y));
            }
            if y != x
                && let Some(fe) = face_edges.get_mut(y)
            {
                fe.push((e, x));
            }
        }
    }
    let mut pair_counts = BTreeMap::new();
    for (x, y) in edge_pair.iter().flatten() {
        let mut pair = [*x, *y];
        pair.sort();
        *pair_counts.entry(pair).or_insert(0usize) += 1;
    }
    let source_edge = |edge: usize| -> Option<ConvertedEdge> {
        let (x, y) = edge_pair.get(edge).copied().flatten()?;
        let mut faces = [x, y];
        faces.sort();
        (x != y && pair_counts.get(&faces) == Some(&1)).then_some(ConvertedEdge { edge, faces })
    };
    let pair = |e: usize| edge_pair.get(e).copied().flatten();
    let edges_of = |f: usize| face_edges.get(f).map(Vec::as_slice).unwrap_or(&[]);
    let touches = |g: usize, h: usize| meeting.contains(&(g, h));

    let charts: Vec<Option<(Region2, Vec<UseChart>)>> = if (recognizing && !surface) || !engraved.is_empty() {
        let chart = |f: usize| not_stopped().map(|()| probe(f).and_then(|s| face_chart(b, &q, &s, f, sag, tol).ok()));
        (0..count).map(chart).collect::<Result<_>>()?
    } else {
        (0..count).map(|_| None).collect()
    };
    let chart_boxes: Vec<Option<solidcraft_geom::Aabb2>> =
        charts.iter().map(|c| c.as_ref().map(|(r, _)| crate::sheet_surface_cuts::loop_box(&r.outer))).collect();
    let extent = |f: usize| -> f64 {
        let Some(Some((_, uses))) = charts.get(f) else { return 0.0 };
        let (big, small) =
            (Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY));
        let (lo, hi) = uses.iter().flat_map(|u| &u.points).fold((big, small), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        if lo.x <= hi.x { lo.dist(hi) } else { 0.0 }
    };
    let cut = |a: &[Region2], b: &[Region2], op: solidcraft_kernel::BoolOp| solidcraft_kernel::planar_regions_boolean(a, b, op, tol).ok();
    let area = |r: &[Region2]| r.iter().map(Region2::area).sum::<f64>();
    // Face `g`, level with face `f` (see `level_of`), in `f`'s parameters: each of its points
    // where the normal through it meets `f`. A roll's chart is laid a turn either way too, where
    // that covers more of `f`.
    let projected = |f: usize, g: usize| -> Option<Region2> {
        let (sf, sg) = (probe(f)?, probe(g)?);
        let rf = &charts.get(f)?.as_ref()?.0;
        let (twin, shift) = charted_on(&sf, &sg)?;
        let (rg, _) = face_chart(b, &q, &twin, g, sag, tol).ok()?;
        if !sf.angular() {
            return Some(Rigid2::shifted(shift).region(&rg));
        }
        [0.0, -std::f64::consts::TAU, std::f64::consts::TAU]
            .iter()
            .map(|k| Rigid2::shifted(shift + Vec2::new(0.0, *k)).region(&rg))
            .map(|r| {
                let on = cut(std::slice::from_ref(rf), std::slice::from_ref(&r), solidcraft_kernel::BoolOp::Intersect).map_or(0.0, |x| area(&x));
                (on, r)
            })
            .max_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, r)| r)
    };
    // Conservative 2D projected AABB pre-filter for `behinds`: skips re-charting and planar
    // booleans for parallel/coaxial faces whose projected extent cannot reach `open_box`.
    let pad = tol * 100.0 + sag;
    let may_overlap = |sf: &Shape, sg: &Shape, g: usize, open_box: &solidcraft_geom::Aabb2| -> bool {
        let Some(gb) = chart_boxes.get(g).copied().flatten() else { return true };
        if gb.is_empty() || open_box.is_empty() {
            return true;
        }
        match (*sf, *sg) {
            (Shape::Plane { plane: pf, .. }, Shape::Plane { plane: pg, .. }) => {
                let mut mapped = solidcraft_geom::Aabb2::EMPTY;
                for c in [Vec2::new(gb.min.x, gb.min.y), Vec2::new(gb.max.x, gb.min.y), Vec2::new(gb.max.x, gb.max.y), Vec2::new(gb.min.x, gb.max.y)]
                {
                    mapped.add(pf.to_local(pg.to_world(c)));
                }
                mapped.is_empty() || open_box.meets(&mapped.inflated(pad))
            }
            (Shape::Cylinder { origin: of, axis: af, .. }, Shape::Cylinder { origin: og, axis: ag, .. }) => {
                let (s, shift) = (af.dot(ag), (og - of).dot(af));
                let (x0, x1) = (gb.min.x * s + shift, gb.max.x * s + shift);
                let (lo, hi) = (x0.min(x1), x0.max(x1));
                !(open_box.max.x < lo - pad || hi + pad < open_box.min.x)
            }
            (Shape::Cone { apex: af, axis, half, .. }, Shape::Cone { apex: ag, .. }) => {
                let dx = (ag - af).dot(axis) * half.det_cos();
                !(open_box.max.x < gb.min.x + dx - pad || gb.max.x + dx + pad < open_box.min.x)
            }
            _ => true,
        }
    };
    // Recognizing, behind face `f`: of the faces level with it that face back at it from inside
    // its material, the one it meets first over the most of its area (a shell's or a plate's other
    // side), and how far behind it lies; with `true`, that it faces back. Found from the faces'
    // surfaces and loops: nearest first, each face takes what of `f` the nearer ones left, so a
    // wall's inside face comes before the wall across the part, and a recess's floor in the other
    // side takes only its own small part.
    // Converting, no face has one: every face is a panel of the sheet, however near another faces
    // back at it, as a surface body's faces always are (it has no thickness of its own).
    // A boolean of what is left of `f` that fails is the error: read as nothing left, the faces
    // farther behind would go unread, and the nearer side could be taken for none.
    let behinds: Vec<Option<(f64, usize)>> = (0..count)
        .map(|f| -> Result<Option<(f64, usize)>> {
            not_stopped()?;
            let Some(sf) = probe(f).filter(|_| recognizing && !surface) else { return Ok(None) };
            let mut found: Vec<(f64, usize)> = (0..count)
                .filter(|g| *g != f)
                .filter_map(|g| {
                    let (depth, same) = level_of(&sf, &probe(g)?, tol)?;
                    (!same && depth > tol).then_some((depth, g))
                })
                .collect();
            found.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
            let Some(Some((chart, _))) = charts.get(f) else { return Ok(None) };
            let mut open = vec![chart.clone()];
            let mut open_area = area(&open);
            let mut open_box = chart_boxes.get(f).copied().flatten().unwrap_or(solidcraft_geom::Aabb2::EMPTY);
            let mut best: Option<(f64, f64, usize)> = None;
            for (depth, g) in found {
                if best.is_some_and(|(best_area, ..)| open_area <= best_area) {
                    break;
                }
                not_stopped()?;
                if let Some(sg) = probe(g)
                    && !may_overlap(&sf, &sg, g, &open_box)
                {
                    continue;
                }
                let Some(p) = projected(f, g) else { continue };
                let p = std::slice::from_ref(&p);
                let inter = solidcraft_kernel::planar_regions_boolean(&open, p, solidcraft_kernel::BoolOp::Intersect, tol)?;
                if inter.is_empty() {
                    continue;
                }
                let first = area(&inter);
                if first > tol * tol && best.is_none_or(|(a, ..)| first > a) {
                    best = Some((first, depth, g));
                }
                open = solidcraft_kernel::planar_regions_boolean(&open, p, solidcraft_kernel::BoolOp::Cut, tol)?;
                if open.is_empty() {
                    break;
                }
                open_area = area(&open);
                if best.is_some_and(|(best_area, ..)| open_area <= best_area) {
                    break;
                }
                open_box = open.iter().fold(solidcraft_geom::Aabb2::EMPTY, |b, r| b.union(&crate::sheet_surface_cuts::loop_box(&r.outer)));
            }
            Ok(best.map(|(_, depth, g)| (depth, g)))
        })
        .collect::<Result<_>>()?;
    let behind = |f: usize| behinds.get(f).copied().flatten().map(|(d, g)| (d, g, true));

    // Recognizing, a face that another faces back at a small distance behind, as a shell's or a
    // plate's do: the sheet keeps that thickness and its material. (Converting, none: see
    // `behinds`.)
    let thin = |f: usize| behind(f).filter(|(d, _, back)| *back && *d > 0.0 && d * 6.0 <= extent(f)).map(|(d, ..)| d);
    // A face's area, exactly from its chart: a plane's chart is the plane, a cylinder's runs along
    // its axis and round it in radians. A cone's is no constant times its chart's: none.
    let face_area = |f: usize| -> f64 {
        let chart = charts.get(f).and_then(Option::as_ref).map_or(0.0, |(r, _)| r.area().abs());
        match probe(f) {
            Some(Shape::Plane { .. }) => chart,
            Some(Shape::Cylinder { radius, .. }) => chart * radius,
            _ => 0.0,
        }
    };
    // Gross outline area of face `f` (excluding inner hole/cutout loops), so cutting holes into
    // a face does not shrink it below an equal-sized un-drilled side face (#35292).
    let face_outer_area = |f: usize| -> f64 {
        let chart = charts.get(f).and_then(Option::as_ref).map_or(0.0, |(r, _)| r.outer.signed_area().abs());
        match probe(f) {
            Some(Shape::Plane { .. }) => chart,
            Some(Shape::Cylinder { radius, .. }) => chart * radius,
            _ => 0.0,
        }
    };
    let face_holes = |f: usize| -> f64 {
        let n = charts.get(f).and_then(Option::as_ref).map_or(0usize, |(r, _)| r.holes.len());
        f64::from(u32::try_from(n).unwrap_or(u32::MAX))
    };
    // Recognizing, where the walk starts, and so which side of a shell or a plate is the sheet's
    // surface: the face given, else the face with the largest outer outline area that has another
    // behind it; of two with the same outer area (e.g. a square bar's sides), the one carrying
    // more inner cutouts/holes, then the one facing most up, then most along y and x, then the
    // one higher up; and from there the larger of the body's two sides (below). Chosen from the
    // picks and the geometry, never from the order of the body's faces. Converting, the body is
    // surfaces, which take the rule's thickness: every face is the sheet's (the faces picked, with
    // every face a bend joins to them), and nothing depends on where the walk starts.
    let first_thin = match faces {
        SheetFaces::Sheet { face: Some(p), .. } => {
            let f = face_at(p, "surface face")?;
            match thin(f) {
                Some(d) => Some((f, d)),
                None => return err(format!("the face at {} has no face behind it a sheet's thickness away: Convert takes its surfaces", at(p))),
            }
        }
        SheetFaces::AllBut(_) | SheetFaces::Picked(_) => None,
        SheetFaces::Sheet { face: None, .. } => {
            let facing = |f: usize| {
                let p = face_point(&q, f).unwrap_or_default();
                let n = probe(f).map_or(Vec3::default(), |s| s.out(p));
                [n.z, n.y, n.x, p.z, p.y, p.x]
            };
            let faces: Vec<(usize, f64)> = (0..count).filter_map(|f| thin(f).map(|d| (f, d))).collect();
            let keys = faces.iter().map(|&(f, _)| {
                let [nz, ny, nx, pz, py, px] = facing(f);
                [face_outer_area(f), face_holes(f), nz, ny, nx, pz, py, px]
            });
            // Each in turn, a number as far from another as rounding allows: a plate stood on its
            // edge by a turn of 90 degrees has an up of about 6e-17 on one side and -6e-17 on the
            // other, which is not a side facing more up.
            highest(keys.collect(), |i, top| match i {
                0 => 1e-9 * top.abs(),
                1 => 0.5,
                2..=4 => 1e-9,
                _ => tol,
            })
            .and_then(|i| faces.get(i).copied())
        }
    };
    if recognizing && first_thin.is_none() {
        return err("not sheet metal: no face of the body has another facing back at it a small, even distance behind; Convert takes its surfaces");
    }
    let (start, sheet) = match (first_thin, &chosen) {
        (Some((f, d)), _) => (f, Some(d)),
        (None, Some(_)) => match first_pick {
            Some(f) => (f, None),
            None => return err("pick a face of the sheet"),
        },
        (None, None) => match (0..count).find(|f| probe(*f).is_some()) {
            Some(f) => (f, None),
            None => return err("not supported yet: a body with no face that is a plane, a cylinder or a cone"),
        },
    };
    let own = sheet.map(|d| (d * 1e9).round() / 1e9);
    // The rule; measuring, there is none, and the body's own thickness stands in for the rule's.
    let rule = match rule {
        Some(rule) => Some(rule(None)?),
        None => None,
    };
    let t = match (&rule, own) {
        (Some(rule), _) => rule.thickness,
        (None, Some(d)) => d,
        (None, None) => return err("not sheet metal: the body has no even thickness of its own"),
    };
    // The body as modelled: its own thickness where Recognize read one, else the rule's.
    let modelled_t = own.unwrap_or(t);
    let shapes: Vec<std::result::Result<Shape, &'static str>> =
        (0..count).map(|f| not_stopped().map(|()| Shape::of(b, &q, f, outward && sheet.is_none(), tol))).collect::<Result<_>>()?;
    let shape = |f: usize| shapes.get(f).copied().unwrap_or(Err("a face the body does not have"));
    // The angle between two unit normals, and whether they point the same way.
    let between = |a: Vec3, b: Vec3| a.dot(b).clamp(-1.0, 1.0).det_acos();
    let meet = |a: Vec3, b: Vec3| between(a, b) <= SMOOTH;
    // Whether faces of shapes `x` and `y` meet smoothly at edge `e`: their normals at its middle.
    // Two planes need no point, a plane's normal being the same all over it. Any other two faces
    // at an edge with no middle can't be read: not smooth, and the body is refused (`no_middle`)
    // before anything read from it is given, as no seam is told from a rip there.
    let no_middle = std::cell::Cell::new(false);
    let turn = |e: usize, x: &Shape, y: &Shape| -> Option<f64> {
        match (middle_of(e), x, y) {
            (Some(m), ..) => Some(between(x.out(m), y.out(m))),
            (None, Shape::Plane { out: a, .. }, Shape::Plane { out: b, .. }) => Some(between(*a, *b)),
            (None, ..) => {
                no_middle.set(true);
                None
            }
        }
    };
    // The radius of a wide round (a roll by [`ROLL_FROM`], no modelled bend) whose axis edge `e` runs
    // along to within `sine`, recognizing.
    let wide_round = |e: usize, s: &Shape, sine: f64| -> Option<f64> {
        let Shape::Cylinder { axis, radius, inward, .. } = *s else { return None };
        let inside = if inward { radius - modelled_t } else { radius };
        let [t0, t1] = q.edge_interval(e).filter(|_| recognizing && inside >= ROLL_FROM * t)?;
        cad_geom::sheet_round::runs_along(q.edge_at(e, t0)?.0, q.edge_at(e, t1)?.0, axis, sine)?.then_some(radius)
    };
    // The radius of a wide round that meets a plane along a straight edge. Of two wide rounds that
    // meet, the radius at which their angle is both their misses: each misses the line they would
    // share by its own.
    let wide = |e: usize, x: &Shape, y: &Shape| -> Option<f64> {
        let round = |s: &Shape| wide_round(e, s, 1e-6);
        match (x, y) {
            (Shape::Cylinder { .. }, Shape::Plane { .. }) => round(x),
            (Shape::Plane { .. }, Shape::Cylinder { .. }) => round(y),
            (Shape::Cylinder { .. }, Shape::Cylinder { .. }) => round(x).zip(round(y)).map(|(a, b)| a * b / (a + b)),
            _ => None,
        }
    };
    // A wide round of a sheet runs on into its walls a hair off smoothly too, as one drawn with
    // rounded coordinates does (#40049): the joint is a seam (see [`onto_walls`]).
    let smooth = |e: usize, x: &Shape, y: &Shape| -> bool {
        turn(e, x, y).is_some_and(|a| a <= SMOOTH || (a <= HAIR_TURN && wide(e, x, y).is_some_and(|r| a * r <= WIDE_MISS)))
    };
    // Whether a cylinder runs into a plane at edge `e`, as a bend modelled with its radius does:
    // smoothly, or a hair off it, as in a section drawn with rounded coordinates (#9644). The line
    // the cylinder would touch the plane at is then within ten tolerances of the edge. What is
    // `smooth` is tangent too: the walk crosses every edge that becomes a seam (#40049).
    let tangent = |e: usize, x: &Shape, y: &Shape| -> bool {
        let Some(a) = turn(e, x, y) else { return false };
        smooth(e, x, y)
            || match (x, y) {
                (Shape::Cylinder { radius, .. }, Shape::Plane { .. }) | (Shape::Plane { .. }, Shape::Cylinder { radius, .. }) => {
                    a <= HAIR_TURN && a * radius <= tol * 10.0
                }
                _ => false,
            }
    };
    let refuse_unread = || -> Result<()> {
        if no_middle.get() { err("not supported yet: an edge between two faces of the body has no middle to read it at") } else { Ok(()) }
    };

    // The faces of the sheet: converting, every face; recognizing, the side of the shell or the
    // plate the start is on. That side runs on smoothly, or across a sharp edge between two planes
    // that is no rim: a face's rims (its thickness faces) touch the face behind it. A wall's
    // outside that runs on in one plane with the base's edge touches it too, and is told from a
    // rim by standing the sheet's thickness in front of the face behind it, unless the face
    // crossed from meets that wall's inside as well: the inside is then the wall's face on its
    // side, and the outside (one face with the base's edge strips beside the wall) a rim from
    // there. A face whose face behind is the sheet's is the sheet's other side.
    let thick = |g: usize| sheet.is_some_and(|d| behind(g).is_some_and(|(e, _, back)| back && (e - d).abs() <= tol * 10.0));
    let touches_across =
        |g: usize, h: usize| touches(g, h) || one_face.iter().enumerate().any(|(k, &o)| k != h && Some(&o) == one_face.get(h) && touches(g, k));
    let rim = |f: usize, g: usize| -> bool {
        let Some((_, h, _)) = behind(f) else { return false };
        touches_across(g, h) && (!thick(g) || behind(g).is_some_and(|(_, inside, _)| touches_across(f, inside)))
    };
    // Recognizing, what each loop of a shell's or a plate's face opens onto (see `Opening`),
    // followed across the faces round it to the first faces level with it.
    let mut around: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); count];
    for (x, y) in edge_pair.iter().copied().flatten() {
        if x != y {
            around.get_mut(x).map(|a| a.insert(y));
            around.get_mut(y).map(|a| a.insert(x));
        }
    }
    let opening = |f: usize, edges: &[usize]| -> Opening {
        let Some(sf) = probe(f) else { return Opening::Open };
        let mut seen = BTreeSet::from([f]);
        let mut queue: VecDeque<usize> = edges.iter().filter_map(|e| pair(*e)).flat_map(|(x, y)| [x, y]).filter(|g| *g != f).collect();
        let (mut walls, mut levels) = (BTreeSet::new(), Vec::new());
        while let Some(g) = queue.pop_front() {
            if !seen.insert(g) {
                continue;
            }
            match probe(g).and_then(|sg| level_of(&sf, &sg, tol)) {
                Some((depth, same)) => levels.push((g, depth, same)),
                None => {
                    walls.insert(g);
                    queue.extend(around.get(g).into_iter().flatten().copied());
                }
            }
        }
        let near = tol * 10.0;
        // Faces standing in front of the face that are only the ends of the sheet's own walls
        // (each a rim of a wall with the sheet's thickness behind it), walls whose faces behind
        // run round to the face's other side, are walls bent up from the face (a collar's round
        // an opening, read from its inside; a tongue's), not material standing on it. A wall that
        // ends on a floor on both its sides (the face, or a face level with it, facing its way and
        // not in front of it: the plate's own face inside the walls, or a recess's floor) stands
        // on the plate, however the others run on; a wall bent up from the face ends on it on one
        // side only, its other side running on round the bend to the face's other side.
        let other = behind(f).filter(|h| h.2).map(|h| h.1);
        let floor = |g: usize| g == f || probe(g).and_then(|sg| level_of(&sf, &sg, tol)).is_some_and(|(depth, same)| same && depth > -near);
        let on_floor = |g: usize| around.get(g).is_some_and(|a| a.iter().any(|h| floor(*h)));
        let walls_of_sheet = || {
            let thick_walls = || walls.iter().copied().filter(|w| thick(*w));
            levels.iter().filter(|(_, depth, _)| *depth < -near).all(|(s, ..)| thick_walls().any(|w| rim(w, *s)))
                && other.is_some_and(|h| thick_walls().filter_map(&behind).any(|(_, inside, _)| inside == h || touches(inside, h)))
                && thick_walls().all(|w| !(on_floor(w) && behind(w).is_some_and(|(_, inside, _)| on_floor(inside))))
        };
        if let Some((g, ..)) = levels.iter().find(|(_, depth, _)| *depth < -near).filter(|_| !walls_of_sheet()) {
            let standing = levels.iter().filter(|(_, depth, _)| *depth < -near).map(|x| x.0);
            return Opening::Raised(*g, walls.into_iter().chain(standing).collect());
        }
        let floors: Vec<usize> = levels.iter().filter(|(_, depth, same)| *same && *depth > near).map(|x| x.0).collect();
        if !floors.is_empty() {
            return Opening::Recess(walls.into_iter().chain(floors).collect());
        }
        if levels.iter().any(|(_, depth, same)| !*same && *depth > near) { Opening::Through(walls) } else { Opening::Open }
    };
    // Each face's inner loops (their edges: its holes, and the openings of recesses and bosses)
    // and what they open onto, for a shell's or a plate's faces. Its outer loop is the panel's
    // outline: the faces round it are the sheet's rims or its other panels.
    let loops_of = |f: usize| -> Result<Vec<(Vec<usize>, Opening)>> {
        not_stopped()?;
        let (Some(loops), Some(Some((region, uses)))) = (q.face_loops(f), charts.get(f)) else { return Ok(Vec::new()) };
        let outer = |edges: &[usize]| {
            let first = edges.first().and_then(|e| uses.iter().find(|u| u.edge == *e)).and_then(|u| u.chart.first().copied());
            first.is_some_and(|c| region.outer.segs.iter().any(|s| s.point_at(s.closest_param(c).clamp(0.0, 1.0)).dist(c) <= tol * 100.0))
        };
        loops
            .into_iter()
            .filter_map(|l| match l {
                TopoLoop::Edges(edges) => Some(edges.into_iter().map(|(e, _)| e as usize).collect::<Vec<usize>>()),
                TopoLoop::Vertex(_) => None,
            })
            .filter(|edges| !outer(edges))
            .map(|edges| -> Result<(Vec<usize>, Opening)> {
                not_stopped()?;
                let what = opening(f, &edges);
                Ok((edges, what))
            })
            .collect()
    };
    let openings: Vec<Vec<(Vec<usize>, Opening)>> = if sheet.is_some() { (0..count).map(loops_of).collect::<Result<_>>()? } else { Vec::new() };
    // A face of a recess in face `f` (its wall or its floor): no panel; the recess is read onto
    // `f`'s panel once the sheet is built (see `sheet_surface_cuts`). A face of material standing
    // on `f` (a boss) is none either: the walk does not cross onto it, and `f`'s panel refuses it
    // as no sheet of even thickness. The sheet's own walls bent up from `f` are no boss (see
    // `opening`): the walk crosses onto them as onto any panel.
    let recessed = |f: usize, g: usize| -> bool {
        openings
            .get(f)
            .is_some_and(|ls| ls.iter().any(|(_, what)| matches!(what, Opening::Recess(faces) | Opening::Raised(_, faces) if faces.contains(&g))))
    };
    // The side a walk from face `from` reaches, crossing onto none of the faces in `rims`.
    let reach = |from: usize, rims: &BTreeSet<usize>| -> Result<BTreeSet<usize>> {
        let mut side = BTreeSet::from([from]);
        let mut queue = VecDeque::from([from]);
        while let Some(f) = queue.pop_front() {
            not_stopped()?;
            for &(e, g) in edges_of(f) {
                if g == f || side.contains(&g) {
                    continue;
                }
                let crosses = sheet.is_none() || {
                    let rim = rim(f, g);
                    let other_side = behind(g).is_some_and(|h| side.contains(&h.1));
                    match (shape(f), shape(g)) {
                        (Ok(sf), Ok(sg)) => {
                            !rim && !other_side
                                && !rims.contains(&g)
                                && !recessed(f, g)
                                && (tangent(e, &sf, &sg) || matches!((sf, sg), (Shape::Plane { .. }, Shape::Plane { .. })))
                        }
                        _ => false,
                    }
                };
                if crosses {
                    side.insert(g);
                    queue.push_back(g);
                }
            }
        }
        Ok(side)
    };
    // The side a walk from face `from` reaches. A face that a face of the side, one with the
    // sheet's thickness behind it, has for a rim is no face of the side, whichever face the walk
    // meets it from first: a plate's end, a rim of its face, is met as well from a wall's outside
    // that runs on in one plane with the plate's edge (as a bracket's does), which takes it for
    // none, its own face behind lying elsewhere. So the walk is taken again with such faces left
    // out, until the side holds none.
    let walk = |from: usize| -> Result<BTreeSet<usize>> {
        let mut rims: BTreeSet<usize> = BTreeSet::new();
        loop {
            let side = reach(from, &rims)?;
            if sheet.is_none() {
                return Ok(side);
            }
            let more: Vec<usize> =
                side.iter().copied().filter(|g| *g != from && side.iter().any(|k| k != g && thick(*k) && touches(*k, *g) && rim(*k, *g))).collect();
            if more.is_empty() {
                return Ok(side);
            }
            rims.extend(more);
        }
    };
    let mut side = walk(start)?;
    // Recognizing with no face given, a shell's or a plate's surface is the larger of its two
    // sides, the outside of its bends (by `face_area`, a cone's left out); of two as large (a
    // plate's), the side of its largest face, where the walk started.
    let mut start = start;
    let given = matches!(faces, SheetFaces::Sheet { face: Some(_), .. });
    if let (false, Some(_), Some((_, h, true))) = (given, sheet, behind(start)) {
        let size = |s: &BTreeSet<usize>| -> f64 { s.iter().map(|f| face_area(*f)).sum() };
        let other = walk(h)?;
        if size(&other) > size(&side) * (1.0 + 1e-9) {
            (start, side) = (h, other);
        }
    }
    // Recognizing, every face of the side has its other side the sheet's thickness behind it, or
    // none: a body of walls of two thicknesses is no one sheet.
    if let (true, Some(d)) = (recognizing, sheet) {
        let mut found: Vec<f64> =
            side.iter().filter_map(|g| behind(*g)).filter(|(e, _, back)| *back && (e - d).abs() > tol * 10.0).map(|(e, ..)| e).collect();
        if !found.is_empty() {
            found.push(d);
            found.sort_by(f64::total_cmp);
            found.dedup_by(|x, y| (*x - *y).abs() <= tol * 10.0);
            let list: Vec<String> = found.iter().map(|e| format!("{e:.3}")).collect();
            return err(format!("walls {} mm thick: not one sheet; Convert takes its surfaces", list.join(" and ")));
        }
    }

    // The walk can't cross a surface that is no panel, bend or roll, so a fold running on from
    // the sheet through one (a hem round a bend is a torus) was dropped without a word (#36249).
    // Only such a face is refused: one the sheet runs on into smoothly, that is one side of a
    // wall of the sheet's thickness, and no part of a recess or a boss. What else the walk
    // leaves (an island in a pocket, walls standing on a plate) is read, or refused, below.
    let mut coverage_notes = Vec::new();
    if let (true, Some(d)) = (recognizing && !surface, sheet) {
        let mut skins = side.clone();
        for &f in &side {
            if let Some((_, back, true)) = behind(f)
                && !skins.contains(&back)
            {
                skins.extend(walk(back)?);
            }
        }
        let opened: BTreeSet<usize> = skins
            .iter()
            .filter_map(|f| openings.get(*f))
            .flatten()
            .filter_map(|(_, what)| match what {
                Opening::Recess(faces) | Opening::Raised(_, faces) => Some(faces),
                Opening::Through(_) | Opening::Open => None,
            })
            .flatten()
            .copied()
            .collect();
        // Skip is intentional: a face met only by skipped skins (or their opposites), or by
        // what lies beyond them, is outside the requested sheet.
        let mut omitted = skipped.clone();
        for &f in &skipped {
            if let Some((_, back, true)) = behind(f) {
                omitted.insert(back);
            }
        }
        if !omitted.is_empty() {
            // Keep the two skins connected to the starting panel without crossing a skip.
            // A panel beyond a skipped flange must not bring a fold farther out back into
            // the check.
            let root = (!omitted.contains(&start)).then_some(start).or_else(|| side.iter().copied().find(|f| !omitted.contains(f)));
            let mut kept = BTreeSet::new();
            let mut queue: VecDeque<usize> = root.into_iter().collect();
            if let Some((_, back, true)) = root.and_then(behind) {
                queue.push_back(back);
            }
            while let Some(f) = queue.pop_front() {
                if omitted.contains(&f) || !skins.contains(&f) || !kept.insert(f) {
                    continue;
                }
                queue.extend(around.get(f).into_iter().flatten().copied());
            }
            omitted.extend(skins.difference(&kept).copied());
        }
        let normal = |f: usize, p: Vec3| q.face_uv(f, p, near).and_then(|uv| q.face_normal(f, uv));
        // The face across a wall `d` thick from face `g`: `d` into the material from a point
        // inside `g`, facing the other way. Points inside, as a rounded edge's tangent line
        // lies `d` from the plate's other side without being a wall.
        let across_wall = |g: usize| -> Option<usize> {
            at_points_inside(b, &q, g, (tol * 10.0, near), |p, n| {
                let back = p - n * d;
                q.faces_at(back, tol * 10.0).into_iter().map(|(_, h)| h).find(|&h| h != g && normal(h, back).is_some_and(|m| meet(n, -m)))
            })
        };
        let mut missing = BTreeSet::new();
        for &f in skins.difference(&omitted) {
            for &(e, g) in edges_of(f) {
                not_stopped()?;
                if shape(g).is_ok() || omitted.contains(&g) || opened.contains(&g) || missing.contains(&g) {
                    continue;
                }
                let smooth_on = middle_of(e).is_some_and(|m| normal(f, m).zip(normal(g, m)).is_some_and(|(a, b)| meet(a, b)));
                // Of a wall's two sides one is named: skipping either leaves both out.
                if smooth_on && across_wall(g).is_some_and(|h| !omitted.contains(&h) && !missing.contains(&h)) {
                    missing.insert(g);
                }
            }
        }
        // Name the doubly curved fold first, rather than a returning panel beyond it.
        let torus = missing.iter().copied().find(|f| matches!(face_surface(b, *f), Some(FaceSurface::Torus { .. })));
        if let Some(f) = torus.or_else(|| missing.first().copied()) {
            let place = |f: usize| (face_names.get(f).cloned().unwrap_or_else(|| f.to_string()), at(face_point(&q, f).unwrap_or_default()));
            let (name, point) = place(f);
            let reason = if torus.is_some() {
                "This torus face curves in two directions and cannot be unfolded."
            } else {
                "The face is not accounted for by a panel, bend, roll or sheet edge."
            };
            if require_all {
                // Every other such face too (a drawn box has one at each corner), so that they can
                // all be skipped at once.
                const NAMED: usize = 12;
                let mut others: Vec<String> = missing.iter().filter(|g| **g != f).map(|g| place(*g)).map(|(n, p)| format!("`{n}` {p}")).collect();
                let unnamed = others.len().saturating_sub(NAMED);
                others.truncate(NAMED);
                let mut others = others.join(", ");
                if unnamed > 0 {
                    others.push_str(&format!(" (+{unnamed})"));
                }
                let way_out = if others.is_empty() {
                    "Pick this face in Skip Faces to leave it out.".to_string()
                } else {
                    format!("The same goes for: {others}. Pick all of these faces in Skip Faces to leave them out.")
                };
                return err(if torus.is_some() {
                    format!(
                        "Cannot recognise sheet metal: a hem or fold follows a bend at face `{name}` at {point}. \
                         {reason} The solid is unchanged. {way_out}"
                    )
                } else {
                    format!(
                        "Cannot recognise sheet metal: face `{name}` at {point} is not accounted for by a panel, bend, roll or sheet edge. \
                         The solid is unchanged. {way_out}"
                    )
                });
            }
            coverage_notes.push(format!(
                "Material is missing from the recognised sheet at face `{name}` at {point}. {reason} \
                 This saved recognition keeps its previous result."
            ));
        }
    }

    // A wide round that misses a wall by more than a hair, but was meant to run into it (#40049):
    // the walk stops there, and what lies beyond would be left out without a word. A wall the walk
    // reached another way (round a tube) is no such: the sheet is cut open at the edge. So with any
    // round the walk did not cross to or from a wide one, whatever kept the two from joining.
    if let (true, Some(d)) = (recognizing && !surface, sheet) {
        // Whether another face lies about the sheet's thickness behind face `g`, facing back.
        let walled = |g: usize| -> bool {
            at_points_inside(b, &q, g, (tol * 10.0, near), |p, n| {
                let back = p - n * d;
                q.faces_at(back, d * NEARLY)
                    .into_iter()
                    .any(|(_, h)| h != g && q.face_uv(h, back, d).and_then(|uv| q.face_normal(h, uv)).is_some_and(|m| between(n, -m) <= 2.0 * NEARLY))
                    .then_some(())
            })
            .is_some()
        };
        let missed = side.difference(&skipped).flat_map(|&f| edges_of(f).iter().map(move |&(e, g)| (f, e, g))).find_map(|(f, e, g)| {
            let (Ok(sf), Ok(sg)) = (shape(f), shape(g)) else { return None };
            let a = turn(e, &sf, &sg).filter(|a| *a <= NEARLY && !tangent(e, &sf, &sg))?;
            wide_round(e, &sf, NEARLY).or_else(|| wide_round(e, &sg, NEARLY))?;
            (!side.contains(&g) && !skipped.contains(&g) && !rim(f, g) && !recessed(f, g) && walled(g)).then_some((middle_of(e)?, a))
        });
        if let Some((p, a)) = missed {
            let said = format!("the bend's round meets the face beside it at {} at an angle of {:.4}°, not smoothly", at(p), a.to_degrees());
            if require_all {
                return err(format!("{said}: make the round tangent to the face"));
            }
            coverage_notes.push(format!("{said}: what lies beyond it is left out. This saved recognition keeps its previous result."));
        }
    }

    // A pick on the other side of a shell or a plate is the face, or the edge, across the
    // thickness from it on the side the sheet is.
    let across = |g: usize| behind(g).filter(|h| h.2).map(|h| h.1);
    let on_side = |g: usize| if side.contains(&g) { Some(g) } else { across(g).filter(|h| side.contains(h)) };
    let on_side_edge = |e: usize| -> Option<usize> {
        let (x, y) = pair(e)?;
        if side.contains(&x) && side.contains(&y) {
            return Some(e);
        }
        let (hx, hy, m) = (on_side(x)?, on_side(y)?, middle_of(e)?);
        edges_of(hx)
            .iter()
            .copied()
            .filter(|&(_, other)| other == hy)
            .filter_map(|(f, _)| middle_of(f).map(|n| (f, n.dist(m))))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(f, _)| f)
    };
    // The edges bent. A bend modelled with its radius may be picked on a tangent edge of its
    // roll: that is a pick of the roll.
    let mut bent: BTreeSet<usize> = BTreeSet::new();
    let mut rolled: BTreeSet<usize> = rolled.iter().filter_map(|g| on_side(*g)).collect();
    for e in 0..edge_count {
        not_stopped()?;
        let Some((x, y)) = pair(e).filter(|_| picked(bends, e)) else { continue };
        match (shape(x), shape(y)) {
            (Ok(sx), Ok(sy)) if x != y && tangent(e, &sx, &sy) => rolled.extend([x, y].into_iter().filter(|g| is_roll(*g)).filter_map(on_side)),
            _ => bent.extend(on_side_edge(e)),
        }
    }
    // The planes a cylinder meets smoothly along its edges.
    let planes_beside = |g: usize| -> BTreeSet<usize> {
        let Ok(sg) = shape(g) else { return BTreeSet::new() };
        edges_of(g)
            .iter()
            .copied()
            .filter_map(|(e, h)| {
                if h == g {
                    return None;
                }
                let sh = shape(h).ok()?;
                (matches!(sh, Shape::Plane { .. }) && tangent(e, &sg, &sh)).then_some(h)
            })
            .collect()
    };
    // Faces `g` and `h` of one cylinder between the same two planes: pieces of one bend that
    // cut-outs across it parted.
    let one_bend = |g: usize, h: usize| -> bool {
        let Ok(Shape::Cylinder { origin: o1, axis: a1, radius: r1, inward: i1, .. }) = shape(g) else { return false };
        let Ok(Shape::Cylinder { origin: o2, axis: a2, radius: r2, inward: i2, .. }) = shape(h) else { return false };
        let off = (o2 - o1) - a1 * (o2 - o1).dot(a1);
        let planes = planes_beside(g);
        let coaxial = a1.cross(a2).len() <= 1e-9 && off.len() <= tol * 10.0;
        coaxial && (r1 - r2).abs() <= tol * 10.0 && i1 == i2 && planes.len() == 2 && planes == planes_beside(h)
    };
    // The faces that run on smoothly from face `g` at its edges.
    let joined = |g: usize| -> BTreeSet<usize> {
        let Ok(sg) = shape(g) else { return BTreeSet::new() };
        edges_of(g)
            .iter()
            .copied()
            .filter_map(|(e, h)| (h != g && side.contains(&h) && shape(h).is_ok_and(|sh| tangent(e, &sg, &sh))).then_some(h))
            .collect()
    };
    // A modelled bend picked on its roll across the thickness from the faces picked: its outside
    // where they are its inside, or the other way round. Converting, every face taken is a panel
    // (see `behinds`), so that roll and the faces it runs into would be panels of the other side,
    // their material meeting the faces picked. The bend is the roll of the same axis, of another
    // radius, that runs smoothly into what the faces picked reach through the bends and rolls
    // picked; the pick is its (`twins`). A roll with no such one, or with two that are not pieces
    // of one bend, is left as picked.
    let mut twins: BTreeMap<usize, usize> = BTreeMap::new();
    if let Some(set) = &chosen {
        let across = |g: usize, h: usize| -> bool {
            let Ok(Shape::Cylinder { origin: o1, axis: a1, radius: r1, .. }) = shape(g) else { return false };
            let Ok(Shape::Cylinder { origin: o2, axis: a2, radius: r2, .. }) = shape(h) else { return false };
            let off = (o2 - o1) - a1 * (o2 - o1).dot(a1);
            a1.cross(a2).len() <= 1e-9 && off.len() <= tol * 10.0 && (r1 - r2).abs() > tol * 10.0
        };
        let mut reached: BTreeSet<usize> = set.iter().filter_map(|g| on_side(*g)).collect();
        loop {
            loop {
                not_stopped()?;
                let before = reached.len();
                for &g in &rolled {
                    let on = joined(g);
                    if reached.contains(&g) || on.iter().any(|h| reached.contains(h)) {
                        reached.insert(g);
                        reached.extend(on);
                    }
                }
                for (x, y) in bent.iter().filter_map(|e| pair(*e)) {
                    if reached.contains(&x) || reached.contains(&y) {
                        reached.extend([x, y]);
                    }
                }
                if reached.len() == before {
                    break;
                }
            }
            let swap = rolled.iter().filter(|g| !reached.contains(g)).find_map(|&g| {
                let found: Vec<usize> =
                    side.iter().copied().filter(|h| !rolled.contains(h) && across(g, *h) && joined(*h).iter().any(|k| reached.contains(k))).collect();
                match found.as_slice() {
                    [h, rest @ ..] if rest.iter().all(|k| one_bend(*h, *k)) => Some((g, *h)),
                    _ => None,
                }
            });
            let Some((g, h)) = swap else { break };
            rolled.remove(&g);
            rolled.insert(h);
            twins.insert(g, h);
        }
    }
    let as_picked = |g: usize| twins.get(&g).copied().unwrap_or(g);
    // A pick on one piece of a bend that cut-outs across it split bends every piece.
    let mut more = Vec::new();
    for h in side.iter().copied().filter(|h| is_roll(*h) && !rolled.contains(h)) {
        not_stopped()?;
        if rolled.iter().any(|g| one_bend(*g, h)) {
            more.push(h);
        }
    }
    rolled.extend(more);
    let (bent, rolled) = (bent, rolled);

    // With no faces picked, the sheet is that whole side (converting, every face). With faces
    // picked, it is those, the rolls of modelled bends with the faces they run smoothly into, and
    // every face a bend joins to them.
    let mut sheet_faces = match &chosen {
        None => side.clone(),
        Some(set) => {
            let mut faces = BTreeSet::new();
            for &g in set {
                let Some(h) = on_side(g) else {
                    return err(format!("the face at {} is not a face of the sheet's side", at(face_point(&q, g).unwrap_or_default())));
                };
                faces.insert(h);
            }
            for &g in &rolled {
                faces.insert(g);
                for &(e, h) in edges_of(g) {
                    if let (Ok(sg), Ok(sh)) = (shape(g), shape(h))
                        && side.contains(&h)
                        && tangent(e, &sg, &sh)
                    {
                        faces.insert(h);
                    }
                }
            }
            loop {
                let before = faces.len();
                for &e in &bent {
                    let Some((x, y)) = pair(e) else { continue };
                    if faces.contains(&x) || faces.contains(&y) {
                        faces.extend([x, y]);
                    }
                }
                if faces.len() == before {
                    break;
                }
            }
            faces
        }
    };
    sheet_faces.retain(|f| !skipped.contains(f) && !engraved.contains(f));
    let mut shaped: BTreeMap<usize, Shape> = BTreeMap::new();
    for &f in &sheet_faces {
        match shape(f) {
            Ok(s) => shaped.insert(f, s),
            Err(why) => {
                // Named too (#29448): the point is on the face's edge, which the face beside it
                // shares, so the name is what `skip` finds this face by.
                let point = at(face_point(&q, f).unwrap_or_default());
                return err(match face_names.get(f) {
                    Some(name) => format!("the face `{name}` at {point} can't be a panel: {why}. Skip it (`{name}`) to leave it out"),
                    None => format!("the face at {point} can't be a panel: {why}. Skip it to leave it out"),
                });
            }
        };
    }

    // Converting, the engravings the user picked (#6748), by the panel each is cut into: the edges
    // of the hole in the panel's face it opens from, and its floors, each as deep as it lies
    // behind the face and drawn in the panel's chart. The faces picked to engrave are no panels,
    // and the hole they open from is no hole of the sheet: the panel keeps that material, less the
    // recess. Read exactly from the faces: each floor is level with the panel's face, facing its
    // way, behind it and short of the rule's thickness; each wall is square to the face; a face
    // level with the panel's face (an island, as in an O) is the panel's surface, and nothing is
    // cut there. A cut whose faces are not picked stays panels: it may be a pocket the design means.
    let mut engravings: BTreeMap<usize, Vec<Engraving>> = BTreeMap::new();
    let mut reached: BTreeSet<usize> = BTreeSet::new();
    for (&f, sf) in shaped.iter().filter(|_| !engraved.is_empty()) {
        not_stopped()?;
        let (Some(loops), Some(Some((region, uses)))) = (q.face_loops(f), charts.get(f)) else { continue };
        let point = at(face_point(&q, f).unwrap_or_default());
        for l in loops {
            let TopoLoop::Edges(edges) = l else { continue };
            let edges: Vec<usize> = edges.into_iter().map(|(e, _)| e as usize).collect();
            let beside: Vec<usize> = edges.iter().filter_map(|e| pair(*e)).flat_map(|(x, y)| [x, y]).filter(|g| *g != f).collect();
            if !beside.iter().any(|g| engraved.contains(g)) {
                continue;
            }
            // Its outer loop is the panel's outline: an engraving there runs off the face.
            let first = edges.first().and_then(|e| uses.iter().find(|u| u.edge == *e)).and_then(|u| u.chart.first().copied());
            if first.is_some_and(|c| region.outer.segs.iter().any(|s| s.point_at(s.closest_param(c).clamp(0.0, 1.0)).dist(c) <= tol * 100.0)) {
                return err(format!("the engraving in the face at {point} reaches the face's edge: not supported yet"));
            }
            if beside.iter().any(|g| !engraved.contains(g)) {
                return err(format!("the engraving in the face at {point} has walls not picked to engrave: pick its walls and its floor"));
            }
            let Shape::Plane { out: n, .. } = *sf else {
                return err(format!("not supported yet: an engraving in a roll, at {point}"));
            };
            let mut group = BTreeSet::new();
            let mut queue: VecDeque<usize> = beside.into_iter().collect();
            while let Some(g) = queue.pop_front() {
                if group.insert(g) {
                    queue.extend(around.get(g).into_iter().flatten().copied().filter(|h| engraved.contains(h)));
                }
            }
            let near = tol * 10.0;
            let mut floors = Vec::new();
            for &g in &group {
                let at_g = at(face_point(&q, g).unwrap_or_default());
                let unread = |why: String| DocError::Invalid(format!("the engraved face at {at_g} can't be read: {why}"));
                let sg = shape(g).map_err(|why| unread(why.to_string()))?;
                match level_of(sf, &sg, tol) {
                    // An island: the panel's own surface.
                    Some((depth, true)) if depth.abs() <= near => {}
                    Some((depth, true)) if depth > near && depth < t => {
                        let (twin, shift) = charted_on(sf, &sg).ok_or_else(|| unread("no chart on the face's plane".into()))?;
                        let (floor, _) = face_chart(b, &q, &twin, g, sag, tol).map_err(unread)?;
                        floors.push((depth, Rigid2::shifted(shift).region(&floor)));
                    }
                    Some((depth, true)) if depth > near => {
                        return err(format!(
                            "the engraving at {at_g} is {depth:.3} mm deep, the sheet {t:.3} mm thick: an engraving stops short of the sheet's thickness"
                        ));
                    }
                    Some((_, true)) => {
                        return err(format!("the engraved floor at {at_g} lies in front of the face at {point}, away from its material"));
                    }
                    Some((_, false)) => {
                        return err(format!("the engraved face at {at_g} faces back at the face at {point}: no floor of an engraving"));
                    }
                    None => {
                        let square = match sg {
                            Shape::Plane { out, .. } => out.dot(n).abs() <= 1e-9,
                            Shape::Cylinder { axis, .. } => axis.cross(n).len() <= 1e-9,
                            Shape::Cone { .. } => false,
                        };
                        if !square {
                            return err(format!(
                                "the engraved face at {at_g} is neither a floor level with the face at {point} nor a wall square to it: not supported yet"
                            ));
                        }
                    }
                }
            }
            if floors.is_empty() {
                return err(format!("the engraving in the face at {point} has no floor: a hole through is no engraving"));
            }
            reached.extend(group);
            engravings.entry(f).or_default().push((edges, floors));
        }
    }
    if let Some(g) = engraved.iter().find(|g| !reached.contains(g)) {
        let at_g = at(face_point(&q, *g).unwrap_or_default());
        return err(format!("the face at {at_g}, picked to engrave, is no face of a recess in a face of the sheet"));
    }

    // The bends modelled with their radius (see `Modelled`): a cylinder whose inside radius is
    // short of ROLL_FROM of the sheet's thicknesses (the rule's: the sheet is made at it), read on
    // the body as modelled (`modelled_t`: its own thickness where Recognize read one), between two
    // planes of the sheet that cross. Their cylinders leave the sheet's faces.
    let mut modelled: Vec<Modelled> = Vec::new();
    for (&f, sf) in &shaped {
        not_stopped()?;
        let Shape::Cylinder { origin, axis, radius, inward, .. } = *sf else { continue };
        let inside = if inward { radius - modelled_t } else { radius };
        if !(inside >= 0.0 && inside < ROLL_FROM * t) {
            continue;
        }
        let mut sides: Vec<(usize, usize)> = Vec::new();
        for &(e, g) in edges_of(f) {
            if g == f {
                continue;
            }
            let Some(sg @ Shape::Plane { .. }) = shaped.get(&g) else { continue };
            let Some([t0, t1]) = q.edge_interval(e) else { continue };
            let (Some((p0, _)), Some((p1, _))) = (q.edge_at(e, t0), q.edge_at(e, t1)) else { continue };
            let along = (p1 - p0).normalized().is_some_and(|d| d.cross(axis).len() <= 1e-6);
            if along && tangent(e, sf, sg) && !sides.iter().any(|(h, _)| *h == g) {
                sides.push((g, e));
            }
        }
        let &[(a, ea), (bb, eb)] = sides.as_slice() else { continue };
        let (Some(Shape::Plane { plane: pa, out: na }), Some(Shape::Plane { plane: pb, out: nb })) = (shaped.get(&a), shaped.get(&bb)) else {
            continue;
        };
        if na.cross(*nb).len() <= 1e-9 {
            continue;
        }
        // Each plane's tangent line is the axis's foot on it; it runs on square across that line
        // to where the other plane crosses it, the sharp, as far as the cylinder runs along its
        // axis.
        // Where the cylinder meets the plane a hair off smoothly, the panel ends at the edge
        // itself, so it runs on from there.
        let hair_off = |g: usize, e: usize| shaped.get(&g).filter(|s| !smooth(e, sf, s)).and_then(|_| middle_of(e));
        let run_on = |plane: &Plane, n: Vec3, m: Vec3, o: Vec3, edge: Option<Vec3>| -> Option<(f64, Vec3)> {
            let foot = edge.unwrap_or_else(|| origin - n * (origin - plane.origin).dot(n));
            let w = n.cross(axis).normalized()?;
            let by = (o - foot).dot(m) / w.dot(m);
            by.is_finite().then(|| (by.abs(), foot + w * by))
        };
        let (Some((sa, on)), Some((sb, _))) = (run_on(pa, *na, *nb, pb.origin, hair_off(a, ea)), run_on(pb, *nb, *na, pa.origin, hair_off(bb, eb)))
        else {
            continue;
        };
        let along: Vec<f64> = [ea, eb].iter().filter_map(|e| q.edge_points(*e, sag)).flatten().map(|(_, p)| (p - origin).dot(axis)).collect();
        let (lo, hi) = along.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(*x), h.max(*x)));
        if !(hi > lo) {
            continue;
        }
        let at = |x: f64| on + axis * (x - (on - origin).dot(axis));
        let (s0, s1) = (at(lo), at(hi));
        // The planes in order, so that the pieces of one bend line up.
        let sides = if a <= bb { [(a, vec![ea], sa), (bb, vec![eb], sb)] } else { [(bb, vec![eb], sb), (a, vec![ea], sa)] };
        let piece = Modelled { rolls: vec![f], sides, sharp: (s0, s1), inside, center: origin };
        // Another piece of a bend already found (cut-outs across it parted them) joins it.
        let same = |m: &&mut Modelled| {
            m.rolls.first().is_some_and(|g| one_bend(*g, f)) && m.sides[0].0 == piece.sides[0].0 && m.sides[1].0 == piece.sides[1].0
        };
        match modelled.iter_mut().find(same) {
            Some(m) => m.join(piece),
            None => modelled.push(piece),
        }
    }
    for m in &modelled {
        for g in &m.rolls {
            shaped.remove(g);
            sheet_faces.remove(g);
        }
    }
    // A roll picked as a bend that is none, as it only nearly runs into a face beside it: that face
    // would be left out of the sheet, or cut off from it, without a word (#9644).
    for (&g, sg) in shaped.iter().filter(|(g, s)| rolled.contains(g) && matches!(s, Shape::Cylinder { .. })) {
        for &(e, h) in edges_of(g).iter().filter(|(_, h)| side.contains(h) && !skipped.contains(h) && !engraved.contains(h)) {
            let Ok(sh @ Shape::Plane { .. }) = shape(h) else { continue };
            if let Some(a) = turn(e, sg, &sh).filter(|a| *a <= NEARLY && !smooth(e, sg, &sh)) {
                let (p, by) = (at(middle_of(e).unwrap_or_default()), a.to_degrees());
                return err(format!(
                    "the bend's round meets the face beside it at {p} at an angle of {by:.4}°, not smoothly: make the round tangent to the face"
                ));
            }
        }
    }
    refuse_unread()?;
    // Measuring: the body's own thickness, each modelled bend's inside radius, and the face the
    // walk started on, whose side is the sheet's surface. The point given is inside that face, off
    // its edges: given back as the face, it names that face and no other (a point of an edge
    // names whichever of the two faces there rounding puts first).
    let Some(rule) = rule.as_ref() else {
        let radii = modelled.iter().map(|m| m.inside).collect();
        let folded = opens_flat(modelled.iter().map(|m| (m.sides[0].0, m.sides[1].0)));
        let inner = || -> Option<Vec3> {
            let (chart, _) = charts.get(start)?.as_ref()?;
            let shape = probe(start)?;
            Some(chart_point(&shape.surface(), &shape.frame()?, chart.interior_point()))
        };
        let surface = crate::apply_point(to_world, inner().or_else(|| face_point(&q, start)).unwrap_or_default());
        return Ok(Reading::Measured(SheetMeasure { thickness: t, radii, folded, surface }));
    };

    // Each edge between two faces of the sheet: a seam where it runs on smoothly, a bend where
    // the user picked it, and cut open everywhere else, as a roll's own seam is.
    let mut roles: Vec<(usize, usize, usize, Role)> = Vec::new();
    for e in 0..edge_count {
        not_stopped()?;
        let Some((x, y)) = pair(e) else { continue };
        let (Some(sx), Some(sy)) = (shaped.get(&x), shaped.get(&y)) else { continue };
        let role = if x == y {
            Role::Rip
        } else if smooth(e, sx, sy) {
            Role::Seam
        } else if bent.contains(&e) {
            Role::Bend
        } else {
            Role::Rip
        };
        roles.push((e, x, y, role));
    }
    refuse_unread()?;
    // A bend is between two faces of the sheet where its edge, or the edge across the thickness
    // from it, is; or on a roll of the sheet.
    let between = |p: &Vec3| {
        let edge = (0..edge_count).filter(|e| on_edge(*p, *e)).filter_map(on_side_edge).any(|e| roles.iter().any(|(f, ..)| *f == e));
        // On a modelled bend: its cylinder, or an edge of it.
        let modelled_at = (0..edge_count)
            .filter(|e| on_edge(*p, *e))
            .filter_map(on_side_edge)
            .filter_map(pair)
            .any(|(x, y)| modelled.iter().any(|m| m.rolls.contains(&as_picked(x)) || m.rolls.contains(&as_picked(y))));
        edge || modelled_at || q.faces_at(*p, near).first().and_then(|(_, g)| on_side(*g)).is_some_and(|g| rolled.contains(&as_picked(g)))
    };
    let mut off = None;
    for p in bends {
        not_stopped()?;
        if !between(p) {
            off = Some(p);
            break;
        }
    }
    if let Some(p) = off {
        // A shell's or a plate's bend onto a wall of another thickness: no sheet of one thickness.
        let other = sheet.and_then(|d| {
            (0..edge_count).filter(|e| on_edge(*p, *e)).filter_map(pair).find_map(|(x, y)| {
                let g = if side.contains(&x) { y } else { x };
                behind(g).map(|(dg, ..)| (dg, d)).filter(|(dg, d)| (dg - d).abs() > tol * 10.0)
            })
        });
        if let Some((dg, d)) = other {
            return err(format!("the bend at {} joins a wall {dg:.3} mm thick to a sheet {d:.3} mm thick: not a sheet of even thickness", at(*p)));
        }
        return err(format!("the bend at {} is not between two faces of the sheet", at(*p)));
    }

    // The seams a hair off smooth (#40049).
    let hairs: BTreeMap<usize, f64> = roles
        .iter()
        .filter(|r| r.3 == Role::Seam)
        .filter_map(|&(e, x, y, _)| turn(e, shaped.get(&x)?, shaped.get(&y)?).filter(|a| *a > SMOOTH).map(|a| (e, a)))
        .collect();

    // The panels, each piece from its first face in the body's order, across its bends and
    // seams; the first piece's start is the flat's frame. A seam a hair off smooth is crossed only
    // to a face no other way leads to: a tube opens there.
    let mut left = sheet_faces.clone();
    let mut parent: BTreeMap<usize, usize> = BTreeMap::new();
    // The edges the walk crossed, each to a face it had not reached.
    let mut crossed: BTreeSet<usize> = BTreeSet::new();
    let mut order = Vec::with_capacity(left.len());
    let mut first = chosen.as_ref().map(|_| start).filter(|f| left.contains(f));
    while let Some(root) = first.take().or_else(|| left.first().copied()) {
        left.remove(&root);
        order.push(root);
        let mut queue = VecDeque::from([root]);
        loop {
            not_stopped()?;
            let Some(f) = queue.pop_front() else {
                let on = |f: usize, g: usize| order.contains(&f) && left.contains(&g);
                let next = roles
                    .iter()
                    .filter(|r| hairs.contains_key(&r.0))
                    .find_map(|&(e, x, y, _)| if on(x, y) { Some((e, x, y)) } else { on(y, x).then_some((e, y, x)) });
                let Some((e, f, g)) = next else { break };
                left.remove(&g);
                crossed.insert(e);
                parent.insert(g, f);
                order.push(g);
                queue.push_back(g);
                continue;
            };
            for &(e, x, y, role) in &roles {
                let g = if x == f {
                    y
                } else if y == f {
                    x
                } else {
                    continue;
                };
                if role != Role::Rip && !hairs.contains_key(&e) && left.remove(&g) {
                    crossed.insert(e);
                    parent.insert(g, f);
                    order.push(g);
                    queue.push_back(g);
                }
            }
            for m in &modelled {
                let (x, y) = (m.sides[0].0, m.sides[1].0);
                let g = if x == f {
                    y
                } else if y == f {
                    x
                } else {
                    continue;
                };
                if left.remove(&g) {
                    parent.insert(g, f);
                    order.push(g);
                    queue.push_back(g);
                }
            }
        }
    }
    if order.is_empty() {
        return err("every face of the body is skipped");
    }
    // The sheet runs on across a step in one plane: of the parts the steps part the panels into,
    // the one with the most area stays where the body has it, and each other part is moved, with
    // all its panels, onto the plane of the part it steps from, less than ten tolerances.
    let mut step_shift: BTreeMap<usize, Vec3> = BTreeMap::new();
    if !stepped.is_empty() {
        let mut part: BTreeMap<usize, usize> = order.iter().map(|f| (*f, *f)).collect();
        let mut joining = true;
        while joining {
            not_stopped()?;
            joining = false;
            let joints = edge_pair.iter().enumerate().filter(|(e, _)| !stepped.contains_key(e)).filter_map(|(_, p)| *p);
            for (x, y) in joints.chain(modelled.iter().map(|m| (m.sides[0].0, m.sides[1].0))) {
                if let (Some(&a), Some(&b)) = (part.get(&x), part.get(&y))
                    && a != b
                {
                    part.values_mut().filter(|k| **k == a.max(b)).for_each(|k| *k = a.min(b));
                    joining = true;
                }
            }
        }
        let mut areas: BTreeMap<usize, f64> = BTreeMap::new();
        for (f, k) in &part {
            *areas.entry(*k).or_default() += face_area(*f);
        }
        let root = areas.iter().max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(a.0))).map(|(k, _)| *k);
        let mut moved: BTreeMap<usize, Vec3> = root.map(|k| (k, Vec3::ZERO)).into_iter().collect();
        let mut moving = true;
        while moving {
            not_stopped()?;
            moving = false;
            for &(g1, g2, _) in stepped.values() {
                let (Some(&k1), Some(&k2), Some(Shape::Plane { plane: p1, out }), Some(Shape::Plane { plane: p2, .. })) =
                    (part.get(&g1), part.get(&g2), probe(g1), probe(g2))
                else {
                    continue;
                };
                let by = out * (p1.origin - p2.origin).dot(out);
                let next = match (moved.get(&k1).copied(), moved.get(&k2).copied()) {
                    (Some(m), None) => Some((k2, m + by)),
                    (None, Some(m)) => Some((k1, m - by)),
                    _ => None,
                };
                if let Some((k, m)) = next {
                    moved.insert(k, m);
                    moving = true;
                }
            }
        }
        step_shift = part.iter().filter_map(|(f, k)| moved.get(k).filter(|m| m.len() > 0.0).map(|m| (*f, *m))).collect();
    }
    let index: BTreeMap<usize, usize> = order.iter().enumerate().map(|(i, f)| (*f, i)).collect();
    let mut panels = Vec::with_capacity(order.len());
    let mut panel_origins = Vec::with_capacity(order.len());
    let mut places = Vec::with_capacity(order.len());
    let mut uses_of: BTreeMap<usize, Vec<UseChart>> = BTreeMap::new();
    let mut recesses: Vec<crate::Recess> = Vec::new();
    // Each opening with slanted or rounded walls the sheet does not keep (see `CountersunkFace`).
    let mut unkept: Vec<(Vec3, Vec3)> = Vec::new();
    for &f in &order {
        not_stopped()?;
        let Some(shape) = shaped.get(&f) else { continue };
        let point = face_point(&q, f).unwrap_or_default();
        let mut place = shape.frame().ok_or_else(|| DocError::Invalid(format!("the face at {} has no frame", at(point))))?;
        if let Some(by) = step_shift.get(&f) {
            place.shift += *by;
        }
        places.push(place);
        let (mut region, mut uses) =
            face_chart(b, &q, shape, f, sag, tol).map_err(|e| DocError::Invalid(format!("the face at {} can't be a panel: {e}", at(point))))?;
        // A wide round a hair off its walls, between two of them, turns by the angle between them.
        // Two rounds that meet each turn to halfway between their normals there.
        let seams: Option<Vec<(usize, Vec3)>> = roles
            .iter()
            .filter(|(_, x, y, _)| recognizing && shape.angular() && (*x == f || *y == f))
            .map(|&(e, x, y, role)| match shaped.get(if x == f { &y } else { &x }) {
                Some(Shape::Plane { out, .. }) if role == Role::Seam && crossed.contains(&e) => Some((e, *out)),
                Some(next @ Shape::Cylinder { .. }) if role == Role::Seam && crossed.contains(&e) => {
                    let m = middle_of(e)?;
                    Some((e, cad_geom::sheet_round::halfway(shape.out(m), next.out(m))?))
                }
                _ => None,
            })
            .collect();
        if let Some(spread) = seams.and_then(|s| onto_walls(shape, &uses, &s))
            && let Some(r) = in_chart(&region, |c| spread.at(c))
        {
            region = r;
            uses.iter_mut().flat_map(|u| &mut u.chart).for_each(|c| *c = spread.at(*c));
        }
        let mut origins = RegionOrigins::unknown(&region);
        for u in &uses {
            let tags = if u.loop_index == 0 { Some(&mut origins.outer) } else { origins.holes.get_mut(u.loop_index - 1) };
            if let Some(tags) = tags {
                for &k in &u.segments {
                    if let Some(tag) = tags.get_mut(k) {
                        *tag = source_edge(u.edge).map(|e| vec![e]);
                    }
                }
            }
        }
        // Which of the region's loops a loop of the face is: the one its first edge runs on.
        let on = |l: &Loop2, edges: &[usize]| {
            let first = edges.first().and_then(|e| uses.iter().find(|u| u.edge == *e)).and_then(|u| u.chart.first().copied());
            first.is_some_and(|c| l.segs.iter().any(|s| s.point_at(s.closest_param(c).clamp(0.0, 1.0)).dist(c) <= tol * 100.0))
        };
        // An engraving picked in the face: the hole it opens from is no hole of the sheet, and
        // each of its floors is a recess of the panel from the sheet's surface, as deep as it lies.
        for (edges, floors) in engravings.get(&f).into_iter().flatten() {
            let mut kept = Vec::new();
            region.holes.retain(|h| {
                let keep = !on(h, edges);
                kept.push(keep);
                keep
            });
            origins.holes = origins.holes.into_iter().zip(kept).filter_map(|(tags, keep)| keep.then_some(tags)).collect();
            let panel = panels.len();
            recesses.extend(floors.iter().map(|(depth, r)| crate::Recess { panel, region: r.clone(), far: false, depth: *depth }));
        }
        // A hole of a shell's or a plate's face opening onto a recess is no hole of the sheet:
        // the panel keeps that material. Material standing on the face (a boss) is no sheet of
        // even thickness.
        if let Some(loops) = openings.get(f) {
            for (edges, what) in loops {
                match what {
                    Opening::Raised(g, _) => {
                        let at_g = face_point(&q, *g).unwrap_or_default();
                        return err(format!("the face at {} is raised at {}: not a plate of even thickness", at(point), at(at_g)));
                    }
                    Opening::Recess(_) => {
                        let mut kept = Vec::new();
                        region.holes.retain(|h| {
                            let keep = !on(h, edges);
                            kept.push(keep);
                            keep
                        });
                        origins.holes = origins.holes.into_iter().zip(kept).filter_map(|(tags, keep)| keep.then_some(tags)).collect();
                    }
                    Opening::Through(_) | Opening::Open => {}
                }
            }
        }
        // Recognizing, the panel keeps the material behind a countersink that opens from the face:
        // the hole is as wide as it is on the far side, and the cone is read once the sheet is
        // built, as a recess is (see `sheet_surface_cuts`).
        if let (Some(d), Shape::Plane { .. }, Some(frame)) = (sheet, *shape, shape.frame()) {
            let (mut sunk, mut through) = (BTreeSet::new(), Vec::new());
            for (_, what) in openings.get(f).into_iter().flatten() {
                match what {
                    Opening::Raised(_, faces) | Opening::Recess(faces) => sunk.extend(faces.iter().copied()),
                    Opening::Through(walls) => through.push(walls),
                    Opening::Open => {}
                }
            }
            let own = (&region, &origins);
            let read = crate::sheet_surface_cuts::countersunk_face(b, &q, f, &frame, d, own, &through, &sunk, &around, &side, countersinks)
                .map_err(DocError::Invalid)?;
            // One that parts the sheet's surface opens from the faces on both its sides.
            for (p, about) in read.unkept {
                if !unkept.iter().any(|(_, c)| c.dist(about) <= tol * 10.0) {
                    unkept.push((p, about));
                }
            }
            if let Some((grown, sources)) = read.grown {
                (region, origins) = (grown, sources);
            }
        }
        // Along a modelled bend, the panel runs on to the bend's sharp.
        for (g, e, by) in modelled.iter().flat_map(|m| m.sides.iter().flat_map(|(g, es, by)| es.iter().map(move |e| (*g, *e, *by)))) {
            let Some(u) = uses.iter().find(|u| u.edge == e).filter(|_| g == f) else { continue };
            let (Some(&a), Some(&z)) = (u.chart.first(), u.chart.last()) else { continue };
            (region, origins) =
                to_sharp(&region, &origins, (a, z), by, tol).map_err(|e| DocError::Invalid(format!("the face at {} {e}", at(point))))?;
        }
        // A step's joint on the face past it: that face's own edge to the step, run as the joint's
        // edge runs.
        for (&e1, &(_, _, e2)) in stepped.iter().filter(|(_, s)| s.1 == f) {
            if partial.contains(&e1) {
                let Some(read) = q.edge_points(e1, sag) else { continue };
                let (ts, points): (Vec<f64>, Vec<Vec3>) = read.into_iter().unzip();
                let chart = points.iter().map(|p| shape.params(*p)).collect();
                uses.push(UseChart { edge: e1, loop_index: 0, segments: Vec::new(), forward: true, ts, points, chart });
                continue;
            }
            let Some(mut twin) = uses.iter().find(|u| u.edge == e2).cloned() else { continue };
            let start = q.edge_interval(e1).and_then(|[t0, _]| q.edge_at(e1, t0)).map(|d| d.0);
            let (along, _, _) = twin.along();
            if let (Some(s), Some(a), Some(z)) = (start, along.first(), along.last())
                && s.dist(*z) < s.dist(*a)
            {
                twin.forward = !twin.forward;
            }
            twin.edge = e1;
            uses.push(twin);
        }
        uses_of.insert(f, uses);
        panels.push(Panel { name: format!("face {f}"), surface: shape.surface(), region });
        panel_origins.push(origins);
    }

    // A hole can interrupt a smooth join between a plane and a roll (#42998). Only one
    // stretch gets the walk onto the other face. The others on that same ruling are joined
    // already. Compare the unwrapped angles: the other end of a turn must still open.
    let ruling = |e: usize, x: usize, y: usize| {
        if pair_counts.get(&[x.min(y), x.max(y)]).copied().unwrap_or(0) < 2 {
            return None;
        }
        let (flat, roll, radius) = match (shaped.get(&x)?, shaped.get(&y)?) {
            (Shape::Plane { .. }, Shape::Cylinder { radius, .. }) => (x, y, *radius),
            (Shape::Cylinder { radius, .. }, Shape::Plane { .. }) => (y, x, *radius),
            _ => return None,
        };
        let u = uses_of.get(&roll)?.iter().find(|u| u.edge == e)?;
        let at = u.chart.first()?.y * radius;
        u.chart.iter().all(|p| (p.y * radius - at).abs() <= tol).then_some(((flat, roll), at))
    };
    let joined: BTreeMap<_, _> = roles
        .iter()
        .filter(|(e, _, _, role)| *role == Role::Seam && crossed.contains(e))
        .filter_map(|&(e, x, y, _)| ruling(e, x, y).map(|(pair, at)| (pair, (at, e))))
        .collect();
    let mut interrupted: BTreeMap<_, BTreeSet<usize>> = BTreeMap::new();
    // The joints: every edge between two faces of the sheet, `a` the face the other was reached
    // from where there is one; nothing about the sheet depends on which way a joint runs. Each
    // rip's plane is kept, by its ends and toward its `a` panel, and each bend's edge, for the
    // bends' ends below.
    let (mut joints, mut edges) = (Vec::new(), Vec::new());
    let mut sharp: Vec<(usize, Vec<Vec3>)> = Vec::new();
    for &(e, x, y, role) in &roles {
        not_stopped()?;
        // A ring of smooth seams (a tube) can't lie flat: it opens where the walk closed it, at a
        // seam the walk did not cross. (A ring of bends is the user's to open: where its seam
        // goes is the design's.) A step's other edges join two faces that lie flat together
        // along the one crossed: they need no joint of their own.
        if stepped.contains_key(&e) && !crossed.contains(&e) {
            continue;
        }
        if role == Role::Seam
            && !crossed.contains(&e)
            && let Some((pair, at)) = ruling(e, x, y)
            && let Some(&(there, first)) = joined.get(&pair)
            && (there - at).abs() <= tol
            && !hairs.contains_key(&e)
            && !hairs.contains_key(&first)
        {
            interrupted.entry(pair).or_default().extend([first, e]);
            continue;
        }
        let role = if role == Role::Seam && !crossed.contains(&e) { Role::Rip } else { role };
        let (Some(&ix), Some(&iy), Some(sx), Some(sy)) = (index.get(&x), index.get(&y), shaped.get(&x), shaped.get(&y)) else { continue };
        let a_first = parent.get(&x) != Some(&y);
        let ((ia, sa, fa), (ib, sb, fb)) = if a_first { ((ix, sx, x), (iy, sy, y)) } else { ((iy, sy, y), (ix, sx, x)) };
        let mid = middle_of(e).unwrap_or_default();
        let (Some(ra), Some(rb)) = (panels.get(ia).map(|p: &Panel| p.region.clone()), panels.get(ib).map(|p: &Panel| p.region.clone())) else {
            continue;
        };
        // The edge on each panel at the same points along it, in its own order: a roll's own
        // seam is two uses of one face, a turn apart.
        let uses = |f: usize| uses_of.get(&f).map(|v| v.iter().filter(|u| u.edge == e).collect::<Vec<&UseChart>>()).unwrap_or_default();
        let (ua, ub) = if fa == fb {
            match uses(fa).as_slice() {
                [p, q] => (*p, *q),
                _ => continue,
            }
        } else {
            match (uses(fa).first(), uses(fb).first()) {
                (Some(p), Some(q)) => (*p, *q),
                _ => continue,
            }
        };
        let (mut points, mut pa, mut ts) = ua.along();
        let (_, mut pb, _) = ub.along();
        let n = points.len();
        if n < 2 || pa.len() != n || pb.len() != n {
            return err(format!("the edge at {} reads differently on its two faces", at(mid)));
        }
        // Which way `a`'s material lies, looked for beside the edge's middle along its way there:
        // beside the line between its ends, a curved edge's panel can lie both ways.
        let left = {
            // `pa` holds `n` ≥ 2 points.
            let point = |i: usize| entry(&pa, i, "point along the edge").copied();
            let (q0, q1, at_k) = if n == 2 {
                (point(0)?, point(1)?, point(0)?.lerp(point(1)?, 0.5))
            } else {
                let k = n / 2;
                (point(k - 1)?, point(k + 1)?, point(k)?)
            };
            let extent = crate::sheet_surface_cuts::loop_box(&ra.outer).size().len().max(1e-9);
            (q1 - q0).normalized().is_some_and(|d| crate::sheet_surface_cuts::region_holds(&ra, at_k + d.perp() * (extent * 1e-4)))
        };
        if !left {
            points.reverse();
            pa.reverse();
            pb.reverse();
            ts.reverse();
        }
        let (Some(&from), Some(&a0), Some(&a1), Some(&b0), Some(&b1)) = (points.first(), pa.first(), pa.last(), pb.first(), pb.last()) else {
            continue;
        };
        // An anchor runs along the edge from its start; a closed edge's ends are one point, and
        // it runs the way the edge leaves there.
        let way = |p: &[Vec2], o: Vec2, end: Vec2| (end - o).normalized().or_else(|| p.get(1).and_then(|q| (*q - o).normalized()));
        let (Some(da), Some(db)) = (way(&pa, a0, a1), way(&pb, b0, b1)) else { continue };
        let (mut anchor_a, mut anchor_b) = (Anchor { panel: ia, origin: a0, dir: da }, Anchor { panel: ib, origin: b0, dir: db });
        let kind = if role == Role::Bend {
            let (Shape::Plane { out: na, .. }, Shape::Plane { out: nb, .. }) = (sa, sb) else {
                return err(format!("not supported yet: a bend on the edge of a roll, at {}", at(mid)));
            };
            let theta = na.dot(*nb).clamp(-1.0, 1.0).det_acos();
            // The bend turns toward the material where `b` rises behind `a`'s face.
            let lift = panels.get(ib).map_or(0.0, |p| {
                let Shape::Plane { plane, .. } = sb else { return 0.0 };
                // The height off `a`'s face rises along one way in `b`'s plane: the outline's
                // points furthest that way and against it (see
                // [`crate::sheet_surface_cuts::extremes`]).
                let way = Vec2::new(plane.x.dot(*na), plane.y.dot(*na));
                let pts = p.region.outer.segs.iter().flat_map(|s| crate::sheet_surface_cuts::extremes(s, &[way]));
                pts.map(|q| (plane.to_world(q) - from).dot(*na)).fold(0.0, |m: f64, h| if h.abs() > m.abs() { h } else { m })
            });
            let len = a0.dist(a1);
            let mut bend = Bend {
                angle: theta,
                radius: rule.bend_radius,
                toward_material: lift < 0.0,
                datum: Datum::Sharp,
                length: len,
                ends: ZoneEnds { near: (0.0, len), far: (0.0, len) },
                tails: (Tail::Keep, Tail::Keep),
                relief: (Relief::None, Relief::None),
                k_factor: None,
                keeps_overhang: [[false; 2]; 2],
            };
            // A wall standing on part of the other panel's edge, its outside in one plane with
            // that edge where it runs on past the wall, bends only where it stands. Past the
            // wall's ends its face is a strip no taller than the sheet (the other panel's own
            // edge), so its outline crosses its tangent line where it crosses a line just above
            // the strip, and runs further along a line within it. A panel whose sides slant, a
            // triangle's, crosses the two lines in different places and bends its whole edge.
            // Past the wall's ends, what of its face lies in the bend's band is trimmed off it.
            let setback = bend.setback(t);
            let mut len = len;
            let stands = |r: &Region2, o: Vec2, d: Vec2, side: f64| {
                let at = |h: f64| extent_across(r, (o + d.perp() * (side * h), d)).map(|(lo, hi): (f64, f64)| (lo.max(0.0), hi.min(len)));
                let same = |x: (f64, f64), y: (f64, f64)| (x.0 - y.0).abs() <= tol && (x.1 - y.1).abs() <= tol;
                match (setback > t * (1.0 + 1e-9), at(setback), at((t + setback) / 2.0), at(t / 2.0)) {
                    (true, Some(top), Some(above), Some(strip)) if same(top, above) && !same(top, strip) => top,
                    _ => (0.0, len),
                }
            };
            let (stand_a, stand_b) = (stands(&ra, a0, da, 1.0), stands(&rb, b0, db, -1.0));
            let (lo, hi) = (stand_a.0.max(stand_b.0), stand_a.1.min(stand_b.1));
            if hi - lo > tol && (lo > tol || hi < len - tol) {
                anchor_a.origin = a0 + da * lo;
                anchor_b.origin = b0 + db * lo;
                let tail = |s: (f64, f64)| if s.0 > tol || s.1 < len - tol { Tail::Trim } else { Tail::Keep };
                bend.tails = (tail(stand_a), tail(stand_b));
                len = hi - lo;
                bend.length = len;
                bend.ends = ZoneEnds { near: (0.0, len), far: (0.0, len) };
            }
            JointKind::Bend(bend)
        } else if role == Role::Seam {
            JointKind::Seam
        } else {
            // The edge as the body has it, from `from` to `to`, at the points it was read at: on
            // each panel, its exact way at each, and the sheet's turn across it there, from the
            // two faces' own normals.
            let sign = if left { 1.0 } else { -1.0 };
            let ways: Vec<Vec3> = ts.iter().filter_map(|t| q.edge_at(e, *t).and_then(|(_, d)| d.normalized())).map(|w| w * sign).collect();
            if ways.len() != n {
                return err(format!("the edge at {} has no way along it", at(mid)));
            }
            let turns = points.iter().zip(&ways).map(|(p, x)| {
                // In the `a` face's frame: x along the edge, y toward its material, z on toward
                // the `b` face; the `b` face runs on from the edge into its own material.
                let (y, into_b) = (-sa.out(*p), sb.out(*p).cross(*x));
                into_b.dot(y).det_atan2(into_b.dot(x.cross(y)))
            });
            JointKind::Rip(Rip {
                curves: (exact_edge(b, sa, e, &pa, tol), exact_edge(b, sb, e, &pb, tol)),
                edges: (pa, pb),
                turns: turns.collect(),
                lap: Lap::Miter { gap: rule.gap },
                source: source_edge(e),
            })
        };
        if role != Role::Seam {
            sharp.push((joints.len(), points));
        }
        joints.push(Joint { a: anchor_a, b: anchor_b, kind });
        edges.push(mid);
    }

    // Each modelled bend, at its sharp, with the rule's radius, or its own where the user keeps
    // them (a sharp inside corner has none to keep); the joint and the radius it was
    // modelled with are kept, to read the body as it is (see `SurfaceConversion::as_modelled`).
    let mut modelled_radii: Vec<(usize, f64)> = Vec::new();
    // Each modelled bend's joint.
    let mut bend_of: Vec<(usize, usize)> = Vec::new();
    for (mi, m) in modelled.iter().enumerate() {
        not_stopped()?;
        let (x, y) = (m.sides[0].0, m.sides[1].0);
        let (a, b) = if parent.get(&x) != Some(&y) { (x, y) } else { (y, x) };
        let (Some(&ia), Some(&ib), Some(Shape::Plane { plane: pa, out: na }), Some(Shape::Plane { plane: pb, out: nb })) =
            (index.get(&a), index.get(&b), shaped.get(&a), shaped.get(&b))
        else {
            continue;
        };
        let Some(ra) = panels.get(ia).map(|p| p.region.clone()) else { continue };
        // Run so that `a`'s material lies to the left: looked for beside the sharp where a piece
        // of the cylinder runs along it (a cut-out across the bend may leave none at its middle).
        let (mut s0, mut s1) = m.sharp;
        let (c0, c1) = (pa.to_local(s0), pa.to_local(s1));
        let extent = crate::sheet_surface_cuts::loop_box(&ra.outer).size().len().max(1e-9);
        let on_sharp = |p: Vec3| {
            let d = s1 - s0;
            s0 + d * ((p - s0).dot(d) / d.dot(d).max(1e-300))
        };
        let first = m.sides.iter().find(|(g, ..)| *g == a).and_then(|(_, es, _)| es.first());
        let beside = first.and_then(|e| middle_of(*e)).map_or(s0.lerp(s1, 0.5), on_sharp);
        let mid = pa.to_local(beside);
        if !(c1 - c0).normalized().is_some_and(|d| crate::sheet_surface_cuts::region_holds(&ra, mid + d.perp() * (extent * 1e-4))) {
            (s0, s1) = (s1, s0);
        }
        let (a0, a1, b0, b1) = (pa.to_local(s0), pa.to_local(s1), pb.to_local(s0), pb.to_local(s1));
        let (Some(da), Some(db)) = ((a1 - a0).normalized(), (b1 - b0).normalized()) else { continue };
        // The bend turns toward the material where its axis lies behind the faces (they are its
        // outside, the axis its thickness and inside radius behind them), and away where it lies
        // in front of them (they are its inside). Read from the bend, it is the same whichever
        // panel is `a`: how far `b` reaches off `a`'s face is not, where `b` is a plate round an
        // opening and `a` the tongue bent up from its edge, the plate running on past the tongue's
        // face on both sides (#11903).
        let toward_material = (m.center - s0).dot(*na) < 0.0;
        let len = s0.dist(s1);
        let bend = Bend {
            angle: na.dot(*nb).clamp(-1.0, 1.0).det_acos(),
            radius: if keep_radii && m.inside > tol && (m.inside - rule.bend_radius).abs() > tol { m.inside } else { rule.bend_radius },
            toward_material,
            datum: Datum::Sharp,
            length: len,
            ends: ZoneEnds { near: (0.0, len), far: (0.0, len) },
            tails: (Tail::Keep, Tail::Keep),
            relief: (Relief::None, Relief::None),
            k_factor: None,
            keeps_overhang: [[false; 2]; 2],
        };
        modelled_radii.push((joints.len(), m.inside));
        bend_of.push((mi, joints.len()));
        joints.push(Joint {
            a: Anchor { panel: ia, origin: a0, dir: da },
            b: Anchor { panel: ib, origin: b0, dir: db },
            kind: JointKind::Bend(bend),
        });
        edges.push(s0.lerp(s1, 0.5));
    }

    // Where a seam joins a round and a wall a hair off smoothly, the sheet runs on smoothly: what
    // lies beyond the round is moved onto it, by about as little as the round misses its walls by.
    // So it is where the hairs are each too fine to tell from smooth, but the sheet would fold off
    // its faces by more than [`fold_onto`] allows.
    // Farther than the hairs explain, a joint was read wrong: the panels stay, and [`fold_onto`]
    // refuses.
    let mut drawn_places = None;
    let mut joined_note = None;
    if recognizing && roles.iter().any(|r| r.3 == Role::Seam) {
        let onto = joined_places(&panels, &joints, &places);
        let reaches: Vec<f64> = panels.iter().map(|p| panel_reach(p, t)).collect();
        let reach = reaches.iter().copied().fold(1.0, f64::max);
        let moved = panels.iter().zip(places.iter().zip(&onto)).flat_map(|(panel, (was, is))| {
            let ends = panel.region.outer.segs.iter().map(|s| s.start());
            ends.map(move |c| chart_point(&panel.surface, was, c).dist(chart_point(&panel.surface, is, c)))
        });
        let moved = moved.fold(0.0, f64::max);
        // A seam's hair turns what lies past it about the seam, no point of it farther off than the
        // whole sheet is long, and makes its round longer or shorter by the hair times its radius.
        let long: f64 = reaches.iter().sum();
        let radius = |f: usize| match shaped.get(&f) {
            Some(Shape::Cylinder { radius, .. }) => *radius,
            _ => 0.0,
        };
        let seams = roles.iter().filter(|(e, _, _, role)| *role == Role::Seam && crossed.contains(e));
        let most: f64 = seams.map(|&(e, x, y, _)| hairs.get(&e).copied().unwrap_or(SMOOTH) * (long + radius(x).max(radius(y)))).sum();
        let hair = hairs.iter().filter(|(e, _)| crossed.contains(*e)).max_by(|a, b| a.1.total_cmp(b.1));
        // Not past a tight round: the walk stops where such a round misses its other wall, and
        // [`fold_onto`]'s refusal is all that says so.
        let tight = |e: usize, x: usize, y: usize| {
            let (Some(x), Some(y)) = (shaped.get(&x), shaped.get(&y)) else { return true };
            [x, y].iter().any(|s| matches!(s, Shape::Cylinder { .. })) && wide(e, x, y).is_none()
        };
        let off = !roles.iter().any(|&(e, x, y, role)| role == Role::Seam && crossed.contains(&e) && tight(e, x, y))
            && places.iter().zip(&onto).any(|(was, is)| is.farthest_off(was, reach) > fold_tol(reach));
        if (hair.is_some() || off) && moved <= most + fold_tol(reach) {
            let moved = panels.iter().zip(places.iter().zip(&onto)).map(|(panel, (was, is))| moved_at_most(panel, was, is)).fold(0.0, f64::max);
            joined_note = hair.filter(|_| moved > tol * 10.0).and_then(|(e, a)| {
                let (p, by) = (at(middle_of(*e)?), a.to_degrees());
                Some(format!(
                    "the bend's round meets the face beside it at {p} {by:.4}° off smooth: the sheet runs on smoothly there, its faces moved by up to {moved:.4} mm"
                ))
            });
            drawn_places = Some(std::mem::replace(&mut places, onto));
        }
    }
    // Where the body has each panel, for what is read from the body's own points.
    let drawn = drawn_places.as_ref().unwrap_or(&places);

    // What of each modelled bend's zone no face of its cylinder covers: the cut-outs across it,
    // and at its ends whatever the body's corner left (a relief's bite, a torn end). Of the strip
    // the zone takes along its sharp, each face of the cylinder is read in the cylinder's own
    // parameters (along its axis, the angle round it) and laid into the flat chart of the bend's
    // `a` panel exactly as the development lays the zone beside it: along the sharp as the bend
    // runs, and across from that panel's tangent line by the angle turned at the rule's neutral
    // radius. Each piece left is kept with the ends of the strip it reaches.
    let mut uncovered: Vec<(usize, Region2, bool, bool)> = Vec::new();
    // Recognizing, each modelled bend as the body has it (see `set_back_ends`).
    let mut own_bends: Vec<OwnBend> = Vec::new();
    for &(mi, j) in bend_of.iter().filter(|_| recognizing) {
        let (Some(m), Some(Joint { a, b, kind: JointKind::Bend(bend), .. })) = (modelled.get(mi), joints.get(j)) else { continue };
        let Some(place) = drawn.get(a.panel) else { continue };
        let (o, d) = (place.point(a.origin.extend(0.0)), place.vector(a.dir.extend(0.0)));
        let run = |panel: usize| {
            let on = m.sides.iter().find(|(g, ..)| order.get(panel) == Some(g)).map(|(_, es, _)| es);
            let points = on.into_iter().flatten().filter_map(|e| q.edge_points(*e, sag)).flatten().map(|(_, p)| p);
            cad_geom::sheet_corner::run_along(points, o, d)
        };
        let setback = Bend { radius: m.inside, ..bend.clone() }.setback(modelled_t);
        let reach = (bend.radius + t) * (bend.angle / 2.0).det_tan();
        own_bends.push(OwnBend { joint: j, a: *a, b: *b, runs: [run(a.panel), run(b.panel)], setback, reach });
    }
    for &(mi, j) in &bend_of {
        not_stopped()?;
        let (Some(m), Some(Joint { a: an, kind: JointKind::Bend(bend), .. })) = (modelled.get(mi), joints.get(j)) else { continue };
        let (Some(place), Some(&face_a)) = (drawn.get(an.panel), order.get(an.panel)) else { continue };
        let (Some((_, on_a, _)), Some((_, on_b, _))) = (m.sides.iter().find(|(g, ..)| *g == face_a), m.sides.iter().find(|(g, ..)| *g != face_a))
        else {
            continue;
        };
        let (o3, d3) = (place.point(an.origin.extend(0.0)), place.vector(an.dir.extend(0.0)));
        let toward_b = Vec2::new(an.dir.y, -an.dir.x);
        let (setback, width, neutral) = (bend.setback(t), bend.allowance(t, rule.k_factor), bend.neutral(t, rule.k_factor));
        let (origin2, dir2, len) = (an.origin, an.dir, bend.length);
        let lay = |along: f64, across: f64| origin2 + dir2 * along + toward_b * across;
        let strip = Region2 {
            outer: Loop2::polygon(&[lay(0.0, -setback), lay(len, -setback), lay(len, width - setback), lay(0.0, width - setback)]).ccw(),
            holes: Vec::new(),
        };
        let mut left = vec![strip];
        for (k, &f) in m.rolls.iter().enumerate() {
            let Ok(sf @ Shape::Cylinder { origin, axis, .. }) = shape(f) else { continue };
            let (Some(&ea), Some(&eb)) = (on_a.get(k), on_b.get(k)) else { continue };
            let (region, uses) =
                face_chart(b, &q, &sf, f, sag, tol).map_err(|e| DocError::Invalid(format!("a modelled bend's face can't be read: {e}")))?;
            // The angle of the face's edge along each plane.
            let angle = |e: usize| {
                let pts = &uses.iter().find(|u| u.edge == e)?.chart;
                (!pts.is_empty()).then(|| pts.iter().map(|c| c.y).sum::<f64>() / pts.len() as f64)
            };
            let (Some(va), Some(vb)) = (angle(ea), angle(eb)) else { continue };
            // The face runs from plane to plane. A hair off smooth (see `tangent`), it turns a hair
            // more or less than the bend: spread over the bend's angle, it leaves no sliver of the
            // zone uncovered, which would cut the wall off the bend.
            let swept = vb - va;
            let spread = swept.abs() > SMOOTH && (SMOOTH..=2.0 * HAIR_TURN).contains(&(swept.abs() - bend.angle).abs());
            let turn = if spread { bend.angle / swept } else { 1.0_f64.copysign(swept) };
            let (base, rate) = ((origin - o3).dot(d3), axis.dot(d3));
            let map = |c: Vec2| lay(base + rate * c.x, -setback + turn * (c.y - va) * neutral);
            let laid = |l: &Loop2| -> Option<Loop2> {
                let segs = l.segs.iter().map(|s| (!matches!(s, Seg2::Arc { .. })).then(|| s.map_controls(map))).collect::<Option<Vec<_>>>()?;
                Some(Loop2 { segs })
            };
            let (Some(outer), Some(holes)) = (laid(&region.outer), region.holes.iter().map(laid).collect::<Option<Vec<_>>>()) else {
                return err(format!("not supported yet: a round edge in the face of the bend at {}", at(o3)));
            };
            let piece = Region2 { outer: outer.ccw(), holes: holes.into_iter().map(|h| h.ccw().reversed()).collect() };
            left = solidcraft_kernel::planar_regions_boolean(&left, std::slice::from_ref(&piece), solidcraft_kernel::BoolOp::Cut, tol)?;
        }
        for r in left.into_iter().filter(|r| r.area() > tol * tol) {
            let x = |p: Vec2| (p - origin2).dot(dir2);
            let reaches = |end: f64| r.outer.segs.iter().any(|s| (x(s.start()) - end).abs() <= tol * 10.0);
            let (at_start, at_end) = (reaches(0.0), reaches(len));
            uncovered.push((j, r, at_start, at_end));
        }
    }

    // A drill through both sides of a tangent join has one cylindrical wall. Its hole in
    // the flat is a circle. Folding the two half outlines separately would sweep the roll's
    // half radially, changing the bore through the thickness. Join the stock across the
    // opening, keep the circle as a joint cut and drill it after folding instead.
    let mut seam_drills = Vec::new();
    let mut circles = Vec::new();
    let mut bridge: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for ((flat, roll), seam) in interrupted {
        let (Some(back), Some(inner)) = (across(flat), across(roll)) else { continue };
        let (Some(&p), Some(&r)) = (index.get(&flat), index.get(&roll)) else { continue };
        let Some(&frame) = drawn.get(p) else { continue };
        if own.is_none_or(|d| (d - t).abs() > tol) || [flat, roll].iter().any(|f| step_shift.contains_key(f)) {
            continue;
        }
        let walls: BTreeSet<_> = edges_of(flat).iter().map(|&(_, g)| g).filter(|&g| touches(g, roll)).collect();
        for wall in walls {
            let Some(Shape::Cylinder { origin, axis, radius, inward: false, .. }) = probe(wall) else { continue };
            if !meet(axis, frame.z) && !meet(-axis, frame.z) {
                continue;
            }
            // A complete through-wall, with no floor, additional panel, or opening to the
            // outside. Merely touching the seam at one point does not meet both faces.
            if !touches(wall, back) || !touches(wall, inner) || edges_of(wall).iter().any(|&(_, g)| ![flat, roll, back, inner, wall].contains(&g)) {
                continue;
            }
            let rim = |f: usize, i: usize| {
                let (chart, _) = charts.get(f)?.as_ref()?;
                let panel = panels.get(i)?;
                if chart.outer != panel.region.outer {
                    return None;
                }
                let uses = uses_of.get(&f)?;
                let mut opening = BTreeSet::new();
                let mut joined = BTreeSet::new();
                for u in uses.iter().filter(|u| u.loop_index == 0) {
                    if seam.contains(&u.edge) {
                        joined.extend(&u.segments);
                    } else if pair(u.edge).is_some_and(|(x, y)| x == wall || y == wall) {
                        opening.extend(&u.segments);
                    }
                }
                across_seam(chart.outer.segs.len(), opening, joined)
            };
            let (Some(on_flat), Some(on_roll)) = (rim(flat, p), rim(roll, r)) else { continue };
            let Some([lo, hi]) = b.face_boundary_ends(&[wall], frame.z)? else { continue };
            let local = frame.inverse();
            let center = local.point(origin);
            // Clear both rims by the reader's length tolerance. Never extend the drill
            // all the way through the part: a return flange can stand behind the roll.
            let from = local.point(lo).z - tol;
            let to = local.point(hi).z + tol;
            let center = Vec2::new(center.x, center.y);
            seam_drills.push(SeamDrill { panel: p, roll: r, center, radius, from, to });
            circles.push(Cut { panel: p, region: Region2 { outer: Loop2::circle(center, radius), holes: Vec::new() } });
            bridge.entry(p).or_default().extend(on_flat);
            bridge.entry(r).or_default().extend(on_roll);
        }
    }
    for (p, slots) in bridge {
        let (Some(panel), Some(origins)) = (panels.get_mut(p), panel_origins.get_mut(p)) else { continue };
        bridge_seam(&mut panel.region.outer, &mut origins.outer, &slots);
    }
    let mut model = Sheet { thickness: t, k_factor: rule.k_factor, panels, joints, corners: Vec::new(), cuts: circles };
    // The corners of an opening that two walls meet at, cut on their diagonals (see
    // `cut_opening_corners`); the joints' lists follow the rips it takes out.
    let (gone, opening_corners, given_up) = cut_opening_corners(&mut model, &mut panel_origins, rule.gap, tol)?;
    if !gone.is_empty() {
        let kept = |j: usize| gone.binary_search(&j).is_err();
        let moved = |j: usize| j - gone.partition_point(|&g| g < j);
        edges = edges.into_iter().enumerate().filter(|(j, _)| kept(*j)).map(|(_, e)| e).collect();
        modelled_radii = modelled_radii.into_iter().filter(|(j, _)| kept(*j)).map(|(j, r)| (moved(j), r)).collect();
        uncovered = uncovered.into_iter().filter(|(j, ..)| kept(*j)).map(|(j, r, s0, s1)| (moved(j), r, s0, s1)).collect();
        own_bends = own_bends.into_iter().filter(|b| kept(b.joint)).map(|b| OwnBend { joint: moved(b.joint), ..b }).collect();
        sharp = sharp.into_iter().filter(|(j, _)| kept(*j)).map(|(j, points)| (moved(j), points)).collect();
    }
    // Each corner where two bends standing on one panel meet, closed as a flanged sheet's is (see
    // `close_corners_on`): both bends run to the corner, the panels beyond them meet on the line
    // their surfaces share there, and a rip of the rule's gap parts them; settled, the corner
    // then takes the rule's relief. Only a corner the body left open closes: panels that meet
    // already (a shell's walls), or are joined to others there (five faces round a corner), stay
    // as they are, and so does a corner whose panels' sides at it are no straight edges from
    // their bends, and, recognizing, one where the body's bends are set back from where closing
    // would end them (see `set_back_ends`).
    let framed: Vec<Option<Rigid3>> = places.iter().copied().map(Some).collect();
    let made = model.joints.len();
    let ends_of = |joint: &Joint| match &joint.kind {
        JointKind::Bend(bend) => Some((joint.a.origin, joint.a.origin + joint.a.dir * bend.length)),
        _ => None,
    };
    let before: Vec<Option<(Vec2, Vec2)>> = model.joints.iter().map(ends_of).collect();
    let body_joints = model.joints.clone();
    let (mut own_gap, mut cut_corners) = (None::<f64>, Vec::new());
    // A body cut on its opening's diagonals is not the body any more, nothing to hold the ends kept
    // against, and a saved recognition keeps its result.
    let keeps = require_all && own.is_some() && opening_corners.is_empty();
    let kept_ends = if keeps { set_back_ends(&own_bends, t, tol * 10.0) } else { Vec::new() };
    let kept = |joint: usize, at_end: bool| kept_ends.contains(&(joint, at_end));
    for j in 0..made {
        not_stopped()?;
        if before.get(j).copied().flatten().is_some() {
            let closed = close_body_corners(&mut model, &panel_origins, &framed, rule.gap, j, &body_joints, &kept, tol)?;
            panel_origins = closed.origins;
            own_gap = match (own_gap, closed.limit) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            if recognizing {
                cut_corners
                    .extend(closed.cut.iter().map(|(panel, c)| places.get(*panel).map_or(String::new(), |place| at(place.point(c.extend(0.0))))));
            }
        }
    }
    // A point on each new rip's edge, as each joint has.
    for joint in model.joints.iter().skip(made) {
        let mid = match &joint.kind {
            JointKind::Rip(rip) => rip.edges.0.first().zip(rip.edges.0.last()).map(|(p, q)| p.lerp(*q, 0.5)),
            _ => None,
        };
        let place = places.get(joint.a.panel);
        edges.push(mid.zip(place).map_or(Vec3::default(), |(p, place)| place.point(p.extend(0.0))));
    }
    // What the body's corner left at a bend's end is the sheet's where the corner stays as
    // modelled, and the rule's relief's where it was closed.
    for (j, region, at_start, at_end) in uncovered {
        let (Some(Some((s0, s1))), Some(now)) = (before.get(j), model.joints.get(j).and_then(ends_of)) else { continue };
        let closed = |was: Vec2, is: Vec2| was.dist(is) > tol;
        if (at_start && closed(*s0, now.0)) || (at_end && closed(*s1, now.1)) {
            continue;
        }
        let Some(panel) = model.joints.get(j).map(|x| x.a.panel) else { continue };
        model.cuts.push(Cut { panel, region });
    }
    let reliefs = Reliefs::of(rule);
    // A body that is sheet metal already is read as it stands: only a conversion ends its bends by
    // its panels.
    let panel_clearance = panel_clearance && !recognizing;
    let mut notes = settle(&mut model, &places, &reliefs, panel_clearance, &|_| None, &|_| None, &|_, _| false, tol, &at, &mut Vec::new())?;
    notes.extend(coverage_notes);
    notes.extend(joined_note);
    // Where walls round an opening were cut on its corners' diagonals, say so.
    if let Some((panel, corner)) = opening_corners.first() {
        let p = places.get(*panel).map_or(Vec3::default(), |place| place.point(corner.extend(0.0)));
        let n = opening_corners.len();
        let (corners, are) = if n == 1 { ("corner", "is") } else { ("corners", "are") };
        let (volume, less) = ((given_up * t).abs(), if given_up < 0.0 { "more" } else { "less" });
        notes.push(format!(
            "{n} {corners} where walls round an opening meet (one at {}) {are} cut on the diagonal, as the flat needs: {volume:.3} mm³ {less}",
            at(p)
        ));
    }
    // Where an opening's walls are not kept as modelled, say so.
    if let Some((p, _)) = unkept.first() {
        let (openings, them) = match unkept.len() {
            1 => (format!("the opening at {}", at(*p)), "it"),
            n => (format!("{n} openings (one at {})", at(*p)), "them"),
        };
        notes.push(format!("some slanted or rounded walls of {openings} are not kept: check {them}"));
    }
    // Where the rule's tooling changes the body, say so.
    if let Some(own) = own.filter(|own| (own - t).abs() > tol) {
        notes.insert(0, format!("the body is {own:.3} mm thick: the sheet is the rule's {t:.3} mm"));
    }
    for (j, inside) in &modelled_radii {
        let Some(Joint { kind: JointKind::Bend(bend), .. }) = model.joints.get(*j) else { continue };
        if (inside - bend.radius).abs() > tol {
            let p = edges.get(*j).copied().unwrap_or_default();
            notes.push(format!("the corner at {} modelled R {inside:.3} bends at the rule's R {:.3}", at(p), rule.bend_radius));
        }
    }
    // A hole reaching into the band a bend takes from its panel has no one place in the flat.
    for joint in &model.joints {
        let JointKind::Bend(bend) = &joint.kind else { continue };
        let setback = bend.setback(t);
        for (an, side) in [(joint.a, 1.0), (joint.b, -1.0)] {
            let (Some(panel), Some(place)) = (model.panels.get(an.panel), places.get(an.panel)) else { continue };
            if panel.surface != Surface::Plane {
                continue;
            }
            let n = an.dir.perp() * side;
            let band = Region2 {
                outer: Loop2::polygon(&[
                    an.origin,
                    an.origin + an.dir * bend.length,
                    an.origin + an.dir * bend.length + n * setback,
                    an.origin + n * setback,
                ])
                .ccw(),
                holes: Vec::new(),
            };
            let band_box = crate::sheet_surface_cuts::loop_box(&band.outer).inflated(1e-9);
            for h in &panel.region.holes {
                if !band_box.meets(&crate::sheet_surface_cuts::loop_box(h)) {
                    continue;
                }
                not_stopped()?;
                let hole = Region2 { outer: h.ccw(), holes: Vec::new() };
                let met = solidcraft_kernel::planar_regions_boolean(
                    std::slice::from_ref(&hole),
                    std::slice::from_ref(&band),
                    solidcraft_kernel::BoolOp::Intersect,
                    1e-9,
                )?;
                if met.iter().map(Region2::area).sum::<f64>() > tol * setback.max(1.0) {
                    let c = h.centroid();
                    return err(format!("the hole at {} reaches into a bend: not supported yet", at(place.point(c.extend(0.0)))));
                }
            }
        }
    }
    // A joint or panel the layout refuses is named by where it is on the body and by its faces,
    // never by its index in the sheet (#33844).
    let faces_of = |panels: &[usize]| -> Vec<String> {
        panels.iter().filter_map(|i| order.get(*i)).filter_map(|f| face_names.get(*f)).map(|n| format!("`{n}`")).collect()
    };
    let development = develop(&model, &made_anchors(&model, &places)).map_err(|e| {
        DocError::Invalid(match e {
            DevelopError::Joint(j, why) => {
                // A rip may part a panel from itself: its face is named once.
                let mut panels: Vec<usize> = model.joints.get(j).map(|x| vec![x.a.panel, x.b.panel]).unwrap_or_default();
                panels.dedup();
                let point = edges.get(j).map(|p| at(*p)).or_else(|| {
                    let f = panels.first().and_then(|i| order.get(*i))?;
                    face_point(&q, *f).map(at)
                });
                refused_joint_words(point.as_deref(), &faces_of(&panels), why)
            }
            DevelopError::Panel(i, words) => {
                let point = order.get(i).and_then(|f| face_point(&q, *f)).map_or_else(String::new, |p| format!(" at {}", at(p)));
                let names = faces_of(&[i]).join(", ");
                let names = if names.is_empty() { names } else { format!(" ({names})") };
                format!("the panel from the face{point}{names}: {words}; skip that face to leave it out of the sheet")
            }
            e => e.to_string(),
        })
    })?;
    // A ring that closes lies flat as a tree of panels does (see `ring_closes`); one that doesn't
    // needs a rip.
    let open: Vec<_> = development.loops.iter().filter(|m| !ring_closes(m.distance, m.angle, tol)).collect();
    if !open.is_empty() {
        let names: Vec<String> = open.iter().filter_map(|m| edges.get(m.joint)).map(|p| at(*p)).collect();
        return err(format!(
            "the edge at {} closes a ring of bends and seams: leave one of the ring's edges out of the bends to cut it open",
            names.join(" and the one at ")
        ));
    }
    // A panel its rips leave no material (#6748): each rip cuts it back from its edge by the
    // rule's mitre, and where those cuts pass each other (a face narrower than the rule's
    // thickness taken in from both its edges, as a thin block's sides under a thick rule) the
    // outline the development draws for it turns inside out. Read from that outline exactly, its
    // signed area from its own lines and arcs: none, or less, is no material. Refused by name
    // before any solid is sewn from it. A planar panel's outline runs counter-clockwise in the
    // flat as in its chart; a roll's is not read here.
    // Each face is named as well as given by a point (#29448): the point is on the face's edge,
    // which the face beside it shares (a thin block's side's is on its corner with the next
    // side), so given back as `skip` it may leave out that face instead; the name finds this one.
    let named = |faces: &[usize]| -> String {
        let names: Vec<String> = faces.iter().filter_map(|f| face_names.get(*f)).map(|n| format!("`{n}`")).collect();
        if names.is_empty() { String::new() } else { format!(" ({})", names.join(", ")) }
    };
    let planar = |i: usize| model.panels.get(i).is_some_and(|p| p.surface == Surface::Plane);
    let gone: Vec<usize> = development
        .panels
        .iter()
        .enumerate()
        .filter(|(i, flat)| planar(*i) && flat.as_ref().is_some_and(|f| f.region.outer.signed_area() <= 0.0))
        .map(|(i, _)| i)
        .collect();
    let gone_faces: Vec<usize> = gone.iter().filter_map(|i| order.get(*i).copied()).collect();
    let gone: Vec<String> = gone
        .iter()
        .map(|i| format!("the panel from the face at {}", at(order.get(*i).and_then(|f| face_point(&q, *f)).unwrap_or_default())))
        .collect();
    if let [rest @ .., last] = gone.as_slice() {
        let list = if rest.is_empty() { last.clone() } else { format!("{} and {last}", rest.join(", ")) };
        let names = named(&gone_faces);
        // A body that is sheet metal already, as a plate (#22938), is Recognize's: said first,
        // with the thickness Recognize reads.
        let advice = match (!recognizing).then(|| measure_sheet_to_recognize(mb, None, &[], to_world)) {
            Some(Ok(m)) => format!(
                "The body is sheet metal {:.3} mm thick already: Recognize it instead, or skip those faces{names}, or use a thinner rule",
                m.thickness
            ),
            _ => format!("Skip those faces{names}, or use a thinner rule"),
        };
        return err(format!(
            "{list}: the rips round each leave it no material, the rule's {t:.3} mm mitred in from its edges past each other. {advice}"
        ));
    }
    let departures = Departures::of(&model, &places, &kept_ends, sharp, &reliefs, (own.unwrap_or(t), &modelled_radii));
    let mut conversion = SurfaceConversion {
        sheet: model,
        development,
        faces: order,
        places,
        drawn_places,
        edges,
        thickness: t,
        notes,
        reliefs,
        own_thickness: own,
        recesses,
        modelled_radii,
        own_gap,
        cut_corners,
        kept_ends,
        departures,
        diagonals: !opening_corners.is_empty(),
        pieces: std::sync::OnceLock::new(),
        origins: panel_origins,
        seam_drills,
        panel_clearance,
    };
    // Converting, each face takes the rule's thickness on its material's side, whatever lies
    // behind it, so two panels' material may meet (a thin block's two sides, each the rule's
    // thickness in): refused, naming them, from the folded parts themselves (see
    // `SurfaceConversion::overlap`). Recognize reads one side of a sheet of one thickness.
    if !recognizing {
        let (shared, unchecked) = conversion.overlap()?;
        let name = |p: Part| match p {
            Part::Panel(i) => {
                let face = conversion.faces.get(i).and_then(|f| face_point(&q, *f));
                format!("the panel from the face at {}", at(face.unwrap_or_default()))
            }
            Part::Bend(j) => format!("the bend at {}", at(conversion.edges.get(j).copied().unwrap_or_default())),
        };
        if let Some((x, y, m)) = shared {
            let panels: Vec<usize> = [x, y]
                .into_iter()
                .filter_map(|p| match p {
                    Part::Panel(i) => conversion.faces.get(i).copied(),
                    Part::Bend(_) => None,
                })
                .collect();
            return err(format!(
                "{} and {} overlap at {}: each is the rule's {t:.3} mm behind its face, and their material meets there. Skip one of the faces{}, or convert under a thinner rule",
                name(x),
                name(y),
                at(m),
                named(&panels)
            ));
        }
        let said: Vec<String> =
            unchecked.into_iter().map(|(x, y, why)| format!("whether {} and {} overlap could not be worked out: {why}", name(x), name(y))).collect();
        conversion.notes.extend(said);
    }
    Ok(Reading::Converted(Box::new(conversion)))
}

/// The map of the chart of a round between two walls, drawn a hair off them (#40049), that turns it
/// by the angle between the walls: `seams` are the edges it joins them along, each with the outward
/// normal the sheet has there (the wall's), and each edge goes to the angle at which the round faces
/// that way. The walls then stay parallel to where the body has them. None for a round that is smooth
/// already, or has no two seams.
fn onto_walls(shape: &Shape, uses: &[UseChart], seams: &[(usize, Vec3)]) -> Option<cad_geom::sheet_round::AngleSpread> {
    let Shape::Cylinder { origin, inward, .. } = *shape else { return None };
    let tau = std::f64::consts::TAU;
    let turned = |&(e, out): &(usize, Vec3)| -> Option<(f64, f64)> {
        let chart = &uses.iter().find(|u| u.edge == e)?.chart;
        let from = chart.first()?.lerp(*chart.last()?, 0.5).y;
        let to = shape.params(origin + if inward { out } else { -out }).y;
        Some((from, to + ((from - to) / tau).round() * tau))
    };
    let &[a, b] = seams else { return None };
    let ((a0, a1), (b0, b1)) = (turned(&a)?, turned(&b)?);
    let off = |from: f64, to: f64| (to - from).abs();
    if off(a0, a1).max(off(b0, b1)) <= SMOOTH || off(a0, b0) <= 10.0 * HAIR_TURN {
        return None;
    }
    cad_geom::sheet_round::AngleSpread::new((a0, a1), (b0, b1))
}

/// A roll's `region` in the chart `map` makes of its own, a linear one; none where an arc is no arc
/// in it.
fn in_chart(region: &Region2, map: impl Fn(Vec2) -> Vec2 + Copy) -> Option<Region2> {
    let laid = |l: &Loop2| -> Option<Loop2> {
        let segs = l.segs.iter().map(|s| (!matches!(s, Seg2::Arc { .. })).then(|| s.map_controls(map))).collect::<Option<Vec<_>>>()?;
        Some(Loop2 { segs })
    };
    Some(Region2 { outer: laid(&region.outer)?, holes: region.holes.iter().map(laid).collect::<Option<_>>()? })
}

/// How far off its place a panel of a sheet that reaches `reach` may fold (see [`fold_onto`]).
fn fold_tol(reach: f64) -> f64 {
    (reach * 1e-6).max(1e-6)
}

/// How far `panel` reaches laid flat, in a sheet `t` thick (a cone's is left out).
fn panel_reach(panel: &Panel, t: f64) -> f64 {
    let size = crate::sheet_surface_cuts::loop_box(&panel.region.outer).size();
    match panel.surface {
        Surface::Plane => size.len(),
        Surface::Cylinder { radius, material_inward } => size.x.det_hypot(size.y * (radius + if material_inward { -t } else { t } / 2.0)),
        Surface::Cone { .. } => 0.0,
    }
}

/// How far, at most, any point of `panel` lies from where `was` puts it once `is` does. A flat
/// panel's own, but for an arc of its outline or any other curve, read by the box or the control
/// points that hold it; a roll's by the boxes that hold its outline in space.
fn moved_at_most(panel: &Panel, was: &Rigid3, is: &Rigid3) -> f64 {
    use cad_geom::sheet_round::farthest_apart;
    let far = |s: &Seg2| {
        let (lo, hi) = crate::sheet_surface_cuts::seg_box(s);
        // The box of the arc of `radius` round the axis over the segment's angles.
        let round = |radius: f64, inward: bool| {
            let (start, end) = (turned(lo.y, inward), turned(hi.y, inward));
            crate::sheet_surface_cuts::seg_box(&Seg2::Arc { center: Vec2::ZERO, radius, start, sweep: end - start })
        };
        match panel.surface {
            Surface::Plane if matches!(s, Seg2::Arc { .. }) => farthest_apart(was, is, lo.extend(0.0), hi.extend(0.0)),
            Surface::Plane => {
                let points = crate::sheet_surface_cuts::extremes(s, &[]);
                points.into_iter().map(|p| farthest_apart(was, is, p.extend(0.0), p.extend(0.0))).fold(0.0, f64::max)
            }
            Surface::Cylinder { radius, material_inward } => {
                let (min, max) = round(radius, material_inward);
                farthest_apart(was, is, min.extend(lo.x), max.extend(hi.x))
            }
            // On straight lines from the arc nearest the apex to the farthest one.
            Surface::Cone { half_angle, material_inward } => [lo.x, hi.x]
                .into_iter()
                .map(|along| {
                    let (min, max) = round(along * half_angle.det_sin(), material_inward);
                    let up = along * half_angle.det_cos();
                    farthest_apart(was, is, min.extend(up), max.extend(up))
                })
                .fold(0.0, f64::max),
        }
    };
    panel.region.outer.segs.iter().map(far).fold(0.0, f64::max)
}

/// The panels' `places`, each moved so that the sheet runs on smoothly across every seam: from the
/// panel of each piece [`fold_onto`] folds it from, which stays, along the seams and bends. A bend
/// carries the panel past it as it lies.
fn joined_places(panels: &[Panel], joints: &[Joint], places: &[Rigid3]) -> Vec<Rigid3> {
    let frame = |an: &Anchor, place: &Rigid3| -> Option<Rigid3> {
        let surface = &panels.get(an.panel)?.surface;
        let (at, out) = (chart_point(surface, place, an.origin), chart_out(surface, place, an.origin));
        Rigid3::on_surface(at, chart_way(surface, place, an.origin, an.dir), out)
    };
    let mut roots: Vec<(usize, &Panel, Vec3)> = panels.iter().enumerate().zip(places).map(|((i, p), at)| (i, p, at.shift)).collect();
    roots.sort_by(|(_, p, a), (_, q, b)| {
        q.region.area().total_cmp(&p.region.area()).then(a.x.total_cmp(&b.x)).then(a.y.total_cmp(&b.y)).then(a.z.total_cmp(&b.z))
    });
    let mut onto = places.to_vec();
    let mut placed = vec![false; panels.len()];
    for (root, ..) in roots {
        let mut queue = VecDeque::from([(root, Rigid3::IDENTITY)]);
        while let Some((i, moved)) = queue.pop_front() {
            let (Some(done), Some(place), Some(own)) = (placed.get_mut(i), onto.get_mut(i), places.get(i)) else { continue };
            if std::mem::replace(done, true) {
                continue;
            }
            *place = own.then(&moved);
            let place = *place;
            for joint in joints {
                let (here, there) = match &joint.kind {
                    JointKind::Rip(_) => continue,
                    _ if joint.a.panel == i => (&joint.a, &joint.b),
                    _ if joint.b.panel == i => (&joint.b, &joint.a),
                    _ => continue,
                };
                let next = match (&joint.kind, frame(here, &place), places.get(there.panel).and_then(|at| frame(there, at))) {
                    (JointKind::Seam, Some(here), Some(there)) => there.inverse().then(&here),
                    _ => moved,
                };
                queue.push_back((there.panel, next));
            }
        }
    }
    onto
}

/// The segments of a single notch bounded on both sides by stretches of the same seam.
/// The first and last segment of a loop are neighbours.
fn across_seam(n: usize, mut rim: BTreeSet<usize>, seam: BTreeSet<usize>) -> Option<BTreeSet<usize>> {
    if rim.is_empty() || seam.len() < 2 || rim.len() + 2 >= n {
        return None;
    }
    let mut starts = rim.iter().copied().filter(|k| !rim.contains(&((k + n - 1) % n)));
    let start = starts.next()?;
    let before = (start + n - 1) % n;
    let after = (start + rim.len()) % n;
    if starts.next().is_some() || !seam.contains(&before) || !seam.contains(&after) {
        return None;
    }
    rim.extend([before, after]);
    Some(rim)
}

/// Put back each uninterrupted ruling before drilling. A new edge spanning several
/// former ones has no single source. Other edges keep their original history.
fn bridge_seam(outline: &mut Loop2, origins: &mut Vec<Option<Vec<ConvertedEdge>>>, slots: &BTreeSet<usize>) {
    let Some(first) = (0..outline.segs.len()).find(|i| !slots.contains(i)) else { return };
    let mut segs = Vec::new();
    let mut tags = Vec::new();
    let mut from = None;
    for k in (first..outline.segs.len()).chain(0..first) {
        let Some(e) = outline.segs.get(k) else { continue };
        if slots.contains(&k) {
            let a = *from.get_or_insert_with(|| e.start());
            if !slots.contains(&((k + 1) % outline.segs.len())) {
                segs.push(Seg2::Line { a, b: e.end() });
                tags.push(None);
                from = None;
            }
        } else {
            segs.push(*e);
            tags.push(origins.get(k).cloned().flatten());
        }
    }
    outline.segs = segs;
    *origins = tags;
}

/// An engraving Convert keeps (see [`read_surfaces`]): the edges of the hole in its panel's face
/// it opens from, and its floors, each as deep as it lies behind the face, in the panel's chart.
type Engraving = (Vec<usize>, Vec<(f64, Region2)>);

/// A part of a folded sheet, as [`SurfaceConversion::overlap`] weighs it: a panel with the tabs
/// that ride with it, or the zone of a bend (by its joint).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Panel(usize),
    Bend(usize),
}

/// What [`SurfaceConversion::overlap`] finds: the first two parts that share material, with the
/// middle of what they share; and each pair whose share could not be worked out, with why.
type Overlaps = (Option<(Part, Part, Vec3)>, Vec<(Part, Part, String)>);

/// How far (radians) a joint that closes a ring may turn from where the rest of the ring puts it.
const RING_TURN: f64 = 1e-6;

/// Whether a joint that closes a ring of bends and seams, `distance` (mm) and `angle` (radians)
/// from where the rest of the ring puts it, lands there: within ten of the tolerance `tol` and
/// [`RING_TURN`]. The ring then lies flat as a tree of panels does, as strips side by side
/// between two panels do, each bent alike (a row of lanced offsets). A ring that doesn't (a
/// tube's walls round to the first) needs a rip.
fn ring_closes(distance: f64, angle: f64, tol: f64) -> bool {
    distance <= tol * 10.0 && angle <= RING_TURN
}

/// The tolerance a sheet's rings close to: a millionth of its flat's size, at least 1e-6 mm.
fn ring_tol(dev: &Development) -> f64 {
    let size = dev
        .panels
        .iter()
        .flatten()
        .map(|p| crate::sheet_surface_cuts::loop_box(&p.region.outer))
        .reduce(|a, b| a.union(&b))
        .map_or(0.0, |b| b.size().len());
    (size * 1e-6).max(1e-6)
}

/// A bend modelled with its radius, as the body has it (see [`set_back_ends`]): its joint and that
/// joint's anchors, how far its tangent line lies from each, how far along them its cylinder's edge
/// on the `a` panel and on the `b` panel runs, and how far the rule's bend reaches from its sharp.
struct OwnBend {
    joint: usize,
    a: Anchor,
    b: Anchor,
    runs: [(f64, f64); 2],
    setback: f64,
    reach: f64,
}

/// The ends of the body's bends that stand back from every corner they could close: the bend's
/// joint, and whether the end is at its anchors' length. Two bends standing on one panel and
/// closed at a corner of it end where their tangent lines on the panel cross, whatever relief is
/// cut there and however far apart their flanges stand (see [`settle`]). A bend whose cylinder ends
/// elsewhere, with its edge on that panel and with the longer of its two edges, was made to end
/// there: a flange set back from the edge's end, or cut short. Closed, the bend would run on to the
/// corner or stop short of its own end, a sheet of another volume than the body's, so such an end
/// is kept as [`SurfaceSheet::kept_ends`] keeps a flange's set-back. Corners are looked for as far
/// off as [`close_corners_on`](crate::sheet_surface_features::close_corners_on) closes them, on a
/// sheet `t` thick; `near` is how near two points are one.
fn set_back_ends(bends: &[OwnBend], t: f64, near: f64) -> Vec<(usize, bool)> {
    use cad_geom::sheet_corner::{StandingBend, end_at_corner};
    // Each bend's end that has a corner to close: whether it ends where one of them would end it.
    let mut ends: BTreeMap<(usize, bool), bool> = BTreeMap::new();
    // The bend on each of its panels, with that panel and the one across it.
    let sides = |b: &OwnBend| {
        let [on_a, on_b] = b.runs;
        let longest = (on_a.0.min(on_b.0), on_a.1.max(on_b.1));
        let on = |an: &Anchor, side: f64, beside| StandingBend { origin: an.origin, dir: an.dir, side, setback: b.setback, beside, longest };
        [(on(&b.a, 1.0, on_a), b.a.panel, b.b.panel), (on(&b.b, -1.0, on_b), b.b.panel, b.a.panel)]
    };
    for x in bends {
        for y in bends.iter().filter(|y| y.joint != x.joint) {
            for (on_x, panel_x, wall_x) in sides(x) {
                for (on_y, panel_y, wall_y) in sides(y) {
                    if panel_x != panel_y || wall_x == wall_y {
                        continue;
                    }
                    let Some(end) = end_at_corner(&on_x, &on_y, x.reach + y.reach + t, near) else { continue };
                    *ends.entry((x.joint, end.at_end)).or_insert(false) |= end.meets;
                }
            }
        }
    }
    ends.into_iter().filter(|(_, there)| !there).map(|(end, _)| end).collect()
}

/// What closing the corners of one bend left (see [`close_body_corners`]).
struct ClosedCorners {
    origins: Vec<RegionOrigins>,
    /// The widest gap the corners' rips could have without cutting the body's flanges back.
    limit: Option<f64>,
    /// Each corner whose flanges the rule's gap cuts back: its panel, and the corner there.
    cut: Vec<(usize, Vec2)>,
}

/// The corners where the bend `j` meets a bend of the body's, closed as [`close_corners_on`] closes
/// a flanged sheet's, its rips the rule's `gap` wide: only a corner the body left open closes, and
/// the body's flanges stand some way apart there already. A rip of the rule's gap cuts each flange
/// back from the corner's mitre line by a length that grows with the gap (see
/// [`solidcraft_feature_sheet_metal::Lap::cuts`]), so a gap wider than the body's own cuts the body's
/// flanges back, and a gap the body's own to within `tol` would leave a step of that size where the
/// cut meets the flange's end, a sliver no face is built from. No corner closes at a bend's end
/// that is `kept` (the bend's joint, and whether the end is at its anchors' length). The gap is the
/// body's own where it lies within `tol` of it (the cut moves a flange's end by less than `tol`: the
/// geometry's own tolerance, a millionth of the body's size). Wider, the rule's gap stands and the
/// corner is said to be cut back.
#[allow(clippy::too_many_arguments)]
fn close_body_corners(
    model: &mut Sheet,
    origins: &[RegionOrigins],
    places: &[Option<Rigid3>],
    gap: f64,
    j: usize,
    body_joints: &[Joint],
    kept: &dyn Fn(usize, bool) -> bool,
    tol: f64,
) -> Result<ClosedCorners> {
    let t = model.thickness;
    let before = model.clone();
    let (_, next) = crate::sheet_surface_features::close_corners_on(model, origins, places, gap, j, Some(body_joints), kept)?;
    let limits: Vec<(f64, f64, usize, Vec2)> = model
        .joints
        .iter()
        .skip(before.joints.len())
        .filter_map(|joint| solidcraft_feature_sheet_metal::flat::rip_gap_limit(&before, joint, t))
        .collect();
    let Some(&(limit, slope, ..)) = limits.iter().min_by(|x, y| x.0.total_cmp(&y.0)) else {
        return Ok(ClosedCorners { origins: next, limit: None, cut: Vec::new() });
    };
    // A flange end moves by `slope` for each mm of gap.
    if gap != limit && (gap - limit).abs() * slope <= tol {
        *model = before;
        let (_, next) = crate::sheet_surface_features::close_corners_on(model, origins, places, limit, j, Some(body_joints), kept)?;
        return Ok(ClosedCorners { origins: next, limit: Some(limit), cut: Vec::new() });
    }
    let cut = limits.iter().filter(|(l, s, ..)| gap > *l && (gap - *l) * *s > tol).map(|(_, _, panel, c)| (*panel, *c)).collect();
    Ok(ClosedCorners { origins: next, limit: Some(limit), cut })
}

/// The corners of an opening that two walls of `model` meet at, cut on their diagonals (#11903):
/// two bends standing on one panel whose lines on it end at one corner of it that its material
/// does not fill (a corner of a hole, or one the outline turns in at), as a collar's walls stand
/// round its opening, closed where they meet or not. Laid flat in the opening beside their edges,
/// the two walls would both take the square at that corner. The panel is slit along the corner's
/// bisector, past where the bends' tangent lines on it cross, the rule's `gap` wide and as much
/// wider as the walls lie further out laid flat than unfolded about their sharps (the kernel's
/// [`solidcraft_feature_sheet_metal::flat::inside_corner_slit`]); each bend ends where the slit's
/// side facing its wall crosses it, and the wall is cut back along that side's line carried on
/// across the bend ([`solidcraft_feature_sheet_metal::flat::slit_side_across`]). Settled, each
/// bend's zone ends along its panels' outlines there (see `settle`): the walls part as they rise,
/// the corner opening into a V, as #11903's flat with its slits drawn folds up. A rip that closed
/// the corner between the walls goes. Walls standing apart at the corner, each ending on the
/// other's inner face, have lines that stop short of it, the sheet's thickness or less: the square
/// of the panel between their ends goes with the slit (the kernel's
/// [`solidcraft_feature_sheet_metal::flat::opening_corner_apart`]), and each wall runs on to the
/// corner before it is cut, as walls meeting there do
/// ([`solidcraft_feature_sheet_metal::flat::wall_to_corner`]): the corner is cut as theirs is.
///
/// The rips gone, in order; each corner cut, with its panel; and the area the walls and the
/// squares between them gave up.
fn cut_opening_corners(model: &mut Sheet, panel_origins: &mut [RegionOrigins], gap: f64, tol: f64) -> Result<(Vec<usize>, Vec<(usize, Vec2)>, f64)> {
    let t = model.thickness;
    let k = model.k_factor;
    // Each bend's lines on its two panels: (joint, the panel, its anchor there, the side its
    // material lies on, the other panel, its anchor, its side, the bend).
    let mut bends = Vec::new();
    for (j, joint) in model.joints.iter().enumerate() {
        let JointKind::Bend(bend) = &joint.kind else { continue };
        bends.push((j, joint.a.panel, joint.a, 1.0, joint.b.panel, joint.b, -1.0, bend.clone()));
        bends.push((j, joint.b.panel, joint.b, -1.0, joint.a.panel, joint.a, 1.0, bend.clone()));
    }
    // How far along its anchors, as the body has them, each bend cut at a corner now runs.
    let mut spans: BTreeMap<usize, (f64, f64)> = BTreeMap::new();
    let (mut gone, mut cut, mut given_up) = (Vec::new(), Vec::<(usize, Vec2)>::new(), 0.0);
    let mut used: BTreeSet<(usize, bool)> = BTreeSet::new();
    for (x, first) in bends.iter().enumerate() {
        for second in bends.iter().skip(x + 1) {
            let (j1, p, on1, side1, w1, an1, wside1, bend1) = first;
            let (j2, q, on2, side2, w2, an2, wside2, bend2) = second;
            if j1 == j2 || p != q || w1 == w2 || w1 == p || w2 == p {
                continue;
            }
            let Some(panel) = model.panels.get(*p) else { continue };
            let (outer, holes, near) = (&panel.region.outer, &panel.region.holes, tol * 100.0);
            let found = solidcraft_feature_sheet_metal::flat::opening_corner_slit(outer, holes, (on1, bend1), (on2, bend2), t, k, gap, near)
                .map(|(corner, slit, end1, end2)| (corner, slit, end1, end2, None))
                .or_else(|| {
                    // Walls standing apart at the corner: the square of the panel between their
                    // ends goes with the slit, and each wall runs on to the corner (below).
                    solidcraft_feature_sheet_metal::flat::opening_corner_apart(outer, holes, (on1, bend1), (on2, bend2), t, k, gap, near)
                        .map(|c| (c.corner, c.slit, c.at_end.0, c.at_end.1, Some((c.square, c.short))))
                });
            let Some((corner, slit, end1, end2, apart)) = found else { continue };
            // Each bend's end lies at one corner: one already cut (three walls meeting there) is cut once.
            if used.contains(&(*j1, end1)) || used.contains(&(*j2, end2)) {
                continue;
            }
            let region = panel.region.clone();
            // The slit, cut from the panel, and the square between walls standing apart.
            let quad = |q: [Vec2; 4]| Region2 { outer: Loop2::polygon(&q).ccw(), holes: Vec::new() };
            let square = apart.map(|(square, _)| quad(square));
            given_up += square.as_ref().map_or(0.0, |r| r.area().abs());
            let cutters: Vec<Region2> = std::iter::once(quad(slit)).chain(square).collect();
            let origins = panel_origins.get(*p).cloned().unwrap_or_else(|| RegionOrigins::unknown(&region));
            let left = crate::sheet_surface::planar_boolean(
                &[region],
                &cutters,
                solidcraft_kernel::BoolOp::Cut,
                &[origins],
                &cutters.iter().map(RegionOrigins::unknown).collect::<Vec<_>>(),
                &mut FlatWork::new(),
            )?;
            let ([kept], [kept_origins]) = (left.geometry.as_slice(), left.origins.as_slice()) else {
                return err(
                    "the slit that parts two walls at a corner of an opening would cut the sheet apart: the corner lies too near another edge",
                );
            };
            if let Some(panel) = model.panels.get_mut(*p) {
                panel.region = kept.clone();
            }
            if let Some(o) = panel_origins.get_mut(*p) {
                *o = kept_origins.clone();
            }
            // Each wall cut back along the slit's side facing it, carried on across its bend: what
            // lies on the corner's side of that line goes. A wall standing apart first runs on to
            // the corner, as walls meeting there do: the cut leaves it what its bend needs to run
            // on to the slit's side.
            let shorts = apart.map(|(_, short)| short);
            for (j, on, side, w, an, wside, bend, at_end, short) in [
                (j1, on1, side1, w1, an1, wside1, bend1, end1, shorts.map(|s| s.0)),
                (j2, on2, side2, w2, an2, wside2, bend2, end2, shorts.map(|s| s.1)),
            ] {
                let Some((along, slant)) = solidcraft_feature_sheet_metal::flat::slit_side_across(&slit, on.origin, on.dir, *side, at_end) else {
                    return err("not supported yet: a wall at a corner of an opening whose bend meets the slit there nowhere");
                };
                // The side crosses the line short of its far end (before the line's near end, for
                // a wall standing apart: its bend runs on to the side).
                let inside = if at_end { along > tol } else { along < bend.length - tol };
                if !inside {
                    return err("not supported yet: a wall at a corner of an opening too short for the slit there");
                }
                let Some(wall) = model.panels.get(*w).map(|panel| panel.region.clone()) else { continue };
                let worigins = panel_origins.get(*w).cloned().unwrap_or_else(|| RegionOrigins::unknown(&wall));
                let (grown, gorigins) = match short {
                    Some(short) => {
                        let strip =
                            solidcraft_feature_sheet_metal::flat::wall_to_corner(&wall.outer, an.origin, an.dir, *wside, bend.length, short, at_end)
                                .map(quad);
                        let Some(strip) = strip else {
                            return err("not supported yet: a wall standing apart at a corner of an opening that cannot run on to it");
                        };
                        let joined = crate::sheet_surface::planar_boolean(
                            std::slice::from_ref(&wall),
                            std::slice::from_ref(&strip),
                            solidcraft_kernel::BoolOp::Union,
                            std::slice::from_ref(&worigins),
                            &[RegionOrigins::unknown(&strip)],
                            &mut FlatWork::new(),
                        )?;
                        let ([grown], [gorigins]) = (joined.geometry.as_slice(), joined.origins.as_slice()) else {
                            return err("not supported yet: a wall standing apart at a corner of an opening that cannot run on to it");
                        };
                        (grown.clone(), gorigins.clone())
                    }
                    None => (wall.clone(), worigins),
                };
                let Some(beyond) =
                    solidcraft_feature_sheet_metal::flat::wall_beyond_slit(&grown.outer, an.origin, an.dir, *wside, along, slant, at_end)
                else {
                    continue;
                };
                let corner_side = Region2 { outer: Loop2::polygon(&beyond).ccw(), holes: Vec::new() };
                let left = crate::sheet_surface::planar_boolean(
                    std::slice::from_ref(&grown),
                    std::slice::from_ref(&corner_side),
                    solidcraft_kernel::BoolOp::Cut,
                    &[gorigins],
                    &[RegionOrigins::unknown(&corner_side)],
                    &mut FlatWork::new(),
                )?;
                let ([trimmed], [torigins]) = (left.geometry.as_slice(), left.origins.as_slice()) else {
                    return err("not supported yet: a wall at a corner of an opening that cutting it on the corner's diagonal leaves in pieces");
                };
                // What the wall had less what it keeps: a wall standing apart may keep more of
                // the strip it ran on with than the cut takes of its own.
                given_up += wall.area().abs() - trimmed.area().abs();
                if let Some(panel) = model.panels.get_mut(*w) {
                    panel.region = trimmed.clone();
                }
                if let Some(o) = panel_origins.get_mut(*w) {
                    *o = torigins.clone();
                }
                // Each end of a bend lies at one corner (see `used`): it moves to the slit's side,
                // back toward the corner or on to it.
                let span = spans.entry(*j).or_insert((0.0, bend.length));
                if at_end {
                    span.1 = along;
                } else {
                    span.0 = along;
                }
            }
            // The rip that closed the corner between them, if one did.
            for (r, joint) in model.joints.iter().enumerate() {
                let pair = (joint.a.panel, joint.b.panel);
                if matches!(joint.kind, JointKind::Rip(_)) && (pair == (*w1, *w2) || pair == (*w2, *w1)) && !gone.contains(&r) {
                    gone.push(r);
                }
            }
            used.extend([(*j1, end1), (*j2, end2)]);
            cut.push((*p, corner));
        }
    }
    // Each bend cut at a corner runs between the slits' sides at its ends.
    for (j, (from, to)) in spans {
        if !(to - from > tol) {
            return err("not supported yet: a wall between two corners of an opening too short for the slits at them");
        }
        let Some(Joint { a, b, kind: JointKind::Bend(bend), .. }) = model.joints.get_mut(j) else { continue };
        let length = bend.length;
        crate::sheet_surface_features::to_corner(a, b, bend, to, length);
        crate::sheet_surface_features::to_corner(a, b, bend, from, 0.0);
    }
    gone.sort_unstable();
    for &r in gone.iter().rev() {
        if r < model.joints.len() {
            model.joints.remove(r);
        }
    }
    Ok((gone, cut, given_up))
}

/// Settles where each bend of `sheet` ends and what is cut there, from where `places` put its
/// panels in space. Where two bends standing on one panel meet at a corner of it, both end where
/// their tangent lines on it cross, with the corner's relief (`chosen` for the two bend joints,
/// else the rule's): a notch, a round or a square relief belonging to the corner, or a tear tight
/// against the rip that parts their other panels. Where a rip cuts a panel the bend joins, its
/// metal ends at the rip's plane, kept off it as a mitre keeps its panels; so does a notched end at
/// a corner a third bend meets, where a rip parts its flange from the third's (side flanges across
/// a bend). Where the stretches of a split edge meet, each bend's end there butts the other's
/// (`butt` says which ends do, by the bend's joint and whether the end is at its anchors' length or
/// their origin, see [`SurfaceSheet::junctions`]): it is no corner, ends square across its joint
/// and is cut nothing. A free end carries on the outline of each panel that ends there (see
/// [`outline_ends`]); where both panels' sides run on across their tangent lines, neither runs on,
/// and both stop at their tangent lines past the end. Elsewhere the rule's bend relief
/// ([`Reliefs::bend_end`], or the shape `shaped` gives the bend's joint, a feature's own) is cut
/// in whichever panel runs on past the end. A bend's edge is its
/// anchors' first [`Bend::length`], so a sheet settled again ends its bends where it did; the
/// corners are the sheet's again. Why any relief asked for was not cut comes back; `at` names a
/// point in what is said.
pub(crate) fn settle(
    sheet: &mut Sheet,
    places: &[Rigid3],
    reliefs: &Reliefs,
    panel_clearance: bool,
    chosen: &dyn Fn([usize; 2]) -> Option<(CornerRelief, f64)>,
    shaped: &dyn Fn(usize) -> Option<BendReliefShape>,
    butt: &dyn Fn(usize, bool) -> bool,
    tol: f64,
    at: &dyn Fn(Vec3) -> String,
    torn: &mut Vec<(usize, usize, bool)>,
) -> Result<Vec<String>> {
    let t = sheet.thickness;
    let (bent, rips) = in_space(sheet, places);
    // Where each bend ends, and what is cut there: (along its `a` anchor, along its `b` anchor,
    // the relief), at its start and at its end.
    let near = |p: Vec3, q: Vec3| p.dist(q) <= tol * 10.0;
    let mut ends: Vec<[(f64, f64, Relief); 2]> = bent
        .iter()
        .map(|e| {
            let slot = shaped(e.joint).map_or_else(|| reliefs.bend_end(), |shape| reliefs.bend_end_as(shape));
            [(0.0, 0.0, slot), (e.len, e.len, slot)]
        })
        .collect();
    let (mut notes, mut corners) = (Vec::new(), Vec::new());
    // Whether bend `i`'s end `e` (0 at its anchors' origin, 1 at their length) butts the next
    // bend of a split edge.
    let butts = |i: usize, e: usize| bent.get(i).is_some_and(|b| butt(b.joint, e == 1));
    // No corner is made where two bends of a split edge butt.
    let found: Vec<BendCorner> = bend_corners(&bent, near).into_iter().filter(|k| !k.ends.iter().any(|&(i, e)| butts(i, e))).collect();
    // Which bend ends a corner has settled already.
    let mut settled: Vec<[bool; 2]> = vec![[false; 2]; bent.len()];
    // How far bend `b`'s end `e` is cut back from its corner to keep its metal off the rips that
    // end there (see `bend_cut`), of those `side` takes (1 where the bend keeps the rip's `a` side,
    // -1 its `b` side, from the rip's two panels). A rip that carries on along the bend's edge,
    // tangent to it, runs alongside the bend rather than across its end, and cuts nothing off it.
    // A mitre keeps the bend's metal as far off its plane as the panels it parts (two returns
    // mitred at a corner, their bends meeting there, stay its gap apart). With the cut come the
    // least it can be, what the rips that don't run away from the bend take, and the widest gap
    // of those that do (a lapped one's too): past a rip running away, the panel may end short of
    // its plane beside the bend (see `clear_of_panels`).
    let rip_cut = |b: &BendEdge, e: usize, side: &dyn Fn(usize, usize) -> Option<f64>| -> Option<(f64, f64, f64)> {
        let d = (b.ends[1] - b.ends[0]).normalized()?;
        let (v, into) = if e == 0 { (b.ends[0], d) } else { (b.ends[1], -d) };
        rips.iter()
            .filter_map(|(r, ends, planes, ways)| {
                let end = ends.iter().position(|p| near(*p, v))?;
                let along = ways.get(end).map(|w| w.dot(into));
                if along.is_some_and(|c| c.abs() > ALONGSIDE) {
                    return None;
                }
                // The rip's way runs along its edge from start to end: out of the corner at its
                // start, into it at its end.
                let away = along.is_some_and(|c| if end == 0 { c < -RUNS_AWAY } else { c > RUNS_AWAY });
                let m = planes.get(end).copied().flatten()?;
                let rip = sheet.joints.get(*r)?;
                // The gap the plane's cut keeps (a mitre's), and the gap the rip asks for between
                // its panels, a lapped one's too.
                let (gap, asked) = match &rip.kind {
                    JointKind::Rip(Rip { lap: Lap::Miter { gap }, .. }) => (*gap, *gap),
                    JointKind::Rip(Rip { lap: Lap::Overlap { gap, .. }, .. }) => (0.0, *gap),
                    _ => (0.0, 0.0),
                };
                Some((m * side(rip.a.panel, rip.b.panel)?, gap, asked, away))
            })
            .filter_map(|(m, gap, asked, away)| Some((bend_cut(v, into, m, b.normals, b.toward, b.radius, t, gap)?, asked, away)))
            .fold(None, |found, (cut, asked, away)| {
                let (most, least, widest) = found.unwrap_or((0.0, 0.0, 0.0));
                let (held, gapped) = if away { (0.0, asked) } else { (cut, 0.0) };
                Some((f64::max(most, cut), f64::max(least, held), f64::max(widest, gapped)))
            })
    };
    for k in &found {
        let notched = || k.at.map(|a| (a, a, Relief::Notch));
        let joints = k.ends.map(|(i, _)| bent.get(i).map_or(usize::MAX, |b| b.joint));
        let (relief, size) = chosen(joints).unwrap_or((reliefs.corner, reliefs.corner_size));
        let values = match relief {
            CornerRelief::Tear => match tear(&bent, &sheet.joints, &rips, places, k, t, near) {
                Ok(Some(torn)) => torn,
                Ok(None) => notched(),
                Err(why) => {
                    notes.push(format!("the corner at {} keeps its notch: {why}", at(k.v)));
                    notched()
                }
            },
            CornerRelief::Round | CornerRelief::Square => {
                // How much of each bend runs on from the corner.
                let left = k.ends.iter().zip(k.at).map(|((i, e), a)| bent.get(*i).map_or(0.0, |b| if *e == 0 { b.len - a } else { a }));
                if !(size >= MIN_RELIEF) {
                    notes.push(format!("no corner relief at {}: the relief size {size:.4} mm is below {MIN_RELIEF} mm", at(k.v)));
                } else if left.fold(f64::INFINITY, f64::min) <= size / 2.0 + 1e-6 {
                    notes.push(format!("no corner relief at {}: a relief {size:.3} mm across would take a whole bend away", at(k.v)));
                } else {
                    corners.push(Corner { joints, relief, size });
                }
                notched()
            }
            CornerRelief::Notch => notched(),
        };
        if matches!(relief, CornerRelief::Notch | CornerRelief::Tear) {
            corners.push(Corner { joints, relief, size });
        }
        // Each bend's far panel round the corner (its flange). Where three bends meet (a flange on
        // a wall's end edge, the wall's bend, and a flange beside the wall), a notched end also
        // keeps its metal off a rip there that parts its own flange from a panel other than its
        // partner's, as a free end does. At a tray's corner the rip parts the two bends' own
        // flanges, and the ends stay as the corner leaves them.
        let walls = k.ends.map(|(i, _)| bent.get(i).and_then(|b| b.other(k.panel)).map(|(an, _)| an.panel));
        for (n, ((i, e), mut value)) in k.ends.iter().zip(values).enumerate() {
            if let (Relief::Notch, Some(b), Some(Some(wall))) = (value.2, bent.get(*i), walls.get(n).copied()) {
                let partner = walls.get(1 - n).copied().flatten();
                let side = |ra: usize, rb: usize| {
                    if ra == wall && Some(rb) != partner {
                        Some(1.0)
                    } else if rb == wall && Some(ra) != partner {
                        Some(-1.0)
                    } else {
                        None
                    }
                };
                if let Some((s, ..)) = rip_cut(b, *e, &side) {
                    let a = if *e == 0 { value.0.max(s) } else { value.0.min(b.len - s) };
                    value = (a, a, Relief::Notch);
                }
            }
            // A bend's end in two corners (where three bends meet) takes the most cut back of
            // the two, notched: the same whichever corner is met first.
            if let (Some(slot), Some(seen)) = (ends.get_mut(*i).and_then(|x| x.get_mut(*e)), settled.get_mut(*i).and_then(|x| x.get_mut(*e))) {
                *slot = if *seen && *slot != value {
                    let back = |x: f64, y: f64| if *e == 0 { x.max(y) } else { x.min(y) };
                    let a = back(back(slot.0, slot.1), back(value.0, value.1));
                    (a, a, Relief::Notch)
                } else {
                    value
                };
                *seen = true;
            }
        }
    }
    for (i, b) in bent.iter().enumerate() {
        if (b.ends[1] - b.ends[0]).normalized().is_none() {
            continue;
        }
        for e in 0..2 {
            if found.iter().any(|k| k.ends.contains(&(i, e))) {
                continue;
            }
            // Where the stretches of a split edge meet, the bend butts the next one: its end runs
            // square across the joint, where the edge's stretches meet, with no relief (each panel
            // keeps or trims what lies past it as its tail says).
            if butts(i, e) {
                let end = if e == 0 { 0.0 } else { b.len };
                if let Some(slot) = ends.get_mut(i).and_then(|x| x.get_mut(e)) {
                    *slot = (end, end, Relief::None);
                }
                continue;
            }
            // The rips that cut either of the bend's panels.
            let mine = |p: usize| p == b.a.panel || p == b.b.panel;
            let side = |ra: usize, rb: usize| {
                if mine(ra) {
                    Some(1.0)
                } else if mine(rb) {
                    Some(-1.0)
                } else {
                    None
                }
            };
            let corner_relief = chosen([b.joint, b.joint]).map_or(reliefs.corner, |(r, _)| r);
            if matches!(corner_relief, CornerRelief::Tear)
                && let Some(Joint { kind: JointKind::Bend(bend), .. }) = sheet.joints.get(b.joint)
                && let Some(torn_end) = tear_rip(b, bend, e, &sheet.joints, &rips, places, t, near)
            {
                if let Some(slot) = ends.get_mut(i).and_then(|x| x.get_mut(e)) {
                    *slot = torn_end;
                }
            } else if let Some((most, least, gap)) = rip_cut(b, e, &side) {
                let s = if panel_clearance && most > least {
                    // Where the sheet already has the end, square across the bend (a sheet not
                    // settled yet has it at its corner).
                    let now = match sheet.joints.get(b.joint) {
                        Some(Joint { kind: JointKind::Bend(bend), .. }) => {
                            let (near, far) =
                                if e == 0 { (bend.ends.near.0, bend.ends.far.0) } else { (b.len - bend.ends.near.1, b.len - bend.ends.far.1) };
                            ((near - far).abs() <= 1e-9).then_some(near)
                        }
                        _ => None,
                    };
                    clear_of_panels(sheet, places, &bent, (i, e), (least, most, now), gap, tol).unwrap_or(most)
                } else {
                    most
                };
                let a = if e == 0 { s } else { b.len - s };
                if let Some(slot) = ends.get_mut(i).and_then(|x| x.get_mut(e)) {
                    *slot = (a, a, Relief::Notch);
                }
            } else if let Some(Joint { kind: JointKind::Bend(bend), .. }) = sheet.joints.get(b.joint) {
                // A free end: the zone carries on each panel's edge that runs through it.
                let end = if e == 0 { 0.0 } else { b.len };
                let (n, f) = outline_ends(sheet, b, bend, end, tol);
                if let (Some(slot), true) = (ends.get_mut(i).and_then(|x| x.get_mut(e)), n.is_some() || f.is_some()) {
                    slot.0 = n.map_or(end, |(s, _)| s);
                    slot.1 = f.map_or(end, |(s, _)| s);
                    // Where both panels' sides run on across their tangent lines, neither panel
                    // runs on past the end: all either has past the zone's end in the bend's band
                    // is the corner its side cuts off between its tangent line and its anchor,
                    // which the zone's end takes the place of. Kept, it stays flat out to the
                    // sharp past the bend's end; where the two sides slant alike (two walls of a
                    // hopper meeting at a corner, their rims level), both corners reach the sharp
                    // there, inside each other's metal. So past the end both panels stop at their
                    // tangent lines, and no bend relief is cut: no panel runs on. The zone's end
                    // is what the two sides make of it under the bend, carried into the zone
                    // square through the sheet (`Relief::Outline`).
                    if let (Some((_, SideWay::Across)), Some((_, SideWay::Across))) = (n, f) {
                        slot.2 = Relief::Outline;
                    }
                    // A tear bend relief cuts nothing: the panel that runs on past the end parts
                    // from the bend along it (see [`tear_slits`]). So does a panel whose side stands at
                    // the end with more of the panel beside it, such as a leg at an inside corner,
                    // where the bend ends square (#43001). Where the zone's end leans, that side is
                    // followed and no straight cut parts the two.
                    let shape = shaped(b.joint).unwrap_or(reliefs.shape);
                    let more = |side: Option<(f64, SideWay)>| side.is_some_and(|(_, way)| way == SideWay::BesideMore);
                    let square = (slot.0 - end).abs() <= tol && (slot.1 - end).abs() <= tol;
                    let a_runs_on = if n.is_none() != f.is_none() { Some(n.is_none()) } else { (square && more(n) != more(f)).then(|| more(n)) };
                    if let (Relief::None, BendReliefShape::Tear, Some(a_runs_on)) = (slot.2, shape, a_runs_on) {
                        torn.push((b.joint, e, a_runs_on));
                    }
                }
            }
        }
    }
    for (b, [(n0, f0, r0), (n1, f1, r1)]) in bent.iter().zip(ends) {
        if n0 >= n1 && f0 >= f1 {
            return err(format!("the bend at {} is cut away by the rips at its ends", at(b.ends[0].lerp(b.ends[1], 0.5))));
        }
        if let Some(Joint { kind: JointKind::Bend(bend), .. }) = sheet.joints.get_mut(b.joint) {
            bend.ends = ZoneEnds { near: (n0, n1), far: (f0, f1) };
            bend.relief = (r0, r1);
        }
    }
    sheet.corners = corners;
    Ok(notes)
}

/// How far past its own outline the flat may carry a panel that a lap runs past its edge, in
/// times the largest cut of the panel's rips, `M`. Each rip's stretch is moved at most `M` off the
/// outline, so two ends to be joined there are at most `2M` apart, and the layout carries their
/// edges on at most 4 such distances (its miter limit) from an end: `M + 4 * 2M`.
const LAP_REACH: f64 = 9.0;

/// How far off panel `p` of `sheet` its rips' laps need a bend kept, past the gap its mitres keep:
/// how much farther than `gap` the widest overlap asks, and how far past the panel's region the
/// metal may run (see [`LAP_REACH`]). `None` where a lap's cut is not a length.
fn lap_growth(sheet: &Sheet, p: usize, gap: f64) -> Option<f64> {
    let (mut asked, mut cut, mut past) = (gap, 0.0_f64, 0.0_f64);
    for joint in &sheet.joints {
        let JointKind::Rip(rip) = &joint.kind else { continue };
        for (panel, on_a) in [(joint.a.panel, true), (joint.b.panel, false)] {
            if panel != p {
                continue;
            }
            if let Lap::Overlap { gap, .. } = rip.lap {
                asked = asked.max(gap);
            }
            for &turn in &rip.turns {
                let (a, b) = rip.lap.cuts(turn, sheet.thickness);
                let c = if on_a { a } else { b };
                if !c.is_finite() {
                    return None;
                }
                cut = cut.max(c.abs());
                past = past.max(-c);
            }
        }
    }
    let carried = if past > 1e-9 { LAP_REACH * cut } else { 0.0 };
    Some(asked - gap + carried)
}

/// How far from its corner end `e` of bend `i` of `bent` may start, from `least` up to `most`, and
/// keep `gap` off what stands round it. The start it has, `now`, stays where it is in that range
/// and clear, so that a sheet settled again ends its bends where it did, though a cut since has
/// made room for a longer one; it moves where something has come too near. What stands round it is
/// every panel but the two the bend joins, through the sheet's thickness and as far as its laps
/// carry it, and every other bend. `None` where that can't be told: a panel that is not flat, a
/// seam between the bend's own two panels, or no gap to keep. Every approximation here takes more
/// room than the metal does, so a start found here is no nearer its corner than it safely can be.
fn clear_of_panels(
    sheet: &Sheet,
    places: &[Rigid3],
    bent: &[BendEdge],
    (i, e): (usize, usize),
    (least, most, now): (f64, f64, Option<f64>),
    gap: f64,
    tol: f64,
) -> Option<f64> {
    let t = sheet.thickness;
    let b = bent.get(i)?;
    let mine = |p: usize| p == b.a.panel || p == b.b.panel;
    // A seam that parts the bend's own two panels, where the plane is all that keeps the bend off
    // the other.
    let held = sheet.joints.iter().any(|j| matches!(j.kind, JointKind::Rip(_)) && mine(j.a.panel) && mine(j.b.panel));
    if !(gap > 0.0) || held {
        return None;
    }
    let sweep = |x: &BendEdge, from: Vec3, to: Vec3| -> Option<BendSweep> {
        let (axis, face, across, turn) = bend_section(from, x.normals, x.toward, x.radius, t)?;
        Some(BendSweep { axis, face, across, turn, inner: x.radius, outer: x.radius + t, run: to - from })
    };
    let clearance = gap + PANEL_CHORD;
    let mut obstacles = Vec::new();
    for (p, panel) in sheet.panels.iter().enumerate() {
        if mine(p) {
            continue;
        }
        if panel.surface != Surface::Plane {
            return None;
        }
        let place = places.get(p)?;
        // A panel's material lies from its surface to the thickness along its frame.
        let outline = panel.region.outer.polyline(PANEL_CHORD);
        let points: Vec<Vec3> = outline.iter().flat_map(|q| [place.point(q.extend(0.0)), place.point(q.extend(t))]).collect();
        // A panel with no material of its own is nothing to keep off.
        if !points.is_empty() {
            obstacles.push(Obstacle { points, clearance: clearance + lap_growth(sheet, p, gap)? });
        }
    }
    for (j, joint) in sheet.joints.iter().enumerate() {
        let JointKind::Bend(bend) = &joint.kind else { continue };
        if j == b.joint {
            continue;
        }
        let zone = [bend.ends.near.0, bend.ends.near.1, bend.ends.far.0, bend.ends.far.1];
        if let Some(x) = bent.iter().find(|x| x.joint == j) {
            // A free end's zone may run on past the edge's end (see `outline_ends`).
            let past = [0.0, x.len].map(|end| outline_ends(sheet, x, bend, end, tol));
            let (lo, hi) = past.iter().flat_map(|(n, f)| [n, f]).flatten().fold((0.0_f64, x.len), |(lo, hi), (s, _)| (lo.min(*s), hi.max(*s)));
            let [start, end] = x.ends;
            obstacles.push(Obstacle { points: sweep(x, start, end)?.hull(lo, hi)?, clearance });
        } else {
            // A hem, a fold or another bend anchored at its tangent lines, whose section isn't
            // worked out here. Every point of its metal is within `r + t` of its axis, and so is
            // the tangent line on either panel: the metal is within `2 (r + t)` of that line. The
            // anchor lies the setback from it.
            let place = places.get(joint.a.panel)?;
            let (lo, hi) = zone.iter().fold((0.0_f64, bend.length), |(lo, hi), s| (lo.min(*s), hi.max(*s)));
            let points = [lo, hi].map(|s| place.point((joint.a.origin + joint.a.dir * s).extend(0.0))).to_vec();
            obstacles.push(Obstacle { points, clearance: clearance + 2.0 * (bend.radius + t) + bend.setback(t) });
        }
    }
    let [start, end] = b.ends;
    let (from, to) = if e == 0 { (start, end) } else { (end, start) };
    let own = sweep(b, from, to)?;
    // The end is stored as a length along the whole edge, which reads back a rounding off what was
    // put there: within `tol` of the range is in it. What is kept is what is shown clear.
    let kept =
        now.filter(|s| (least - tol..=most + tol).contains(s)).map(|s| s.clamp(least, most)).filter(|&s| clear_from(&own, &obstacles, s, most));
    Some(kept.unwrap_or_else(|| clear_start(&own, &obstacles, least, most)))
}

/// Where the flat `dev` of `sheet` is cut at each bend end a tear bend relief parts (`torn`, see
/// [`SurfaceSheet::torn`]): along the zone's end, from `depth` inside the tangent line of the
/// panel that runs on past it (as deep as the rule's slot would reach) out to the far edge of the
/// panel that ends there, its farthest corner on that line. The cut has no width: the tear takes
/// no metal, and the panel that runs on parts from the bend along it. Each cut is solidcore's
/// ([`tear_slit`]): this only picks the zone's end, the panel that ends there and its place.
fn tear_slits(sheet: &Sheet, dev: &Development, torn: &[(usize, usize, bool)], depth: f64) -> Vec<[Vec2; 2]> {
    let mut out = Vec::new();
    for &(joint, e, a_runs_on) in torn {
        let Some(Joint { a, b, kind: JointKind::Bend(bend), .. }) = sheet.joints.get(joint) else { continue };
        let Some(z) = dev.zones.iter().find(|z| z.joint == joint) else { continue };
        let (Some(&near), Some(&far)) = (z.near.get(e), z.far.get(e)) else { continue };
        let pick = |p: (f64, f64)| if e == 0 { p.0 } else { p.1 };
        // From the panel that runs on toward the one that ends at the bend's end.
        let (from, to, ends, at) = if a_runs_on { (near, far, b, pick(bend.ends.far)) } else { (far, near, a, pick(bend.ends.near)) };
        let Some(place) = dev.placements.get(ends.panel).copied().flatten() else { continue };
        let Some(region) = sheet.panels.get(ends.panel).map(|p| &p.region) else { continue };
        out.extend(tear_slit(from, to, depth, ends, at, &region.outer, &place));
    }
    out
}

/// The stretches of the cut `[a, b]` that lie in the material of the flat `regions`: the line less
/// what runs along an edge of their loops, split where it crosses them, each piece kept where its
/// middle lies inside an outline and in none of its holes. A notch through a junction's far edge
/// leaves the cut from the bend line out to the notch's edge; where it takes the whole line, no
/// cut is left. Along an edge the blank is cut already, and whether a point on it is inside is a
/// toss-up: a tear ends where the plate does, not at the end of the flange's free side (#39416).
pub(crate) fn in_material(regions: &[Region2], [a, b]: [Vec2; 2]) -> Vec<[Vec2; 2]> {
    let cut = Seg2::Line { a, b };
    let edges = regions.iter().flat_map(|r| std::iter::once(&r.outer).chain(&r.holes)).flat_map(|l| &l.segs);
    let along: Vec<Seg2> = edges.filter_map(|edge| cut.shared_with(edge, ON_LINE)).collect();
    cut.uncovered_by(&along, ON_LINE)
        .iter()
        .flat_map(|piece| between_crossings(regions, [piece.start(), piece.end()]))
        // A rounding at a piece's end is no cut.
        .filter(|[p, q]| p.dist(*q) > ON_LINE)
        .collect()
}

/// The stretches of `[a, b]`, which runs along no edge of the flat `regions`, inside them (see
/// [`in_material`]).
fn between_crossings(regions: &[Region2], [a, b]: [Vec2; 2]) -> Vec<[Vec2; 2]> {
    let line = [Seg2::Line { a, b }];
    let mut at = vec![0.0, 1.0];
    for l in regions.iter().flat_map(|r| std::iter::once(&r.outer).chain(&r.holes)) {
        at.extend(solidcraft_feature_sheet_metal::crossings(&line, &l.segs).iter().map(|c| c.1));
    }
    at.sort_by(f64::total_cmp);
    at.dedup();
    let holds = crate::sheet_surface_cuts::holds;
    let inside = |p: Vec2| regions.iter().any(|r| holds(&r.outer, p) && !r.holes.iter().any(|h| holds(h, p)));
    let mut out: Vec<[Vec2; 2]> = Vec::new();
    for w in at.windows(2) {
        let &[t0, t1] = w else { continue };
        if t1 <= t0 || !inside(a.lerp(b, (t0 + t1) / 2.0)) {
            continue;
        }
        let (p, q) = (a.lerp(b, t0), a.lerp(b, t1));
        match out.last_mut() {
            Some(last) if last[1] == p => last[1] = q,
            _ => out.push([p, q]),
        }
    }
    out
}

/// Whether the end of the bend of joint `joint` at its anchors' length (`at_end`), or at their
/// origin, butts the next bend of a split edge, of the pairs `junctions` (see
/// [`SurfaceSheet::junctions`]).
pub(crate) fn butts(junctions: &[[usize; 2]], joint: usize, at_end: bool) -> bool {
    junctions.iter().any(|&[ends, starts]| if at_end { ends == joint } else { starts == joint })
}

/// The bends between two planar panels (anchored at their sharps) and the rips of `sheet`, as
/// [`settle`] works with them: where `places` put their edges in space, and each rip's plane at
/// either end.
fn in_space(sheet: &Sheet, places: &[Rigid3]) -> (Vec<BendEdge>, Vec<RipEnds>) {
    let t = sheet.thickness;
    let surface = |p: usize| sheet.panels.get(p).map(|x| &x.surface);
    let mut bent = Vec::new();
    let mut rips: Vec<RipEnds> = Vec::new();
    for (j, joint) in sheet.joints.iter().enumerate() {
        let (Some(sa), Some(sb), Some(pa), Some(pb)) =
            (surface(joint.a.panel), surface(joint.b.panel), places.get(joint.a.panel), places.get(joint.b.panel))
        else {
            continue;
        };
        match &joint.kind {
            JointKind::Bend(bend) if bend.datum == Datum::Sharp && matches!((sa, sb), (Surface::Plane, Surface::Plane)) => {
                let on_a = |s: f64| pa.point((joint.a.origin + joint.a.dir * s).extend(0.0));
                bent.push(BendEdge {
                    joint: j,
                    ends: [on_a(0.0), on_a(bend.length)],
                    normals: (-pa.z, -pb.z),
                    toward: bend.toward_material,
                    len: bend.length,
                    a: joint.a,
                    b: joint.b,
                    setback: bend.setback(t),
                    radius: bend.radius,
                });
            }
            JointKind::Rip(rip) => {
                let (Some(&s0), Some(&s1), Some(&q0), Some(&q1)) = (rip.edges.0.first(), rip.edges.0.last(), rip.edges.1.first(), rip.edges.1.last())
                else {
                    continue;
                };
                let (from, to) = (chart_point(sa, pa, s0), chart_point(sa, pa, s1));
                // The edge's way at each end: exactly, from either panel's curves where it has
                // them, else from its points' run there.
                let exact = |curves: &[Seg2], surface: &Surface, place: &Rigid3, end: usize| -> Option<Vec3> {
                    let (c, d) = if end == 0 {
                        curves.first().map(|g| (g.start(), g.start_tangent()))?
                    } else {
                        curves.last().map(|g| (g.end(), g.end_tangent()))?
                    };
                    chart_way(surface, place, c, d).normalized()
                };
                let run = |end: usize| -> Option<Vec3> {
                    let pts = &rip.edges.0;
                    let (c, d) = if end == 0 {
                        (*pts.first()?, *pts.get(1)? - *pts.first()?)
                    } else {
                        (*pts.last()?, *pts.last()? - *pts.iter().rev().nth(1)?)
                    };
                    chart_way(sa, pa, c, d).normalized()
                };
                let way = |end: usize| exact(&rip.curves.0, sa, pa, end).or_else(|| exact(&rip.curves.1, sb, pb, end)).or_else(|| run(end));
                let (Some(first), Some(last)) = (way(0), way(1)) else { continue };
                let plane = |s: Vec2, q: Vec2, x: Vec3| rip_plane(chart_out(sa, pa, s), chart_out(sb, pb, q), -x);
                rips.push((j, [from, to], [plane(s0, q0, first), plane(s1, q1, last)], [first, last]));
            }
            _ => {}
        }
    }
    (bent, rips)
}

/// The angle round a roll's axis at the angle parameter `v` of its chart (see `Shape::params`).
fn turned(v: f64, inward: bool) -> f64 {
    if inward { v } else { -v }
}

/// The point of a panel on `surface` at parameters `c`, where `place` puts the panel's frame.
fn chart_point(surface: &Surface, place: &Rigid3, c: Vec2) -> Vec3 {
    let local = match *surface {
        Surface::Plane => c.extend(0.0),
        Surface::Cylinder { radius, material_inward } => {
            let a = turned(c.y, material_inward);
            Vec3::new(radius * a.det_cos(), radius * a.det_sin(), c.x)
        }
        Surface::Cone { half_angle, material_inward } => {
            let a = turned(c.y, material_inward);
            Vec3::new(half_angle.det_sin() * a.det_cos(), half_angle.det_sin() * a.det_sin(), half_angle.det_cos()) * c.x
        }
    };
    place.point(local)
}

/// The unit normal away from the material at parameters `c` of a panel on `surface`.
fn chart_out(surface: &Surface, place: &Rigid3, c: Vec2) -> Vec3 {
    let side = |inward: bool| if inward { 1.0 } else { -1.0 };
    let local = match *surface {
        Surface::Plane => Vec3::new(0.0, 0.0, -1.0),
        Surface::Cylinder { material_inward, .. } => {
            let a = turned(c.y, material_inward);
            Vec3::new(a.det_cos(), a.det_sin(), 0.0) * side(material_inward)
        }
        Surface::Cone { half_angle, material_inward } => {
            let a = turned(c.y, material_inward);
            (Vec3::new(a.det_cos(), a.det_sin(), 0.0) * half_angle.det_cos() - Vec3::Z * half_angle.det_sin()) * side(material_inward)
        }
    };
    place.vector(local)
}

/// The way in space a curve through parameters `c` of a panel on `surface` runs, running `d`
/// there in the parameters.
fn chart_way(surface: &Surface, place: &Rigid3, c: Vec2, d: Vec2) -> Vec3 {
    let local = match *surface {
        Surface::Plane => d.extend(0.0),
        Surface::Cylinder { radius, material_inward } => {
            let a = turned(c.y, material_inward);
            Vec3::Z * d.x + Vec3::new(-a.det_sin(), a.det_cos(), 0.0) * (radius * turned(d.y, material_inward))
        }
        Surface::Cone { half_angle, material_inward } => {
            let a = turned(c.y, material_inward);
            let (sin, cos) = half_angle.det_sin_cos();
            Vec3::new(sin * a.det_cos(), sin * a.det_sin(), cos) * d.x
                + Vec3::new(-a.det_sin(), a.det_cos(), 0.0) * (c.x * sin * turned(d.y, material_inward))
        }
    };
    place.vector(local)
}

/// Names of the edges of `body` at the bend points, to find them again after the body changes. A
/// point on no edge gets none, and keeps its place: a bend picked on its roll, or a point the
/// conversion then says is no bend.
pub fn bend_edge_names(st: &crate::ModelState, body: &str, pts: &[Vec3]) -> Vec<String> {
    let Some(b) = st.body(body) else { return Vec::new() };
    if b.body.is_mesh() {
        return vec![String::new(); pts.len()];
    }
    let q = Query::of(&b.body);
    let size = b.body.size();
    let (near, sag) = ((size * 2e-3).max(1e-3), (size * 1e-4).max(1e-4));
    let edges = b.body.edge_count();
    let on = |p: &Vec3| (0..edges).any(|e| q.edge_distance(e, *p, sag).is_some_and(|d| d <= near));
    pts.iter().zip(crate::naming::edge_names_at(b, pts)).map(|(p, name)| if on(p) { name } else { String::new() }).collect()
}

/// A planar face of `b`: its plane and its outward normal, as the record has its side.
pub(crate) fn planar_face(b: &Body, q: &Query, f: usize, tol: f64) -> Option<(Plane, Vec3)> {
    match Shape::of(b, q, f, false, tol) {
        Ok(Shape::Plane { plane, out }) => Some((plane, out)),
        _ => None,
    }
}

/// Face `f` of `b`, a plane whose outward normal is `out`, exactly in the coordinates of `plane`
/// (any plane parallel to it).
pub(crate) fn face_region(b: &Body, q: &Query, plane: &Plane, out: Vec3, f: usize, tol: f64) -> Option<Region2> {
    let sag = (b.size() * 1e-4).max(1e-4);
    face_chart(b, q, &Shape::Plane { plane: *plane, out }, f, sag, tol).ok().map(|(r, _)| r)
}

/// Face `f` of `b`, a cylinder, as a region in its own chart: x along its axis, y the angle
/// round it (unwrapped on one turn). `None` for a face that is not a cylinder or whose loops
/// cannot be read. For the Midsurface pairing of round walls.
pub(crate) fn cylinder_chart(b: &Body, q: &Query, f: usize, tol: f64) -> Option<Region2> {
    cylinder_chart_with_side(b, q, f, tol).map(|(r, _)| r)
}

/// Face `f` of `b`, a cylinder, as a region in its own chart together with whether its material
/// lies inward (a shaft: `true`) or outward (a bore: `false`).
pub(crate) fn cylinder_chart_with_side(b: &Body, q: &Query, f: usize, tol: f64) -> Option<(Region2, bool)> {
    let shape = Shape::of(b, q, f, false, tol).ok()?;
    let Shape::Cylinder { inward, .. } = shape else { return None };
    let sag = (b.size() * 1e-4).max(1e-4);
    face_chart(b, q, &shape, f, sag, tol).ok().map(|(r, _)| (r, inward))
}

/// Face `f` of `b`, a cylinder, as a region in the chart of cylinder face `host` (the same axis,
/// the same angle origin and sense, `f`'s own radius): where two coaxial faces lie round the axis
/// compared on one chart. Of two faces a little off coaxial, each is read about its own axis, so
/// that the two rounds of a bend between the same two walls cover the same angles. `None` when
/// either is not a cylinder or a loop cannot be read.
pub(crate) fn cylinder_chart_in(b: &Body, q: &Query, f: usize, host: usize, tol: f64) -> Option<Region2> {
    let (Shape::Cylinder { origin, axis, e1, e2, inward, .. }, Shape::Cylinder { origin: own, radius, .. }) =
        (Shape::of(b, q, host, false, tol).ok()?, Shape::of(b, q, f, false, tol).ok()?)
    else {
        return None;
    };
    // The place on `f`'s own axis level with the host's origin.
    let origin = cad_geom::lean_geom::plane_shadow(own, origin, axis);
    let shape = Shape::Cylinder { origin, axis, e1, e2, radius, inward };
    let sag = (b.size() * 1e-4).max(1e-4);
    face_chart(b, q, &shape, f, sag, tol).ok().map(|(r, _)| r)
}

/// The place in `keys` of the highest key, compared value by value: at each, the keys within
/// `slack` of the highest still left stay. Measured from that top value, not from one key to the
/// next, so the answer does not depend on the order of `keys`; the last of those left.
fn highest<const N: usize>(keys: Vec<[f64; N]>, slack: impl Fn(usize, f64) -> f64) -> Option<usize> {
    let mut left: Vec<(usize, [f64; N])> = keys.into_iter().enumerate().collect();
    for i in 0..N {
        let value = |k: &[f64; N]| k.get(i).copied().unwrap_or_default();
        let top = left.iter().map(|(_, k)| value(k)).max_by(f64::total_cmp)?;
        left.retain(|(_, k)| top - value(k) <= slack(i, top));
    }
    left.last().map(|(at, _)| *at)
}

/// A refused joint in a user's terms (#33844): the edge at `point` (the middle of the body's
/// edge the joint was read from) between `faces`, what is wrong, and what to change. A rip is an
/// edge the sheet is cut open along; a bend or seam is laid out across its edge.
fn refused_joint_words(point: Option<&str>, faces: &[String], why: JointRefusal) -> String {
    let faces = match faces {
        [] => String::new(),
        [one] => format!(" on {one}"),
        [rest @ .., last] => format!(" between {} and {last}", rest.join(", ")),
    };
    let edge = match point {
        Some(p) => format!("the edge at {p}{faces}"),
        None if !faces.is_empty() => format!("the edge{faces}"),
        None => "an edge of the sheet".to_string(),
    };
    let rip = matches!(
        why,
        JointRefusal::RipPoints
            | JointRefusal::RipNotFinite
            | JointRefusal::RipLap
            | JointRefusal::RipOffSurface
            | JointRefusal::RipOffOutline
            | JointRefusal::RipAgainstOutline
    );
    let (what, todo) = if rip {
        ("can't be cut open", "pick it as a bend, or skip one of the faces beside it")
    } else {
        ("can't be laid flat", "skip one of the faces beside it")
    };
    format!("{edge} {what}: {}. To convert the body, {todo}", joint_words(why))
}

/// What `found` first gives for a point of face `g` of `b` and the face's normal there, of nine points
/// spread over the face's parameter box. `on` is how close to the face a point has to be to lie on it,
/// and `near` how close a point of its edges is to it.
///
/// Another kernel's box may be far larger than the face ([`Body::face_domain`]), with few of the nine on
/// it or none. Where they gave nothing, nine in the box of the face's own edges are tried too, then,
/// with no point on the face yet, a finer grid there, and nine in the box of the body's record.
fn at_points_inside<T>(b: &Body, q: &Query, g: usize, (on, near): (f64, f64), mut found: impl FnMut(Vec3, Vec3) -> Option<T>) -> Option<T> {
    const AT: [f64; 3] = [0.5, 0.25, 0.75];
    const FINER: u32 = 16;
    let on_face = std::cell::Cell::new(false);
    let mut look = |[[u0, u1], [v0, v1]]: [[f64; 2]; 2], at: &[f64]| {
        at.iter().flat_map(|a| at.iter().map(move |b| [u0 + a * (u1 - u0), v0 + b * (v1 - v0)])).find_map(|uv| {
            let p = q.face_point(g, uv).filter(|p| q.face_contains(g, *p, on))?;
            on_face.set(true);
            found(p, q.face_normal(g, uv)?)
        })
    };
    let first = b.face_domain(g).and_then(|domain| look(domain, &AT));
    if first.is_some() || b.held_body().is_none() {
        return first;
    }
    if let Some(domain) = edge_box(q, g, near) {
        let second = look(domain, &AT);
        if second.is_some() || on_face.get() {
            return second;
        }
        let finer: Vec<f64> = (1..FINER).map(|i| f64::from(i) / f64::from(FINER)).collect();
        let third = look(domain, &finer);
        if third.is_some() {
            return third;
        }
    }
    if on_face.get() {
        return None;
    }
    look(b.try_record().ok()?.faces.get(g)?.domain, &AT)
}

/// The parameter box of points along the edges of face `g`, each within `near` of it.
fn edge_box(q: &Query, g: usize, near: f64) -> Option<[[f64; 2]; 2]> {
    const STEPS: u32 = 8;
    let loops = q.face_loops(g)?;
    let edges = loops.iter().filter_map(|l| if let TopoLoop::Edges(edges) = l { Some(edges) } else { None }).flatten();
    let points = edges
        .filter_map(|&(e, _)| Some((e as usize, q.edge_interval(e as usize)?)))
        .flat_map(|(e, [t0, t1])| (0..=STEPS).filter_map(move |i| q.edge_at(e, t0 + (t1 - t0) * f64::from(i) / f64::from(STEPS)).map(|(p, _)| p)));
    points.filter_map(|p| q.face_uv(g, p, near)).fold(None, |all, [u, v]| {
        let [[u0, u1], [v0, v1]] = all.unwrap_or([[u, u], [v, v]]);
        Some([[u0.min(u), u1.max(u)], [v0.min(v), v1.max(v)]])
    })
}

/// A point of face `f`: halfway along the first edge of its outer loop.
fn face_point(q: &Query, f: usize) -> Option<Vec3> {
    let loops = q.face_loops(f)?;
    let first = loops.iter().find_map(|l| match l {
        TopoLoop::Edges(edges) => edges.first(),
        TopoLoop::Vertex(_) => None,
    })?;
    let e = first.0 as usize;
    let [t0, t1] = q.edge_interval(e)?;
    q.edge_at(e, 0.5 * (t0 + t1)).map(|d| d.0)
}

/// The original drilled wall of a circular joint cut, square to its flat panel.
/// The depth interval is that of the wall's trims on both sides of the sheet.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SeamDrill {
    pub(crate) panel: usize,
    roll: usize,
    pub(crate) center: Vec2,
    pub(crate) radius: f64,
    from: f64,
    to: f64,
}

impl SeamDrill {
    pub(crate) fn on_seam(&self, j: &Joint) -> bool {
        matches!(j.kind, JointKind::Seam) && ((j.a.panel, j.b.panel) == (self.panel, self.roll) || (j.a.panel, j.b.panel) == (self.roll, self.panel))
    }

    pub(crate) fn is_cut(&self, cut: &Cut) -> bool {
        cut.panel == self.panel
            && cut.region.holes.is_empty()
            && solidcraft_kernel::affine::loop_circle(&cut.region.outer) == Some((self.center, self.radius))
    }
}

// Keep the builder's piece and role until after drilling. The persistent name
// of a cap can be shared by several panels after a fold.
type BuiltRole = (Piece, crate::sheet::FaceRole);

fn keep_role(made: &std::cell::RefCell<Vec<BuiltRole>>, p: Piece, r: crate::sheet::FaceRole) -> Option<String> {
    let mut made = made.borrow_mut();
    made.push((p, r));
    Some((made.len() - 1).to_string())
}

fn built_role<'a>(made: &'a [BuiltRole], key: &Option<String>) -> Option<&'a BuiltRole> {
    made.get(key.as_deref()?.parse::<usize>().ok()?)
}

/// The depth span needed to clear the roll can reach behind the flat into a
/// close hem. Both skins of both panels must be trimmed. The tool can leave
/// pieces of its cylindrical wall, never a floor or a change to another panel.
fn confined_drill(d: &SeamDrill, cut: &Body, keys: &[Option<String>], made: &[BuiltRole]) -> bool {
    use crate::sheet::FaceRole;

    let Some(h) = cut.history().filter(|h| h.faces.len() == cut.face_count()) else { return false };
    // A later cut opening into the drill can leave a rim along the old
    // circle. It disappears when drilled. Only new cut walls on these two
    // panels may disappear, never a wall read from the original solid.
    let cut_wall = |i| {
        matches!(keys.get(i).and_then(|k| built_role(made, k)),
            Some((Piece::Panel(p), FaceRole::Wall { source: None, .. })) if *p == d.panel || *p == d.roll)
    };
    let mut remaining: BTreeSet<_> = (0..keys.len()).filter(|&i| !cut_wall(i)).collect();
    let mut caps = BTreeSet::from([(d.panel, true), (d.panel, false), (d.roll, true), (d.roll, false)]);
    let mut wall = false;
    for (i, f) in h.faces.iter().enumerate() {
        match f.origins.as_slice() {
            [FaceOrigin::Face { operand: 0, face }] => {
                if cut_wall(*face) {
                    continue;
                }
                if !remaining.remove(face) {
                    return false;
                }
                if f.change == Change::Kept {
                    continue;
                }
                let Some((Piece::Panel(p), FaceRole::Cap { surface, .. })) = keys.get(*face).and_then(|k| built_role(made, k)) else { return false };
                if f.change != Change::Modified || !caps.remove(&(*p, *surface)) {
                    return false;
                }
            }
            [FaceOrigin::Face { operand: 1, .. }] if matches!(face_surface(cut, i), Some(FaceSurface::Cylinder { .. })) => {
                wall = true;
            }
            _ => return false,
        }
    }
    wall && caps.is_empty() && remaining.is_empty()
}

fn drill_seams(
    drills: &[SeamDrill],
    mut body: Body,
    mut keys: Vec<Option<String>>,
    made: &[BuiltRole],
    frames: &[Option<Rigid3>],
) -> Result<(Body, Vec<Option<String>>)> {
    for d in drills {
        let frame = frames.get(d.panel).copied().flatten().ok_or_else(|| DocError::Invalid("a drilled panel has no place".into()))?;
        let base = frame.point(Vec3::new(d.center.x, d.center.y, d.from));
        let tool = solidcraft_kernel::cylinder(base, frame.z, d.radius, d.to - d.from)?;
        body = solidcraft_kernel::boolean(&body, &tool, solidcraft_kernel::BoolOp::Cut)?
            .ok_or_else(|| DocError::Invalid("a drill takes the whole sheet".into()))?;
        if !confined_drill(d, &body, &keys, made) {
            return err("a drilled hole on the seam may cut another wall. Move the hole or increase the clearance");
        }
        keys = crate::sheet::carried(&keys, &body);
    }
    Ok((body, keys))
}

/// The flat and the unfolded solid use the ordinary joint cuts. On the folded body
/// a circular cut read from a through drill keeps the drill's direction, so leave its
/// material for the cylinder to remove. If an edit changed the cut, its old drill no
/// longer applies. Circles drawn in the flat have no drill.
fn drill_stock(
    dev: &Development,
    seeds: &[RegionOrigins],
    joints: &[Joint],
    drills: &[SeamDrill],
    work: &mut FlatWork,
) -> Result<Option<(Pieces, Vec<SeamDrill>)>> {
    if drills.is_empty() {
        return Ok(None);
    }
    let mut stock = dev.clone();
    let mut found = Vec::new();
    stock.cuts.retain(|c| {
        let [Seg2::Arc { center, radius, sweep, .. }] = c.outer.segs.as_slice() else { return true };
        if !c.holes.is_empty() || sweep.abs() != std::f64::consts::TAU {
            return true;
        }
        let drill = drills.iter().find(|b| {
            b.radius == *radius
                && dev.placements.get(b.panel).copied().flatten().is_some_and(|place| place.point(b.center) == *center)
                && joints.iter().any(|j| b.on_seam(j))
        });
        if let Some(b) = drill {
            found.push(*b);
            return false;
        }
        true
    });
    if found.is_empty() {
        return Ok(None);
    }
    Ok(Some((crate::sheet_surface::pieces(&stock, seeds, joints, work)?, found)))
}

impl SurfaceConversion {
    /// The flat pattern: each placed panel less its trims, and the bend zones, joined.
    pub fn flat(&self) -> Result<Vec<Region2>> {
        crate::sheet_surface::join_pieces(&self.pieces()?.geometry, &mut FlatWork::new())
    }

    /// The flat's pieces: each placed panel less its trims, and the zones, all less the corners'
    /// reliefs. Cut the first time they are asked for.
    fn pieces(&self) -> Result<&Pieces> {
        if let Some(p) = self.pieces.get() {
            return Ok(p);
        }
        let cut = crate::sheet_surface::pieces(&self.development, &self.origins, &self.sheet.joints, &mut FlatWork::new())?;
        Ok(self.pieces.get_or_init(|| cut))
    }

    /// Where two parts of the folded sheet share material (see [`Part`]): the first two found, in
    /// the parts' order, and the middle of what they share; and each pair whose share the kernel
    /// could not work out, with why. Each part is its pieces of the flat carried into space through
    /// the sheet's thickness, as the folded solid has them (`sheet_surface_fold::solid`); every two
    /// are intersected exactly and what they share weighed, as `inspect.interference` weighs it. No
    /// sampling and no rule of thumb: parts that only touch (a rip's two panels, kept its gap apart
    /// or none) share no volume. A panel and the zone of its own bend lie either side of the bend's
    /// tangent line on it (a bend turns at most half a turn), so that pair is not weighed.
    fn overlap(&self) -> Result<Overlaps> {
        let mut parts: BTreeMap<Part, Vec<(Piece, Region2)>> = BTreeMap::new();
        for (piece, region) in &self.pieces()?.geometry {
            let part = match *piece {
                Piece::Panel(i) | Piece::Tab(_, i) => Part::Panel(i),
                Piece::Zone(z) => match self.development.zones.get(z) {
                    Some(zone) => Part::Bend(zone.joint),
                    None => continue,
                },
            };
            parts.entry(part).or_default().push((*piece, region.clone()));
        }
        if parts.len() < 2 {
            return Ok((None, Vec::new()));
        }
        let placed: Vec<Option<Rigid3>> = self.places.iter().copied().map(Some).collect();
        let folded = fold_onto(&self.sheet, &self.development, &placed)?;
        let mut solids = Vec::with_capacity(parts.len());
        for (part, pieces) in parts {
            crate::progress::not_stopped("sheet metal")?;
            let made = crate::sheet_surface_fold::solid(
                &self.development,
                &folded,
                self.thickness,
                PieceSource { geometry: &pieces, origins: &[] },
                &[],
                &[],
                &mut FlatWork::new(),
                &|_, _| None,
            )?;
            solids.push((part, made.0));
        }
        let own_bend = |a: Part, b: Part| match (a, b) {
            (Part::Panel(i), Part::Bend(j)) | (Part::Bend(j), Part::Panel(i)) => {
                self.sheet.joints.get(j).is_some_and(|x| x.a.panel == i || x.b.panel == i)
            }
            _ => false,
        };
        let mut unchecked = Vec::new();
        for (k, (a, sa)) in solids.iter().enumerate() {
            for (b, sb) in solids.iter().skip(k + 1) {
                if own_bend(*a, *b) {
                    continue;
                }
                crate::progress::not_stopped("sheet metal")?;
                let shared = match solidcraft_kernel::boolean(sa, sb, solidcraft_kernel::BoolOp::Intersect) {
                    Ok(Some(o)) => o,
                    Ok(None) => continue,
                    Err(e) => {
                        unchecked.push((*a, *b, e.to_string()));
                        continue;
                    }
                };
                let m = match solidcraft_kernel::measure_mass(&shared) {
                    Ok(m) => m,
                    Err(e) => {
                        unchecked.push((*a, *b, e.to_string()));
                        continue;
                    }
                };
                // A rounding of the measure (the one `inspect.interference` allows), so that parts
                // touching face to face share none: not a tolerance on where the parts lie.
                if m.volume > 1e-9 * sa.size().max(sb.size()).max(1.0).det_powi(3) {
                    return Ok((Some((*a, *b, m.centroid)), unchecked));
                }
            }
        }
        Ok((None, unchecked))
    }

    fn folded_stock(&self) -> Result<(std::borrow::Cow<'_, Pieces>, Vec<SeamDrill>)> {
        use std::borrow::Cow;

        match drill_stock(&self.development, &self.origins, &self.sheet.joints, &self.seam_drills, &mut FlatWork::new())? {
            Some((pieces, drills)) => Ok((Cow::Owned(pieces), drills)),
            None => Ok((Cow::Borrowed(self.pieces()?), Vec::new())),
        }
    }

    /// The folded sheet: its solid, sewn from the flat's pieces carried into space.
    pub fn solid(&self) -> Result<Body> {
        let places: Vec<Option<Rigid3>> = self.places.iter().copied().map(Some).collect();
        let folded = fold_onto(&self.sheet, &self.development, &places)?;
        let (pieces, drills) = self.folded_stock()?;
        let made = std::cell::RefCell::new(Vec::new());
        let (body, keys) = crate::sheet_surface_fold::lapped_solid(
            &self.sheet,
            &self.development,
            &folded,
            self.thickness,
            pieces.source(),
            &[],
            &[],
            &mut FlatWork::new(),
            &|p, r| if drills.is_empty() { None } else { keep_role(&made, p, r) },
        )?;
        Ok(drill_seams(&drills, body, keys, &made.into_inner(), &folded.places)?.0)
    }

    /// [`Self::solid`], with what each face was made for (see [`crate::sheet::FaceNamer`]) and
    /// its sketch frame (see [`cap_frame`]), the panels keyed as `sk`'s sheet keys them (the
    /// conversion's own, in the same order) and made as its recipes say, less `sk`'s recesses (the
    /// engravings Convert keeps), each from its panel where the fold puts it.
    pub(crate) fn parted_solid(&self, sk: &SurfaceSheet) -> Result<(Body, Vec<Option<SheetFace>>, Vec<Option<Plane>>)> {
        let places: Vec<Option<Rigid3>> = self.places.iter().copied().map(Some).collect();
        let folded = fold_onto(&self.sheet, &self.development, &places)?;
        let (pieces, drills) = self.folded_stock()?;
        let namer = crate::sheet::FaceNamer::new(&sk.sheet, &self.development, &pieces.geometry, &[], &sk.recipes, &[]);
        let made = std::cell::RefCell::new(Vec::new());
        let keep = |p, r| keep_role(&made, p, r);
        let (body, keys) = crate::sheet_surface_fold::lapped_solid(
            &self.sheet,
            &self.development,
            &folded,
            self.thickness,
            pieces.source(),
            &[],
            &[],
            &mut FlatWork::new(),
            &keep,
        )?;
        let made = made.into_inner();
        let (body, keys) = sk.recessed_named(body, keys, &folded.places)?;
        let (body, keys) = drill_seams(&drills, body, keys, &made, &folded.places)?;
        // What each face was made for, and a panel's cap's sketch frame, carried through the cuts.
        type Made = (Option<(SheetPart, Option<f64>)>, Option<Plane>);
        let named: Vec<Option<Made>> = keys
            .iter()
            .map(|k| {
                built_role(&made, k).cloned().map(|(p, r)| {
                    let frame = match (p, &r) {
                        (crate::sheet_surface::Piece::Panel(i), crate::sheet::FaceRole::Cap { surface, .. }) => {
                            folded.places.get(i).copied().flatten().and_then(|f| cap_frame(&self.development, f, i, *surface, self.thickness))
                        }
                        _ => None,
                    };
                    (namer.part(p, r, &[]), frame)
                })
            })
            .collect();
        let parts = named.iter().map(|n| n.as_ref().and_then(|n| n.0.clone())).collect();
        let frames = named.into_iter().map(|n| n.and_then(|n| n.1)).collect();
        Ok((body, crate::sheet::ranked(parts), frames))
    }
}

/// The flat a sheet is made with (see [`SurfaceSheet::flat`]): where the maker placed its planar
/// panel with the most material, then the one lying lowest in x, y and z. A sheet with no planar
/// panel (a roll) has its flat in the chart of the placed panel with the most material as the
/// development lays it out, then the lowest: the chart the development lays a roll out in. Taken
/// from the panels' geometry, never their order. None where the maker placed no panel.
pub(crate) fn made_flat(sheet: &Sheet, places: &[Option<Rigid3>]) -> Option<Rigid3> {
    let flat = most_material(placed_panels(sheet, places, true), |i| sheet.panels.get(i).map_or(0.0, |p| p.region.area()));
    if flat.is_some() {
        return flat;
    }
    let mut placed = placed_panels(sheet, places, false);
    let (one, more) = (placed.next(), placed.next());
    if more.is_none() {
        return one.map(|(_, at)| at);
    }
    // A roll's chart is not its material's shape: its developed panel is.
    let dev = develop(sheet, &[]).ok()?;
    most_material(placed_panels(sheet, places, false), |i| dev.panels.get(i).and_then(Option::as_ref).map_or(0.0, |p| p.region.area()))
}

/// The panels of `sheet` the maker placed (`places`), only the planar ones where `planar`, each
/// with its place.
fn placed_panels<'a>(sheet: &'a Sheet, places: &'a [Option<Rigid3>], planar: bool) -> impl Iterator<Item = (usize, Rigid3)> + 'a {
    sheet
        .panels
        .iter()
        .enumerate()
        .filter(move |(_, p)| !planar || matches!(p.surface, Surface::Plane))
        .filter_map(move |(i, _)| Some((i, places.get(i).copied().flatten()?)))
}

/// Of `among`, the panel with the most material by `area`, then the one whose place lies lowest
/// in x, y and z: its place.
fn most_material(among: impl Iterator<Item = (usize, Rigid3)>, area: impl Fn(usize) -> f64) -> Option<Rigid3> {
    among
        .min_by(|a, b| {
            let (sa, sb) = (a.1.shift, b.1.shift);
            area(b.0).total_cmp(&area(a.0)).then(sa.x.total_cmp(&sb.x)).then(sa.y.total_cmp(&sb.y)).then(sa.z.total_cmp(&sb.z))
        })
        .map(|(_, at)| at)
}

/// How far (as a share of the sheet's reach) a panel's place may lie off the flat's plane and
/// still lie in it: a rounding of the places, which the maker computed alike.
pub(crate) const IN_FLAT: f64 = 1e-9;

/// What the development of `sheet` lays its flat out from (see `solidcraft_feature_sheet_metal::develop`):
/// the panel the flat was taken from (see [`made_flat`]), a roll's too, at the flat's origin; and
/// each planar panel placed (`places`) in the plane of the flat `flat`, facing its way, at the
/// chart position its place puts it in. A panel whose material a cut took keeps its place, and
/// still anchors the flat. With `held`, only the panel at that point anchors its connected
/// piece; pieces separated by rips retain their anchors. Nothing depends on the panels' order.
pub(crate) fn flat_anchors(sheet: &Sheet, places: &[Option<Rigid3>], flat: &Rigid3, held: Option<Vec2>) -> Vec<(usize, Rigid2)> {
    let back = flat.inverse();
    // How far the sheet reaches, read only for a panel square to the flat.
    let reach = || sheet.panels.iter().map(|p| crate::sheet_surface_cuts::loop_box(&p.region.outer).size().len()).fold(1.0, f64::max);
    let mut anchors: Vec<_> = sheet
        .panels
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let at = places.get(i).copied().flatten()?;
            // The panel the flat was taken from lies at it exactly.
            if at == *flat {
                return Some((i, Rigid2::IDENTITY));
            }
            if !matches!(p.surface, Surface::Plane) {
                return None;
            }
            let m = at.then(&back);
            let level = m.z.dist(Vec3::Z) <= IN_FLAT && m.shift.z.abs() <= IN_FLAT * reach();
            let turn = Vec2::new(m.x.x, m.x.y).normalized()?;
            let place = Rigid2::along_unit(turn, Vec2::new(m.shift.x, m.shift.y));
            level.then_some((i, place))
        })
        .collect();
    // Without an explicit hold, preserve the maker's anchors exactly, including their order.
    let Some(held) = held else { return anchors };
    let Some(start) = held_anchor(sheet, &anchors, held) else { return anchors };
    let piece = anchored_piece(sheet, start);
    anchors.retain(|(i, _)| *i == start || !piece.contains(i));
    anchors
}

/// Which anchor's outer outline holds the point. Holes and later flat cuts do not release the
/// hold. If the outline has gone, keep the nearest anchor. At a shared boundary or equal
/// distance, prefer the most material, then the panel's name, as the layout does.
fn held_anchor(sheet: &Sheet, anchors: &[(usize, Rigid2)], held: Vec2) -> Option<usize> {
    anchors
        .iter()
        .filter_map(|(i, at)| {
            let panel = sheet.panels.get(*i)?;
            let q = at.inverse().point(held);
            let outline = &panel.region.outer;
            let edge_distance = outline.segs.iter().map(|s| s.distance_to(q)).fold(f64::INFINITY, f64::min);
            let distance = if crate::sheet_surface_cuts::holds(outline, q) || edge_distance <= 1e-9 { 0.0 } else { edge_distance };
            Some((*i, panel, distance))
        })
        .min_by(|(_, a, da), (_, b, db)| da.total_cmp(db).then_with(|| b.region.area().total_cmp(&a.region.area())).then_with(|| a.name.cmp(&b.name)))
        .map(|(i, _, _)| i)
}

/// The panels the layout reaches from `start`: bends and seams, never rips (the same links as
/// `anchor_offset` in the layout). Other pieces keep all their original anchors.
fn anchored_piece(sheet: &Sheet, start: usize) -> BTreeSet<usize> {
    let mut touching = vec![Vec::new(); sheet.panels.len()];
    for joint in &sheet.joints {
        if matches!(joint.kind, JointKind::Rip(_)) {
            continue;
        }
        if let Some(neighbours) = touching.get_mut(joint.a.panel) {
            neighbours.push(joint.b.panel);
        }
        if let Some(neighbours) = touching.get_mut(joint.b.panel) {
            neighbours.push(joint.a.panel);
        }
    }
    let mut piece = BTreeSet::from([start]);
    let mut queue = VecDeque::from([start]);
    while let Some(i) = queue.pop_front() {
        for &other in touching.get(i).into_iter().flatten() {
            if piece.insert(other) {
                queue.push_back(other);
            }
        }
    }
    piece
}

/// [`flat_anchors`] of a sheet as its maker makes it (see [`made_flat`]).
fn made_anchors(sheet: &Sheet, places: &[Rigid3]) -> Vec<(usize, Rigid2)> {
    let places: Vec<Option<Rigid3>> = places.iter().copied().map(Some).collect();
    made_flat(sheet, &places).map(|flat| flat_anchors(sheet, &places, &flat, None)).unwrap_or_default()
}

/// `sheet` folded, each piece of its flat where the panels with a place of their own (the faces
/// they were converted from) put it. Every placed panel must fold onto its place through the
/// bends and seams that reach it: anywhere else, a joint was read wrong, and that is an error
/// rather than a sheet in the wrong place. Onto it means within the millionth of its size Convert
/// reads the body's faces to: a body is no more exact than that (a section drawn through points
/// rounded to six places is a sheet to a few millionths of a millimetre), and a joint read wrong
/// misses by far more.
pub(crate) fn fold_onto(sheet: &Sheet, dev: &Development, places: &[Option<Rigid3>]) -> Result<Fold> {
    // The panel a piece is folded from is picked by geometry, never by the panels' order: the one
    // with the most material in its chart, then the one whose place lies lowest in x, y and z.
    // Every other placed panel then folds to its place within the body's tolerance (checked
    // below), so the pick moves nothing. `fold` starts a piece from its first panel: where the
    // pick is another, the piece is folded from the identity first and then moved so that the
    // pick lies at its place.
    let area = |i: usize| sheet.panels.get(i).map_or(0.0, |p| p.region.area());
    let first = |a: &(usize, Rigid3), b: &(usize, Rigid3)| {
        let (sa, sb) = (a.1.shift, b.1.shift);
        area(b.0).total_cmp(&area(a.0)).then(sa.x.total_cmp(&sb.x)).then(sa.y.total_cmp(&sb.y)).then(sa.z.total_cmp(&sb.z))
    };
    let mut roots = Vec::with_capacity(dev.pieces.len());
    let mut moved = Vec::new();
    for (k, piece) in dev.pieces.iter().enumerate() {
        let (i, at) = piece
            .iter()
            .filter_map(|i| places.get(*i).copied().flatten().map(|at| (*i, at)))
            .min_by(first)
            .ok_or_else(|| DocError::Invalid("a piece of the sheet has no place".into()))?;
        if piece.first() == Some(&i) {
            roots.push(at);
        } else {
            roots.push(Rigid3::IDENTITY);
            moved.push((k, i, at));
        }
    }
    let mut folded = fold(sheet, dev, &roots).map_err(|e| DocError::Invalid(e.to_string()))?;
    if !moved.is_empty() {
        for (k, i, at) in moved {
            let from = folded.places.get(i).copied().flatten().ok_or_else(|| DocError::Invalid("a piece of the sheet has no place".into()))?;
            if let Some(root) = roots.get_mut(k) {
                *root = from.inverse().then(&at);
            }
        }
        folded = fold(sheet, dev, &roots).map_err(|e| DocError::Invalid(e.to_string()))?;
    }
    let reach = dev.panels.iter().flatten().map(|p| crate::sheet_surface_cuts::loop_box(&p.region.outer).size().len()).fold(1.0, f64::max);
    let tol = fold_tol(reach);
    // A ring that closes laid flat must close folded too: strips side by side, bent alike, do;
    // one stepping up beside one stepping down as far lies flat the same but parts when folded.
    if let Some(m) = folded.loops.iter().find(|m| !ring_closes(m.distance, m.angle, tol)) {
        let panel = sheet.joints.get(m.joint).map_or(0, |j| j.b.panel);
        let name = sheet.panels.get(panel).map_or_else(|| format!("panel {panel}"), |p| p.name.clone());
        return err(format!(
            "the sheet closes a ring of bends and seams that parts {:.3e} mm at {name} when folded: cut one of the ring's joints open",
            m.distance
        ));
    }
    for (i, (got, own)) in folded.places.iter().zip(places).enumerate() {
        let (Some(got), Some(own)) = (got, own) else { continue };
        let off = got.farthest_off(own, reach);
        if off > tol {
            let name = sheet.panels.get(i).map_or_else(|| format!("panel {i}"), |p| p.name.clone());
            return err(format!("the sheet folds {name} {off:.3e} mm from where the body has it"));
        }
    }
    Ok(folded)
}

/// A source region and complete segment origins captured together. The source payload prevents
/// a stale sidecar from being rebound to a later, unrelated region with the same segment counts.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ConvertedBoundary {
    pub region: Region2,
    pub origins: RegionOrigins,
}

/// How the faces of a sheet a combined mirror doubled (`SurfaceSheet::doubled`) came from the
/// two halves and where they lie on the joined body the model keeps after the mirror. A later
/// rebuild of the sheet names its faces from this, as they were before the mirror doubled it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MirrorJoin {
    /// The mirror feature that joined the copy.
    pub feature: u64,
    /// Its copy instance (`1`).
    pub instance: usize,
    /// Each face of the doubled sheet's last build, by its face index: the source face of the
    /// original sheet's build it was made for (`source`), whether the copy half made it (`copy`),
    /// and its face on the joined body the model keeps (none where the join has no face for it).
    pub faces: Vec<Option<MirrorJoinFace>>,
    /// The names the two halves' faces had before the mirror doubled the sheet, by the same face
    /// indices as `faces`: what a later rebuild names them from, also after the design is
    /// reopened from its saved state (where the naming history of the source is not at hand).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<Option<crate::lineage::FaceName>>,
}

/// One face of a doubled sheet's build (see [`MirrorJoin`]).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MirrorJoinFace {
    /// The face's index in the original sheet's `parts` (before the mirror doubled it).
    pub source: usize,
    /// Whether the mirrored copy half made the face.
    pub copy: bool,
    /// The face's index on the joined body the model keeps after the mirror.
    pub joined: Option<usize>,
}

/// A sheet metal body made from surfaces (#6748), as the model keeps it: its sheet of panels and
/// joints, the master every later feature changes; where each panel lies in space, for the panels
/// that the body's faces placed; and its flat pattern as last laid out, which
/// `sheet.flat_pattern` shows. The body itself is the folded sheet, or its flat while unfolded.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SurfaceSheet {
    pub body: String,
    pub rule: String,
    pub sheet: Sheet,
    /// Each panel's frame in space where a face of the body put it; none for a panel a later
    /// feature added, which lies where its joints fold it.
    pub places: Vec<Option<Rigid3>>,
    /// Where the sheet's flat lies in space while it is unfolded: the frame of the chart its
    /// development lays the flat out in, as the feature that made the sheet put it (its sketch's
    /// plane, the converted face's chart). It is the sheet's, no panel's: the sheet keeps it
    /// through every later feature, whatever they add, cut away or reorder, and a copy or a
    /// transfer of the body moves it with the sheet.
    pub flat: Rigid3,
    /// The last unfold's fixed point in the flat's own frame. The point follows the sheet,
    /// rather than a panel index, through additions, cuts, splits, reordering and copies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<Vec2>,
    /// The body is the flat pattern, lying in the sheet's flat.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unfolded: bool,
    pub thickness: f64,
    pub k_factor: f64,
    /// The flat material, in the sheet's flat.
    pub regions: Vec<Region2>,
    pub bends: Vec<SurfaceBendLine>,
    /// How many of the panels are rolls.
    pub rolls: usize,
    /// The rolls' lines in the flat (see [`RollLine`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roll_lines: Vec<RollLine>,
    /// What the sheet's bends end with, as its rule had it.
    pub reliefs: Reliefs,
    /// A feature's own corner relief, in place of the rule's, for a bend it made: the bend's
    /// joint, the relief, its size, and the feature's place in the timeline. A corner takes the
    /// relief of whichever of its two bends' features comes later in the timeline (the one
    /// evaluated later overrides); two bends of one feature ask for one relief.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub corner_reliefs: Vec<(usize, CornerRelief, f64, usize)>,
    /// A feature's own bend relief shape, in place of the rule's, at the free ends of a bend it
    /// made: the bend's joint and the shape.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bend_reliefs: Vec<(usize, BendReliefShape)>,
    /// Where the stretches of a split edge meet (`sheet.flange`'s `segments`, see
    /// [`SurfaceSheet::flanges_on`]), the two bends there: the joint of the bend that ends at the
    /// junction (at its anchors' length) and the joint of the bend that starts there (at their
    /// origin). The two butt: no corner is closed between them and no bend relief is cut at either
    /// end, each ending square across its joint (see [`settle`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub junctions: Vec<[usize; 2]>,
    /// The bend ends a flange's set-back or extension keeps where they are (see
    /// [`SurfaceSheet::flanges_on`]): the joint and the end (false at its anchors' origin, true at
    /// their length). No corner is closed there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_ends: Vec<(usize, bool)>,
    /// The bend ends where a profile flange's side leans across the bend (see
    /// [`SurfaceSheet::profile_flange_on`]): the joint and the end, as `kept_ends` has them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leaning: Vec<(usize, bool)>,
    /// Where the flat is cut along a junction of a split edge whose two stretches bend to opposite
    /// sides (see [`SurfaceSheet::junctions`]), as last laid out: each `[start, end]` in the flat,
    /// from the deeper of the two bends' lines on the panel they stand on out to the nearer of
    /// their flanges' far edges. The cut has no width: the flat's material (`regions`) is the same
    /// either side of it, and the two stretches part along it, as they do folded. Also the cuts
    /// along the sides of a flange in a hole that lie along the hole's, with no relief between.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slits: Vec<[Vec2; 2]>,
    /// The bend ends a tear bend relief parts, as last settled (see [`settle`]): each bend's
    /// joint, the end (0 at its anchors' origin, 1 at their length), and whether its `a` panel is
    /// the one that runs on past the end. The flat is cut along each (see [`tear_slits`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub torn: Vec<(usize, usize, bool)>,
    /// The junctions of split edges whose segment asked for a `tear` (`sheet.flange`'s
    /// `segments[].relief`), each as [`SurfaceSheet::junctions`] has the pair, with how far
    /// before the deeper bend line the slit starts. A tear is the junction's own slit, made
    /// whichever sides the two bends turn to and started this far into the panel they stand on
    /// (see [`SurfaceSheet::slits`]). A relief that takes material out is a cut of the sheet's
    /// ([`SurfaceSheet::relieve_junction`]) and needs no record.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub junction_tears: Vec<([usize; 2], f64)>,
    /// Why a relief asked for was not cut, as the sheet was last built.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// How much of the sheet's flat lies over the rest of it (mm²), as it was last built: none
    /// where nothing does. A feature that finds it there and leaves it as it is says nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doubled: Option<f64>,
    /// The recesses cut into its flat panels (see `sheet_surface_cuts`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recesses: Vec<crate::Recess>,
    /// The conical countersinks cut into its flat panels (see `sheet_surface_cuts`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub countersinks: Vec<crate::Countersink>,
    /// The recesses in the flat, as pockets measured from its face on the sheet's surface.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pockets: Vec<crate::sheet::SheetPocket>,
    /// The pieces cuts parted from its panels that hold none of their joints: they stay where
    /// they were (see `sheet_surface_cuts`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loose: Vec<crate::Loose>,
    /// The feature that changed the body in a way the sheet can't hold (a fillet, a join into a
    /// bend), while the body keeps that change: its flat exports are refused until a sheet metal
    /// feature builds the body from the sheet again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub altered_by: Option<String>,
    /// A side of it was moved with its body (see [`crate::sheet_surface_sides`]). The sheet follows
    /// the move, and what is cut later, for its flat pattern; where the end of a bend was moved, the
    /// body stays as those features leave it, that end one face, until a sheet metal feature builds
    /// it from the sheet again. What the sheet can't hold only refuses the flat pattern (see
    /// `altered_by`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub side_moved: bool,
    /// The base feature that keeps the body as it was saved, while this version builds another from
    /// the sheet (#41034). Every later feature works on the body as saved; none reads its change
    /// onto the sheet and builds the body from it. `altered_by` is the same feature until a later
    /// one changes the body, and then that one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_as_saved: Option<String>,
    /// What Scale did to the body while the sheet could not follow it (see `altered_by`): a map
    /// in the body's frame, column-major. The perforation holes, which are not in the body, are
    /// scaled by it (see [`crate::sheet_surface_perforation`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scaled: Option<crate::Mat>,
    /// Each face of its body's sketch frame, where the sheet gives one: a panel's cap's is the flat
    /// pattern's, as it is read (see [`cap_frame`]). What a sketch on the face is drawn in.
    #[serde(skip)]
    pub frames: Vec<Option<Plane>>,
    /// Holes drilled along its flat panels into their rims (#560), each in its panel's frame
    /// (`base` and `axis` in the chart, `base.z` its depth into the material): cut where the
    /// panel lies, folded or flat.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bores: Vec<crate::sheet::SheetBore>,
    /// The recognized drills behind circular cuts crossing a plane and roll. Applied only
    /// to the folded sheet while the matching circle is still present.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) seam_drills: Vec<SeamDrill>,
    /// Where text cut through it went, in the flat: each letter with its counters, so its DXF
    /// can put them on their own layer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<Region2>,
    /// Perforation fields (#732): holes on a grid over the flat, not cut into the body.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub perforations: Vec<crate::sheet::SheetPerforation>,
    /// For each perforation field, by its feature, how many joints the sheet had when the field
    /// was made: the field keeps clear of those bends, and the bends made after it run through
    /// it, as a press brake bends perforated stock.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub perforation_joints: Vec<(u64, usize)>,
    /// The mounting holes of press-in hardware in the flat (#17752), as the hardware's features
    /// cut them: what the flat pattern lists and the DXF notes beside each hole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hardware: Vec<crate::sheet::SheetHardware>,
    /// The sketch lines that made panels' edges: the panel (by its key, `Panel::name`), each line's
    /// id and its ends in that panel's chart. Any panel a sketch made has its own (a base flange's);
    /// a rim on one is made by that line (see [`RimEdge::Sketch`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sketch_curves: Vec<(String, String, Vec2, Vec2)>,
    /// Original converted boundaries carried through explicit parent events, by panel key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub converted_boundaries: BTreeMap<String, ConvertedBoundary>,
    /// What each face of its body was made for, as it was last built (see [`SheetFace`]): what it
    /// reports to the model, which names its faces from it (#7990). Never a name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Option<SheetFace>>,
    /// For a sheet a combined mirror doubled, how its faces relate to the two halves and the
    /// joined body the model keeps (see [`MirrorJoin`]). Cleared once the sheet builds again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror_join: Option<MirrorJoin>,
    /// What made each panel, by the panel's key (see [`PanelMade`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipes: Vec<(String, PanelMade)>,
    /// The holes cuts made in its panels (see [`HoleRecord`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holes: Vec<HoleRecord>,
    /// The beads pressed into its planar panels (see `sheet_surface_bead`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beads: Vec<crate::SurfaceBead>,
    /// A bend beside a rip that runs away from it ends as near the corner as keeps the gap off the
    /// sheet's other panels (see [`settle`]): the sheet of a conversion saved with that, false on
    /// every other.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub panel_clearance: bool,
}

/// What a face of a sheet's body was made for, by its builder: the sheet's own structure, never a
/// name (#6748, #7990). The model names the face from it, by what made it (see
/// `lineage::sheet_lineage`). A panel is its key (`Panel::name`), fixed when the panel is made,
/// never its place among the sheet's panels.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum SheetPart {
    /// A panel's face on the sheet's surface (`surface`), or the one a thickness into the material.
    Cap { panel: String, surface: bool },
    /// A panel's wall along an edge of its outline, by what made the edge.
    Rim { panel: String, edge: RimEdge },
    /// The curved face of the bend that makes `panel`: its outside (`outer`) or its inside.
    Bend { panel: String, outer: bool },
    /// The end of the bend that makes `panel` at its anchors' origin (`at_origin`), or the other.
    BendEnd { panel: String, at_origin: bool },
    /// A cap of a piece of the bend that makes `panel` riding flat with a panel (a tab).
    Tab { panel: String, surface: bool },
    /// A wall of a hole the cut `feature` made, along its sketch curve `curve`.
    Hole { feature: u64, curve: String },
    /// A face drilled by a hole tool at one sketch point, by the tool's part and face role.
    Drill { feature: u64, role: String },
    /// A wall of the relief cut where the bends that make `panels` (sorted) meet at a corner.
    Relief { panels: [String; 2] },
    /// A face of the bead the feature `feature` pressed along its sketch curve `curve`: `face` is
    /// what it is (see `sheet_surface_bead::face_role`).
    Bead { feature: u64, curve: String, face: String },
    /// A wall of a hole of the perforation `feature` cut into the solid (#732).
    Perforation { feature: u64 },
}

/// What made an edge of a panel's outline.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum RimEdge {
    /// A line of the sketch that made the panel (its id).
    Sketch { curve: String },
    /// A generated wall on the exact original converted boundary edge.
    Converted { edge: usize, faces: [usize; 2] },
    /// On a panel a bend makes, the edge along the bend farthest from it.
    Far,
    /// On a panel a bend makes, an edge across the bend's ends: at the anchors' origin
    /// (`at_origin`), or at the other end.
    End { at_origin: bool },
    /// On a panel a bend makes, the stretch of an edge along the bend past one of its ends.
    Past { at_origin: bool },
}

impl RimEdge {
    /// The role of a rim on an edge so made, as the model names it (`side:<curve>`, `far`,
    /// `end0` at the bend's anchors' origin and `end1`, `past0` and `past1` likewise): what made
    /// the edge, never its place in the outline.
    pub(crate) fn role(&self) -> String {
        match self {
            RimEdge::Sketch { curve } => format!("side:{curve}"),
            RimEdge::Converted { .. } => "side".into(),
            RimEdge::Far => "far".into(),
            RimEdge::End { at_origin } => if *at_origin { "end0" } else { "end1" }.into(),
            RimEdge::Past { at_origin } => if *at_origin { "past0" } else { "past1" }.into(),
        }
    }
}

/// A face of a sheet's body as its builder made it: what for, and, where several faces are made
/// for one part (a hole's wall's pieces, a bend's tabs), its place among them, from 1, in the order
/// they start along the part's definition (a hole's sketch curve, a bend's anchor, a relief's
/// outline). The place is a rank, never a measure: it holds while sizes change.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct SheetFace {
    pub part: SheetPart,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<usize>,
}

/// A built face's part, its place along the part, and its sketch frame where it has one.
type BuiltSheetFace = (Option<(SheetPart, Option<f64>)>, Option<Plane>);

/// What made a panel of a sheet made from surfaces: the feature, and what it made the panel from
/// or on. Its faces are named by it (see `lineage::sheet_lineage`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum PanelMade {
    /// A base flange's panel, from a profile of its sketch.
    Sketch { feature: u64 },
    /// A contour flange's panel along its sketch curve `curve`.
    Contour { feature: u64, curve: String },
    /// A panel a bend makes (a flange, a hem, a path flange's first) on the rim `on` of another
    /// panel; none where what made that rim is not known, or where the rim is on an edge of the
    /// body the sheet was converted from: `edge` is that rim then (#38345).
    Bend {
        feature: u64,
        on: Option<SheetPart>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edge: Option<SheetPart>,
    },
    /// A path flange's panel along its path's sketch line `curve`, past its first.
    Chain { feature: u64, curve: String },
    /// A piece of panel `from` a fold parted off, the `place`th (from 1) the fold parted off it in
    /// the order the pieces start along its line: its faces are pieces of `from`'s, whose chart it
    /// keeps.
    Fold { feature: u64, from: String, place: usize },
    /// A panel Convert made from face `face` of the body it converted: the face's place in that
    /// body as the conversion read it, which names the panel's faces after that face's while it
    /// converts. The panel's key holds the face's name, never this place (see
    /// [`SurfaceSheet::converted`]).
    Converted { feature: u64, face: usize },
}

impl PanelMade {
    /// The feature that made the panel.
    pub fn feature(&self) -> u64 {
        match self {
            PanelMade::Sketch { feature }
            | PanelMade::Contour { feature, .. }
            | PanelMade::Bend { feature, .. }
            | PanelMade::Chain { feature, .. }
            | PanelMade::Fold { feature, .. }
            | PanelMade::Converted { feature, .. } => *feature,
        }
    }
}

/// A hole a cut made in a panel: the panel (by key) whose chart the hole's loop is drawn in, the
/// cut, and each segment of its loop with the id of the sketch curve under it (empty where none
/// is known) and that curve's segment as drawn, in the chart: what the wall's pieces are ordered
/// along. A fold's pieces keep their panel's chart, so the hole is read there wherever it is.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HoleRecord {
    pub panel: String,
    pub feature: u64,
    pub segs: Vec<(Seg2, String, Option<Seg2>)>,
    /// A drilled circle's wall has a point-based role in place of a sketch curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) drill_role: Option<String>,
    /// A cut across a bend, whose walls builds before this record named from geometry: those
    /// names stay theirs as former names (see `lineage::Operand::Grown`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) unnamed_before: bool,
}

/// The sketch frame of a cap of panel `i` of a sheet developed as `dev`, whose chart `frame` puts
/// in space: on the sheet's surface (`surface`), or a thickness `t` into the material. Its
/// coordinates are the flat pattern's as it is read (see [`SurfaceSheet::shown`]), the other
/// face's mirrored, so a sketch on it measures as the flat pattern does; it faces out of the sheet.
pub(crate) fn cap_frame(dev: &Development, frame: Rigid3, i: usize, surface: bool, t: f64) -> Option<Plane> {
    let back = dev.placements.get(i).copied().flatten()?.inverse();
    let o = back.point(Vec2::new(0.0, 0.0));
    let (x, y) = (back.vector(Vec2::new(1.0, 0.0)), back.vector(Vec2::new(0.0, if surface { -1.0 } else { 1.0 })));
    let z = if surface { 0.0 } else { t };
    Plane::new(frame.point(Vec3::new(o.x, o.y, z)), frame.vector(Vec3::new(x.x, x.y, 0.0)), frame.vector(Vec3::new(y.x, y.y, 0.0)))
}

/// `r` through `map`, a rigid map of the plane (mirrored or not): lines and arcs stay lines and
/// arcs, free-form curves map exactly through their control points.
pub(crate) fn rigid_region(r: &Region2, map: impl Fn(Vec2) -> Vec2) -> Region2 {
    rigid_region_observed(r, map, None)
}

/// The same rigid map, reporting the actual loop-order decision to an optional metadata observer.
/// The observer cannot alter geometry or fail the map; ordinary callers allocate no metadata.
pub(crate) fn rigid_region_observed(r: &Region2, map: impl Fn(Vec2) -> Vec2, mut observe: Option<&mut dyn FnMut(usize, usize, bool)>) -> Region2 {
    let seg = rigid_seg(&map);
    let map_loop = |lp: &Loop2| Loop2 { segs: lp.segs.iter().map(&seg).collect() };
    let mut oriented = |lp: &Loop2, index: usize, hole: bool| {
        let mapped = map_loop(lp);
        let ccw = mapped.is_ccw();
        if let Some(observer) = observe.as_mut() {
            observer(index, mapped.segs.len(), if hole { ccw } else { !ccw });
        }
        // Exactly Loop2::ccw's clone/reversal sequence, including >=0 at zero and false at NaN.
        let canonical = if ccw { mapped.clone() } else { mapped.reversed() };
        if hole { canonical.reversed() } else { canonical }
    };
    Region2 { outer: oriented(&r.outer, 0, false), holes: r.holes.iter().enumerate().map(|(i, h)| oriented(h, i + 1, true)).collect() }
}

/// Each segment through `map`, a rigid map of the plane (mirrored or not), still running the way
/// it ran: where a mirror turns a counterclockwise arc clockwise, it stays so (`rigid_region`
/// turns whole loops back counterclockwise; a segment ordered along keeps its own direction).
pub(crate) fn rigid_seg(map: impl Fn(Vec2) -> Vec2) -> impl Fn(&Seg2) -> Seg2 {
    let (o, ex, ey) = (map(Vec2::new(0.0, 0.0)), map(Vec2::new(1.0, 0.0)), map(Vec2::new(0.0, 1.0)));
    let (ax, ay) = (ex - o, ey - o);
    let mirrored = ax.cross(ay) < 0.0;
    let rot = ax.y.det_atan2(ax.x);
    move |sg: &Seg2| match *sg {
        Seg2::Line { a, b } => Seg2::Line { a: map(a), b: map(b) },
        Seg2::Arc { center, radius, start, sweep } if mirrored => Seg2::Arc { center: map(center), radius, start: rot - start, sweep: -sweep },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: map(center), radius, start: rot + start, sweep },
        other => other.map_controls(&map),
    }
}

/// A line across a roll in a sheet's flat, along its rulings, as a bend has its tangent and
/// center lines: where the roll starts, where it ends, or its middle; `panel` is the roll's.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RollLine {
    pub panel: usize,
    pub kind: RollEdge,
    pub start: Vec2,
    pub end: Vec2,
}

/// A roll of a sheet's flat, as a bend has its row: its number among the rolls, its panel, its
/// inside radius (none for a cone, whose radius runs along it), how far it turns (degrees), its
/// length along its rulings and how wide it lies in the flat.
#[derive(Clone, Debug, PartialEq)]
pub struct RollInfo {
    pub index: usize,
    pub panel: usize,
    pub radius: Option<f64>,
    pub angle_deg: f64,
    pub length: f64,
    pub width: f64,
}

/// Which of a roll's lines a [`RollLine`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RollEdge {
    Start,
    End,
    Middle,
}

impl RollEdge {
    /// Its name, as `sheet.flat_pattern` gives it.
    pub fn name(self) -> &'static str {
        match self {
            RollEdge::Start => "start",
            RollEdge::End => "end",
            RollEdge::Middle => "middle",
        }
    }
}

/// A bend in a sheet's flat: its zone, its center line, how far it turns (radians), its inside
/// radius, whether it turns toward the material, and the zone's width.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SurfaceBendLine {
    pub zone: Region2,
    pub start: Vec2,
    pub end: Vec2,
    pub angle: f64,
    pub radius: f64,
    pub up: bool,
    pub allowance: f64,
    /// The bend's own K-factor, where it unfolds by another than the sheet's (#32315).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub k_factor: Option<f64>,
    /// The tabs the cuts leave of its zone: they ride flat with a panel, and the bend's line
    /// stops at them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<Region2>,
    /// The bend's joint in the sheet.
    #[serde(default)]
    pub joint: usize,
}

/// A piece of a contour flange's profile pushed out along its plane's normal (see
/// [`SurfaceSheet::contour`]): its panel's surface, where the panel's frame lies, the panel's
/// region in its chart, the piece's way along the profile at its start and at its end (unit, in
/// space), and where the joints at its start and at its end run in the panel's chart, each from
/// where it starts to where it ends.
struct Pushed {
    surface: Surface,
    place: Rigid3,
    region: Region2,
    ways: [Vec3; 2],
    ends: [[Vec2; 2]; 2],
}

impl Pushed {
    /// Whether the piece is a roll: a circular arc's panel is a cylinder, a line's a plane.
    fn roll(&self) -> bool {
        matches!(self.surface, Surface::Cylinder { .. })
    }
}

/// Piece `seg` of a contour flange's profile in `plane` pushed out `width` along the plane's
/// normal, the piece as drawn the sheet's surface and its material on the right of the travel (on
/// the left when `flip`); the joints at its ends run from the height `z0` above the plane to `z1`.
/// A line's panel is a plane, and a circular arc's a roll keeping the arc's own radius. A piece on
/// any other curve, the sketch curve `id`, is refused: its panel would be free-form, and a
/// free-form panel's flat has no closed form (#15743).
fn pushed(plane: &Plane, seg: &Seg2, id: &str, width: f64, flip: bool, (z0, z1): (f64, f64)) -> Result<Pushed> {
    let normal = plane.normal();
    // The chart's rectangle from `lo` to `hi`, counterclockwise.
    let rect =
        |lo: Vec2, hi: Vec2| Region2 { outer: Loop2::polygon(&[lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]).ccw(), holes: Vec::new() };
    // A height above the plane as a plane's chart has it across the profile: up the normal, or
    // flipped down it from the far side, so that the chart's `u x v` points to the material. (The
    // same map takes the chart's coordinate back to the height.)
    let across = |z: f64| if flip { width - z } else { z };
    let ways = [plane.dir_to_world(seg.start_tangent()), plane.dir_to_world(seg.end_tangent())];
    match *seg {
        Seg2::Line { a, b } => {
            let (a, b) = (plane.to_world(a), plane.to_world(b));
            let d = (b - a).normalized().ok_or_else(|| DocError::Invalid("a zero-length line in the contour".into()))?;
            // The frame's z toward the material: right of the travel (d x n), or left when flipped.
            let (origin, y) = if flip { (a + normal * width, normal * -1.0) } else { (a, normal) };
            let place = Rigid3::frame(origin, d, y).ok_or_else(|| DocError::Invalid("a contour line has no frame".into()))?;
            let len = a.dist(b);
            let at = |x: f64| [Vec2::new(x, across(z0)), Vec2::new(x, across(z1))];
            Ok(Pushed { surface: Surface::Plane, place, region: rect(Vec2::ZERO, Vec2::new(len, width)), ways: [d, d], ends: [at(0.0), at(len)] })
        }
        Seg2::Arc { center, radius, start, sweep } => {
            // The material lies outside the arc where it is on the right of a counterclockwise
            // travel or on the left of a clockwise one, and the drawn arc is the roll's inside;
            // otherwise it lies inside, and the drawn arc is the roll's outside.
            let inward = (sweep < 0.0) != flip;
            // The roll's axis is the normal through the arc's center, its chart the length along
            // it and the angle round it from the plane's x, toward its y where the material lies
            // inward and toward -y where it lies outward (see `Surface::Cylinder`).
            let place =
                Rigid3::frame(plane.to_world(center), plane.x, plane.y).ok_or_else(|| DocError::Invalid("a contour arc has no frame".into()))?;
            let turned = |angle: f64| if inward { angle } else { -angle };
            let (v0, v1) = (turned(start), turned(start + sweep));
            let at = |v: f64| [Vec2::new(z0, v), Vec2::new(z1, v)];
            Ok(Pushed {
                surface: Surface::Cylinder { radius, material_inward: inward },
                place,
                region: rect(Vec2::new(0.0, v0.min(v1)), Vec2::new(width, v0.max(v1))),
                ways,
                ends: [at(v0), at(v1)],
            })
        }
        Seg2::Cubic { .. } | Seg2::Conic { .. } | Seg2::Bezier { .. } => Err(free_form_contour(id)),
    }
}

/// A contour flange's surfaces `segs` (each drawn on the sketch curve beside it in `curves`) with
/// each bend drawn in taken out: an arc between two lines, running on into both (within
/// `SMOOTH`), whose inside radius is short of `ROLL_FROM` of the rule's thickness `t` and which
/// turns no more than `DRAWN_BEND_TURNS`. Those two lines run on to where they meet, the bend's
/// virtual sharp, as Convert bends a cylinder modelled between two planes, and the arc and its
/// curve go (#34077). Its material lies on the
/// right of the travel, or the left when `flip`, so the arc's inside is the drawn arc where the
/// material lies outside it, and the thickness in from it where the material lies inside (as
/// `pushed` reads it). Any other arc stays, a roll that keeps its radius. Also each arc taken
/// out: its sketch curve, its inside radius and how far it turns (radians).
#[allow(clippy::type_complexity)]
fn drawn_bends(segs: &[Seg2], curves: &[(String, String)], t: f64, flip: bool) -> (Vec<Seg2>, Vec<(String, String)>, Vec<(String, f64, f64)>) {
    let mut out: Vec<Seg2> = Vec::with_capacity(segs.len());
    let mut kept = Vec::with_capacity(segs.len());
    let mut drawn = Vec::new();
    // Where the line after an arc taken out starts: the virtual sharp.
    let mut from: Option<Vec2> = None;
    for (i, (seg, curve)) in segs.iter().zip(curves).enumerate() {
        let seg = match (*seg, from.take()) {
            (Seg2::Line { b, .. }, Some(a)) => Seg2::Line { a, b },
            (seg, _) => seg,
        };
        if let Seg2::Arc { radius, sweep, .. } = seg
            && let (Some(&before @ Seg2::Line { a, .. }), Some(after)) = (out.last(), segs.get(i + 1))
        {
            let inside = if (sweep < 0.0) != flip { radius - t } else { radius };
            if (0.0..ROLL_FROM * t).contains(&inside)
                && sweep.abs() <= DRAWN_BEND_TURNS + SMOOTH
                && let Some(sharp) = cad_geom::loop_corner::round_sharp(&before, &seg, after, SMOOTH)
            {
                if let Some(last) = out.last_mut() {
                    *last = Seg2::Line { a, b: sharp };
                }
                from = Some(sharp);
                drawn.push((curve.0.clone(), inside, sweep.abs()));
                continue;
            }
        }
        out.push(seg);
        kept.push(curve.clone());
    }
    (out, kept, drawn)
}

/// What a contour flange says of a bend drawn in as the arc `id`, `inside` its inside radius and `turn`
/// how far it turns (radians): the radius it bends at instead, `rule`'s (the sheet rule's, or the one
/// typed for the flange), and how far along each side the bend starts from where the arc did,
/// (`inside` - that radius) x tan(`turn` / 2). Nothing where the arc was drawn at that radius: the
/// part is as drawn.
fn drawn_bend_note(id: &str, inside: f64, turn: f64, rule: &ConvertRule) -> Option<String> {
    let moved = (inside - rule.bend_radius) * (turn / 2.0).det_tan();
    if moved.abs() < 5e-4 {
        return None;
    }
    let way = if moved > 0.0 { "nearer the corner" } else { "farther from the corner" };
    let look = if moved.abs() > rule.thickness { ", more than the sheet is thick: check that the part still fits" } else { "" };
    Some(format!(
        "the arc `{id}`, inside R {inside:.3}, is a bend drawn in: it bends at R {:.3}, so on each side the bend starts {:.3} mm {way} than drawn{look}",
        rule.bend_radius,
        moved.abs()
    ))
}

/// The surfaces of a contour flange's profile `segs` drawn `depth` into the material from the
/// face the surfaces are (see [`SurfaceSheet::contour`]), through the kernel's
/// [`solidcraft_feature_sheet_metal::offset_contour`]: each line shifted, each arc's radius changed, end to
/// end again, the material on the right of the travel or on the left when `flip`. Its refusals
/// are worded here.
fn offset_profile(segs: &[Seg2], depth: f64, thickness: f64, flip: bool) -> Result<Vec<Seg2>> {
    use solidcraft_feature_sheet_metal::ContourRefusal as R;
    solidcraft_feature_sheet_metal::offset_contour(segs, depth, thickness, flip, SMOOTH).map_err(|why| {
        DocError::Invalid(
            match why {
                R::ZeroLength => "a zero-length curve in the contour",
                R::TurnsBack => "a contour flange turns back on itself",
                R::CornersMiss => "the shifted curves at a sharp corner of a contour flange do not meet",
                R::LineTooShort => "a contour line is shorter than its shifted corners",
                R::RadiusTooSmall => "a contour arc's radius is no larger than the sheet is thick",
                R::ArcTooShort => "a contour arc is shorter than its shifted corners",
            }
            .into(),
        )
    })
}

/// Why no contour flange is made along the sketch curve `id`, neither a line nor a circular arc:
/// its panel would be free-form, and a free-form panel's flat has no closed form (#15743).
pub(crate) fn free_form_contour(id: &str) -> DocError {
    DocError::Invalid(format!(
        "not supported yet: a contour flange along `{id}`, neither a line nor a circular arc: a free-form panel's flat has no closed form (#15743)"
    ))
}

/// What a sheet says of a countersink that reaches a bend: it is a panel's, and a bend has no
/// place for its cone.
pub(crate) const COUNTERSINK_IN_BEND: &str = "a countersink reaches into a bend zone: not supported yet";

/// Whether the opening `circle` of a countersink, in the flat, reaches a bend's zone or a tab of
/// one, of the flat's `pieces`.
pub(crate) fn reaches_bend(circle: &Loop2, pieces: &[(Piece, Region2)]) -> bool {
    pieces.iter().any(|(piece, region)| matches!(piece, Piece::Zone(_) | Piece::Tab(..)) && !crate::sheet_surface::loop_clear_of(circle, region))
}

impl SurfaceSheet {
    /// Read only the sidecar captured with this exact current source region.
    pub(crate) fn panel_origins(&self, i: usize) -> RegionOrigins {
        let Some(panel) = self.sheet.panels.get(i) else { return RegionOrigins::default() };
        let Some(boundary) = self.converted_boundaries.get(&panel.name).filter(|b| b.region == panel.region) else {
            return RegionOrigins::default();
        };
        if !charge_sources(&mut FlatWork::new(), boundary.origins.outer.iter().chain(boundary.origins.holes.iter().flatten()), 1, false) {
            return RegionOrigins::default();
        }
        boundary.origins.clone()
    }

    /// Capture a known parent map at the same event that installs a panel's geometry.
    pub(crate) fn remember_panel_origins(&mut self, i: usize, origins: RegionOrigins) {
        if let Some(panel) = self.sheet.panels.get(i) {
            let mut observer = FlatWork::new();
            let mut known = false;
            'source: for lp in std::iter::once(&origins.outer).chain(&origins.holes) {
                if !observer.charge_history(Some(1)) {
                    self.converted_boundaries.remove(&panel.name);
                    return;
                }
                for tag in lp {
                    if !observer.charge_history(Some(1)) {
                        self.converted_boundaries.remove(&panel.name);
                        return;
                    }
                    if tag.as_ref().is_some_and(|source| !source.is_empty()) {
                        known = true;
                        break 'source;
                    }
                }
            }
            if !known {
                self.converted_boundaries.remove(&panel.name);
                return;
            }
            let cost = (|| {
                let mut count = 0usize;
                for lp in std::iter::once(&panel.region.outer).chain(&panel.region.holes) {
                    count = count.checked_add(lp.segs.len())?;
                }
                count.checked_mul(std::mem::size_of::<Seg2>())?.checked_add((panel.region.holes.len() + 1).checked_mul(std::mem::size_of::<Loop2>())?)
            })();
            if observer.charge_history(cost) && charge_sources(&mut observer, origins.outer.iter().chain(origins.holes.iter().flatten()), 1, false) {
                self.converted_boundaries.insert(panel.name.clone(), ConvertedBoundary { region: panel.region.clone(), origins });
            } else {
                self.converted_boundaries.remove(&panel.name);
            }
        }
    }

    pub(crate) fn set_panel_region(&mut self, i: usize, region: Region2, origins: RegionOrigins) -> Result<()> {
        let count = self.sheet.panels.len();
        let panel = self.sheet.panels.get_mut(i).ok_or(DocError::Missing { what: "panel", index: i, count })?;
        panel.region = region;
        self.remember_panel_origins(i, origins);
        Ok(())
    }

    pub(crate) fn panel_origin_seeds(&self) -> Vec<RegionOrigins> {
        (0..self.sheet.panels.len()).map(|i| self.panel_origins(i)).collect()
    }

    /// A converted body's sheet as the model keeps it, for the body `body` under the rule `rule`,
    /// and its folded solid. `feature` is the Convert, and `names` the model's names for the faces
    /// of the body it converted, by their places in it: each panel's key is the Convert's and the
    /// name of the face the panel was (`F2/F1:+z`), never the face's place in the body, which an
    /// edit before the Convert can change (#7990; see [`PanelMade::Converted`]).
    pub fn converted(body: &str, rule: &str, c: &SurfaceConversion, feature: u64, names: &[String]) -> Result<(SurfaceSheet, Body)> {
        let mut recipes = Vec::with_capacity(c.sheet.panels.len());
        let mut keyed = c.sheet.clone();
        for (panel, face) in keyed.panels.iter_mut().zip(&c.faces) {
            let name = names
                .get(*face)
                .filter(|n| !n.is_empty())
                .ok_or_else(|| DocError::Invalid(format!("a face of `{body}` has no name to key its panel by")))?;
            panel.name = format!("F{feature}/{name}");
            recipes.push((panel.name.clone(), PanelMade::Converted { feature, face: *face }));
        }
        // The flat lies where the conversion's development laid it out (see `made_flat`).
        let placed: Vec<Option<Rigid3>> = c.places.iter().copied().map(Some).collect();
        let flat = made_flat(&c.sheet, &placed).ok_or_else(|| DocError::Invalid("the converted body gives the sheet no flat face".into()))?;
        let mut sheet = SurfaceSheet {
            body: body.into(),
            rule: rule.into(),
            sheet: keyed,
            places: placed,
            flat,
            held: None,
            unfolded: false,
            thickness: c.thickness,
            k_factor: c.sheet.k_factor,
            regions: Vec::new(),
            bends: Vec::new(),
            rolls: 0,
            roll_lines: Vec::new(),
            reliefs: c.reliefs,
            corner_reliefs: Vec::new(),
            bend_reliefs: Vec::new(),
            torn: Vec::new(),
            junctions: Vec::new(),
            kept_ends: c.kept_ends.clone(),
            leaning: Vec::new(),
            slits: Vec::new(),
            junction_tears: Vec::new(),
            notes: c.notes.clone(),
            doubled: None,
            // The engravings Convert keeps; Recognize reads a body's own once it is built.
            recesses: c.recesses.clone(),
            countersinks: Vec::new(),
            pockets: Vec::new(),
            loose: Vec::new(),
            labels: Vec::new(),
            seam_drills: c.seam_drills.clone(),
            bores: Vec::new(),
            altered_by: None,
            kept_as_saved: None,
            scaled: None,
            side_moved: false,
            frames: Vec::new(),
            perforations: Vec::new(),
            perforation_joints: Vec::new(),
            hardware: Vec::new(),
            sketch_curves: Vec::new(),
            converted_boundaries: BTreeMap::new(),
            parts: Vec::new(),
            mirror_join: None,
            recipes,
            holes: Vec::new(),
            beads: Vec::new(),
            panel_clearance: c.panel_clearance,
        };
        for (i, source) in c.origins.iter().enumerate() {
            sheet.remember_panel_origins(i, source.clone());
        }
        let pieces = &c.pieces()?.geometry;
        // A flange on a hole's edge must lie clear in the hole when laid flat, as `build` checks.
        let cuts = crate::sheet_surface::refuse_overlaps(&c.sheet, &[], &c.development, pieces, &mut FlatWork::new())?;
        sheet.laid_out(&c.development, pieces, c.flat()?)?;
        sheet.cut_along(cuts);
        let (solid, parts, frames) = c.parted_solid(&sheet)?;
        sheet.parts = parts;
        sheet.frames = frames;
        Ok((sheet, solid))
    }

    /// A sheet of one flat panel, `region` in `plane`, its material the rule's thickness along the
    /// plane's normal (a base flange), and its folded body. The sheet's surface is its top, the
    /// face a thickness along the normal, its material below it, as a plate thickened from its top
    /// has it: flanges rise from it.
    /// `feature` is the base flange, whose sketch's lines `curves` are: the panel's key is its own
    /// (see [`PanelMade::Sketch`]).
    #[allow(clippy::too_many_arguments)]
    pub fn base(
        body: &str,
        rule_name: &str,
        rule: &ConvertRule,
        plane: Plane,
        region: Region2,
        curves: &[(String, Vec2, Vec2)],
        feature: u64,
    ) -> Result<(SurfaceSheet, Body)> {
        let top = plane.origin + plane.normal() * rule.thickness;
        let place = Rigid3::frame(top, plane.x, plane.y * -1.0).ok_or_else(|| DocError::Invalid("the sketch's plane has no frame".into()))?;
        // The top's chart runs y the other way: the same outline, mirrored in it (exactly; free-form
        // curves through their control points).
        let f = |p: Vec2| Vec2::new(p.x, -p.y);
        let mirror = |l: &Loop2| {
            let segs = l
                .segs
                .iter()
                .map(|s| match *s {
                    Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: f(center), radius, start: -start, sweep: -sweep },
                    other => other.map_controls(f),
                })
                .collect();
            Loop2 { segs }
        };
        let region = Region2 { outer: mirror(&region.outer).ccw(), holes: region.holes.iter().map(|h| mirror(h).ccw().reversed()).collect() };
        let made = PanelMade::Sketch { feature };
        let panel = Panel { name: format!("F{feature}"), surface: Surface::Plane, region };
        // The panel's own sketch lines.
        let curves = curves.iter().map(|(id, a, b)| (panel.name.clone(), id.clone(), f(*a), f(*b))).collect();
        let recipes = vec![(panel.name.clone(), made)];
        Self::made(body, rule_name, rule, vec![panel], vec![Some(place)], Vec::new(), curves, recipes)
    }

    /// A sheet from an open profile pushed out along its plane's normal (a contour flange): `segs`
    /// in `plane`, end to end, the face of the sheet, its material on the right of the travel (or
    /// the left when `flip`), `width` along the plane's normal. Each piece of the profile is a
    /// panel on its own surface (see `pushed`): a line's a plane, a circular arc's a roll that
    /// keeps the arc's own radius; a piece on any other curve is refused, as a free-form panel's
    /// flat has no closed form (#15743). An arc between two lines whose inside radius is short of
    /// `ROLL_FROM` thicknesses, turning at most `DRAWN_BEND_TURNS`, is no panel but a bend drawn in:
    /// the lines run on to their virtual sharp, which bends as any other (see `drawn_bends`), and
    /// the notes returned say so, one for each such arc drawn at another radius than `rule`'s.
    /// Where two pieces meet, the sheet runs on across a seam where their ways there are one,
    /// within `SMOOTH` as Convert reads a body's faces; anywhere else it bends at the rule's
    /// radius, the corner its virtual sharp, and a line shorter than the bends at its ends need is
    /// refused, naming it. Its other edges, the profile's two long edges and its two ends, are
    /// free. And its folded body, built as every sheet is (see [`SurfaceSheet::build`]).
    /// `feature` is the contour flange, `curves` the
    /// sketch curve each piece was drawn on and the piece's key: the curve's id, with the piece's
    /// place on it where it was drawn in several (`s3.2`); each panel's key is the feature's and
    /// its piece's (see [`PanelMade::Contour`]).
    ///
    /// `depth` is how far into the material the drawn profile lies from the face the sheet's
    /// surfaces are (0 on that face, half the thickness through the middle, the thickness on the
    /// other face): each surface lies that far from the profile on the side away from the
    /// material, so a drawn line's panel is the line shifted, a drawn arc's roll has its radius
    /// less or more by it, and the virtual sharp of two lines is where their shifted lines meet,
    /// while the bends' setbacks follow from the surfaces. `symmetric` takes `width` each way
    /// across the plane, twice the width in all.
    #[allow(clippy::too_many_arguments)]
    pub fn contour(
        body: &str,
        rule_name: &str,
        rule: &ConvertRule,
        plane: &Plane,
        segs: &[Seg2],
        width: f64,
        depth: f64,
        symmetric: bool,
        flip: bool,
        feature: u64,
        curves: &[(String, String)],
    ) -> Result<(SurfaceSheet, Body, Vec<String>)> {
        if segs.is_empty() {
            return err("a contour flange needs an open profile");
        }
        if curves.len() != segs.len() {
            return err("a contour flange's curves and its profile differ");
        }
        // A profile that ends where it starts, as near as its curves are read to meet end to end
        // (see `contour_profile`), is closed.
        if let (Some(first), Some(last)) = (segs.first(), segs.last())
            && first.start().dist(last.end()) <= 1e-5
        {
            return err("a contour flange needs an open profile");
        }
        // Two pieces that meet anywhere but where one runs on into the next would put the sheet's
        // material where it has some already.
        for (i, a) in segs.iter().enumerate() {
            if segs
                .iter()
                .skip(i + 2)
                .any(|b| !solidcraft_feature_sheet_metal::crossings(std::slice::from_ref(a), std::slice::from_ref(b)).is_empty())
            {
                return err("a contour flange's profile crosses itself");
            }
        }
        if !(depth.is_finite() && depth >= 0.0 && depth <= rule.thickness) {
            return err("the contour flange's profile lies outside the sheet's thickness");
        }
        // A line shorter than its bends need would have them run through each other: the layout takes
        // each bend's band off the line's panel by itself and leaves nothing of it, and the part
        // built then no longer follows the sketch (#44468).
        let too_short = |segs: &[Seg2], curves: &[(String, String)], depth: f64, measured: &str| {
            let short = solidcraft_feature_sheet_metal::contour_line_too_short(segs, depth, rule.thickness, rule.bend_radius, flip, SMOOTH)?;
            let line = curves.get(short.at).map_or("", |(c, _)| c.as_str());
            Some(DocError::Invalid(if short.needed.is_infinite() {
                format!("the contour line after `{line}` runs straight back along it: no bend joins them")
            } else {
                format!(
                    "the contour line `{line}`{measured} is {} mm long, but the bends at its ends need {} mm",
                    crate::eval::show_mm(short.length),
                    crate::eval::show_mm(short.needed)
                )
            }))
        };
        let short_as_drawn = too_short(segs, curves, depth, "");
        let segs = match offset_profile(segs, depth, rule.thickness, flip) {
            Ok(segs) => segs,
            Err(e) => return Err(short_as_drawn.unwrap_or(e)),
        };
        // An arc drawn between two lines, short of `ROLL_FROM` thicknesses inside, is a bend drawn
        // in (#34077): the lines run on to their virtual sharp and bend there at the rule's radius,
        // as Convert bends a cylinder modelled between two planes, so a contour comes out as its
        // walls converted would. Any other arc is a roll that keeps its radius, and so is one that
        // turns past `DRAWN_BEND_TURNS`, which Convert still bends.
        let (segs, curves, drawn_in) = drawn_bends(&segs, curves, rule.thickness, flip);
        let (segs, curves) = (&*segs, &*curves);
        // Beside a bend drawn in, a line has the room up to the virtual sharp, and that bend needs
        // its share of it: the lines are measured as they bend, on the sheet's face.
        let short = if drawn_in.is_empty() { short_as_drawn } else { too_short(segs, curves, 0.0, ", measured to the sharp corners of its bends,") };
        if let Some(e) = short {
            return Err(e);
        }
        // A symmetric flange runs `width` each way across the plane: from a plane a width back.
        let back = Plane { origin: plane.origin - plane.normal() * width, x: plane.x, y: plane.y };
        let (plane, width) = if symmetric { (&back, width * 2.0) } else { (plane, width) };
        let normal = plane.normal();
        let side = if flip { -1.0 } else { 1.0 };
        // Where a joint between two pieces runs, as heights above the plane: up its normal, or
        // down it when flipped, so that the material of the piece before it lies on its left.
        let heights = if flip { (width, 0.0) } else { (0.0, width) };
        let pieces: Vec<Pushed> = segs.iter().zip(curves).map(|(s, (id, _))| pushed(plane, s, id, width, flip, heights)).collect::<Result<_>>()?;
        let mut joints = Vec::with_capacity(pieces.len().saturating_sub(1));
        for (i, pair) in pieces.windows(2).enumerate() {
            let [a, b] = pair else { continue };
            // How far the profile turns where the two meet, from their own ways there.
            let (da, db) = (a.ways[1], b.ways[0]);
            let angle = da.cross(db).len().det_atan2(da.dot(db));
            // A roll's edge cannot take a bend (the develop lays out no bend on one), so an arc
            // that does not run on into the curve beside it is refused here, naming the arc: the
            // sheet would bend on the edge of the roll.
            if angle > SMOOTH && (a.roll() || b.roll()) {
                let id = if a.roll() { curves.get(i) } else { curves.get(i + 1) }.map_or("", |(c, _)| c.as_str());
                return err(format!(
                    "not supported yet: the arc `{id}` is not tangent to the curve beside it: make it tangent, or draw a line there for a bend (#15576)"
                ));
            }
            // The joint on each panel, as its chart has it, from where it starts.
            let anchor = |panel: usize, [from, to]: [Vec2; 2]| (to - from).normalized().map(|dir| Anchor { panel, origin: from, dir });
            let (Some(on_a), Some(on_b)) = (anchor(i, a.ends[1]), anchor(i + 1, b.ends[0])) else {
                return err("the contour flange distance must be positive");
            };
            let kind = if angle <= SMOOTH {
                // The pieces run on into each other: the sheet does too.
                JointKind::Seam
            } else {
                // The material of the piece before the corner lies on the right of its travel, or
                // on its left when flipped.
                let toward = da.cross(normal) * side;
                JointKind::Bend(Bend {
                    angle,
                    radius: rule.bend_radius,
                    toward_material: db.dot(toward) > 0.0,
                    datum: Datum::Sharp,
                    length: width,
                    ends: ZoneEnds { near: (0.0, width), far: (0.0, width) },
                    tails: (Tail::Keep, Tail::Keep),
                    relief: (Relief::None, Relief::None),
                    k_factor: None,
                    keeps_overhang: [[false; 2]; 2],
                })
            };
            joints.push(Joint { a: on_a, b: on_b, kind });
        }
        let mut panels = Vec::with_capacity(pieces.len());
        let mut places = Vec::with_capacity(pieces.len());
        let mut recipes = Vec::with_capacity(pieces.len());
        for (piece, (curve, key)) in pieces.into_iter().zip(curves) {
            let name = format!("F{feature}/{key}");
            recipes.push((name.clone(), PanelMade::Contour { feature, curve: curve.clone() }));
            panels.push(Panel { name, surface: piece.surface, region: piece.region });
            places.push(Some(piece.place));
        }
        let (sheet, solid) = Self::made(body, rule_name, rule, panels, places, joints, Vec::new(), recipes)?;
        let notes = drawn_in.iter().filter_map(|(id, inside, turn)| drawn_bend_note(id, *inside, *turn, rule)).collect();
        Ok((sheet, solid, notes))
    }

    /// A sheet of `panels`, each where `places` puts it, joined by `joints`, under the rule, and
    /// its folded body; `sketch_curves` and `recipes` as [`SurfaceSheet`] keeps them.
    #[allow(clippy::too_many_arguments)]
    fn made(
        body: &str,
        rule_name: &str,
        rule: &ConvertRule,
        panels: Vec<Panel>,
        places: Vec<Option<Rigid3>>,
        joints: Vec<Joint>,
        sketch_curves: Vec<(String, String, Vec2, Vec2)>,
        recipes: Vec<(String, PanelMade)>,
    ) -> Result<(SurfaceSheet, Body)> {
        let model = Sheet { thickness: rule.thickness, k_factor: rule.k_factor, panels, joints, corners: Vec::new(), cuts: Vec::new() };
        // The flat lies where the maker placed its largest flat panel (see `made_flat`).
        let flat = made_flat(&model, &places).ok_or_else(|| DocError::Invalid("the sheet's maker gives it no flat panel".into()))?;
        let mut sheet = SurfaceSheet {
            body: body.into(),
            rule: rule_name.into(),
            sheet: model,
            places,
            flat,
            held: None,
            unfolded: false,
            thickness: rule.thickness,
            k_factor: rule.k_factor,
            regions: Vec::new(),
            bends: Vec::new(),
            rolls: 0,
            roll_lines: Vec::new(),
            reliefs: Reliefs::of(rule),
            corner_reliefs: Vec::new(),
            bend_reliefs: Vec::new(),
            torn: Vec::new(),
            junctions: Vec::new(),
            kept_ends: Vec::new(),
            leaning: Vec::new(),
            slits: Vec::new(),
            junction_tears: Vec::new(),
            notes: Vec::new(),
            doubled: None,
            recesses: Vec::new(),
            countersinks: Vec::new(),
            pockets: Vec::new(),
            loose: Vec::new(),
            labels: Vec::new(),
            seam_drills: Vec::new(),
            bores: Vec::new(),
            altered_by: None,
            kept_as_saved: None,
            scaled: None,
            side_moved: false,
            frames: Vec::new(),
            perforations: Vec::new(),
            perforation_joints: Vec::new(),
            hardware: Vec::new(),
            sketch_curves,
            converted_boundaries: BTreeMap::new(),
            parts: Vec::new(),
            mirror_join: None,
            recipes,
            holes: Vec::new(),
            beads: Vec::new(),
            panel_clearance: false,
        };
        let solid = sheet.build()?;
        Ok((sheet, solid))
    }

    /// Hole centres of a perforation field in the flat: a grid continuous over the developed flat,
    /// margin clear of its edges, its cut-outs and the zones of the bends the sheet had when the
    /// field was made (see [`crate::sheet::perforation_grid`]). A bend made after the field runs
    /// through it, as a press brake bends perforated stock.
    pub fn perforation_holes(&self, p: &crate::sheet::SheetPerforation) -> Vec<Vec2> {
        let before = self.perforation_joints.iter().find(|(f, _)| *f == p.feature).map_or(0, |(_, n)| *n);
        let zones: Vec<Region2> = self.bends.iter().filter(|b| b.joint < before).map(|b| b.zone.clone()).collect();
        crate::sheet::perforation_grid(&self.regions, &zones, p)
    }

    /// Every hole of the sheet's perforation fields in the flat, field by field, as its centre and
    /// radius: what the flat pattern's DXF and a drawing's flat pattern view draw of a sheet as it is
    /// read ([`Self::shown`]), whether its fields are cut into the solid or not.
    pub fn perforation_circles(&self) -> Vec<(Vec2, f64)> {
        self.perforations.iter().flat_map(|p| self.perforation_holes(p).into_iter().map(|c| (c, p.diameter / 2.0))).collect()
    }

    /// Says that the body is kept as saved (see `kept_as_saved`), for what can't work on it.
    pub fn kept_note(&self) -> String {
        format!("`{}` is kept as it was saved, and this version builds it differently from its sheet metal features", self.body)
    }

    /// Why a sheet metal feature can't change the body kept as saved (see `kept_as_saved`).
    pub fn kept_refusal(&self) -> String {
        format!("{}, which would lose the shape as saved: choose Use Rebuilt Body first", self.kept_note())
    }

    /// Whether the flat describes the body: refused while a feature the sheet can't hold changed
    /// it (see `altered_by`).
    pub fn flat_matches_body(&self) -> Result<()> {
        match &self.altered_by {
            None => Ok(()),
            Some(_) if self.kept_as_saved.is_some() => Err(DocError::Invalid(format!(
                "{}, so the flat pattern, DXF and bend table would not match the part: Use Rebuilt Body gives this version's body, with its flat pattern",
                self.kept_note()
            ))),
            Some(feature) => Err(DocError::Invalid(format!(
                "not supported yet: the flat pattern of `{}` can't include {feature}, which changed the body after its sheet metal features, so the flat pattern, DXF and bend table would not match the part; remove or suppress {feature}, or make that shape with sheet metal features",
                self.body
            ))),
        }
    }

    /// `measured`, the B-rep's measure of this sheet's body, with the holes its perforation fields
    /// leave out of the body taken off where the sheet lies now (folded, or laid out flat): a
    /// cylinder through a flat panel, or bent with a bend made after its field (see
    /// [`crate::sheet_surface_perforation`]). `placement` maps the sheet's geometry into the
    /// measurement's frame. The bounds and the topology stay as measured.
    pub fn correct_perforation_properties(&self, measured: &mut solidcraft_kernel::BodyMeasure, placement: &crate::Mat) -> Result<()> {
        let (mut removed, mut area_delta, mut moment_delta) = (0.0, 0.0, Vec3::ZERO);
        self.visit_perforation_holes(placement, |center, volume, area, _| {
            removed += volume;
            area_delta += area;
            // From the measured centre, so that a far placement keeps its digits.
            moment_delta += (measured.centroid - center) * volume;
        })?;
        if removed == 0.0 {
            return Ok(());
        }
        let volume = measured.volume - removed;
        let area = measured.area + area_delta;
        let centroid = measured.centroid + moment_delta / volume;
        if !(volume.is_finite() && volume > 0.0 && area.is_finite() && area >= 0.0 && centroid.is_finite()) {
            return Err(DocError::Invalid(format!("invalid perforation physical properties for `{}`", self.body)));
        }
        measured.volume = volume;
        measured.area = area;
        measured.centroid = centroid;
        Ok(())
    }

    /// `measured`, the mass properties of this sheet's body at unit density (its inertia about
    /// its centroid), with the same holes taken off as [`Self::correct_perforation_properties`]
    /// takes.
    pub fn correct_perforation_mass_properties(&self, measured: &mut solidcraft_geom::MassProperties, placement: &crate::Mat) -> Result<()> {
        use solidcraft_geom::inertia;
        let (mut removed, mut moment_delta, mut removed_inertia) = (0.0, Vec3::ZERO, [[0.0; 3]; 3]);
        self.visit_perforation_holes(placement, |center, volume, _, own| {
            let delta = measured.centroid - center;
            removed += volume;
            moment_delta += delta * volume;
            let about_center = inertia::shifted(&own, volume, delta);
            for (row, hole) in removed_inertia.iter_mut().zip(about_center) {
                for (value, h) in row.iter_mut().zip(hole) {
                    *value += h;
                }
            }
        })?;
        if removed == 0.0 {
            return Ok(());
        }
        let volume = measured.volume - removed;
        let delta = moment_delta / volume;
        let centroid = measured.centroid + delta;
        let mut tensor = measured.inertia;
        for (row, hole) in tensor.iter_mut().zip(removed_inertia) {
            for (value, h) in row.iter_mut().zip(hole) {
                *value -= h;
            }
        }
        // From the old centre to the new one: the parallel-axis term taken back.
        let tensor = inertia::shifted(&tensor, -volume, delta);
        if !(volume.is_finite() && volume > 0.0 && centroid.is_finite() && tensor.iter().flatten().all(|v| v.is_finite())) {
            return Err(DocError::Invalid(format!("invalid perforation inertia for `{}`", self.body)));
        }
        measured.volume = volume;
        measured.centroid = centroid;
        measured.inertia = tensor;
        Ok(())
    }

    /// Each hole of the perforation fields as what it takes out of the body (see
    /// [`crate::sheet_surface_perforation`]), in the frame `placement` maps the sheet into: its
    /// centroid, volume, the area its walls add to the body's faces less the area it opens in
    /// them, and its inertia about its centroid at unit density. Refused: a placement that scales
    /// or shears, and the holes `hole_masses` refuses.
    fn visit_perforation_holes(
        &self,
        placement: &crate::Mat,
        mut visit: impl FnMut(Vec3, f64, f64, solidcraft_geom::inertia::Tensor3),
    ) -> Result<()> {
        if self.perforations.is_empty() {
            return Ok(());
        }
        if placement.iter().flatten().any(|v| !v.is_finite()) {
            return Err(DocError::Invalid(format!("invalid perforation physical properties for `{}`", self.body)));
        }
        let [x, y, z] = [0, 1, 2].map(|i| Vec3::new(placement[i][0], placement[i][1], placement[i][2]));
        let rigid = placement[0][3] == 0.0
            && placement[1][3] == 0.0
            && placement[2][3] == 0.0
            && placement[3][3] == 1.0
            && [x, y, z].iter().all(|a| (a.dot(*a) - 1.0).abs() < 1e-9)
            && x.dot(y).abs() < 1e-9
            && x.dot(z).abs() < 1e-9
            && y.dot(z).abs() < 1e-9;
        if !rigid {
            return Err(DocError::Invalid("not supported yet: perforation physical properties under scale or shear".into()));
        }
        let rotation = [0, 1, 2].map(|r| [0, 1, 2].map(|c| placement[c][r]));
        for hole in crate::sheet_surface_perforation::hole_masses(self)? {
            visit(
                crate::apply_point(placement, hole.centroid),
                hole.volume,
                hole.area,
                solidcraft_geom::inertia::transformed(&hole.inertia, &rotation),
            );
        }
        Ok(())
    }

    /// The sheet with its flat as a flat pattern is read: seen from the sheet's surface, the side
    /// its up bends rise to. The panels' charts face the material, so the flat they lay out is
    /// that view mirrored; here its regions, bends, roll lines, pockets and perforation outlines
    /// are mirrored back (a base flange's flat is its sketch's outline as drawn). A bend row runs
    /// along the bend with the material of the panel the bend was made on (the joint's `a` panel)
    /// on the left of its direction, as the flat is read: the anchors keep that material on their
    /// left in the chart, and the mirror flips handedness, so each bend's centre line is turned
    /// round here.
    pub fn shown(&self) -> SurfaceSheet {
        let f = |p: Vec2| Vec2::new(p.x, -p.y);
        let r = |g: &Region2| rigid_region(g, f);
        let mut out = self.clone();
        out.mirror_join = None;
        out.regions = self.regions.iter().map(r).collect();
        out.slits = self.slits.iter().map(|[a, b]| [f(*a), f(*b)]).collect();
        for b in &mut out.bends {
            b.zone = r(&b.zone);
            // Turned round with the mirror: the material of the panel the bend was made on (the
            // joint's `a` panel) stays on its left.
            (b.start, b.end) = (f(b.end), f(b.start));
            b.tabs = b.tabs.iter().map(r).collect();
        }
        for l in &mut out.roll_lines {
            (l.start, l.end) = (f(l.start), f(l.end));
        }
        for p in &mut out.pockets {
            p.region = r(&p.region);
        }
        for p in &mut out.perforations {
            if let Some(o) = &mut p.outline {
                *o = o.iter().map(r).collect();
            }
        }
        out.labels = self.labels.iter().map(r).collect();
        for h in &mut out.hardware {
            h.center = f(h.center);
        }
        out
    }

    /// Whether keeping the picked point removes another anchor in the same connected piece.
    /// Only such unfolds need to discard a cache made before fixed points selected an anchor.
    pub(crate) fn has_competing_flat_anchors(&self, flat: &Rigid3, held: Vec2) -> bool {
        flat_anchors(&self.sheet, &self.places, flat, None).len() > flat_anchors(&self.sheet, &self.places, flat, Some(held)).len()
    }

    /// The sheet laid out flat, from its flat (see [`flat_anchors`]): what every feature reads its
    /// flat pattern and its pieces from.
    pub fn develop(&self) -> std::result::Result<Development, solidcraft_feature_sheet_metal::DevelopError> {
        develop(&self.sheet, &flat_anchors(&self.sheet, &self.places, &self.flat, self.held))
    }

    /// Each panel's frame in space as the sheet folds now: [`SurfaceSheet::places`], with the
    /// panels later features added placed where their joints fold them.
    pub fn folded_places(&self) -> crate::Result<Vec<Option<Rigid3>>> {
        let dev = self.develop().map_err(|e| crate::DocError::Invalid(e.to_string()))?;
        Ok(fold_onto(&self.sheet, &dev, &self.places)?.places)
    }

    /// Each of [`Self::bend_infos`] where the sheet folds it now (see [`crate::sheet::FoldedBend`]):
    /// the middle of its line wrapped onto the sheet's own fold, so no folding is worked out
    /// twice. A bend the fold does not place is left out.
    pub fn folded_bends(&self) -> crate::Result<Vec<crate::sheet::FoldedBend>> {
        let dev = self.develop().map_err(|e| crate::DocError::Invalid(e.to_string()))?;
        let fold = fold_onto(&self.sheet, &dev, &self.places)?;
        Ok(self
            .bend_infos()
            .into_iter()
            .filter_map(|info| {
                let joint = self.bends.get(info.index.checked_sub(1)?)?.joint;
                let bent = fold.bends.get(joint).copied().flatten()?;
                let at = bent.point(info.start.lerp(info.end, 0.5), 0.0);
                Some(crate::sheet::FoldedBend { info, at, axis: bent.axis() })
            })
            .collect())
    }

    /// `regions` of a plane parallel to a flat panel, seen through it along the plane's normal,
    /// in the flat: through the panel nearest the plane of those that hold the first region's
    /// inner point (of two as near, the one with more material, then the first by name: never by
    /// the panels' order). None where no panel does. Laid flat, the plane is read straight onto
    /// the flat, whatever the regions lie on: a panel, a bend or a roll.
    pub fn flat_of(&self, plane: &Plane, regions: &[Region2]) -> Option<Vec<Region2>> {
        let normal = plane.normal();
        let parallel = |z: Vec3| z.cross(normal).len() <= 1e-6;
        if self.unfolded {
            if !parallel(self.flat.z) {
                return None;
            }
            let inv = self.flat.inverse();
            let map = |p: Vec2| {
                let q = inv.point(plane.to_world(p));
                Vec2::new(q.x, q.y)
            };
            return Some(regions.iter().map(|r| rigid_region(r, map)).collect());
        }
        let dev = self.develop().ok()?;
        let frames = crate::sheet_surface_cuts::frames(self, &dev).ok()?;
        let first = regions.first()?.interior_point();
        let chart = |frame: &Rigid3, p: Vec2| {
            let q = frame.inverse().point(plane.to_world(p));
            Vec2::new(q.x, q.y)
        };
        // Each panel that holds the point: how far its face lies from the plane, and where.
        let mut best: Option<(f64, &Panel, Rigid2, Rigid3)> = None;
        for (i, (panel, frame)) in self.sheet.panels.iter().zip(&frames).enumerate() {
            let (Surface::Plane, Some(frame), Some(Some(at))) = (&panel.surface, frame, dev.placements.get(i)) else { continue };
            if !parallel(frame.z) || !crate::sheet_surface_cuts::holds(&panel.region.outer, chart(frame, first)) {
                continue;
            }
            let d = (frame.shift - plane.origin).dot(normal).abs();
            let nearer = best.as_ref().is_none_or(|(e, other, ..)| {
                d.total_cmp(e).then_with(|| other.region.area().total_cmp(&panel.region.area())).then_with(|| panel.name.cmp(&other.name)).is_lt()
            });
            if nearer {
                best = Some((d, panel, *at, *frame));
            }
        }
        let (_, _, at, frame) = best?;
        Some(regions.iter().map(|r| rigid_region(r, |p| at.point(chart(&frame, p)))).collect())
    }

    /// A perforation field's outline in the flat: closed `regions` of a sketch in `plane`, read
    /// through each flat panel whose face or other face the plane lies in, clipped to that panel
    /// (an outline on one face never reaches the next panel in the flat). Refused when the plane
    /// lies on no panel's face.
    pub fn perforation_outline(&self, plane: &Plane, regions: &[Region2]) -> Result<Vec<Region2>> {
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let frames = crate::sheet_surface_cuts::frames(self, &dev)?;
        let pieces = crate::sheet_surface::pieces(&dev, &[], &[], &mut crate::sheet::FlatWork::new())?.geometry;
        let t = self.thickness;
        let mut out = Vec::new();
        let mut found = false;
        for (i, (panel, frame)) in self.sheet.panels.iter().zip(&frames).enumerate() {
            let (Surface::Plane, Some(frame), Some(Some(at))) = (&panel.surface, frame, dev.placements.get(i)) else { continue };
            let z = (plane.origin - frame.shift).dot(frame.z);
            if frame.z.cross(plane.normal()).len() > 1e-6 || !(-1e-6..=t + 1e-6).contains(&z) {
                continue;
            }
            found = true;
            let inv = frame.inverse();
            let map = |p: Vec2| {
                let q = inv.point(plane.to_world(p));
                at.point(Vec2::new(q.x, q.y))
            };
            let mapped: Vec<Region2> = regions.iter().map(|r| rigid_region(r, map)).collect();
            // The panel's material in the flat, short of its bends.
            let own: Vec<Region2> =
                pieces.iter().filter(|(p, _)| matches!(p, crate::sheet_surface::Piece::Panel(k) if *k == i)).map(|(_, r)| r.clone()).collect();
            out.extend(solidcraft_kernel::planar_regions_boolean(&own, &mapped, solidcraft_kernel::BoolOp::Intersect, 1e-9)?);
        }
        if !found {
            return err("the perforation's outline sketch must lie on a face of the sheet");
        }
        Ok(out)
    }

    /// Each roll of the flat (see [`RollInfo`]), from its lines: its length is its middle line's
    /// reach, its width how far its start and end lines lie apart.
    pub fn roll_infos(&self) -> Vec<RollInfo> {
        let t = self.sheet.thickness;
        let mut out = Vec::new();
        for (i, p) in self.sheet.panels.iter().enumerate() {
            let radius = match p.surface {
                Surface::Cylinder { radius, material_inward } => Some(if material_inward { radius - t } else { radius }),
                Surface::Cone { .. } => None,
                Surface::Plane => continue,
            };
            let lines = |kind: RollEdge| self.roll_lines.iter().filter(move |l| l.panel == i && l.kind == kind);
            let Some(d) = lines(RollEdge::Middle).next().and_then(|l| (l.end - l.start).normalized()) else { continue };
            let along: Vec<f64> = lines(RollEdge::Middle).flat_map(|l| [l.start.dot(d), l.end.dot(d)]).collect();
            let length = along.iter().copied().fold(f64::NEG_INFINITY, f64::max) - along.iter().copied().fold(f64::INFINITY, f64::min);
            let across = |kind: RollEdge| lines(kind).next().map(|l| l.start.lerp(l.end, 0.5).dot(d.perp()));
            let (Some(a), Some(b)) = (across(RollEdge::Start), across(RollEdge::End)) else { continue };
            let bounds = crate::sheet_surface_cuts::loop_box(&p.region.outer);
            let (lo, hi) = (bounds.min.y, bounds.max.y);
            out.push(RollInfo { index: out.len() + 1, panel: i, radius, angle_deg: (hi - lo).to_degrees(), length, width: (a - b).abs() });
        }
        out
    }

    /// The sheet as the body it was converted from has it, `own` thick and its modelled bends
    /// at the radii `modelled` gives (joint, inside radius), not the rule's: what to read the
    /// body's own engravings against.
    pub fn as_modelled(&self, own: f64, modelled: &[(usize, f64)]) -> SurfaceSheet {
        let mut out = self.clone();
        out.mirror_join = None;
        out.sheet.thickness = own;
        for (j, r) in modelled {
            if let Some(Joint { kind: JointKind::Bend(b), .. }) = out.sheet.joints.get_mut(*j) {
                b.radius = *r;
            }
        }
        out
    }

    /// Lays the sheet out again after a change to it, and builds its body: the folded sheet, or
    /// its flat while it is unfolded.
    pub fn build(&mut self) -> Result<Body> {
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let tol = ring_tol(&dev);
        if let Some(m) = dev.loops.iter().find(|m| !ring_closes(m.distance, m.angle, tol)) {
            let panel = self.sheet.joints.get(m.joint).map_or(0, |j| j.a.panel);
            let name = self.sheet.panels.get(panel).map_or("", |p| p.name.as_str());
            return err(format!("the sheet closes a ring of bends and seams at {name}: cut one of the ring's joints open"));
        }
        self.settle(&dev)?;
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let unrelieved = self.unrelieved(&dev)?;
        self.notes.extend(unrelieved);
        let mut work = FlatWork::new();
        let keep_origins = charge_sources(
            &mut work,
            self.converted_boundaries.values().flat_map(|b| b.origins.outer.iter().chain(b.origins.holes.iter().flatten())),
            1,
            false,
        );
        let seeds = if keep_origins { self.panel_origin_seeds() } else { Vec::new() };
        let pieces = crate::sheet_surface::pieces(&dev, &seeds, &self.sheet.joints, &mut work)?;
        let Regions { geometry: pieces, origins: piece_origins } = pieces;
        // A flange on a hole's edge must lie clear in the hole when laid flat.
        let cuts = crate::sheet_surface::refuse_overlaps(&self.sheet, &self.junctions, &dev, &pieces, &mut work)?;
        let regions = crate::sheet_surface::join_pieces(&pieces, &mut work)?;
        let over = crate::sheet_surface::lies_over_itself(&dev, &pieces, &regions);
        self.check_countersinks(&dev, &pieces)?;
        // An edit can enlarge a hole without replacing the original cut in
        // sheet.cuts. Replay its drill only while some of its rim survives.
        self.seam_drills.retain(|d| {
            let Some(Some(place)) = dev.placements.get(d.panel) else { return false };
            let circle = (place.point(d.center), d.radius);
            regions
                .iter()
                .flat_map(Region2::loops)
                .flat_map(|l| &l.segs)
                .any(|s| matches!(s, Seg2::Arc { center, radius, .. } if solidcraft_kernel::affine::same_circle((*center, *radius), circle, 1e-9)))
        });
        self.laid_out(&dev, &pieces, regions)?;
        self.cut_along(cuts);
        // The loose pieces lie in the flat where their panels do.
        let loose: Vec<Region2> =
            self.loose.iter().filter_map(|l| dev.placements.get(l.panel).copied().flatten().map(|at| at.region(&l.region))).collect();
        self.regions.extend(loose);
        // A field cut into the solid makes the sheet lay out the holes of every field below: count them on the flat first, so a field over the limit
        // is refused before one hole is laid out.
        if self.perforations.iter().any(|p| p.model) && self.perforations.iter().any(|p| crate::sheet::perforation_over_limit(&self.regions, p)) {
            return err(crate::sheet::perforation_too_many());
        }
        // Each panel's frame: folded, or laid flat in the sheet's flat (see `SurfaceSheet::flat`).
        let (folded, frames) = if self.unfolded {
            let base = self.flat;
            (None, dev.placements.iter().map(|p| p.map(|r| crate::sheet_surface_cuts::lift(&base, &r))).collect::<Vec<_>>())
        } else {
            let folded = fold_onto(&self.sheet, &dev, &self.places)?;
            let frames = folded.places.clone();
            (Some(folded), frames)
        };
        let stock = if self.unfolded { None } else { drill_stock(&dev, &seeds, &self.sheet.joints, &self.seam_drills, &mut work)? };
        let (pieces, piece_origins, drills) = match stock {
            Some((stock, drills)) => (stock.geometry, stock.origins, drills),
            None => (pieces, piece_origins, Vec::new()),
        };
        // A flat that lies over itself is built as asked where it can be, with a note; where the
        // solid's faces can't be joined for it, the note is why.
        self.doubled = over.as_ref().map(|over| over.area);
        let over = over.map(|over| {
            // On a flat panel; a rolled one's frame doesn't say where its flat's points are.
            let flat_panel = |p: usize| self.sheet.panels.get(p).is_some_and(|x| x.surface == Surface::Plane);
            let places: Vec<String> = over
                .near
                .iter()
                .filter(|(_, panel)| flat_panel(*panel))
                .filter_map(|&(q, panel)| {
                    let (flat, frame) = (dev.placements.get(panel).copied().flatten()?, frames.get(panel).copied().flatten()?);
                    Some(at(frame.point(flat.inverse().point(q).extend(0.0))))
                })
                .collect();
            // Every place while they are few: a feature that doubles a second corner names it too.
            const NAMED: usize = 4;
            let place = match places.as_slice() {
                [] => String::new(),
                [one] => format!(" near {one}"),
                [few @ .., last] if places.len() <= NAMED => format!(" near {} and {last}", few.join(", ")),
                many => format!(" near {} and {} more", many.iter().take(NAMED).cloned().collect::<Vec<_>>().join(", "), many.len() - NAMED),
            };
            format!(
                "{}{place}, {:.3} mm² of it: no flat piece folds into this part, so make a flange there shorter or set it back further",
                crate::LIES_OVER_ITSELF,
                over.area
            )
        });
        // Only a failed join: a run that was stopped, or broke inside the kernel, says nothing of
        // the part, and any other refusal has a reason of its own.
        let refused = |e: DocError| match (&over, &e) {
            (_, DocError::Kernel(KernelError::Stopped(_) | KernelError::Internal(_))) => e,
            (Some(over), DocError::Kernel(_)) => DocError::Invalid(over.clone()),
            _ => e,
        };
        let (solid_pieces, solid_origins) = if self.countersinks.is_empty() {
            (pieces, piece_origins)
        } else {
            let pieces = self.solid_pieces_for_countersinks(&dev, &pieces, &piece_origins, &mut work)?;
            (pieces.geometry, pieces.origins)
        };
        let namer = crate::sheet::FaceNamer::new(&self.sheet, &dev, &solid_pieces, &self.sketch_curves, &self.recipes, &self.beads);
        // What the builder made each face for, in the order it makes them: each face's name from
        // the builder is its place in that order, read back below.
        let made = std::cell::RefCell::new(Vec::new());
        let keep = |p, r| keep_role(&made, p, r);
        // The holes of perforations cut into the solid (#732), clear of the beads' footprints: the
        // same laid flat as folded, so a sheet laid flat with beads is folded for where they are.
        let modelled = |fold: Option<&Fold>| {
            let footprints = match fold {
                _ if self.beads.is_empty() || !self.perforations.iter().any(|p| p.model) => Vec::new(),
                Some(fold) => crate::sheet_surface_bead::footprints(self, fold)?,
                None => crate::sheet_surface_bead::footprints(self, &fold_onto(&self.sheet, &dev, &self.places)?)?,
            };
            crate::sheet_surface_perforation::modelled_holes(self, &dev, &footprints)
        };
        let (mut body, mut keys) = match &folded {
            Some(folded) => {
                let forms = crate::sheet_surface_bead::forms(self, &solid_pieces, folded)?;
                let holes = modelled(Some(folded))?;
                crate::sheet_surface_fold::lapped_solid(
                    &self.sheet,
                    &dev,
                    folded,
                    self.thickness,
                    PieceSource { geometry: &solid_pieces, origins: &solid_origins },
                    &forms,
                    &holes,
                    &mut work,
                    &keep,
                )
                .map_err(refused)?
            }
            // Laid flat in the sheet's flat: the same faces, so the flat's are the folded
            // sheet's (#7990), and the same holes cut into the solid.
            None => crate::sheet_surface_fold::solid_flat(
                &dev,
                self.flat,
                self.thickness,
                PieceSource { geometry: &solid_pieces, origins: &solid_origins },
                &modelled(None)?,
                &mut work,
                &keep,
            )
            .map_err(refused)?,
        };
        let made = made.into_inner();
        // Each loose piece where its panel is.
        for l in &self.loose {
            let frame = frames.get(l.panel).copied().flatten().ok_or_else(|| DocError::Invalid("a loose piece's panel has no place".into()))?;
            let plane = Plane::new(frame.shift, frame.x, frame.y).ok_or_else(|| DocError::Invalid("a loose piece's panel has no plane".into()))?;
            let piece = solidcraft_kernel::extrude_planar_regions(&plane, std::slice::from_ref(&l.region), 0.0, self.thickness)?;
            body = solidcraft_kernel::boolean(&body, &piece, solidcraft_kernel::BoolOp::Union)?
                .ok_or_else(|| DocError::Invalid("a loose piece".into()))?;
            keys = crate::sheet::carried(&keys, &body);
        }
        let (body, keys) = self.recessed_named(body, keys, &frames)?;
        let (body, keys) = self.countersunk_named(body, keys, &frames)?;
        let (body, keys) = drill_seams(&drills, body, keys, &made, &frames)?;
        // What each face was made for, and a panel's cap's sketch frame (the flat pattern's).
        let names: Vec<Option<BuiltSheetFace>> = keys
            .iter()
            .map(|k| {
                built_role(&made, k).cloned().map(|(p, r)| {
                    let frame = match (p, &r) {
                        (crate::sheet_surface::Piece::Panel(i), crate::sheet::FaceRole::Cap { surface, .. }) => {
                            frames.get(i).copied().flatten().and_then(|f| cap_frame(&dev, f, i, *surface, self.thickness))
                        }
                        _ => None,
                    };
                    (namer.part(p, r, &self.holes), frame)
                })
            })
            .collect();
        let (body, names) = self.bored(body, names, &frames)?;
        self.notes.extend(over);
        self.parts = crate::sheet::ranked(names.iter().map(|n| n.as_ref().and_then(|n| n.0.clone())).collect());
        self.frames = names.into_iter().map(|n| n.and_then(|n| n.1)).collect();
        Ok(body)
    }

    /// Depth slack (mm) within which a countersink is treated as reaching the far face cleanly,
    /// shared by flat-hole omission and the 3D cone cut so the exit circle and flat bore agree.
    const FULL_COUNTERSINK_TOL: f64 = 1e-6;

    /// Refuses any countersink whose outer cone circle reaches into a bend zone or panel trim
    /// (for example after adding a flange or widening a bend radius).
    fn check_countersinks(&self, dev: &Development, pieces: &[(Piece, Region2)]) -> Result<()> {
        for cs in &self.countersinks {
            let Some(place) = dev.placements.get(cs.panel).copied().flatten() else { continue };
            let circle = Loop2::circle(place.point(cs.center), cs.outer_radius);
            if reaches_bend(&circle, pieces) {
                return Err(DocError::Invalid(COUNTERSINK_IN_BEND.into()));
            }
            for tr in dev.trims.iter().filter(|tr| tr.panel == cs.panel) {
                if !crate::sheet_surface::loop_clear_of(&circle, &tr.region) {
                    return Err(DocError::Invalid(COUNTERSINK_IN_BEND.into()));
                }
            }
        }
        Ok(())
    }

    /// `pieces` adjusted for building the 3D solid before [`Self::countersunk_named`] cuts the
    /// cones: omits standalone exit circles of full-thickness countersinks, and fills back any
    /// opposing-cone breakthrough opening (less non-full circular bores) so the two cones cut
    /// through solid metal cleanly without a zero-height vertical wall along their intersection.
    /// The flat pattern keeps the exact through-opening from `pieces`.
    fn solid_pieces_for_countersinks(
        &self,
        dev: &Development,
        pieces: &[(Piece, Region2)],
        origins: &[RegionOrigins],
        work: &mut FlatWork,
    ) -> Result<Pieces> {
        let copy_sources = |source: Option<&RegionOrigins>, work: &mut FlatWork| {
            let Some(source) = source else { return RegionOrigins::default() };
            let overhead = source
                .holes
                .len()
                .checked_mul(std::mem::size_of::<Vec<Option<Vec<ConvertedEdge>>>>())
                .and_then(|n| n.checked_add(std::mem::size_of::<RegionOrigins>()));
            if work.charge_history(overhead) && charge_sources(work, source.outer.iter().chain(source.holes.iter().flatten()), 1, false) {
                source.clone()
            } else {
                RegionOrigins::default()
            }
        };
        let t = self.thickness;
        let tol = 1e-7;
        let mut by_panel: BTreeMap<usize, Vec<&crate::Countersink>> = BTreeMap::new();
        for cs in &self.countersinks {
            by_panel.entry(cs.panel).or_default().push(cs);
        }
        let mut edits: BTreeMap<usize, (Vec<(Vec2, f64)>, Vec<Region2>)> = BTreeMap::new();
        for (panel, list) in by_panel {
            let Some(place) = dev.placements.get(panel).copied().flatten() else { continue };
            let full: Vec<(Vec2, f64)> = list
                .iter()
                .filter(|c| c.head_clearance + c.depth >= t - Self::FULL_COUNTERSINK_TOL)
                .map(|c| (place.point(c.center), c.inner_radius()))
                .collect();
            let has_near = list.iter().any(|c| !c.far);
            let has_far = list.iter().any(|c| c.far);
            let mut patch: Vec<Region2> = Vec::new();
            if has_near && has_far {
                let owned: Vec<crate::Countersink> = list.iter().map(|c| (*c).clone()).collect();
                let breakthrough = crate::sheet_surface_cuts::opposing_breakthrough(&owned, t, tol).map_err(DocError::Invalid)?;
                if !breakthrough.is_empty() {
                    let non_full_bores: Vec<Region2> = list
                        .iter()
                        .filter(|c| c.head_clearance + c.depth < t - Self::FULL_COUNTERSINK_TOL && c.inner_radius() > 1e-6)
                        .map(|c| Region2 { outer: Loop2::circle(c.center, c.inner_radius()), holes: Vec::new() })
                        .collect();
                    let mut patch_local = breakthrough;
                    for bore in &non_full_bores {
                        if patch_local.is_empty() {
                            break;
                        }
                        patch_local =
                            solidcraft_kernel::planar_regions_boolean(&patch_local, std::slice::from_ref(bore), solidcraft_kernel::BoolOp::Cut, tol)?;
                    }
                    patch.extend(patch_local.iter().map(|r| place.region(r)));
                    // If a full-thickness countersink merged with the breakthrough opening, its
                    // exit hole is no longer a standalone circle: include its disc in the patch.
                    for c in list.iter().filter(|c| c.head_clearance + c.depth >= t - Self::FULL_COUNTERSINK_TOL && c.inner_radius() > 1e-6) {
                        patch.push(Region2 { outer: Loop2::circle(place.point(c.center), c.inner_radius()), holes: Vec::new() });
                    }
                }
            }
            if !full.is_empty() || !patch.is_empty() {
                edits.insert(panel, (full, patch));
            }
        }
        if edits.is_empty() {
            return Ok(Regions { geometry: pieces.to_vec(), origins: origins.iter().map(|source| copy_sources(Some(source), work)).collect() });
        }
        let is_matching_circle = |lp: &Loop2, want_center: Vec2, want_radius: f64| -> bool {
            let Some(Seg2::Arc { sweep: first_sweep, .. }) = lp.segs.first() else { return false };
            let mut total = 0.0;
            for seg in &lp.segs {
                let Seg2::Arc { center, radius, sweep, .. } = *seg else { return false };
                if center.dist(want_center) > 1e-3 || (radius - want_radius).abs() > 1e-3 || sweep.signum() != first_sweep.signum() {
                    return false;
                }
                total += sweep;
            }
            (total.abs() - std::f64::consts::TAU).abs() < 1e-6
        };
        let mut out = Vec::with_capacity(pieces.len());
        let mut out_origins = Vec::new();
        for (ri, (piece, region)) in pieces.iter().enumerate() {
            let mut source = copy_sources(origins.get(ri), work);
            let Piece::Panel(p) = *piece else {
                out.push((*piece, region.clone()));
                out_origins.push(source);
                continue;
            };
            let Some((full, patch)) = edits.get(&p) else {
                out.push((*piece, region.clone()));
                out_origins.push(source);
                continue;
            };
            let holes = if full.is_empty() {
                region.holes.clone()
            } else {
                let mut kept = Vec::new();
                let holes = region
                    .holes
                    .iter()
                    .filter(|h| {
                        let keep = !full.iter().any(|(c, r)| is_matching_circle(h, *c, *r));
                        kept.push(keep);
                        keep
                    })
                    .cloned()
                    .collect();
                source.holes = source.holes.into_iter().zip(kept).filter_map(|(tags, keep)| keep.then_some(tags)).collect();
                holes
            };
            let cur = Region2 { outer: region.outer.clone(), holes };
            if patch.is_empty() {
                out.push((*piece, cur));
                out_origins.push(source);
                continue;
            }
            let outer_only = Region2 { outer: cur.outer.clone(), holes: Vec::new() };
            let outer_source = RegionOrigins {
                outer: if charge_sources(work, source.outer.iter(), 1, false) { source.outer.clone() } else { Vec::new() },
                holes: Vec::new(),
            };
            let mut cur_vec = vec![cur];
            let mut cur_origins = vec![source];
            for pr in patch {
                let clipped = solidcraft_kernel::planar_regions_boolean_with_history(
                    std::slice::from_ref(pr),
                    std::slice::from_ref(&outer_only),
                    solidcraft_kernel::BoolOp::Intersect,
                    tol,
                )?;
                let clipped = crate::sheet_surface::compose_regions(clipped, &[RegionOrigins::default()], std::slice::from_ref(&outer_source), work);
                if !clipped.geometry.is_empty() {
                    let joined =
                        solidcraft_kernel::planar_regions_boolean_with_history(&cur_vec, &clipped.geometry, solidcraft_kernel::BoolOp::Union, tol)?;
                    let joined = crate::sheet_surface::compose_regions(joined, &cur_origins, &clipped.origins, work);
                    cur_vec = joined.geometry;
                    cur_origins = joined.origins;
                }
            }
            out.extend(cur_vec.into_iter().map(|r| (*piece, r)));
            out_origins.extend(cur_origins);
        }
        Ok(Regions { geometry: out, origins: out_origins })
    }

    /// Cut each conical countersink in its panel's frame, carrying the body's face names through
    /// each cut (see [`Self::recessed_named`]).
    fn countersunk_named<T: Clone>(&self, mut body: Body, mut names: Vec<Option<T>>, frames: &[Option<Rigid3>]) -> Result<(Body, Vec<Option<T>>)> {
        let t = self.sheet.thickness;
        for cs in &self.countersinks {
            let frame = frames.get(cs.panel).copied().flatten().ok_or_else(|| DocError::Invalid("a countersunk panel has no place".into()))?;
            let tan_h = cs.half_angle.det_tan();
            if !(tan_h > 0.0 && tan_h.is_finite() && cs.outer_radius > 0.0 && cs.depth > 0.0) {
                continue;
            }
            let hc = cs.head_clearance.max(0.0);
            let avail = (t - hc).max(0.0);
            let full = hc + cs.depth >= t - Self::FULL_COUNTERSINK_TOL;
            let depth = if full { avail } else { cs.depth.min(avail) };
            if depth <= 0.0 {
                continue;
            }
            let r_in = (cs.outer_radius - depth * tan_h).max(0.0);
            // Past the opening face by a hair, as `recessed` does, so no face of the tool lies on
            // the sheet's; above the face the tool stays at `outer_radius` (a cylinder, #5041) so
            // it cuts nothing beside the rim.
            let margin = t * 1e-3 + 2.0 * body.tolerance();
            // When the cone meets a through-hole or exits the far face, run it a little past its
            // inner rim into air so the cone crosses the bore or exits the sheet cleanly rather
            // than ending on an existing edge. Stop at `depth` when a flat floor sits there.
            let end_depth = hc + depth;
            let on_floor = !full
                && self.recesses.iter().any(|r| {
                    r.panel == cs.panel
                        && r.far == cs.far
                        && (r.depth - end_depth).abs() <= 1e-4
                        && crate::sheet_surface_cuts::region_holds(&r.region, cs.center)
                });
            let extra = if full {
                if r_in > 1e-6 { margin.min(0.5 * r_in / tan_h) } else { 0.0 }
            } else if on_floor {
                0.0
            } else {
                let next_floor = self
                    .recesses
                    .iter()
                    .filter(|r| {
                        r.panel == cs.panel
                            && r.far == cs.far
                            && r.depth > end_depth + 1e-4
                            && crate::sheet_surface_cuts::region_holds(&r.region, cs.center)
                    })
                    .map(|r| r.depth)
                    .fold(t, f64::min);
                let max_past = (next_floor - end_depth) * 0.5;
                if r_in > 1e-6 && max_past > 0.0 { ((r_in * 0.1) / tan_h).min(max_past) } else { 0.0 }
            };
            let len = depth + extra;
            let r_end = (cs.outer_radius - len * tan_h).max(0.0);
            let z_rim = 0.0 - hc;
            // Revolve seam turned 0.613 rad off `frame.x` so it never coincides with the vertical
            // edges where `sheet_surface::halved` splits circular hole walls (at 0 and π).
            let (s, c) = 0.613_f64.det_sin_cos();
            let radial = frame.x * c + frame.y * s;
            let up = if cs.far { frame.z } else { -frame.z };
            let origin = frame.point(Vec3::new(cs.center.x, cs.center.y, if cs.far { t } else { 0.0 }));
            let rp = Plane::new(origin, radial, up).ok_or_else(|| DocError::Invalid("a countersunk panel has no plane".into()))?;
            let pts = if r_end > 1e-9 {
                vec![
                    Vec2::new(cs.outer_radius, z_rim),
                    Vec2::new(r_end, z_rim - len),
                    Vec2::new(0.0, z_rim - len),
                    Vec2::new(0.0, margin),
                    Vec2::new(cs.outer_radius, margin),
                ]
            } else {
                vec![Vec2::new(cs.outer_radius, z_rim), Vec2::new(0.0, z_rim - len), Vec2::new(0.0, margin), Vec2::new(cs.outer_radius, margin)]
            };
            let region = Region2 { outer: Loop2::polygon(&pts), holes: Vec::new() };
            let tool = solidcraft_kernel::revolve(&rp, &[region], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU)?
                .pop()
                .ok_or_else(|| DocError::Invalid("a countersink tool could not be built".into()))?;
            body = solidcraft_kernel::boolean(&body, &tool, solidcraft_kernel::BoolOp::Cut)?
                .ok_or_else(|| DocError::Invalid("a countersink takes the whole sheet".into()))?;
            names = crate::sheet::carried(&names, &body);
        }
        Ok((body, names))
    }

    /// [`Self::recessed`], carrying `names`, its faces' names, through each cut.
    fn recessed_named<T: Clone>(&self, body: Body, names: Vec<Option<T>>, frames: &[Option<Rigid3>]) -> Result<(Body, Vec<Option<T>>)> {
        let mut out = (body, names);
        for r in &self.recesses {
            let one = SurfaceSheet { recesses: vec![r.clone()], ..self.clone() };
            let body = one.recessed(out.0, frames)?;
            out.1 = crate::sheet::carried(&out.1, &body);
            out.0 = body;
        }
        Ok(out)
    }

    /// Cut each bore in its panel's frame, keeping the body's face parts and identifying new
    /// faces by the exact cut history and the drill that made them. A bore is its panel's alone:
    /// where it runs out past a slanted rim that a bend was put on later, the bend stays whole
    /// (#41520).
    fn bored(
        &self,
        mut body: Body,
        mut names: Vec<Option<BuiltSheetFace>>,
        frames: &[Option<Rigid3>],
    ) -> Result<(Body, Vec<Option<BuiltSheetFace>>)> {
        for b in &self.bores {
            let frame = frames.get(b.panel).copied().flatten().ok_or_else(|| DocError::Invalid("a bored panel has no place".into()))?;
            let axis = frame.vector(b.axis);
            let base = frame.point(b.base);
            let Some(plane) = axis.normalized().and_then(|a| Plane::new(base, a.any_perp(), a.cross(a.any_perp()))) else { continue };
            let circle = Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), b.radius), holes: Vec::new() };
            let (from, to) = (b.height.min(0.0), b.height.max(0.0));
            let mut tool = solidcraft_kernel::extrude_planar_regions(&plane, std::slice::from_ref(&circle), from, to)?;
            let mut tool_names = match (&b.source, tool.history().filter(|h| h.operands == 0)) {
                (Some(source), Some(history)) => history
                    .faces
                    .iter()
                    .map(|f| {
                        // The planar builder can split the drill's one circle into arcs. All
                        // profile origins of its wall still belong to that one circle.
                        let role = match f.origins.as_slice() {
                            [FaceOrigin::Profile { .. }, rest @ ..] if rest.iter().all(|p| matches!(p, FaceOrigin::Profile { .. })) => {
                                format!("{}:side:0", source.role)
                            }
                            origins => crate::lineage::part_role(origins, &source.role)?,
                        };
                        Some((Some((SheetPart::Drill { feature: source.feature, role }, None)), None))
                    })
                    .collect(),
                _ => Vec::new(),
            };
            for ground in self.ground_of_bends(b) {
                let level = Plane::new(frame.shift, frame.x, frame.y).ok_or_else(|| DocError::Invalid("a bored panel has no plane".into()))?;
                let ground = Region2 { outer: Loop2::polygon(&ground), holes: Vec::new() };
                // Clear of the bore above and below, which lies inside the sheet's thickness.
                let block = solidcraft_kernel::extrude_planar_regions(&level, std::slice::from_ref(&ground), 0.0, self.thickness)?;
                tool = solidcraft_kernel::boolean(&tool, &block, solidcraft_kernel::BoolOp::Cut)?
                    .ok_or_else(|| DocError::Invalid("a bore lies outside its panel".into()))?;
                tool_names = crate::sheet::carried_from(&tool_names, &[], &tool);
            }
            body = solidcraft_kernel::boolean(&body, &tool, solidcraft_kernel::BoolOp::Cut)?
                .ok_or_else(|| DocError::Invalid("a bore takes the whole sheet".into()))?;
            names = crate::sheet::carried_from(&names, &tool_names, &body);
        }
        Ok((body, names))
    }

    /// The ground past the slanted rims bore `b` runs out of that bends on its panel take up, in
    /// the panel's chart (see [`cad_geom::panel_drill::ground_past_rim`]).
    fn ground_of_bends(&self, b: &crate::sheet::SheetBore) -> Vec<[Vec2; 4]> {
        let hair = self.thickness * 1e-2;
        self.sheet
            .joints
            .iter()
            .filter_map(|j| match &j.kind {
                JointKind::Bend(bend) => Some((j, bend.length, bend.setback(self.sheet.thickness))),
                JointKind::Seam | JointKind::Rip(_) => None,
            })
            // The material of the joint's `a` panel lies on the left of its anchor, that of its `b`
            // panel on the right.
            .flat_map(|(j, length, setback)| {
                let ends = |a: &Anchor| [a.origin, a.origin + a.dir * length];
                let [b0, b1] = ends(&j.b);
                [(j.a.panel, ends(&j.a), setback), (j.b.panel, [b1, b0], setback)]
            })
            .filter(|(panel, ..)| *panel == b.panel)
            .filter_map(|(_, line, setback)| cad_geom::panel_drill::ground_past_rim(b.base, b.axis, b.height, b.radius, line, setback, hair))
            .collect()
    }

    /// `body` with the sheet's recesses cut from it, each from its panel where `frames` put it.
    fn recessed(&self, mut body: Body, frames: &[Option<Rigid3>]) -> Result<Body> {
        let t = self.sheet.thickness;
        for r in &self.recesses {
            // Past the face it opens from, a hair, so that no face of the cut lies on the sheet's:
            // a thousandth of the thickness clear of both bodies' tolerances. Within the larger of
            // them two places are one, and the tool's corners, as far off the sheet's edges as the
            // hair, must stay off their balls: twice the body's tolerance covers the tool's own,
            // made at the kernel's (2e-5), no larger. A sheet's body is held to a millionth of
            // its size (1.02e-3 for a 1000 x 200 plate), past a thousandth of a 1 mm thickness
            // (#20769).
            let margin = t * 1e-3 + 2.0 * body.tolerance();
            let frame = frames.get(r.panel).copied().flatten().ok_or_else(|| DocError::Invalid("a recessed panel has no place".into()))?;
            let plane = Plane::new(frame.shift, frame.x, frame.y).ok_or_else(|| DocError::Invalid("a recessed panel has no plane".into()))?;
            let (from, to) = if r.far { (t - r.depth, t + margin) } else { (-margin, r.depth) };
            let tool = solidcraft_kernel::extrude_planar_regions(&plane, std::slice::from_ref(&r.region), from, to)?;
            body = solidcraft_kernel::boolean(&body, &tool, solidcraft_kernel::BoolOp::Cut)?
                .ok_or_else(|| DocError::Invalid("a recess takes the whole sheet".into()))?;
        }
        Ok(body)
    }

    /// Where `dev` cut no bend relief past a bend's end that a panel runs on past, the relief
    /// having no width, and where it cut away a corner of a panel that the bend would have left
    /// loose: a note for each, at the end on that panel's tangent line.
    fn unrelieved(&self, dev: &Development) -> Result<Vec<String>> {
        if dev.unrelieved.is_empty() && dev.trimmed_corners.is_empty() {
            return Ok(Vec::new());
        }
        let places = fold_onto(&self.sheet, dev, &self.places)?.places;
        let t = self.sheet.thickness;
        let mut notes = Vec::new();
        let unrelieved = dev.unrelieved.iter().map(|end| (end, false));
        for (&(j, panel, u), trimmed) in unrelieved.chain(dev.trimmed_corners.iter().map(|end| (end, true))) {
            let Some(Joint { a, b, kind: JointKind::Bend(bend) }) = self.sheet.joints.get(j) else { continue };
            // The `a` panel's material lies left of its anchor, the `b` panel's right.
            let (an, side) = if a.panel == panel { (a, 1.0) } else { (b, -1.0) };
            let c = an.origin + an.dir * u + an.dir.perp() * (side * bend.setback(t));
            let Some(place) = places.get(panel).copied().flatten() else { continue };
            let end = at(place.point(c.extend(0.0)));
            let note = if trimmed {
                format!("the corner past the bend's end at {end} was cut away: the bend leaves nothing to hold it")
            } else {
                format!("no bend relief at {end}: the relief width {:.4} mm leaves nothing to cut", self.reliefs.width)
            };
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
        Ok(notes)
    }

    /// Settles where the sheet's bends end (see [`settle`]), from where its development `dev`
    /// folds its panels.
    pub(crate) fn settle(&mut self, dev: &Development) -> Result<()> {
        let folded = fold_onto(&self.sheet, dev, &self.places)?;
        let places: Vec<Rigid3> =
            folded.places.iter().copied().collect::<Option<_>>().ok_or_else(|| DocError::Invalid("a panel of the sheet has no place".into()))?;
        let reach = dev.panels.iter().flatten().map(|p| crate::sheet_surface_cuts::loop_box(&p.region.outer).size().len()).fold(1.0, f64::max);
        let own = self.corner_reliefs.clone();
        // The bend whose feature comes later in the timeline overrides (never the joints' order,
        // which is when they were made); two bends of one feature ask for the same relief.
        let chosen = move |[x, y]: [usize; 2]| {
            let of = |j: usize| own.iter().find(|(k, ..)| *k == j).copied();
            let later = match (of(x), of(y)) {
                (Some(a), Some(b)) if b.3 > a.3 => Some(b),
                (a, b) => a.or(b),
            };
            later.map(|(_, r, s, _)| (r, s))
        };
        let shapes = self.bend_reliefs.clone();
        let shaped = move |joint: usize| shapes.iter().rev().find(|(j, _)| *j == joint).map(|(_, shape)| *shape);
        let junctions = self.junctions.clone();
        let butt = move |joint: usize, at_end: bool| butts(&junctions, joint, at_end);
        let mut torn = Vec::new();
        let (reliefs, clearance, tol) = (&self.reliefs, self.panel_clearance, (reach * 1e-6).max(1e-6));
        self.notes = settle(&mut self.sheet, &places, reliefs, clearance, &chosen, &shaped, &butt, tol, &at, &mut torn)?;
        self.torn = torn;
        self.settle_leaning()
    }

    /// The bend ends where a profile flange's side leans across the bend, as [`settle`] left them.
    /// The zone's end runs straight in the flat from the bend's end on the panel under the flange
    /// to the place where the side crosses the flange's tangent line, where neither panel runs on
    /// past the end ([`Relief::Taper`]), or where the panel under the flange does and the side
    /// flares over its bend relief by no more than the relief's width ([`Relief::Lean`]). Carried
    /// in square through the sheet ([`Relief::Outline`]), a side drawn from the outer sharp has
    /// already moved along the bend by the inner one, which left a step halfway round a bend that
    /// turns away from the material. Anything else is refused: a corner with another bend or a rip
    /// (a notch or a tear), a tear bend relief, and an end that was not read from the side.
    fn settle_leaning(&mut self) -> Result<()> {
        const WHY: &str = "not supported yet: the flange's profile leans across the bend where its end";
        for &(joint, at_end) in &self.leaning {
            let parted = self.torn.iter().any(|&(j, end, _)| j == joint && end == usize::from(at_end));
            let Some(Joint { kind: JointKind::Bend(bend), .. }) = self.sheet.joints.get_mut(joint) else { continue };
            // How far the side has moved out past the bend's end by the flange's tangent line.
            let outward = if at_end { bend.ends.far.1 - bend.length } else { -bend.ends.far.0 };
            let relief = if at_end { &mut bend.relief.1 } else { &mut bend.relief.0 };
            let (width, depth, round) = match *relief {
                Relief::Outline => {
                    *relief = Relief::Taper;
                    continue;
                }
                Relief::Slot { width, depth } => (width, depth, false),
                Relief::Obround { width, depth } => (width, depth, true),
                Relief::None if !parted => (0.0, 0.0, false),
                _ => {
                    return err(format!(
                        "{WHY} meets another bend, a rip or a tear; draw that side square to the edge out to the bend's tangent line"
                    ));
                }
            };
            if outward.abs() <= 1e-9 {
                return err(format!("{WHY} cannot follow it; draw that side square to the edge out to the bend's tangent line"));
            }
            if outward > width + 1e-9 {
                return err(format!(
                    "{WHY} runs on into the panel under it: it flares {outward:.3} mm past its bend's end, more than the bend relief's width, {width:.3} mm"
                ));
            }
            *relief = Relief::Lean { width, depth, round };
        }
        Ok(())
    }

    /// The bends of the flat as the sheet tools list them, numbered from 1. A bend is listed
    /// where its center line has material that bends: one entry for each stretch the reliefs,
    /// cut-outs and tabs leave of it, all with the bend's number, and none for a bend they take
    /// whole.
    pub fn bend_infos(&self) -> Vec<crate::sheet::BendInfo> {
        let mut out = Vec::new();
        for (i, b) in self.bends.iter().enumerate() {
            let line = [Seg2::Line { a: b.start, b: b.end }];
            let mut cuts: Vec<f64> = vec![0.0, 1.0];
            for r in self.regions.iter().chain(&b.tabs) {
                for l in std::iter::once(&r.outer).chain(&r.holes) {
                    cuts.extend(solidcraft_feature_sheet_metal::crossings(&line, &l.segs).iter().map(|c| c.1));
                }
            }
            cuts.sort_by(f64::total_cmp);
            cuts.dedup_by(|x, y| (*x - *y).abs() <= 1e-12);
            for w in cuts.windows(2) {
                let (u0, u1) = (w[0], w[1]);
                let (start, end) = (b.start.lerp(b.end, u0), b.start.lerp(b.end, u1));
                let mid = start.lerp(end, 0.5);
                let holds_mid = |r: &Region2| crate::sheet_surface_cuts::region_holds(r, mid);
                if start.dist(end) <= 1e-9 || !self.regions.iter().any(holds_mid) || b.tabs.iter().any(holds_mid) {
                    continue;
                }
                out.push(crate::sheet::BendInfo {
                    index: i + 1,
                    angle_deg: b.angle.to_degrees(),
                    radius: b.radius,
                    up: b.up,
                    allowance: b.allowance,
                    k_factor: b.k_factor,
                    length: start.dist(end),
                    start,
                    end,
                });
            }
        }
        out
    }

    /// Cuts the sides of flanges free only where material remains and no earlier slit
    /// (including a tear made by `laid_out`) already parts it.
    fn cut_along(&mut self, cuts: Vec<[Vec2; 2]>) {
        for side in cuts.into_iter().flat_map(|s| in_material(&self.regions, s)) {
            let left = solidcraft_feature_sheet_metal::flat::uncut_stretches(side, &self.slits);
            self.slits.extend(left);
        }
    }

    /// Keeps the flat `regions` of the development `dev` (joined from its `pieces`), with its
    /// bends and their tabs, and rolls and their lines.
    pub(crate) fn laid_out(&mut self, dev: &Development, pieces: &[(Piece, Region2)], regions: Vec<Region2>) -> Result<()> {
        self.bends = dev
            .zones
            .iter()
            .enumerate()
            .filter_map(|(k, z)| {
                let JointKind::Bend(b) = &self.sheet.joints.get(z.joint)?.kind else { return None };
                Some(SurfaceBendLine {
                    zone: z.region.clone(),
                    start: (z.near[0] + z.far[0]) * 0.5,
                    end: (z.near[1] + z.far[1]) * 0.5,
                    angle: b.angle,
                    radius: b.radius,
                    // Up toward the reader of the flat, who sees it from the surface (see
                    // `shown`): away from the material.
                    up: !b.toward_material,
                    allowance: b.allowance(self.sheet.thickness, self.sheet.k_factor),
                    k_factor: b.k_factor,
                    tabs: pieces.iter().filter(|(p, _)| matches!(p, Piece::Tab(t, _) if *t == k)).map(|(_, r)| r.clone()).collect(),
                    joint: z.joint,
                })
            })
            .collect();
        self.regions = regions;
        self.slits = crate::sheet_surface_junction::junction_slits(&self.sheet, dev, &self.junctions, &self.junction_tears)
            .into_iter()
            .chain(tear_slits(&self.sheet, dev, &self.torn, self.reliefs.depth))
            .flat_map(|s| in_material(&self.regions, s))
            .collect();
        self.rolls = self.sheet.panels.iter().filter(|p| p.surface != Surface::Plane).count();
        self.roll_lines =
            if self.rolls > 0 { roll_lines(&self.sheet, &fold_onto(&self.sheet, dev, &self.places)?, &self.regions) } else { Vec::new() };
        self.thickness = self.sheet.thickness;
        self.k_factor = self.sheet.k_factor;
        let t = self.thickness;
        self.pockets = self
            .recesses
            .iter()
            .filter_map(|r| {
                let place = dev.placements.get(r.panel).copied().flatten()?;
                // The sheet's surface is its top (z t), the face one thickness into the material
                // its bottom (z 0), folded or flat: a pocket's side is the face it is on.
                let (z0, z1) = if r.far { (0.0, r.depth) } else { (t - r.depth, t) };
                Some(crate::sheet::SheetPocket { region: place.region(&r.region), z0, z1 })
            })
            .collect();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    /// A convert refused at a joint names the edge by its point and faces and says what to do,
    /// never the joint's index in the sheet (#33844: "joint 69: a rip's edge runs against its
    /// panel's outline").
    #[test]
    fn a_refused_joint_is_named_by_its_edge_and_faces() {
        use solidcraft_feature_sheet_metal::{DevelopError, JointRefusal};
        let old = DevelopError::Joint(69, JointRefusal::RipAgainstOutline).to_string();
        assert_eq!(old, "joint 69: a rip's edge runs against its panel's outline");
        let said = super::refused_joint_words(
            Some("(100.000, 0.000, 20.000)"),
            &["`F1:end`".to_string(), "`F2:side`".to_string()],
            JointRefusal::RipAgainstOutline,
        );
        assert_eq!(
            said,
            "the edge at (100.000, 0.000, 20.000) between `F1:end` and `F2:side` can't be cut open: a rip's edge runs against its \
             panel's outline. To convert the body, pick it as a bend, or skip one of the faces beside it"
        );
        assert!(!said.contains("joint"), "{said}");
        let bend = super::refused_joint_words(Some("(1.000, 2.000, 3.000)"), &[], JointRefusal::BendRange);
        assert!(
            bend.starts_with("the edge at (1.000, 2.000, 3.000) can't be laid flat: ") && bend.ends_with("skip one of the faces beside it"),
            "{bend}"
        );
        let nowhere = super::refused_joint_words(None, &[], JointRefusal::RipOffOutline);
        let one = super::refused_joint_words(None, &["`F3`".to_string()], JointRefusal::RipOffOutline);
        assert!(one.starts_with("the edge on `F3` can't be cut open"), "{one}");
        assert!(nowhere.starts_with("an edge of the sheet can't be cut open"), "{nowhere}");
    }

    /// A plate 100 x 60 x 2 is measured as sheet and a bend point on each of its 12 edges gets that edge's name.
    /// The same plate as a mesh body has no exact faces or edges: it is refused by name, has no
    /// threaded hole to make plain, and none of its bend points gets a name.
    #[test]
    fn a_mesh_body_is_refused_as_sheet_and_its_bend_points_name_no_edge() {
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 2.0)).unwrap();
        let shown = solid.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
        let mesh = solidcraft_kernel::mesh_body(&shown.positions, &shown.triangles).unwrap();
        assert!(mesh.is_mesh());
        let mut state = crate::ModelState::default();
        for (name, body) in [("Plate", solid), ("Mesh", mesh)] {
            state.bodies.push(crate::ModelBody::new(name.into(), body, 1));
        }
        let here = crate::assembly::IDENTITY;
        let measured = |name: &str| super::measure_sheet_body(state.body(name).unwrap(), None, &[], &here);
        assert!((measured("Plate").unwrap().thickness - 2.0).abs() < 1e-9);
        let refused = measured("Mesh").unwrap_err().to_string();
        assert!(refused.contains("a mesh body has no faces to convert"), "{refused}");
        assert!(crate::plain_threaded_holes(&state.body("Mesh").unwrap().body).is_none());
        // The middles of the plate's 12 edges, then the middle of its top, 30 mm from the nearest.
        let mut points = Vec::new();
        for z in [0.0, 2.0] {
            points.extend([(50.0, 0.0), (50.0, 60.0), (0.0, 30.0), (100.0, 30.0)].map(|(x, y)| Vec3::new(x, y, z)));
        }
        points.extend([(0.0, 0.0), (100.0, 0.0), (0.0, 60.0), (100.0, 60.0)].map(|(x, y)| Vec3::new(x, y, 1.0)));
        points.push(Vec3::new(50.0, 30.0, 2.0));
        let mut names = super::bend_edge_names(&state, "Plate", &points);
        assert_eq!(names.pop().as_deref(), Some(""));
        let own: std::collections::BTreeSet<&String> = names.iter().filter(|n| !n.is_empty()).collect();
        assert!(names.len() == 12 && own.len() == 12, "each edge its own name: {names:?}");
        assert_eq!(super::bend_edge_names(&state, "Mesh", &points), vec![""; 13]);
        assert!(super::bend_edge_names(&state, "Gone", &points).is_empty());
    }

    /// The search for modelled threads goes round a plate's wavy side, a freeform face, from its
    /// edges. A body another kernel holds is asked for them, never for its record (#42580).
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_plate_without_a_record_is_searched_for_threads() {
        use crate::midsurface::tests::no_record;
        let wave = [(100.0, 0.0), (104.0, 15.0), (97.0, 30.0), (103.0, 45.0), (100.0, 60.0)].map(|(x, y)| Vec2::new(x, y));
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let mut segs = vec![line((0.0, 0.0), (100.0, 0.0))];
        segs.extend(super::curve_through(&wave));
        segs.extend([line((100.0, 60.0), (0.0, 60.0)), line((0.0, 60.0), (0.0, 0.0))]);
        let outline = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
        let plate = solidcraft_kernel::extrude(&cad_values::Plane::XY, &[outline], 0.0, 2.0).unwrap().remove(0);
        assert!((0..plate.face_count()).any(|f| super::face_surface(&plate, f).is_none()), "no freeform side");
        let held = no_record::hold(&plate);
        assert!(crate::plain_threaded_holes(&plate).is_none() && crate::plain_threaded_holes(&held).is_none());
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", solidcraft_kernel::record_reads().sites);

        // A plate 60 x 25 x 3 with an M4 thread cut in a hole through it. The thread is found from
        // the edges its faces share, and its faces are the same for a body another kernel holds.
        use crate::{Document, FeatureKind, Model, Operation, dir_expr, point_expr};
        let mut doc = Document::new("threaded plate");
        let plate = FeatureKind::Box {
            corner: point_expr(Vec3::ZERO),
            length: "60".into(),
            width: "25".into(),
            height: "3".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        let drill = FeatureKind::Cylinder {
            base: point_expr(Vec3::new(30.0, 12.5, -1.0)),
            axis: dir_expr(Vec3::Z),
            radius: "1.65".into(),
            height: "5".into(),
            operation: Operation::Cut,
            references: Vec::new(),
        };
        let mut thread = crate::eval::cost_tests::marking(Vec3::new(31.65, 12.5, 1.5));
        if let FeatureKind::Thread { designation, modeled, .. } = &mut thread {
            (*designation, *modeled) = (Some("M4".into()), true);
        }
        for kind in [plate, drill, thread] {
            doc.add_feature(kind, None).unwrap();
        }
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
        let threaded = model.state().bodies[0].body.clone();
        let held = crate::sheet_surface_shadow::tests::sampled_once::hold(&threaded, true);
        let (own, other) = (crate::plain_threaded_holes(&threaded).unwrap(), crate::plain_threaded_holes(&held).unwrap());
        // Six sides and one plain hole.
        assert_eq!((own.0.face_count(), other.0.face_count()), (7, 7));
        assert_eq!(own.1, other.1);
    }

    /// A plate 100 x 60 x 2 with a pocket 20 x 10, 0.5 deep, in its top. Recognize reads it as one
    /// panel with a recess, and Convert keeps the pocket as an engraving where its floor and walls
    /// are picked: both find it from the loops of the top. A body another kernel holds that has no
    /// record to give reads the same (#42580).
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_pocket_is_read_in_a_plate_without_a_record() {
        use solidcraft_geom::Region2Geom;

        use super::{ConvertRule, ReliefShape, SheetFaces};
        use crate::midsurface::tests::no_record;
        let solid = |lo: [f64; 3], hi: [f64; 3]| solidcraft_kernel::box_solid(lo.into(), hi.into()).unwrap();
        let plate = solid([0.0; 3], [100.0, 60.0, 2.0]);
        let pocket = solid([40.0, 25.0, 1.5], [60.0, 35.0, 3.0]);
        let part = solidcraft_kernel::boolean(&plate, &pocket, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        assert_eq!(part.face_count(), 11);
        let own = crate::ModelBody::new("Plate".into(), part, 1);
        let mut held = crate::ModelBody::new("Plate".into(), no_record::hold(&own.body), 1);
        held.names = crate::naming::NameCell::known(crate::naming::face_names(&own));
        let rule = ConvertRule {
            thickness: 2.0,
            k_factor: 0.5,
            bend_radius: 2.0,
            gap: 0.1,
            corner_relief: ReliefShape::Notch,
            corner_relief_size: 1.0,
            relief_width: 1.0,
            relief_depth: 1.0,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        let top = [Vec3::new(10.0, 10.0, 2.0)];
        let floor_and_walls = [(50.0, 30.0, 1.5), (40.0, 30.0, 1.75), (60.0, 30.0, 1.75), (50.0, 25.0, 1.75), (50.0, 35.0, 1.75)];
        let engrave = floor_and_walls.map(|(x, y, z)| Vec3::new(x, y, z));
        let here = crate::assembly::IDENTITY;
        let read = |mb: &crate::ModelBody, faces: SheetFaces, engrave: &[Vec3]| {
            let c = super::convert_surfaces(mb, &|_| Ok(rule), &[], faces, engrave, false, &here).unwrap();
            (c.faces, c.sheet, c.recesses, c.thickness, c.own_thickness, c.notes)
        };
        let recognize = |mb: &crate::ModelBody| read(mb, SheetFaces::Sheet { face: Some(top[0]), skip: &[], keep_radii: false }, &[]);
        let convert = |mb: &crate::ModelBody| read(mb, SheetFaces::Picked(&top), &engrave);

        let (faces, _, _, _, thickness, _) = recognize(&own);
        assert_eq!((faces.len(), thickness), (1, Some(2.0)));
        assert_eq!(format!("{:?}", recognize(&held)), format!("{:?}", recognize(&own)));
        assert_eq!(held.body.held_record_reads(), Some((false, 0)), "recognized: {:?}", solidcraft_kernel::record_reads().sites);

        let (faces, _, recesses, ..) = convert(&own);
        assert_eq!((faces.len(), recesses.len()), (1, 1));
        assert!((recesses[0].depth - 0.5).abs() < 1e-9 && (recesses[0].region.area() - 200.0).abs() < 1e-6, "{recesses:?}");
        assert_eq!(format!("{:?}", convert(&held)), format!("{:?}", convert(&own)));
        assert_eq!(held.body.held_record_reads(), Some((false, 0)), "converted: {:?}", solidcraft_kernel::record_reads().sites);
    }

    #[test]
    fn the_highest_key_is_the_same_in_any_order() {
        // Each is within the slack of its neighbour on the first value, the ends are not.
        let keys = [[0.0, 100.0], [0.75, 50.0], [1.5, 0.0]];
        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let at = super::highest(order.iter().map(|&k| keys[k]).collect(), |_, _| 1.0);
            assert_eq!(at.map(|i| order[i]), Some(1), "{order:?}");
        }
    }

    use cad_geom::det::DetMath;
    use std::cell::Cell;
    use std::f64::consts::PI;

    use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};
    use solidcraft_geom::{PlaneGeom, Seg2Geom};

    use super::{extent_across, strip_steps};

    /// Three planar anchors: 10 x 8 at x 0, 6 x 8 at x 20, and 4 x 8 at x 50. The first two
    /// connect through a bend, an unplaced bridge, and a seam; a rip separates the third.
    fn held_anchor_sheet() -> (super::Sheet, Vec<Option<super::Rigid3>>) {
        use solidcraft_feature_sheet_metal::{Anchor, Bend, Cut, Datum, Joint, JointKind, Lap, Panel, Relief, Rigid3, Rip, Sheet, Tail, ZoneEnds};
        let rectangle =
            |w: f64| Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(w, 0.0), Vec2::new(w, 8.0), Vec2::new(0.0, 8.0)]), holes: Vec::new() };
        let joint = |a, b, kind| Joint {
            a: Anchor { panel: a, origin: Vec2::ZERO, dir: Vec2::X },
            b: Anchor { panel: b, origin: Vec2::ZERO, dir: Vec2::X },
            kind,
        };
        let mut sheet = Sheet {
            thickness: 2.0,
            k_factor: 0.4,
            panels: [("wide", 10.0), ("narrow", 6.0), ("separate", 4.0), ("bridge", 1.0)]
                .into_iter()
                .map(|(name, w)| Panel { name: name.into(), region: rectangle(w), ..Panel::default() })
                .collect(),
            joints: vec![
                joint(
                    0,
                    3,
                    JointKind::Bend(Bend {
                        angle: PI / 2.0,
                        radius: 1.0,
                        toward_material: true,
                        datum: Datum::Sharp,
                        length: 8.0,
                        ends: ZoneEnds { near: (0.0, 8.0), far: (0.0, 8.0) },
                        tails: (Tail::Keep, Tail::Keep),
                        relief: (Relief::None, Relief::None),
                        k_factor: None,
                        keeps_overhang: [[false; 2]; 2],
                    }),
                ),
                joint(3, 1, JointKind::Seam),
                joint(
                    1,
                    2,
                    JointKind::Rip(Rip {
                        edges: (Vec::new(), Vec::new()),
                        curves: (Vec::new(), Vec::new()),
                        turns: Vec::new(),
                        lap: Lap::Miter { gap: 0.1 },
                        source: None,
                    }),
                ),
            ],
            corners: Vec::new(),
            // Ignore even a cut covering the held panel: anchoring follows the outer outline.
            cuts: vec![Cut { panel: 1, region: rectangle(6.0) }],
        };
        sheet.panels[1].region.holes.push(Loop2::circle(Vec2::new(3.0, 4.0), 1.0));
        let at = |x| Some(Rigid3 { shift: Vec3::new(x, 0.0, 0.0), ..Rigid3::IDENTITY });
        (sheet, vec![at(0.0), at(20.0), at(50.0), None])
    }

    /// Reorder panels and every reference to them, retaining each panel's geometric placement.
    fn reverse_anchor_panels(sheet: &mut super::Sheet, places: &mut [Option<super::Rigid3>]) {
        let last = sheet.panels.len() - 1;
        sheet.panels.reverse();
        places.reverse();
        for joint in &mut sheet.joints {
            joint.a.panel = last - joint.a.panel;
            joint.b.panel = last - joint.b.panel;
        }
        for cut in &mut sheet.cuts {
            cut.panel = last - cut.panel;
        }
    }

    #[test]
    fn a_held_anchor_ignores_holes_and_cuts_and_leaves_ripped_pieces_where_they_were() {
        use solidcraft_feature_sheet_metal::{Rigid2, Rigid3};
        use std::collections::BTreeMap;
        let (mut sheet, mut places) = held_anchor_sheet();
        let expected = BTreeMap::from([
            ("wide".to_string(), Rigid2::IDENTITY),
            ("narrow".to_string(), Rigid2::along_unit(Vec2::X, Vec2::new(20.0, 0.0))),
            ("separate".to_string(), Rigid2::along_unit(Vec2::X, Vec2::new(50.0, 0.0))),
        ]);
        for _ in 0..2 {
            let named = |held| -> BTreeMap<_, _> {
                super::flat_anchors(&sheet, &places, &Rigid3::IDENTITY, held).into_iter().map(|(i, at)| (sheet.panels[i].name.clone(), at)).collect()
            };
            // With no held point, all the original anchors stay where they were.
            assert_eq!(named(None), expected);
            for (held, name) in [(Vec2::new(5.0, 4.0), "wide"), (Vec2::new(23.0, 4.0), "narrow"), (Vec2::new(31.0, 4.0), "narrow")] {
                // At x = 31 the outlines end at x = 10 and 26; the latter is nearest (5 mm).
                let kept = named(Some(held));
                assert_eq!(kept.len(), 2, "{held:?}: {kept:?}");
                assert_eq!(kept.get(name), expected.get(name));
                assert_eq!(kept.get("separate"), expected.get("separate"), "a rip releases the other piece");
            }
            reverse_anchor_panels(&mut sheet, &mut places);
        }
    }

    #[test]
    fn a_hold_on_a_shared_seam_chooses_by_material_then_name_in_either_panel_order() {
        use solidcraft_feature_sheet_metal::{Anchor, Joint, JointKind, Panel, Rigid3, Sheet};
        let rectangle =
            |w: f64| Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(w, 0.0), Vec2::new(w, 8.0), Vec2::new(0.0, 8.0)]), holes: Vec::new() };
        for right_width in [8.0, 4.0] {
            let mut sheet = Sheet {
                panels: vec![
                    Panel { name: "z left".into(), region: rectangle(8.0), ..Panel::default() },
                    Panel { name: "a right".into(), region: rectangle(right_width), ..Panel::default() },
                ],
                joints: vec![Joint {
                    a: Anchor { panel: 0, origin: Vec2::new(8.0, 0.0), dir: Vec2::Y },
                    b: Anchor { panel: 1, origin: Vec2::ZERO, dir: Vec2::Y },
                    kind: JointKind::Seam,
                }],
                ..Sheet::default()
            };
            let mut places = vec![Some(Rigid3::IDENTITY), Some(Rigid3 { shift: Vec3::new(8.0, 0.0, 0.0), ..Rigid3::IDENTITY })];
            for _ in 0..2 {
                let anchors = super::flat_anchors(&sheet, &places, &Rigid3::IDENTITY, Some(Vec2::new(8.0, 4.0)));
                assert_eq!(anchors.len(), 1);
                let expected = if right_width == 8.0 { "a right" } else { "z left" };
                assert_eq!(sheet.panels[anchors[0].0].name, expected);
                reverse_anchor_panels(&mut sheet, &mut places);
            }
        }
    }

    /// A plate whose side runs at a slant to its bend has the side cut in two where it crosses the
    /// tangent line (a cut-out's corner there). The two pieces are one line, wherever the loop
    /// starts: with the cut the loop's first vertex they are its last segment and its first, and
    /// read either way the side crosses the tangent line, so the end follows the outlines. The
    /// plate's sharp runs along x from the origin, its material above; 2 mm sheet, R 2, a right
    /// angle toward the material, so its tangent line lies at y = (R + T) tan 45° = 4, which its
    /// side x = −0.75 y crosses at x = −3. The flange's side carries the plate's on across the
    /// sharp and crosses the flange's tangent line 3 along.
    #[test]
    fn a_side_split_where_its_loop_starts_still_crosses_the_tangent_line() {
        use cad_values::Vec3;
        use solidcraft_feature_sheet_metal::{Anchor, Bend, Datum, Panel, Relief, Sheet, Tail, ZoneEnds};

        use super::{BendEdge, SideWay, outline_ends};
        let poly =
            |pts: &[(f64, f64)]| Region2 { outer: Loop2::polygon(&pts.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>()), holes: Vec::new() };
        let flange = Panel { name: "flange".into(), region: poly(&[(0.0, 0.0), (15.0, -20.0), (100.0, -20.0), (100.0, 0.0)]), ..Panel::default() };
        let bend = Bend {
            angle: PI / 2.0,
            radius: 2.0,
            toward_material: true,
            datum: Datum::Sharp,
            length: 100.0,
            ends: ZoneEnds { near: (0.0, 100.0), far: (0.0, 100.0) },
            tails: (Tail::Keep, Tail::Keep),
            relief: (Relief::None, Relief::None),
            k_factor: None,
            keeps_overhang: [[false; 2]; 2],
        };
        let edge = BendEdge {
            joint: 0,
            ends: [Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 0.0, 0.0)],
            normals: (Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.0)),
            toward: true,
            len: 100.0,
            a: Anchor { panel: 0, origin: Vec2::new(0.0, 0.0), dir: Vec2::new(1.0, 0.0) },
            b: Anchor { panel: 1, origin: Vec2::new(0.0, 0.0), dir: Vec2::new(1.0, 0.0) },
            setback: 4.0,
            radius: 2.0,
        };
        let read = |plate: &[(f64, f64)]| {
            let sheet = Sheet {
                thickness: 2.0,
                k_factor: 0.44,
                panels: vec![Panel { name: "plate".into(), region: poly(plate), ..Panel::default() }, flange.clone()],
                ..Sheet::default()
            };
            outline_ends(&sheet, &edge, &bend, 0.0, 1e-9)
        };
        let starts_at_the_cut = read(&[(-3.0, 4.0), (0.0, 0.0), (100.0, 0.0), (100.0, 60.0), (-45.0, 60.0)]);
        let cut_inside = read(&[(100.0, 0.0), (100.0, 60.0), (-45.0, 60.0), (-3.0, 4.0), (0.0, 0.0)]);
        let near = |got: Option<(f64, SideWay)>, want: f64| got.is_some_and(|(s, way)| (s - want).abs() < 1e-9 && way == SideWay::Across);
        assert!(near(starts_at_the_cut.0, -3.0) && near(starts_at_the_cut.1, 3.0), "{starts_at_the_cut:?}");
        assert_eq!(starts_at_the_cut, cut_inside);

        // A 2 mm chamfer stops short of the tangent line, on a side that goes on up or along a
        // shoulder: it is not carried on to x = −4, which is past the sheet (#40695).
        let chamfered = read(&[(0.0, 0.0), (100.0, 0.0), (100.0, 60.0), (-2.0, 60.0), (-2.0, 2.0)]);
        let chamfered_tab = read(&[(0.0, 0.0), (100.0, 0.0), (100.0, 60.0), (-45.0, 60.0), (-45.0, 2.0), (-2.0, 2.0)]);
        assert_eq!((chamfered.0, chamfered_tab.0), (None, None));
        // The side of a leg that runs away from the bend, and a square step short of the tangent
        // line, still say that the plate has more beside the end (#43001).
        let leg = read(&[(0.0, 0.0), (100.0, 0.0), (100.0, 60.0), (-45.0, 60.0), (-45.0, -30.0), (0.0, -30.0)]);
        let step = read(&[(0.0, 0.0), (100.0, 0.0), (100.0, 60.0), (-45.0, 60.0), (-45.0, 2.0), (0.0, 2.0)]);
        for (what, got) in [("leg", leg.0), ("step", step.0)] {
            assert!(got.is_some_and(|(s, way)| s.abs() < 1e-9 && way == SideWay::BesideMore), "{what}: {got:?}");
        }
    }

    /// Where a line crosses an outline is read off its curves. A disc of radius 2 round the
    /// origin (two half turns), crossed along x through (−5, 1): its circle meets y = 1 at
    /// x = ±√3, so 5 − √3 (3.2679…) and 5 + √3 (6.7320…) along from (−5, 1); chords 1e-4 inside
    /// the circle would meet it short of both. An arch from (4, 0) back to the origin, a cubic
    /// with control points (4, 3) and (0, 3), closed by the line along y = 0: the cubic's y is
    /// 9 t (1 − t), 1 at t = (3 ∓ √5) / 6, where its x, 4 (1 − t)² (1 + 2 t), is 2 ± 22 √5 / 27
    /// (3.8220…, 0.1779…); crossed along x through (−1, 1), 3 − 22 √5 / 27 and 3 + 22 √5 / 27
    /// along. A line along y = 3, above the arch's top (9/4), crosses neither.
    #[test]
    fn a_line_crosses_an_outline_where_its_curves_do() {
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
        let half = |start: f64| Seg2::Arc { center: Vec2::ZERO, radius: 2.0, start, sweep: PI };
        let disc = Region2 { outer: Loop2 { segs: vec![half(0.0), half(PI)] }, holes: Vec::new() };
        let root3 = 3f64.sqrt();
        let got = extent_across(&disc, (Vec2::new(-5.0, 1.0), Vec2::X));
        assert!(got.is_some_and(|g| near(g, (5.0 - root3, 5.0 + root3))), "{got:?}");
        let arch = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a: Vec2::ZERO, b: Vec2::new(4.0, 0.0) },
                    Seg2::Cubic { p0: Vec2::new(4.0, 0.0), p1: Vec2::new(4.0, 3.0), p2: Vec2::new(0.0, 3.0), p3: Vec2::ZERO },
                ],
            },
            holes: Vec::new(),
        };
        let reach = 22.0 * 5f64.sqrt() / 27.0;
        let got = extent_across(&arch, (Vec2::new(-1.0, 1.0), Vec2::X));
        assert!(got.is_some_and(|g| near(g, (3.0 - reach, 3.0 + reach))), "{got:?}");
        assert_eq!(extent_across(&arch, (Vec2::new(-1.0, 3.0), Vec2::X)), None);
    }

    /// A cut keeps to the material: not along an edge, on whichever side of it the material lies, for
    /// all of the edge or a part of it, nor through a hole (#39416). An L, 10 x 10 less its corner
    /// past (4, 4), with a hole x 1 … 2, y 1 … 3; and a strip with a round hole of radius 1.
    #[test]
    fn a_cut_keeps_to_the_material_and_off_the_outline() {
        use super::in_material;
        use solidcraft_geom::Vec2Geom;
        let v = Vec2::new;
        let l = Region2 {
            outer: Loop2::polygon(&[v(0.0, 0.0), v(10.0, 0.0), v(10.0, 4.0), v(4.0, 4.0), v(4.0, 10.0), v(0.0, 10.0)]),
            holes: vec![Loop2::polygon(&[v(1.0, 1.0), v(1.0, 3.0), v(2.0, 3.0), v(2.0, 1.0)])],
        };
        let disc = Loop2 { segs: vec![Seg2::Arc { center: v(7.0, 2.0), radius: 1.0, start: 0.0, sweep: 2.0 * PI }] };
        let round = Region2 { outer: Loop2::polygon(&[v(0.0, 0.0), v(10.0, 0.0), v(10.0, 4.0), v(0.0, 4.0)]), holes: vec![disc] };
        let check = |r: &Region2, cut: [Vec2; 2], want: &[[Vec2; 2]]| {
            // Run either way, a cut keeps the same stretches.
            for back in [false, true] {
                let [a, b] = if back { [cut[1], cut[0]] } else { cut };
                let mut got = in_material(std::slice::from_ref(r), [a, b]);
                if back {
                    got = got.into_iter().rev().map(|[p, q]| [q, p]).collect();
                }
                let near = got.len() == want.len() && got.iter().flatten().zip(want.iter().flatten()).all(|(p, q)| p.dist(*q) < 1e-9);
                assert!(near, "{cut:?}, back {back}: {got:?}, not {want:?}");
            }
        };
        // Up to the inside corner, then along the edge above it (material left of it) or beside it
        // (material below it), and on past the outline.
        check(&l, [v(4.0, 1.0), v(4.0, 12.0)], &[[v(4.0, 1.0), v(4.0, 4.0)]]);
        check(&l, [v(1.0, 4.0), v(12.0, 4.0)], &[[v(1.0, 4.0), v(4.0, 4.0)]]);
        // On a part of an edge only, and along the outline's own sides.
        check(&l, [v(4.0, 5.0), v(4.0, 7.0)], &[]);
        check(&l, [v(0.0, 0.0), v(10.0, 0.0)], &[]);
        check(&l, [v(0.0, 2.0), v(0.0, 9.0)], &[]);
        // Past a hole, along its side: what lies before it and after it; and through it.
        check(&l, [v(2.0, 0.0), v(2.0, 10.0)], &[[v(2.0, 0.0), v(2.0, 1.0)], [v(2.0, 3.0), v(2.0, 10.0)]]);
        check(&l, [v(0.0, 2.0), v(10.0, 2.0)], &[[v(0.0, 2.0), v(1.0, 2.0)], [v(2.0, 2.0), v(10.0, 2.0)]]);
        // Through a round hole 0.6 above its centre, where it is 1.6 across, and clear of every edge.
        check(&round, [v(5.0, 2.6), v(9.0, 2.6)], &[[v(5.0, 2.6), v(6.2, 2.6)], [v(7.8, 2.6), v(9.0, 2.6)]]);
        check(&round, [v(1.0, 1.0), v(4.0, 3.0)], &[[v(1.0, 1.0), v(4.0, 3.0)]]);
    }

    /// #21829: a cone frustum roll must be recognized and converted at any sweep angle (not only
    /// multiples of 90°), including non-quarter sweeps and a closed 360° cone, preserving its
    /// solid volume and producing the expected annular-sector flat pattern.
    #[test]
    fn cone_roll_recognizes_and_converts_at_any_sweep_angle() {
        use cad_values::{Plane, Vec3};
        use solidcraft_geom::Region2Geom;
        use solidcraft_kernel::{revolve, revolve_sheet};

        use super::{ConvertRule, ReliefShape, SheetFaces, SurfaceSheet, convert_surfaces};
        use crate::{IDENTITY, ModelBody};

        // Cross-section on Plane::XZ (x = +X, y = -Z, so (r, -z) maps to world (r, 0, z)).
        let xz = Plane::XZ;
        let profile = Region2 {
            outer: Loop2::polygon(&[Vec2::new(60.0, 0.0), Vec2::new(30.0, -40.0), Vec2::new(29.2, -39.4), Vec2::new(59.2, 0.6)]),
            holes: Vec::new(),
        };
        let rule = ConvertRule {
            thickness: 1.0,
            k_factor: 0.5,
            bend_radius: 1.0,
            gap: 0.1,
            corner_relief: ReliefShape::Round,
            corner_relief_size: 1.0,
            relief_width: 1.0,
            relief_depth: 1.0,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        // Analytic volume for open sweep θ: 50 mm² * 44.6 mm * θ = 2230 * θ mm³; with K = 0.5 and
        // thickness 1 mm, the flat annular sector area matches 2230 * θ mm².
        for deg in [10.0_f64, 45.0, 90.0, 100.0, 180.0, 200.0, 270.0, 359.9, 360.0] {
            let rad = deg.to_radians();
            let body = revolve(&xz, std::slice::from_ref(&profile), Vec2::ZERO, Vec2::new(0.0, -1.0), rad)
                .unwrap_or_else(|e| panic!("revolve {deg}°: {e}"))
                .remove(0);
            let mb = ModelBody::new("Cone".into(), body, 1);
            let mid = (0.5 * rad).min(1.0);
            let pick = Vec3::new(45.0 * mid.det_cos(), 45.0 * mid.det_sin(), 20.0);
            let conv = convert_surfaces(
                &mb,
                &|_| Ok(rule),
                &[],
                SheetFaces::Sheet { face: Some(pick), skip: &[], keep_radii: false },
                &[],
                false,
                &IDENTITY,
            )
            .unwrap_or_else(|e| panic!("convert_surfaces {deg}°: {e}"));
            let (sheet, solid) =
                SurfaceSheet::converted("Cone", "T1", &conv, 1, &crate::naming::face_names(&mb)).unwrap_or_else(|e| panic!("converted {deg}°: {e}"));
            assert!(solid.validity().is_empty(), "{deg}°: {:?}", solid.validity());
            let vol = solidcraft_kernel::measure(&solid).unwrap().volume;
            let expected = 50.0 * 44.6 * rad;
            assert_eq!(sheet.regions.len(), 1, "{deg}°: expected 1 flat region");
            let flat_area = sheet.regions[0].area();
            if deg < 360.0 {
                assert!((vol - expected).abs() < 0.2, "{deg}°: got vol {vol:.3}, expected {expected:.3}");
                assert!((flat_area - expected).abs() < 0.2, "{deg}°: got flat area {flat_area:.3}, expected {expected:.3}");
                let rolls = sheet.roll_infos();
                assert_eq!(rolls.len(), 1, "{deg}°: expected 1 roll, got {rolls:?}");
                assert!((rolls[0].length - 50.0).abs() < 0.05, "{deg}°: roll slant length {}", rolls[0].length);
            } else {
                // Closed 360° cone opens along a narrow 0.1 mm rip gap (~5 mm² removed along 50 mm slant).
                assert!(vol > expected - 10.0 && vol < expected, "360°: got vol {vol:.3}, full {expected:.3}");
                assert!(flat_area > expected - 10.0 && flat_area < expected, "360°: flat area {flat_area:.3}, full {expected:.3}");
            }
        }

        // Convert on a revolved cone sheet (surface body), both inside and outside directions.
        let slant = vec![Seg2::Line { a: Vec2::new(60.0, 0.0), b: Vec2::new(30.0, -40.0) }];
        for (deg, outward) in [(100.0_f64, false), (100.0, true), (359.9, false)] {
            let rad = deg.to_radians();
            let surface = revolve_sheet(&xz, std::slice::from_ref(&slant), Vec2::ZERO, Vec2::new(0.0, -1.0), 0.0, rad)
                .unwrap_or_else(|e| panic!("revolve_sheet {deg}°: {e}"));
            let mb = ModelBody::new("ConeSheet".into(), surface, 2);
            let conv = convert_surfaces(&mb, &|_| Ok(rule), &[], SheetFaces::AllBut(&[]), &[], outward, &IDENTITY)
                .unwrap_or_else(|e| panic!("convert sheet {deg}° outward={outward}: {e}"));
            let (sheet, solid) = SurfaceSheet::converted("ConeSheet", "T1", &conv, 2, &crate::naming::face_names(&mb))
                .unwrap_or_else(|e| panic!("converted sheet {deg}° outward={outward}: {e}"));
            assert!(solid.validity().is_empty(), "sheet {deg}° outward={outward}: {:?}", solid.validity());
            assert_eq!(sheet.regions.len(), 1, "sheet {deg}° outward={outward}: expected 1 flat region");
        }
    }

    /// The arc from `p` through `m` to `q`.
    fn arc_through(p: Vec2, m: Vec2, q: Vec2) -> Seg2 {
        use solidcraft_geom::prelude::*;
        let (a, b) = (m - p, q - p);
        let d = 2.0 * a.cross(b);
        let c = p + Vec2::new(b.y * a.dot(a) - a.y * b.dot(b), a.x * b.dot(b) - b.x * a.dot(a)) * (1.0 / d);
        let angle = |p: Vec2| (p.y - c.y).det_atan2(p.x - c.x);
        let ccw = d > 0.0;
        let sweep = if ccw { angle(q) - angle(p) } else { angle(p) - angle(q) }.rem_euclid(2.0 * PI);
        Seg2::Arc { center: c, radius: p.dist(c), start: angle(p), sweep: if ccw { sweep } else { -sweep } }
    }

    /// A section through `points`, each an end of its segments, with the point an arc to the next
    /// runs through where there is one.
    fn section_through(points: &[(f64, f64, Option<(f64, f64)>)]) -> Region2 {
        use solidcraft_geom::prelude::*;
        let ends = points.iter().zip(points.iter().cycle().skip(1));
        let segs = ends.map(|(p, q)| {
            let (a, b) = (Vec2::new(p.0, p.1), Vec2::new(q.0, q.1));
            p.2.map_or(Seg2::Line { a, b }, |m| arc_through(a, Vec2::new(m.0, m.1), b))
        });
        Region2 { outer: Loop2 { segs: segs.collect() }.ccw(), holes: Vec::new() }
    }

    /// `body`, `t` thick, as Recognize makes it a sheet by a rule of its thickness, inside radius
    /// `r` and a gap of 0.5: the conversion, the sheet, its volume, one valid piece, and how far the
    /// corners of its box lie from the body's.
    fn recognized(
        body: solidcraft_kernel::Body,
        t: f64,
        r: f64,
    ) -> std::result::Result<(super::SurfaceConversion, super::SurfaceSheet, [f64; 2]), String> {
        use solidcraft_geom::prelude::*;

        use super::{ConvertRule, ReliefShape, SheetFaces, SurfaceSheet, convert_surfaces};
        use crate::{IDENTITY, ModelBody};
        let rule = ConvertRule {
            thickness: t,
            k_factor: 0.44,
            bend_radius: r,
            gap: 0.5,
            corner_relief: ReliefShape::Round,
            corner_relief_size: 1.0,
            relief_width: 1.0,
            relief_depth: 1.0,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        let mb = ModelBody::new("S".into(), body, 1);
        let faces = SheetFaces::Sheet { face: None, skip: &[], keep_radii: false };
        let conv = convert_surfaces(&mb, &|_| Ok(rule), &[], faces, &[], false, &IDENTITY).map_err(|e| e.to_string())?;
        let (sheet, solid) = SurfaceSheet::converted("S", "T", &conv, 1, &crate::naming::face_names(&mb)).map_err(|e| e.to_string())?;
        assert!(solid.validity().is_empty(), "{:?}", solid.validity());
        assert_eq!(solid.lumps().unwrap().len(), 1);
        let (was, is) = (mb.body.outline_bounds(), solid.outline_bounds());
        let volume = solidcraft_kernel::measure(&solid).unwrap().volume;
        Ok((conv, sheet, [volume, was.min.dist(is.min).max(was.max.dist(is.max))]))
    }

    /// #40049: an L 1.5 thick, walls 29 and 70, a wide round of inside R 12, 100 long, its arcs drawn
    /// through points rounded to 3 decimals: the round meets its walls about 0.001° off smoothly. It is
    /// one sheet of three panels joined by two seams, and no rip. Solid (29 + 70)·1.5 + π/4(13.5² - 12²)
    /// by 100, flat 29 + 70 + (π/2)·12.75 by 100: the arc's middle is under 0.0001 off, so its radius is
    /// within 0.0001/(1 - cos 45°) = 0.00034 mm, 0.08 mm³ of the solid. With the arcs' middles 0.1 mm
    /// out, over a degree off, it is refused.
    #[test]
    fn a_wide_round_a_hair_off_its_walls_joins_them() {
        use cad_values::Plane;
        use solidcraft_geom::Region2Geom;
        use solidcraft_kernel::extrude;

        use super::JointKind;

        let read = |outer: (f64, f64), inner: (f64, f64)| {
            let l = section_through(&[
                (0.0, 0.0, None),
                (29.0, 0.0, Some(outer)),
                (42.5, 13.5, None),
                (42.5, 83.5, None),
                (41.0, 83.5, None),
                (41.0, 13.5, Some(inner)),
                (29.0, 1.5, None),
                (0.0, 1.5, None),
            ]);
            recognized(extrude(&Plane::XY, &[l], 0.0, 100.0).unwrap().remove(0), 1.5, 12.0)
        };
        let (conv, sheet, [volume, off]) = read((38.546, 3.954), (37.485, 5.015)).unwrap();
        assert_eq!(conv.sheet.panels.len(), 3);
        assert_eq!(conv.sheet.joints.iter().filter(|j| matches!(j.kind, JointKind::Seam)).count(), 2);
        assert_eq!(conv.sheet.joints.len(), 2);
        let expected = (99.0 * 1.5 + PI / 4.0 * (13.5 * 13.5 - 144.0)) * 100.0;
        assert!((volume - expected).abs() < 0.08, "{volume} vs {expected}");
        assert_eq!(sheet.regions.len(), 1);
        let flat = (99.0 + PI / 2.0 * 12.75) * 100.0;
        assert!((sheet.regions[0].area() - flat).abs() < 0.06, "{} vs {flat}", sheet.regions[0].area());
        // The walls stay parallel to where they were, and the farther end within twice the hair.
        assert!(off < 0.001, "{off}");

        let out = 0.1 / 2f64.sqrt();
        let said = read((38.546 + out, 3.954 - out), (37.485 + out, 5.015 - out)).err().unwrap();
        assert!(said.contains("the bend's round meets the face beside it at (") && said.contains("not smoothly"), "{said}");
    }

    /// A body another kernel holds, whose kernel gives this parameter box for each of its faces; all else
    /// is read from its record.
    #[cfg(feature = "solidcore")]
    #[derive(Debug)]
    struct Boxes(solidcraft_kernel::api::record::brep::Brep, [[f64; 2]; 2]);

    #[cfg(feature = "solidcore")]
    impl solidcraft_kernel::api::HeldBody for Boxes {
        fn backend(&self) -> solidcraft_kernel::api::BackendId {
            solidcraft_kernel::api::BackendId("boxes")
        }
        fn export(&self) -> std::result::Result<solidcraft_kernel::api::Exported, solidcraft_kernel::api::BackendError> {
            Ok(solidcraft_kernel::api::Exported { record: self.0.clone(), history: None })
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn topology(&self) -> Option<std::result::Result<solidcraft_kernel::api::HeldTopology, solidcraft_kernel::api::BackendError>> {
            Some(Ok(solidcraft_kernel::api::topology::of_record(&self.0)))
        }
        fn face_domain(&self, _: u64) -> Option<std::result::Result<[[f64; 2]; 2], solidcraft_kernel::api::BackendError>> {
            Some(Ok(self.1))
        }
    }

    #[cfg(feature = "solidcore")]
    fn boxed(body: &solidcraft_kernel::Body, domain: [[f64; 2]; 2]) -> solidcraft_kernel::Body {
        solidcraft_kernel::Body::held(std::sync::Arc::new(Boxes(body.record().clone(), domain)))
    }

    /// [`boxed`] in a box far larger than any face here, with none of the nine points spread over it on one.
    #[cfg(feature = "solidcore")]
    fn far_boxes(body: &solidcraft_kernel::Body) -> solidcraft_kernel::Body {
        boxed(body, [[-1.3e4, 3.1e4]; 2])
    }

    /// The L of [`a_wide_round_a_hair_off_its_walls_joins_them`] with its arcs 0.1 mm out: the wall behind
    /// the face the round misses is found with a kernel whose boxes are far larger than the faces too, and
    /// the L is refused in the same words.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_wall_behind_a_missed_round_is_found_in_a_box_far_larger_than_the_face() {
        let out = 0.1 / 2f64.sqrt();
        let l = section_through(&[
            (0.0, 0.0, None),
            (29.0, 0.0, Some((38.546 + out, 3.954 - out))),
            (42.5, 13.5, None),
            (42.5, 83.5, None),
            (41.0, 83.5, None),
            (41.0, 13.5, Some((37.485 + out, 5.015 - out))),
            (29.0, 1.5, None),
            (0.0, 1.5, None),
        ]);
        let body = solidcraft_kernel::extrude(&cad_values::Plane::XY, &[l], 0.0, 100.0).unwrap().remove(0);
        let held = recognized(far_boxes(&body), 1.5, 12.0).err().unwrap();
        assert!(held.contains("the bend's round meets the face beside it at ("), "{held}");
        assert_eq!(held, recognized(body, 1.5, 12.0).err().unwrap());
    }

    /// The points inside a face: on each of a box's six faces, and on a frame 4 wide round a window 32 by
    /// 22, one is found for a kernel whose boxes are far larger than the faces, each on its face; from the
    /// record's box where the edges cannot be put on the face.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_point_inside_a_face_is_found_in_a_box_far_larger_than_the_face() {
        use solidcraft_kernel::{BoolOp, boolean, query::Query};
        let plate = block([0.0; 3], [40.0, 30.0, 2.0]);
        let frame = boolean(&plate, &block([4.0, 4.0, -1.0], [36.0, 26.0, 3.0]), BoolOp::Cut).unwrap().unwrap();
        for (what, body) in [("box", &plate), ("frame", &frame)] {
            for near in [1e-3, -1.0] {
                let held = far_boxes(body);
                let q = Query::of(&held);
                for g in 0..body.face_count() {
                    let found = super::at_points_inside(&held, &q, g, (1e-5, near), |p, _| Some(p));
                    assert!(found.is_some_and(|p| q.face_contains(g, p, 1e-5)), "{what} {g} {near}: {found:?}");
                }
            }
        }
    }

    #[cfg(feature = "solidcore")]
    fn block(a: [f64; 3], b: [f64; 3]) -> solidcraft_kernel::Body {
        solidcraft_kernel::box_solid(cad_values::Vec3::from(a), cad_values::Vec3::from(b)).unwrap()
    }

    /// A 40 x 30 x 2 plate with a pocket 1 deep from below round (8, 6), and a box for its top with one of
    /// the nine points on it, the middle one, over the pocket: no face lies 2 behind it. The bottom is
    /// found 2 behind another point.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_wall_is_found_where_the_one_point_on_the_face_lies_over_a_pocket() {
        use solidcraft_geom::prelude::*;
        use solidcraft_kernel::{BoolOp, boolean, query::Query};
        let plate = boolean(&block([0.0; 3], [40.0, 30.0, 2.0]), &block([5.0, 3.0, -1.0], [11.0, 9.0, 1.0]), BoolOp::Cut).unwrap().unwrap();
        let (over, top) = (cad_values::Vec3::new(8.0, 6.0, 2.0), cad_values::Vec3::new(30.0, 20.0, 2.0));
        let q = Query::of(&plate);
        let g = (0..plate.face_count()).find(|&g| q.face_contains(g, top, 1e-5)).unwrap();
        let [u, v] = q.face_uv(g, over, 1e-5).unwrap();
        let held = boxed(&plate, [[u - 1e4, u + 1e4], [v - 1e4, v + 1e4]]);
        let q = Query::of(&held);
        let mut asked = Vec::new();
        let wall = super::at_points_inside(&held, &q, g, (1e-5, 1e-3), |p, n| {
            asked.push(p);
            q.faces_at(p - n * 2.0, 1e-5).first().map(|&(_, h)| h)
        });
        assert!(asked[0].dist(over) < 1e-6, "{asked:?}");
        assert!(asked.len() > 1 && wall.is_some_and(|h| h != g), "{asked:?} {wall:?}");
    }

    /// #40049 (review of #40300): how far the note says a panel moved holds for all of its outline, not
    /// only its segments' ends. Turned by `a` about a line, a point `d` from it moves 2 d sin(a/2). A
    /// half disc of radius 30, its straight side on the line: 30 at the middle of its arc, where both
    /// ends lie on the line. Half a round of radius 10 from z = 0 to 5, turned about the line through
    /// both its ends at z = 0: 10 to the side and 5 up at its middle, √125, where its ends are 5 off.
    #[test]
    fn a_panels_move_is_bounded_past_its_segments_ends() {
        use super::{Panel, Rigid3, Surface, moved_at_most};

        let a = 0.001_f64;
        let (sin, cos) = (a.det_sin(), a.det_cos());
        let by = |d: f64| 2.0 * d * (a / 2.0).det_sin();
        let panel = |surface: Surface, segs: Vec<Seg2>| {
            let region = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
            Panel { name: "P".into(), surface, region }
        };
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };

        let arc = Seg2::Arc { center: Vec2::ZERO, radius: 30.0, start: -PI / 2.0, sweep: PI };
        let disc = panel(Surface::Plane, vec![arc, line((0.0, 30.0), (0.0, -30.0))]);
        let about_y = Rigid3::frame(Vec3::ZERO, Vec3::new(cos, 0.0, -sin), Vec3::Y).unwrap();
        let far = moved_at_most(&disc, &Rigid3::IDENTITY, &about_y);
        assert!((far - by(30.0)).abs() < 1e-12, "{far} vs {}", by(30.0));

        let sides = [line((0.0, 0.0), (5.0, 0.0)), line((5.0, 0.0), (5.0, PI)), line((5.0, PI), (0.0, PI)), line((0.0, PI), (0.0, 0.0))];
        let about_x = Rigid3::frame(Vec3::ZERO, Vec3::X, Vec3::new(0.0, cos, sin)).unwrap();
        for material_inward in [true, false] {
            let round = panel(Surface::Cylinder { radius: 10.0, material_inward }, sides.to_vec());
            let far = moved_at_most(&round, &Rigid3::IDENTITY, &about_x);
            assert!((far - by(125f64.sqrt())).abs() < 1e-12, "{far} vs {}", by(125f64.sqrt()));
            assert_eq!(moved_at_most(&round, &about_x, &about_x), 0.0);
        }
        assert_eq!(moved_at_most(&disc, &about_y, &about_y), 0.0);
    }

    /// #40049: an S 1.5 thick, walls 30 and 40, two wide rounds of 50° running straight into each
    /// other, inside R 12, 100 long, rounded to 3 decimals: each round meets its wall and the other
    /// round a hair off smoothly. One sheet of four panels and three seams, as drawn exactly:
    /// ((30 + 40)·1.5 + 2·(50°/2)(13.5² - 12²))·100, to 0.01 mm of each round's length (0.75 mm³ each
    /// side of the two).
    #[test]
    fn two_wide_rounds_a_hair_off_each_other_join() {
        use cad_values::Plane;
        use solidcraft_kernel::extrude;

        let s = section_through(&[
            (0.0, 0.0, None),
            (30.0, 0.0, Some((35.705, 1.265))),
            (40.342, 4.822, Some((44.463, 7.985))),
            (49.534, 9.109, None),
            (89.534, 9.109, None),
            (89.534, 10.609, None),
            (49.534, 10.609, Some((43.829, 9.344))),
            (39.193, 5.787, Some((35.071, 2.624))),
            (30.0, 1.5, None),
            (0.0, 1.5, None),
        ]);
        let (conv, sheet, [volume, off]) = recognized(extrude(&Plane::XY, &[s], 0.0, 100.0).unwrap().remove(0), 1.5, 12.0).unwrap();
        assert_eq!((conv.sheet.panels.len(), conv.sheet.joints.len(), sheet.regions.len()), (4, 3, 1));
        let expected = (70.0 * 1.5 + 50f64.to_radians() * (13.5 * 13.5 - 144.0)) * 100.0;
        assert!((volume - expected).abs() < 3.0, "{volume} vs {expected}");
        assert!(off < 0.02, "{off}");
    }

    /// #40049: a wide round that misses its walls by 0.0035 mm, more than ten of the body's tolerances
    /// (0.0019), is crossed by the walk as it is joined by the seam. An L 3.87 thick, walls 53.918 and
    /// 78.557, inside R 48.17, turning 0.616956, 100 long, rounded to 3 decimals: 48 % of it was left,
    /// without a word. Solid ((53.918 + 78.557)·3.87 + 0.616956/2·(52.04² - 48.17²))·100, each side, 163
    /// long, within 0.0005 of where it should be: 8 mm³.
    #[test]
    fn a_wide_round_more_than_ten_tolerances_off_keeps_its_wall() {
        use cad_values::Plane;
        use solidcraft_kernel::extrude;

        let l = section_through(&[
            (0.0, -1.935, None),
            (53.918, -1.935, Some((69.718, 0.521))),
            (84.026, 7.659, None),
            (148.1, 53.109, None),
            (145.861, 56.265, None),
            (81.787, 10.815, Some((68.543, 4.209))),
            (53.918, 1.935, None),
            (0.0, 1.935, None),
        ]);
        let (conv, sheet, [volume, off]) = recognized(extrude(&Plane::XY, &[l], 0.0, 100.0).unwrap().remove(0), 3.87, 48.17).unwrap();
        assert_eq!((conv.sheet.panels.len(), conv.sheet.joints.len(), sheet.regions.len()), (3, 2, 1));
        let expected = ((53.918 + 78.557) * 3.87 + 0.616956 / 2.0 * (52.04 * 52.04 - 48.17 * 48.17)) * 100.0;
        assert!((volume - expected).abs() < 16.0, "{volume} vs {expected}");
        assert!(off < 0.02, "{off}");
    }

    /// #40049: a section of three walls and two wide rounds, rounded to 3 decimals, whose last wall's
    /// two sides the rounding left out of parallel, so that the sheet has no face behind it: it is
    /// refused, naming the wall. 31 % of it was left out without a word, where the walk stopped at a
    /// round that misses its wall by 0.0024 mm.
    #[test]
    fn a_wide_round_beside_a_wall_out_of_parallel_is_refused() {
        use cad_values::Plane;
        use solidcraft_kernel::extrude;

        let s = section_through(&[
            (0.0, -1.355, None),
            (54.873, -1.355, Some((68.162, 3.838))),
            (74.409, 16.665, None),
            (78.907, 72.293, Some((80.073, 77.236))),
            (82.655, 81.609, None),
            (124.903, 133.391, None),
            (122.803, 135.104, None),
            (80.556, 83.322, Some((77.559, 78.248))),
            (76.206, 72.512, None),
            (71.708, 16.884, Some((66.324, 5.83))),
            (54.873, 1.355, None),
            (0.0, 1.355, None),
        ]);
        let said = recognized(extrude(&Plane::XY, &[s], 0.0, 100.0).unwrap().remove(0), 2.71, 16.89).err().unwrap();
        assert!(said.contains("the panel from the face at (124.903, 133.391") && said.contains("leave it no material"), "{said}");
    }

    /// #40049: a closed tube 1 thick, two flats and two rounds of outside R 20, 50 long, one round 3°
    /// off smooth with the flat beside it: the walk reaches that flat the other way round, and the tube
    /// opens at the crease, as it did before a wide round could join a wall it nearly meets. Its section
    /// is the walls' middle line, two flats of 60 and two half rounds of 19.5 to 0.1, less the gap of 0.5.
    #[test]
    fn a_tube_with_one_crease_beside_a_wide_round_opens_there() {
        use cad_values::Plane;
        use solidcraft_geom::prelude::*;
        use solidcraft_kernel::extrude;

        let ring = |points: &[(f64, f64, Option<(f64, f64)>)]| section_through(points).outer;
        let outer = ring(&[
            (-1.046719125, 0.027409305, None),
            (59.991019561, 2.016e-06, Some((79.999999496, 19.99550978))),
            (60.0, 40.0, None),
            (0.0, 40.0, Some((-19.9931465, 20.523538966))),
        ]);
        let inner = ring(&[
            (-1.019975726, 1.027397397, None),
            (59.991468582, 1.000001915, Some((78.999999521, 19.995734291))),
            (60.0, 39.0, None),
            (0.0, 39.0, Some((-18.993149416, 20.510171809))),
        ]);
        let tube = Region2 { outer, holes: vec![inner.reversed()] };
        let (conv, sheet, [volume, _]) = recognized(extrude(&Plane::XY, &[tube], 0.0, 50.0).unwrap().remove(0), 1.0, 19.0).unwrap();
        assert_eq!((conv.sheet.panels.len(), sheet.regions.len()), (4, 1));
        assert_eq!(conv.sheet.joints.iter().filter(|j| matches!(j.kind, super::JointKind::Seam)).count(), 3);
        let expected = (120.0 + 2.0 * PI * 19.5 - 0.5) * 50.0;
        assert!((volume - expected).abs() < 5.0, "{volume} vs {expected}");
    }

    /// #40049: an L 3.93 thick with a tight bend, inside R 9.64, 100 long, drawn through points rounded
    /// to 4 decimals, its bend smooth with one wall only, and one wall's sides a hair out of
    /// parallel. The sheet is refused or whole, never given with 37 % of the body as when a tight round was joined like a
    /// wide one.
    #[test]
    fn a_tight_bend_a_hair_off_never_loses_a_wall_in_silence() {
        use cad_values::Plane;
        use solidcraft_geom::Region2Geom;
        use solidcraft_kernel::extrude;

        let l = section_through(&[
            (0.0, -1.965, None),
            (21.0819, -1.965, Some((29.3136, -6.5882))),
            (29.6497, -16.0233, None),
            (-5.231, -83.6638, None),
            (-1.7381, -85.465, None),
            (33.1427, -17.8245, Some((32.6694, -4.5429))),
            (21.0819, 1.965, None),
            (0.0, 1.965, None),
        ]);
        let whole = l.area() * 100.0;
        match recognized(extrude(&Plane::XY, &[l], 0.0, 100.0).unwrap().remove(0), 3.93, 9.64) {
            Ok((_, _, [volume, _])) => assert!((volume - whole).abs() < 5.0, "{volume} vs {whole}"),
            Err(said) => assert!(said.contains("from where the body has it") || said.contains("leave it no material"), "{said}"),
        }
    }

    /// #40049: a flange with a tight bend on the side of a wall that a wide round, rounded to 3
    /// decimals, carries a hair off its place: the bend's own faces are read where the body has the
    /// wall, and no sliver of the bend is cut. An L 2 thick, walls 35 and 50, inside R 14, 100 long, with
    /// a flange 22 wide on the 35 wall's end: a bend of inside R 3 and 8 straight.
    #[test]
    fn a_tight_bend_past_a_wide_round_a_hair_off_is_not_cut() {
        use cad_values::Plane;
        use solidcraft_kernel::{BoolOp, boolean, extrude};

        let l = section_through(&[
            (0.0, 0.0, None),
            (35.0, 0.0, Some((46.314, 4.686))),
            (51.0, 16.0, None),
            (51.0, 66.0, None),
            (49.0, 66.0, None),
            (49.0, 16.0, Some((44.899, 6.101))),
            (35.0, 2.0, None),
            (0.0, 2.0, None),
        ]);
        let h = 0.5f64.sqrt();
        let flange = section_through(&[
            (0.0, 100.0, None),
            (2.0, 100.0, Some((5.0 - 3.0 * h, 100.0 + 3.0 * h))),
            (5.0, 103.0, None),
            (13.0, 103.0, None),
            (13.0, 105.0, None),
            (5.0, 105.0, Some((5.0 - 5.0 * h, 100.0 + 5.0 * h))),
        ]);
        let plane = Plane { origin: Vec3::new(5.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        let (l, flange) = (extrude(&Plane::XY, &[l], 0.0, 100.0).unwrap().remove(0), extrude(&plane, &[flange], 0.0, 22.0).unwrap().remove(0));
        let body = boolean(&l, &flange, BoolOp::Union).unwrap().unwrap();
        let (conv, sheet, [volume, off]) = recognized(body, 2.0, 3.0).unwrap();
        assert!(conv.sheet.cuts.is_empty(), "{:?}", conv.sheet.cuts);
        assert_eq!(sheet.regions.len(), 1);
        let expected = (85.0 * 2.0 + PI / 4.0 * (256.0 - 196.0)) * 100.0 + (PI / 4.0 * (25.0 - 9.0) + 16.0) * 22.0;
        assert!((volume - expected).abs() < 2.0, "{volume} vs {expected}");
        assert!(off < 0.01, "{off}");
    }

    /// Plates of 10 and 5 are told from their faces to be no sheet under 4.24; ones of 4 and 2 are left to be measured.
    #[test]
    fn a_thick_plate_is_told_by_its_faces_and_a_thin_one_is_measured() {
        use cad_values::{Plane, Vec3};
        use solidcraft_kernel::extrude;

        use super::{flat_and_thick, measure_sheet_body};
        use crate::{IDENTITY, ModelBody};

        let floor = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
        let corners = [Vec2::new(0.0, 0.0), Vec2::new(120.0, 0.0), Vec2::new(120.0, 90.0), Vec2::new(0.0, 90.0)];
        let outline = Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() };
        for (thick, told) in [(10.0, true), (5.0, true), (4.0, false), (2.0, false)] {
            let body = extrude(&floor, std::slice::from_ref(&outline), 0.0, thick).unwrap().remove(0);
            let mb = ModelBody::new("Plate".into(), body, 1);
            assert_eq!(flat_and_thick(&mb, 4.24), told, "{thick}");
            let read = measure_sheet_body(&mb, None, &[], &IDENTITY).unwrap();
            assert!((read.thickness - thick).abs() < 1e-9 && !read.folded, "{thick}: {read:?}");
        }
    }

    #[test]
    fn multi_cutout_bent_bracket_recognizes_and_converts_with_exact_flat_area() {
        use cad_values::{Plane, Vec3};
        use solidcraft_geom::Region2Geom;
        use solidcraft_kernel::{BoolOp, boolean, extrude};

        use super::{ConvertRule, ReliefShape, SheetFaces, SurfaceSheet, convert_surfaces, measure_sheet_body};
        use crate::{IDENTITY, ModelBody};

        // 2 mm thick 90° L-bracket (80 x 120 horizontal leg, 60 x 120 vertical leg) with 6 through-holes.
        let l_profile = Region2 {
            outer: Loop2::polygon(&[
                Vec2::new(0.0, 0.0),
                Vec2::new(80.0, 0.0),
                Vec2::new(80.0, 2.0),
                Vec2::new(2.0, 2.0),
                Vec2::new(2.0, 60.0),
                Vec2::new(0.0, 60.0),
            ]),
            holes: Vec::new(),
        };
        let mut body = extrude(&Plane::XY, std::slice::from_ref(&l_profile), 0.0, 120.0).unwrap().remove(0);

        let horiz = Plane::new(Vec3::ZERO, Vec3::Z, Vec3::X).unwrap();
        for (z, x) in [(30.0, 25.0), (90.0, 25.0), (30.0, 55.0), (90.0, 55.0)] {
            let circle = Region2 { outer: Loop2::circle(Vec2::new(z, x), 4.0), holes: Vec::new() };
            let hole = extrude(&horiz, std::slice::from_ref(&circle), -5.0, 10.0).unwrap().remove(0);
            body = boolean(&body, &hole, BoolOp::Cut).unwrap().unwrap();
        }
        let vert = Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap();
        for (y, z) in [(30.0, 40.0), (30.0, 80.0)] {
            let circle = Region2 { outer: Loop2::circle(Vec2::new(y, z), 4.0), holes: Vec::new() };
            let hole = extrude(&vert, std::slice::from_ref(&circle), -5.0, 10.0).unwrap().remove(0);
            body = boolean(&body, &hole, BoolOp::Cut).unwrap().unwrap();
        }

        let mb = ModelBody::new("Bracket".into(), body, 1);
        let measured = measure_sheet_body(&mb, None, &[], &IDENTITY).unwrap();
        assert!((measured.thickness - 2.0).abs() < 1e-9, "measured thickness {}", measured.thickness);

        let rule = ConvertRule {
            thickness: 2.0,
            k_factor: 0.5,
            bend_radius: 2.0,
            gap: 0.1,
            corner_relief: ReliefShape::Notch,
            corner_relief_size: 1.0,
            relief_width: 1.0,
            relief_depth: 1.0,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        let bend_pick = [Vec3::new(0.0, 0.0, 60.0)];

        // Recognize mode (`SheetFaces::Sheet`): exercises `behinds`, adjacency tables, and hole-vs-bend-band filter.
        let recognized =
            convert_surfaces(&mb, &|_| Ok(rule), &bend_pick, SheetFaces::Sheet { face: None, skip: &[], keep_radii: false }, &[], false, &IDENTITY)
                .unwrap();
        assert_eq!(recognized.own_thickness, Some(2.0));
        assert!((recognized.thickness - 2.0).abs() < 1e-9);
        assert_eq!(recognized.sheet.panels.len(), 2);
        assert_eq!(recognized.sheet.joints.len(), 1);
        let (rec_sheet, rec_solid) = SurfaceSheet::converted("Bracket", "T1", &recognized, 1, &crate::naming::face_names(&mb)).unwrap();
        assert!(rec_solid.validity().is_empty(), "{:?}", rec_solid.validity());
        assert_eq!(rec_sheet.regions.len(), 1);
        assert_eq!(rec_sheet.regions[0].holes.len(), 6);
        assert_eq!(rec_sheet.bends.len(), 1);

        // Flat length = (80 - 4) + (2 + 0.5 * 2) * PI / 2 + (60 - 4) = 132 + 1.5 * PI; width = 120; minus 6 * PI * 4^2.
        let expected_flat_area = (132.0 + 1.5 * PI) * 120.0 - 6.0 * PI * 16.0;
        let rec_flat_area = rec_sheet.regions[0].area();
        assert!((rec_flat_area - expected_flat_area).abs() < 0.05, "got flat area {rec_flat_area:.6}, expected {expected_flat_area:.6}");

        // Convert mode (`SheetFaces::Picked`, no engravings): exercises the skipped-`charts` fast path.
        let picked_faces = [Vec3::new(40.0, 0.0, 60.0), Vec3::new(0.0, 30.0, 60.0)];
        let converted = convert_surfaces(&mb, &|_| Ok(rule), &bend_pick, SheetFaces::Picked(&picked_faces), &[], false, &IDENTITY).unwrap();
        assert_eq!(converted.sheet.panels.len(), 2);
        assert_eq!(converted.sheet.joints.len(), 1);
        let (conv_sheet, conv_solid) = SurfaceSheet::converted("Bracket", "T1", &converted, 2, &crate::naming::face_names(&mb)).unwrap();
        assert!(conv_solid.validity().is_empty(), "{:?}", conv_solid.validity());
        assert_eq!(conv_sheet.regions.len(), 1);
        assert_eq!(conv_sheet.regions[0].holes.len(), 6);
        assert_eq!(conv_sheet.bends.len(), 1);
        assert!((conv_sheet.regions[0].area() - rec_flat_area).abs() < 1e-6);
    }
    fn review_source_plate() -> crate::SurfaceSheet {
        let rule = crate::ConvertRule {
            thickness: 2.0,
            k_factor: 0.5,
            bend_radius: 1.0,
            gap: 0.1,
            corner_relief: crate::sheet::ReliefShape::Notch,
            corner_relief_size: 0.0,
            relief_width: 0.0,
            relief_depth: 0.0,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        let region =
            Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(20.0, 0.0), Vec2::new(20.0, 10.0), Vec2::new(0.0, 10.0)]), holes: Vec::new() };
        crate::SurfaceSheet::base("Plate", "Rule", &rule, cad_values::Plane::XY, region, &[], 1).unwrap().0
    }

    #[test]
    fn side_cuts_keep_earlier_slits_and_skip_the_hole() {
        let mut sheet = review_source_plate();
        let p = Vec2::new;
        sheet.regions = vec![Region2 {
            outer: Loop2::polygon(&[p(0.0, 0.0), p(16.0, 0.0), p(16.0, 8.0), p(0.0, 8.0)]),
            holes: vec![Loop2::polygon(&[p(8.0, 2.0), p(8.0, 6.0), p(12.0, 6.0), p(12.0, 2.0)])],
        }];
        let cut = |x, y| [p(x, 4.0), p(y, 4.0)];
        sheet.slits = vec![cut(16.0, 14.0), cut(4.0, 2.0)];
        // Only x = 0..8 and 12..16 are material. The last cut retraces part of the first.
        sheet.cut_along(vec![cut(-8.0, 24.0), cut(7.0, 5.0)]);
        assert_eq!(sheet.slits, [cut(16.0, 14.0), cut(4.0, 2.0), cut(0.0, 2.0), cut(4.0, 8.0), cut(12.0, 14.0)]);
    }

    #[test]
    fn a_large_sketch_skips_mapping_sheet_walls_with_no_name_sources() {
        let mut sheet = review_source_plate();
        let panel = sheet.sheet.panels[0].name.clone();
        let outline = Loop2::polygon(&[Vec2::new(2.0, 2.0), Vec2::new(4.0, 2.0), Vec2::new(4.0, 4.0), Vec2::new(2.0, 4.0)]);
        let drawn = Region2 { outer: outline.clone(), holes: Vec::new() };
        let mut sketch = solidcraft_sketch::Sketch::new();
        for edge in &outline.segs {
            sketch.add_line(edge.start(), edge.end(), None, None, None).unwrap();
        }
        for i in 0..2000 {
            let y = 15.0 + f64::from(i);
            sketch.add_line(Vec2::new(0.0, y), Vec2::new(2.0, y), None, None, None).unwrap();
        }
        let mut solved = crate::SolvedSketch {
            guessed_side_names: false,
            feature: 2,
            name: "Large sketch".into(),
            plane: super::Plane::XY,
            report: solidcraft_sketch::solve(&mut sketch),
            sketch,
            profiles: Vec::new(),
            profiles_3d: Vec::new(),
            ends: Default::default(),
        };
        let mappings = std::cell::Cell::new(0);
        sheet.name_hole(&panel, &outline, 3, &solved, std::slice::from_ref(&drawn), &|p| {
            mappings.set(mappings.get() + 1);
            p
        });
        assert_eq!(mappings.get(), 0);
        let hole = &sheet.holes[0];
        let expected: Vec<_> = outline.segs.iter().map(|edge| (*edge, String::new(), None)).collect();
        assert_eq!(hole.segs, expected);

        solved.sketch.curves.truncate(outline.segs.len());
        sheet.name_hole(&panel, &outline, 4, &solved, std::slice::from_ref(&drawn), &|p| p);
        for ((edge, name, source), curve) in sheet.holes[1].segs.iter().zip(&solved.sketch.curves) {
            assert_eq!(name, &curve.id);
            assert_eq!(source, &Some(*edge));
        }
    }

    #[test]
    fn unknown_panel_origins_do_not_persist_a_geometry_only_sidecar() {
        let mut sheet = review_source_plate();
        let region = sheet.sheet.panels[0].region.clone();
        let name = sheet.sheet.panels[0].name.clone();
        sheet.remember_panel_origins(0, super::RegionOrigins::unknown(&region));
        assert!(sheet.converted_boundaries.is_empty());
        assert!(serde_json::to_value(&sheet).unwrap().get("converted_boundaries").is_none());
        let tag = Some(vec![super::ConvertedEdge { edge: 2, faces: [0, 1] }]);
        let mut known = super::RegionOrigins::unknown(&region);
        known.outer[0] = tag;
        sheet.remember_panel_origins(0, known.clone());
        assert_eq!(sheet.panel_origins(0), known);
        assert_eq!(sheet.converted_boundaries[&name].region, region);
        sheet.sheet.panels[0].region.outer.segs.rotate_left(1);
        assert_eq!(sheet.panel_origins(0), super::RegionOrigins::default(), "the stale-region guard remains active");
        sheet.remember_panel_origins(0, super::RegionOrigins::default());
        assert!(sheet.converted_boundaries.is_empty(), "a later observer decline removes stale evidence too");
    }

    #[test]
    fn countersink_patch_origins_use_the_builds_exhausted_history_allowance() {
        use solidcraft_geom::Loop2Geom as _;
        let mut sheet = review_source_plate();
        sheet.countersinks = [false, true]
            .into_iter()
            .map(|far| crate::Countersink {
                panel: 0,
                center: Vec2::new(10.0, 5.0),
                far,
                outer_radius: 3.0,
                half_angle: std::f64::consts::FRAC_PI_4,
                depth: 1.5,
                head_clearance: 0.0,
            })
            .collect();
        let dev = sheet.develop().unwrap();
        let region = Region2 { outer: sheet.sheet.panels[0].region.outer.clone(), holes: vec![Loop2::circle(Vec2::new(10.0, 5.0), 2.0).reversed()] };
        let tag = |edge| Some(vec![super::ConvertedEdge { edge, faces: [0, edge + 1] }]);
        let source = super::RegionOrigins { outer: (0..4).map(tag).collect(), holes: vec![vec![None; region.holes[0].segs.len()]] };
        let pieces = vec![(super::Piece::Panel(0), region)];
        let normal = sheet.solid_pieces_for_countersinks(&dev, &pieces, std::slice::from_ref(&source), &mut super::FlatWork::new()).unwrap();
        assert!(normal.origins.iter().flat_map(|r| &r.outer).any(Option::is_some), "the unchanged outer boundary remains observable");
        let mut spent = super::FlatWork::new();
        assert!(!spent.charge_history(None));
        let unknown = sheet.solid_pieces_for_countersinks(&dev, &pieces, std::slice::from_ref(&source), &mut spent).unwrap();
        assert_eq!(unknown.geometry, normal.geometry, "the observer cannot change the opposing-cone patch");
        assert!(unknown.origins.iter().flat_map(|r| r.outer.iter().chain(r.holes.iter().flatten())).all(Option::is_none));
        assert!(!spent.charge_history(Some(1)), "patch rounds never reset the build allowance");
    }

    #[test]
    fn observed_rigid_regions_report_the_actual_canonical_and_zero_area_loop_orders() {
        use solidcraft_geom::Loop2Geom as _;
        let outer = Loop2::polygon(&[Vec2::ZERO, Vec2::new(4.0, 0.0), Vec2::new(4.0, 4.0), Vec2::new(0.0, 4.0)]);
        let hole = Loop2::polygon(&[Vec2::new(1.0, 1.0), Vec2::new(2.0, 1.0), Vec2::new(2.0, 2.0), Vec2::new(1.0, 2.0)]);
        let zero = Loop2::polygon(&[Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(2.0, 0.0)]);
        for (region, want) in [
            (Region2 { outer: outer.clone(), holes: vec![hole.reversed()] }, vec![(0, 4, true), (1, 4, true)]),
            (Region2 { outer: outer.reversed(), holes: vec![hole] }, vec![(0, 4, false), (1, 4, false)]),
            (Region2 { outer: zero.clone(), holes: vec![zero] }, vec![(0, 3, false), (1, 3, true)]),
        ] {
            let f = |p: Vec2| Vec2::new(-p.x, p.y);
            let plain = super::rigid_region(&region, f);
            let mut events = Vec::new();
            let mut observe = |i, n, reversed| events.push((i, n, reversed));
            let watched = super::rigid_region_observed(&region, f, Some(&mut observe));
            assert_eq!(watched, plain);
            assert_eq!(events, want);
        }
    }

    /// An arc read from its circle's seam (an imported plate's corner): its edge comes as a spline
    /// whose first span is 1e-12 long, a knot a hair past the edge's start, then the quarter
    /// circle. Read at a tolerance it is that quarter's one conic, from the edge's start; with no
    /// tolerance the short span is a segment of its own. A plate's face bounded by it, with a hole
    /// at the arc's centre, intersects the same face read from each other start of its outline, as
    /// Recognize intersects a face with the one behind it: with the short span a segment of its
    /// own, every start but the first fails (status 1001).
    #[test]
    fn a_span_shorter_than_the_tolerance_runs_on_into_its_neighbour() {
        use solidcraft_geom::Region2Geom;
        use solidcraft_kernel::{BoolOp, PlanarPiece, PlanarSpline, planar_regions_boolean};
        let r = 3.6;
        let (a, apex, b) = (Vec2::new(r, 0.0), Vec2::new(r, r), Vec2::new(0.0, r));
        let (first, second) = (Vec2::new(r, -2e-12), Vec2::new(r, -1e-12));
        let start = 4.0 - 1.1e-12;
        let piece = PlanarPiece::Spline(PlanarSpline {
            degree: 2,
            knots: vec![start, start, start, 4.0, 4.0, 4.5, 4.5, 4.5],
            points: vec![first, second, a, apex, b],
            weights: vec![1.0, 1.0, 1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0],
        });
        let read = super::segments(std::slice::from_ref(&piece), 1e-6).unwrap_or_default();
        let [Seg2::Conic { a: from, apex: corner, b: to, w }] = read.as_slice() else { panic!("one conic, not {read:?}") };
        assert_eq!((*from, *corner, *to), (first, apex, b));
        assert!((w - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-12, "{w}");
        assert_eq!(super::segments(std::slice::from_ref(&piece), 0.0).map(|s| s.len()), Some(2));
        let corner_lines = [
            (b, Vec2::new(-1.0, r)),
            (Vec2::new(-1.0, r), Vec2::new(-1.0, -1.0)),
            (Vec2::new(-1.0, -1.0), Vec2::new(r, -1.0)),
            (Vec2::new(r, -1.0), first),
        ];
        let outline: Vec<Seg2> = read.iter().copied().chain(corner_lines.iter().map(|&(a, b)| Seg2::Line { a, b })).collect();
        let hole = Loop2 { segs: vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 0.8, start: 0.0, sweep: -2.0 * PI }] };
        let face = Region2 { outer: Loop2 { segs: outline.clone() }, holes: vec![hole.clone()] };
        let want = PI * r * r / 4.0 + (r + 1.0) + r - PI * 0.64;
        for k in 0..outline.len() {
            let mut from_k = outline.clone();
            from_k.rotate_left(k);
            let behind = Region2 { outer: Loop2 { segs: from_k }, holes: vec![hole.clone()] };
            let both = planar_regions_boolean(std::slice::from_ref(&face), std::slice::from_ref(&behind), BoolOp::Intersect, 9.4e-6)
                .unwrap_or_else(|e| panic!("start {k}: {e}"));
            let area: f64 = both.iter().map(Region2::area).sum();
            assert!((area - want).abs() < 1e-6, "start {k}: {area} against {want}");
        }
    }

    /// Two strips 10 × 10 join a plate to a far plate, each with two 90° bends (1 mm sheet, R 1,
    /// K 0.5): the plates are joined two ways, a ring. Both stepping the same way, the far plate
    /// lands where either strip puts it, laid flat and folded: the ring closes, and the sheet
    /// folds. With the second strip stepping the other way (its bends turned away from the
    /// material first), each strip still lays out as long, so the ring closes flat; folded, the
    /// far plate lands above the plate through one strip and below it through the other: refused.
    #[test]
    fn a_ring_that_closes_flat_but_parts_folded_is_refused() {
        use solidcraft_feature_sheet_metal::{Anchor, Bend, Datum, Joint, JointKind, Panel, Relief, Rigid2, Rigid3, Sheet, Tail, ZoneEnds, develop};
        use solidcraft_geom::Loop2Geom;

        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
            let pts = [Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)];
            Region2 { outer: Loop2::polygon(&pts).ccw(), holes: Vec::new() }
        };
        let bend = |toward_material: bool| Bend {
            angle: PI / 2.0,
            radius: 1.0,
            toward_material,
            datum: Datum::Sharp,
            length: 10.0,
            ends: ZoneEnds { near: (0.0, 10.0), far: (0.0, 10.0) },
            tails: (Tail::Keep, Tail::Keep),
            relief: (Relief::None, Relief::None),
            k_factor: None,
            keeps_overhang: [[false; 2]; 2],
        };
        let joint = |a: usize, b: usize, at: Vec2, toward: bool| Joint {
            a: Anchor { panel: a, origin: at, dir: Vec2::X },
            b: Anchor { panel: b, origin: at, dir: Vec2::X },
            kind: JointKind::Bend(bend(toward)),
        };
        let sheet = |alike: bool| Sheet {
            thickness: 1.0,
            k_factor: 0.5,
            panels: [
                ("plate", rect(0.0, 0.0, 30.0, 20.0)),
                ("one", rect(0.0, -10.0, 10.0, 0.0)),
                ("two", rect(20.0, -10.0, 30.0, 0.0)),
                ("far", rect(0.0, -30.0, 30.0, -10.0)),
            ]
            .into_iter()
            .map(|(name, region)| Panel { name: name.into(), region, ..Panel::default() })
            .collect(),
            joints: vec![
                joint(0, 1, Vec2::new(0.0, 0.0), true),
                joint(1, 3, Vec2::new(0.0, -10.0), false),
                joint(0, 2, Vec2::new(20.0, 0.0), alike),
                joint(2, 3, Vec2::new(20.0, -10.0), !alike),
            ],
            corners: Vec::new(),
            cuts: Vec::new(),
        };
        let places = [Some(Rigid3::IDENTITY), None, None, None];
        for alike in [true, false] {
            let sheet = sheet(alike);
            let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_else(|e| panic!("the sheet lays out: {e}"));
            let [ring] = dev.loops.as_slice() else { panic!("one ring: {:?}", dev.loops) };
            assert!(super::ring_closes(ring.distance, ring.angle, 1e-6), "laid flat, the ring closes: {ring:?}");
            match super::fold_onto(&sheet, &dev, &places) {
                Ok(_) if alike => {}
                Err(e) if !alike => assert!(
                    e.to_string().contains("closes a ring of bends and seams that parts") && e.to_string().contains("at far when folded"),
                    "{e}"
                ),
                other => panic!("alike {alike}: {:?}", other.map(|f| f.loops)),
            }
        }
    }

    // `strip_steps`, which reads an edge's points once and only for a pair its cheap tests keep,
    // against the original pair loop of `read_surfaces` kept below, which read both edges' points
    // for every pair before testing anything.
    //
    // `strip_steps_bench` (ignored; run with `--ignored --nocapture`) prints the edge readings each
    // one makes on a plate face with holes, on a strip step, and on the seeded random cases.

    type Found = Vec<(usize, usize, usize, usize)>;

    /// The original pair loop of `read_surfaces`, its closures passed in as `strip_steps` takes them
    /// (`level` with the plane face already given): both edges' points read for every pair, then
    /// every test.
    fn strip_steps_old<P>(
        meets: &[(usize, usize)],
        level: impl Fn(usize) -> Option<P>,
        joined: impl Fn(usize, usize) -> bool,
        beside: impl Fn(usize, usize) -> bool,
        along: impl Fn(usize) -> Option<Vec<Vec3>>,
        low: impl Fn(&P, &Vec3) -> bool,
        on: impl Fn(usize, &[Vec3]) -> bool,
    ) -> Found {
        let mut found = Vec::new();
        for (i, &(ex, gx)) in meets.iter().enumerate() {
            for &(ey, gy) in meets.iter().skip(i + 1) {
                let is_joined = joined(gx, gy);
                let (Some(p1), Some(_), Some(px), Some(py)) = (level(gx), level(gy), along(ex), along(ey)) else { continue };
                let is_low = px.iter().chain(&py).all(|p| low(&p1, p));
                if is_joined || !beside(gx, gy) || !is_low {
                    continue;
                }
                if on(ex, &py) {
                    found.push((ex, gx, ey, gy));
                } else if on(ey, &px) {
                    found.push((ey, gy, ex, gx));
                }
            }
        }
        found
    }

    /// One plane face's edges and what each test answers. A face's `level` is the depth its points
    /// must lie within (`low`: `|z| <= level`); an edge lies `on` another when every point's `y` is at
    /// most the other's `reach`.
    #[derive(Clone, Debug, Default)]
    struct Case {
        meets: Vec<(usize, usize)>,
        level: Vec<Option<f64>>,
        joined: Vec<(usize, usize)>,
        beside: Vec<Vec<bool>>,
        points: Vec<Option<Vec<Vec3>>>,
        reach: Vec<f64>,
    }

    /// How often each test ran.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    struct Counts {
        along: usize,
        beside: usize,
        on: usize,
    }

    /// `case` through `strip_steps` (or, `old`, the original), with how often each test ran.
    fn run(case: &Case, old: bool) -> (Found, Counts) {
        let (along_n, beside_n, on_n) = (Cell::new(0), Cell::new(0), Cell::new(0));
        let level = |g: usize| case.level.get(g).copied().flatten();
        let joined = |gx: usize, gy: usize| case.joined.iter().any(|&(a, b)| (a, b) == (gx, gy) || (a, b) == (gy, gx));
        let beside = |gx: usize, gy: usize| {
            beside_n.set(beside_n.get() + 1);
            case.beside.get(gx).and_then(|row| row.get(gy)).copied().unwrap_or(false)
        };
        let along = |e: usize| {
            along_n.set(along_n.get() + 1);
            case.points.get(e).cloned().flatten()
        };
        let low = |t: &f64, p: &Vec3| p.z.abs() <= *t;
        let on = |e: usize, ps: &[Vec3]| {
            on_n.set(on_n.get() + 1);
            case.reach.get(e).is_some_and(|r| ps.iter().all(|p| p.y <= *r))
        };
        let found = if old {
            strip_steps_old(&case.meets, level, joined, beside, along, low, on)
        } else {
            strip_steps(&case.meets, level, joined, beside, along, low, on)
        };
        (found, Counts { along: along_n.get(), beside: beside_n.get(), on: on_n.get() })
    }

    /// Both, checked to agree: the same steps in the same order, and `on` asked the same number of
    /// times. The new one reads each edge of `meets` at most once.
    fn both(case: &Case) -> (Found, Counts, Counts) {
        let (old, before) = run(case, true);
        let (new, after) = run(case, false);
        assert_eq!(new, old, "{case:?}");
        assert_eq!(after.on, before.on, "{case:?}");
        assert!(after.along <= case.meets.len() && after.along <= before.along, "{case:?}: {before:?} → {after:?}");
        (new, before, after)
    }

    /// A small deterministic generator for seeded test data.
    struct Lcg(u64);
    impl Lcg {
        fn bits(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            self.0 >> 11
        }
        fn below(&mut self, n: usize) -> usize {
            (self.bits() % n.max(1) as u64) as usize
        }
        fn chance(&mut self, p: f64) -> bool {
            (self.bits() as f64 / (1u64 << 53) as f64) < p
        }
        /// Mostly within ±2, sometimes exactly at a depth or reach, not a number, infinite or huge.
        fn coord(&mut self) -> f64 {
            match self.below(20) {
                0 => f64::NAN,
                1 => f64::INFINITY,
                2 => f64::NEG_INFINITY,
                3 => 1e300,
                4 => 1.0,
                5 => -1.0,
                6 => 0.5,
                _ => self.bits() as f64 / (1u64 << 53) as f64 * 4.0 - 2.0,
            }
        }
    }

    fn random_case(rng: &mut Lcg) -> Case {
        let (faces, edges) = (1 + rng.below(7), 1 + rng.below(12));
        let meets: Vec<(usize, usize)> = (0..rng.below(14)).map(|_| (rng.below(edges), rng.below(faces))).collect();
        let depths = [0.5, 1.0, 2.0, f64::NAN, f64::INFINITY];
        let level: Vec<Option<f64>> =
            (0..faces).map(|_| if rng.chance(0.75) { depths.get(rng.below(depths.len())).copied() } else { None }).collect();
        let joined: Vec<(usize, usize)> = (0..rng.below(3)).map(|_| (rng.below(faces), rng.below(faces))).collect();
        let beside: Vec<Vec<bool>> = (0..faces).map(|_| (0..faces).map(|_| rng.chance(0.6)).collect::<Vec<bool>>()).collect();
        let points: Vec<Option<Vec<Vec3>>> = (0..edges)
            .map(|_| {
                if rng.chance(0.1) {
                    return None;
                }
                Some((0..rng.below(5)).map(|_| Vec3::new(rng.coord(), rng.coord(), rng.coord() * 0.5)).collect())
            })
            .collect();
        let reach: Vec<f64> = (0..edges).map(|_| rng.coord()).collect();
        Case { meets, level, joined, beside, points, reach }
    }

    /// A plate's top face with `holes` round holes through it: its four sides, planes square to it,
    /// and each hole's wall, a cylinder (no level), met along two half circles. No two sides are
    /// beside each other (neighbours are square, opposite ones a plate's width apart).
    fn plate(holes: usize) -> Case {
        let sides = 4;
        let faces = 1 + sides + holes;
        let mut case = Case { level: vec![None; faces], beside: vec![vec![false; faces]; faces], ..Case::default() };
        for s in 0..sides {
            case.meets.push((s, 1 + s));
            case.level[1 + s] = Some(1.0);
            case.points.push(Some(vec![Vec3::new(s as f64, 0.0, 0.0), Vec3::new(s as f64 + 1.0, 0.0, 0.0)]));
        }
        for h in 0..holes {
            for _ in 0..2 {
                case.meets.push((case.points.len(), 1 + sides + h));
                case.points.push(Some((0..16).map(|k| Vec3::new(h as f64, k as f64, 0.0)).collect()));
            }
        }
        case.reach = vec![0.0; case.points.len()];
        case
    }

    /// A wall's end (the plane face) with four edges round it: to faces 1 and 3, level with each
    /// other and beside each other, along edges 0 and 2, which lie low and one along the other, and
    /// to faces 2 and 4 across its ends.
    fn strip() -> Case {
        let mut beside = vec![vec![false; 5]; 5];
        beside[1][3] = true;
        beside[3][1] = true;
        let line = |z: f64| Some(vec![Vec3::new(0.0, 0.0, z), Vec3::new(10.0, 0.0, z)]);
        Case {
            meets: vec![(0, 1), (1, 2), (2, 3), (3, 4)],
            level: vec![None, Some(1.0), Some(1.0), Some(1.0), Some(1.0)],
            joined: Vec::new(),
            beside,
            points: vec![line(0.0), line(5.0), line(0.0), line(5.0)],
            reach: vec![0.0; 4],
        }
    }

    #[test]
    fn seeded_random_faces_find_the_same_steps_in_the_same_order() {
        let mut rng = Lcg(0x2813_9000_5EED_0001);
        let (mut kept, mut several) = (0, 0);
        for _ in 0..4000 {
            let case = random_case(&mut rng);
            let (found, _, _) = both(&case);
            kept += usize::from(!found.is_empty());
            several += usize::from(found.len() > 1);
        }
        // Not vacuous: steps are found (1317 faces), and many faces find more than one (951), where
        // their order counts.
        assert!(kept > 1000 && several > 500, "{kept} faces with a step, {several} with more than one");
    }

    #[test]
    fn no_pair_reads_nothing() {
        for meets in [vec![], vec![(0, 1)]] {
            let case = Case { meets, level: vec![None, Some(1.0)], beside: vec![vec![true; 2]; 2], points: vec![line_at(0.0)], ..Case::default() };
            let (found, before, after) = both(&case);
            assert!(found.is_empty());
            assert_eq!((before.along, after.along), (0, 0));
        }
    }

    fn line_at(z: f64) -> Option<Vec<Vec3>> {
        Some(vec![Vec3::new(0.0, 0.0, z), Vec3::new(1.0, 0.0, z)])
    }

    /// The edge cases each test decides: points exactly at the depth (kept), just past it, not a
    /// number or infinite (dropped); an edge whose points cannot be read (`None`); an edge read as no
    /// points (`Some` of an empty list, which every `all` keeps); a joined pair; a level that is not a
    /// number; one face met twice, and the same edge twice; faces not beside; an edge and a face that
    /// are not there.
    #[test]
    fn edge_cases_match_the_original() {
        let base = || {
            let mut c = strip();
            c.beside = vec![vec![true; 5]; 5];
            c
        };
        let mut cases = Vec::new();
        for z in [1.0, 1.0 + f64::EPSILON, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300] {
            let mut c = base();
            c.points[2] = line_at(z);
            cases.push(c);
        }
        for reach in [0.0, -f64::MIN_POSITIVE, f64::NAN, f64::INFINITY] {
            let mut c = base();
            c.reach[0] = reach;
            cases.push(c);
        }
        let mut c = base();
        c.points[2] = None;
        cases.push(c);
        let mut c = base();
        c.points[1] = Some(Vec::new());
        cases.push(c);
        let mut c = base();
        c.joined = vec![(3, 1)];
        cases.push(c);
        let mut c = base();
        c.level[3] = Some(f64::NAN);
        cases.push(c);
        let mut c = base();
        c.meets = vec![(0, 1), (2, 1), (0, 1), (2, 3), (2, 3)];
        cases.push(c);
        let mut c = base();
        c.beside[1][3] = false;
        cases.push(c);
        let mut c = base();
        c.meets.push((7, 9));
        cases.push(c);
        let mut found_any = false;
        for c in &cases {
            found_any |= !both(c).0.is_empty();
        }
        assert!(found_any);
    }

    /// The plate face's pairs are all turned away by the cheap tests, so no edge is read, where the
    /// original read both edges of every pair; the strip step reads only its own two edges.
    #[test]
    fn edges_are_read_only_for_pairs_the_cheap_tests_keep() {
        let (found, before, after) = both(&plate(40));
        assert!(found.is_empty());
        assert_eq!((before.along, after.along), (84 * 83, 0));
        assert_eq!(before.beside, after.beside);
        let (found, before, after) = both(&strip());
        assert_eq!(found, vec![(0, 1, 2, 3)]);
        assert_eq!((before.along, after.along), (12, 2));
        assert!(after.along * 6 <= before.along);
    }

    #[test]
    #[ignore = "bench: prints the edge readings before and after"]
    fn strip_steps_bench() {
        let mut rng = Lcg(0x2813_9000_5EED_0001);
        let random: Vec<Case> = (0..4000).map(|_| random_case(&mut rng)).collect();
        let rows = [
            ("plate face, 40 holes (84 edges)", vec![plate(40)]),
            ("wall's end strip step (4 edges)", vec![strip()]),
            ("4000 seeded random faces", random),
        ];
        println!("| Scenario | Before | After | Speedup |");
        println!("|---|---|---|---|");
        for (name, cases) in rows {
            let (mut before, mut after) = (0, 0);
            for c in &cases {
                let (_, b, a) = both(c);
                before += b.along;
                after += a.along;
            }
            let speedup = if after == 0 { "no edge read".to_string() } else { format!("{:.1}x", before as f64 / after as f64) };
            println!("| {name}: edge readings | {before} | {after} | {speedup} |");
        }
    }

    /// A plate 100 x 80 x 2 with `nx` by `ny` square holes, 2 + 4 + 4 `nx` `ny` faces.
    fn holed_plate(nx: usize, ny: usize) -> crate::ModelBody {
        use solidcraft_geom::Loop2Geom;
        let rectangle = |x: f64, y: f64, w: f64, h: f64| {
            let corners = [Vec2::new(x, y), Vec2::new(x + w, y), Vec2::new(x + w, y + h), Vec2::new(x, y + h)];
            Loop2::polygon(&corners)
        };
        let (px, py) = (90.0 / nx as f64, 70.0 / ny as f64);
        let side = px.min(py) / 2.0;
        let mut holes = Vec::new();
        for i in 0..nx {
            for j in 0..ny {
                holes.push(rectangle(5.0 + px * i as f64 + side / 2.0, 5.0 + py * j as f64 + side / 2.0, side, side).reversed());
            }
        }
        let region = Region2 { outer: rectangle(0.0, 0.0, 100.0, 80.0), holes };
        let body = solidcraft_kernel::extrude(&cad_values::Plane::XY, &[region], 0.0, 2.0).unwrap().remove(0);
        crate::ModelBody::new("Plate".into(), body, 1)
    }

    /// `body` recognized and made the sheet of a rule of its own thickness, and what it has cut in
    /// it read onto that, as Recognize Sheet Metal does.
    fn sheet_of(body: &crate::ModelBody) -> crate::Result<crate::SurfaceSheet> {
        let rule = super::ConvertRule {
            thickness: 2.0,
            k_factor: 0.44,
            bend_radius: 2.0,
            gap: 0.5,
            corner_relief: super::ReliefShape::Notch,
            corner_relief_size: 1.0,
            relief_width: 1.0,
            relief_depth: 1.0,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        let faces = super::SheetFaces::Sheet { face: None, skip: &[], keep_radii: false };
        let read = super::convert_surfaces(body, &|_| Ok(rule), &[], faces, &[], false, &crate::IDENTITY)?;
        let (sheet, solid) = crate::SurfaceSheet::converted("Plate", "T1", &read, 1, &crate::naming::face_names(body))?;
        Ok(crate::sheet_surface_cuts::engraved(&sheet, &solid, &body.body, read.drawn_places.as_deref())?.0)
    }

    /// Counts the questions whether to stop, answers yes from question `from` on, and keeps where the
    /// work was at each that came more than `slow` after the one before.
    struct Asked {
        from: usize,
        slow: std::time::Duration,
        asked: std::sync::atomic::AtomicUsize,
        last: std::sync::Mutex<(std::time::Instant, Vec<(std::time::Duration, String)>)>,
    }

    impl Asked {
        fn new(from: usize, slow: std::time::Duration) -> std::sync::Arc<Asked> {
            let last = std::sync::Mutex::new((std::time::Instant::now(), Vec::new()));
            std::sync::Arc::new(Asked { from, slow, asked: Default::default(), last })
        }
        fn count(&self) -> usize {
            self.asked.load(std::sync::atomic::Ordering::Relaxed)
        }
    }

    impl solidcraft_kernel::watch::Watch for Asked {
        fn cancelled(&self) -> bool {
            let mut last = self.last.lock().unwrap();
            let waited = last.0.elapsed();
            if waited > self.slow {
                last.1.push((waited, std::backtrace::Backtrace::force_capture().to_string()));
            }
            last.0 = std::time::Instant::now();
            self.asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= self.from
        }
        fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
    }

    /// Review of #40299: a Cancel during Recognize was seen only once the whole body was read. The plate
    /// has 2 + 4 + 4 * 12 = 54 faces, and the reading asks at least once for each. Told to stop at any
    /// question, it ends with the cancel, having asked fewer times more than there are faces, and never
    /// reads as a refusal of the body.
    #[test]
    fn a_conversion_asks_at_every_face_whether_to_stop() {
        let body = holed_plate(4, 3);
        let never = std::time::Duration::MAX;
        let all = Asked::new(usize::MAX, never);
        let sheet = solidcraft_kernel::watch::watching(all.clone(), || sheet_of(&body)).unwrap();
        assert_eq!((sheet.sheet.panels.len(), sheet.regions[0].holes.len()), (1, 12));
        let asked = all.count();
        assert!(asked > 216, "{asked} questions");
        for from in [0, 1, 54, 108, 216, asked / 2, asked * 3 / 4] {
            let stop = Asked::new(from, never);
            let error = solidcraft_kernel::watch::watching(stop.clone(), || sheet_of(&body)).unwrap_err().to_string();
            assert!(error.contains("cancel"), "stopped at {from} of {asked}: {error}");
            assert!(stop.count() < from + 54, "stopped at {from} of {asked}, but asked {} times", stop.count());
        }
    }

    /// The longest times a conversion of a plate with 300 holes goes without asking whether to stop,
    /// and where it was at the question after each.
    #[test]
    #[ignore = "bench: prints the longest waits between two questions"]
    fn conversion_waits_bench() {
        let body = holed_plate(20, 15);
        let watch = Asked::new(usize::MAX, std::time::Duration::from_millis(50));
        let start = std::time::Instant::now();
        solidcraft_kernel::watch::watching(watch.clone(), || sheet_of(&body)).unwrap();
        println!("{:?} in all, {} questions", start.elapsed(), watch.count());
        let mut waits = watch.last.lock().unwrap().1.clone();
        waits.sort_by_key(|w| std::cmp::Reverse(w.0));
        for (waited, at) in waits.iter().take(12) {
            println!("{waited:?}");
            at.lines().filter(|l| l.contains("sheet_surface")).take(6).for_each(|l| println!("    {}", l.trim()));
        }
    }
}

#[cfg(test)]
mod settled_again_tests {
    use super::*;

    fn rect(x0: f64, x1: f64, y0: f64, y1: f64) -> Region2 {
        Region2 { outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]), holes: Vec::new() }
    }

    /// A floor and a wall bent along X on an edge `length` long, the floor's far side slanting
    /// away from the bend and ripped from a third panel that stands on it (drawn with no material
    /// of its own). A fourth panel, free, lies across the bend's far end.
    fn corner(length: f64, gap: f64) -> (Sheet, Vec<Rigid3>) {
        let (x, y, z) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let side = 10.0_f64.det_hypot(40.0);
        let way = Vec2::new(10.0 / side, 40.0 / side);
        let up = Vec3::new(way.x, way.y, 0.0);
        let inward = Vec3::new(-way.y, way.x, 0.0);
        let places = vec![
            Rigid3 { x, y, z, shift: Vec3::default() },
            Rigid3 { x, y: -z, z: y, shift: Vec3::default() },
            Rigid3 { x: up, y: -z, z: inward, shift: x * length },
            Rigid3 { x, y, z, shift: z * 2.0 },
        ];
        let panel = |region: Region2| Panel { name: String::new(), surface: Surface::Plane, region };
        let floor = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(length, 0.0), Vec2::new(length + 10.0, 40.0), Vec2::new(0.0, 40.0)]),
            holes: Vec::new(),
        };
        let panels =
            vec![panel(floor), panel(rect(0.0, length, -40.0, 0.0)), panel(Region2::default()), panel(rect(length - 40.0, length, 0.0, 9.0))];
        let anchor = |panel: usize, origin: Vec2, dir: Vec2| Anchor { panel, origin, dir };
        let along = Vec2::new(1.0, 0.0);
        let bend = Bend {
            angle: std::f64::consts::FRAC_PI_2,
            radius: 5.0,
            toward_material: true,
            datum: Datum::Sharp,
            length,
            ends: ZoneEnds { near: (0.0, length), far: (0.0, length) },
            tails: (Tail::Keep, Tail::Keep),
            relief: (Relief::None, Relief::None),
            k_factor: None,
            keeps_overhang: [[false; 2]; 2],
        };
        let corner = Vec2::new(length, 0.0);
        let rip = Rip {
            edges: (vec![corner, corner + Vec2::new(10.0, 40.0)], vec![Vec2::default(), Vec2::new(side, 0.0)]),
            curves: (Vec::new(), Vec::new()),
            turns: vec![std::f64::consts::FRAC_PI_2; 2],
            lap: Lap::Miter { gap },
            source: None,
        };
        let joints = vec![
            Joint { a: anchor(0, Vec2::default(), along), b: anchor(1, Vec2::default(), along), kind: JointKind::Bend(bend) },
            Joint { a: anchor(0, corner, way), b: anchor(2, Vec2::default(), along), kind: JointKind::Rip(rip) },
        ];
        (Sheet { thickness: 4.0, k_factor: 0.44, panels, joints, ..Sheet::default() }, places)
    }

    /// Settles `sheet` and gives where its bend ends, along its `a` anchor.
    fn settled(sheet: &mut Sheet, places: &[Rigid3], gap: f64) -> f64 {
        let reliefs = Reliefs { gap, corner: CornerRelief::Notch, corner_size: 8.0, width: 2.0, depth: 1.0, shape: BendReliefShape::Rectangular };
        settle(sheet, places, &reliefs, true, &|_| None, &|_| None, &|_, _| false, 1e-6, &|_| String::new(), &mut Vec::new())
            .unwrap_or_else(|e| panic!("{e}"));
        match sheet.joints.first().map(|j| &j.kind) {
            Some(JointKind::Bend(bend)) => bend.ends.near.1,
            _ => panic!("no bend"),
        }
    }

    /// #35576: a bend with nothing clear short of the rip's plane ends at the plane's setback, and
    /// stays there when the panel that held it is trimmed and the sheet settled again. Stored as
    /// `length - most`, the setback reads back a rounding above `most` for some lengths.
    #[test]
    fn a_bend_held_at_the_rips_plane_stays_there_when_the_panel_beside_it_is_trimmed() {
        let mut rounded_up = 0;
        for gap in [1.0, 1.1, 1.2, 1.3, 1.4] {
            for length in [40.0, 100.0, 200.0, 400.0, 800.0, 1600.0, 3200.0] {
                let (mut sheet, places) = corner(length, gap);
                let held = settled(&mut sheet, &places, gap);
                // The rip's plane's own setback, as `settle` works it out.
                let (bent, rips) = in_space(&sheet, &places);
                let (Some(b), Some(m)) = (bent.first(), rips.first().and_then(|r| r.2.first().copied().flatten())) else { panic!("no bend or rip") };
                let [start, end] = b.ends;
                let into = (start - end).normalized().unwrap_or_else(|| panic!("no edge"));
                let most = bend_cut(end, into, m, b.normals, b.toward, b.radius, sheet.thickness, gap).unwrap_or_else(|| panic!("no cut"));
                assert!((length - held - most).abs() < 1e-9, "{length}: ends at {held}, the plane's setback is {most}");
                if length - held > most {
                    rounded_up += 1;
                }
                // Trimmed clear of the bend's end, the panel leaves room to the corner.
                let trimmed = rect(length - 40.0, length - 30.0, 0.0, 9.0);
                let (mut fresh, _) = corner(length, gap);
                for s in [&mut sheet, &mut fresh] {
                    if let Some(p) = s.panels.get_mut(3) {
                        p.region = trimmed.clone();
                    }
                }
                let open = settled(&mut fresh, &places, gap);
                assert!(open > held + 9.0, "{length}: {open} against {held}");
                for _ in 0..5 {
                    let again = settled(&mut sheet, &places, gap);
                    assert!((again - held).abs() < 1e-9, "{length}: {again} from {held}");
                }
            }
        }
        assert!(rounded_up > 0, "no length read back above the plane's setback");
    }
}
