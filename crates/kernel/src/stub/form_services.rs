//! The stub build's Forms maths, under the names the solidcore build re-exports from its adapter
//! (`solidcraft_kernel::form_services`). The stub has no kernel: a call that can refuse refuses
//! with [`NO_KERNEL`]; one that cannot answers a value no caller takes for a real one (false,
//! NaN), counted as unanswered. Its types are the plain data the feature builds or reads.
// The stub answers without reading the arguments.
#![allow(unused_variables)]

use std::fmt;

use super::NO_KERNEL;

/// A Forms call refused by the stub build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused(&'static str);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {NO_KERNEL}", self.0)
    }
}

impl std::error::Error for Refused {}

/// A Forms answer, or the stub's refusal.
pub type Result<T> = std::result::Result<T, Refused>;

fn refused<T>(call: &'static str) -> Result<T> {
    Err(Refused(call))
}

fn nan() -> cad_values::Vec3 {
    cad_values::Vec3::new(f64::NAN, f64::NAN, f64::NAN)
}

/// Control cages: primitives, extrusion, projection, offsets and cubic tensor fits.
pub mod form_cage {
    use super::{Result, refused};
    use crate::stub::unanswered;
    use cad_values::Vec3;

    /// The most controls an editable cage may have (solidcore's bound).
    pub const MAX_POINTS: usize = 200_000;
    /// The most faces an editable cage may have (solidcore's bound).
    pub const MAX_FACES: usize = 200_000;
    /// The most rows of faces a bridge may have (solidcore's bound).
    pub const MAX_BRIDGE_SEGMENTS: usize = 64;

    /// A cage primitive's family.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Primitive {
        /// A rectangular solid.
        Box,
        /// An open rectangular grid.
        Plane,
        /// A spherified cube.
        Quadball,
        /// A cylinder with quad end caps.
        Cylinder,
        /// A latitude-longitude sphere with quad poles.
        Sphere,
        /// A periodic torus.
        Torus,
        /// A hollow, closed tube.
        Tube,
        /// A capped pipe on an open sampled path.
        Pipe,
    }

    /// Project onto a line or a plane.
    #[derive(Clone, Copy, Debug)]
    pub enum Projection {
        /// Project onto a line.
        Line,
        /// Project onto a plane.
        Plane,
    }

    /// Smooth, or Even out along the cage.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Smoothing {
        /// Toward the neighbours' average.
        Smooth,
        /// The part of that step along the cage.
        EvenOut,
    }

    /// One level of a cage and the points that move in it.
    #[derive(Clone, Copy)]
    pub struct SmoothLevel<'a> {
        /// The corners of each face.
        pub faces: &'a [Vec<usize>],
        /// Edges with a crease.
        pub creased_edges: &'a [[usize; 2]],
        /// Points that may move, with their weights.
        pub moving: &'a [(usize, f64)],
    }

    /// One point that slides, and the points that give its way.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct SlideRail {
        /// The point that moves.
        pub point: usize,
        /// The other end of the edge it slides along.
        pub toward: usize,
        /// The point on the other side, for a way along the curve through the three.
        pub behind: Option<usize>,
    }

    /// How far the points slide.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum SlideAmount {
        /// A share of each point's way to the next point.
        Fraction(f64),
        /// A length in millimetres.
        Distance(f64),
    }

    /// A distance that is not shorter than every edge the points slide along.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct TooFar {
        /// The length of the shortest of those edges, in millimetres.
        pub shortest: f64,
    }

    /// What an extrusion moves: face slots onto the cap, or a strip on true free edges.
    #[derive(Clone, Copy, Debug)]
    pub enum ExtrusionSelection<'a> {
        /// Move these face slots onto the cap.
        Faces(&'a [usize]),
        /// Add a strip to these true free edges.
        Boundary(&'a [[usize; 2]]),
    }

    /// One side face an extrusion appended.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct ExtrusionWall {
        /// Face index in the result.
        pub face: usize,
        /// Directed edge on the source cage.
        pub base: [usize; 2],
        /// Directed edge on the cap.
        pub cap: [usize; 2],
    }

    /// Coordinates and oriented faces of a generated control cage.
    pub struct CageGeometry {
        /// The controls.
        pub points: Vec<Vec3>,
        /// The corners of each face.
        pub faces: Vec<Vec<usize>>,
    }

    /// An extruded cage, its cap controls and its walls.
    pub struct CageExtrusion {
        /// The cage.
        pub cage: CageGeometry,
        /// Old selected control to its translated cap control.
        pub cap: std::collections::BTreeMap<usize, usize>,
        /// The appended side faces.
        pub walls: Vec<ExtrusionWall>,
    }

    /// The smallest Bevel Edge width in millimetres (solidcore's bound).
    pub const MIN_BEVEL_WIDTH: f64 = 0.001;

    /// One control that a bevel appends.
    #[derive(Clone, Debug, Eq, PartialEq)]
    pub struct BevelPlaced {
        /// Index of the new control in the result.
        pub point: usize,
        /// The control of a beveled edge that it stands beside.
        pub origin: usize,
        /// Far ends of the source edges at `origin` that end at `point` in the result.
        pub toward: Vec<usize>,
    }

    /// A beveled cage and the identity of its new controls.
    pub struct CageBevel {
        /// The cage.
        pub cage: CageGeometry,
        /// The appended controls in index order.
        pub placed: Vec<BevelPlaced>,
    }

    /// Why a well-formed selection cannot be beveled.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum BevelRefusal {
        /// The edge has a face on one side only.
        OpenEdge([usize; 2]),
        /// The edge is a whole chain and both its ends lie inside the cage.
        Lone([usize; 2]),
        /// Both edges at this inner control end a chain.
        Stranded(usize),
        /// The edges at this control leave no direction to place a control in.
        NoDirection(usize),
        /// The band does not fit between the neighbouring edges.
        TooWide {
            /// The largest width that fits, rounded down to a micrometre.
            limit: f64,
        },
    }

    /// Refused: no kernel bevels a cage.
    pub fn bevel_edges(
        points: &[Vec3],
        faces: &[Vec<usize>],
        edges: &[[usize; 2]],
        width: f64,
    ) -> Result<std::result::Result<CageBevel, BevelRefusal>> {
        refused("Form bevel")
    }

    /// Refused: no kernel extrudes a cage.
    pub fn extrude(points: &[Vec3], faces: &[Vec<usize>], selection: ExtrusionSelection<'_>, delta: Vec3, influence: bool) -> Result<CageExtrusion> {
        refused("Form cage extrusion")
    }

    /// Refused: no kernel moves a control.
    pub fn displaced(point: Vec3, delta: Vec3) -> Result<Vec3> {
        refused("Form control move")
    }

    /// Refused: no kernel projects controls.
    pub fn project(points: &[Vec3], projection: Projection, direction: Option<Vec3>, origin: Option<Vec3>) -> Result<Vec<Vec3>> {
        refused("Form projection")
    }

    /// Refused: no kernel smooths controls.
    pub fn smooth_points(
        points: &[Vec3],
        levels: &[SmoothLevel<'_>],
        mode: Smoothing,
        strength: f64,
        iterations: usize,
    ) -> Result<Vec<(usize, Vec3)>> {
        refused("Form smoothing")
    }

    /// Refused: no kernel slides controls.
    pub fn slide_points(points: &[Vec3], rails: &[SlideRail], amount: SlideAmount) -> Result<std::result::Result<Vec<(usize, Vec3)>, TooFar>> {
        refused("Form edge slide")
    }

    /// Where an inner point of an inset goes from the point on the outline it starts at.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum InsetWay {
        /// Along the cage edge to this point.
        Along(usize),
        /// Into the four-sided face whose corner the point is: the corners after, opposite and before it.
        Into([usize; 3]),
    }

    /// One inner point of an inset.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct InsetCut {
        /// The point of the cage it starts at.
        pub point: usize,
        /// Where it goes from there.
        pub way: InsetWay,
    }

    /// How far each inner point of an inset goes in.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum InsetWidth {
        /// This share of every edge it moves along.
        Share(f64),
        /// This far along every edge it moves along, in mm.
        Length(f64),
    }

    /// A width that leaves no room.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct NoRoom {
        /// The width that would close the narrowest place.
        pub limit: f64,
    }

    /// Refused: no kernel insets the faces of a cage.
    pub fn inset_points(points: &[Vec3], cuts: &[InsetCut], width: InsetWidth) -> Result<std::result::Result<Vec<Vec3>, NoRoom>> {
        refused("Form inset")
    }

    /// Where interpolated points end.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Interpolated {
        /// Each target's point and where it ends.
        pub points: Vec<(usize, Vec3)>,
        /// The largest distance left between a target and its place on the surface, in mm.
        pub deviation: f64,
    }

    /// Refused: no kernel interpolates controls.
    pub fn interpolate<F>(points: &[Vec3], targets: &[(usize, Vec3)], tolerance: f64, limits: F) -> Result<Interpolated>
    where
        F: FnMut(&[Vec3]) -> Option<Vec<Vec3>>,
    {
        refused("Form interpolation")
    }

    /// The most handles a curve through a chain takes.
    pub const MAX_CURVE_HANDLES: usize = 16;

    /// A chain of points on the curve that carries it.
    #[derive(Clone, Debug, PartialEq)]
    pub struct ChainCurve {
        /// The handles.
        pub handles: Vec<Vec3>,
        /// The chain point each handle sits at.
        pub stations: Vec<usize>,
        /// Where the chain's points go.
        pub points: Vec<Vec3>,
        /// The curve as a polyline.
        pub curve: Vec<Vec3>,
        /// How far each point of the chain is from where it was given.
        pub moves: Vec<f64>,
    }

    /// Refused: no kernel places the handles of a chain's curve.
    pub fn chain_curve_stations(points: usize, closed: bool, handles: usize, image: Option<&[usize]>) -> Result<Vec<usize>> {
        refused("Form chain curve")
    }

    /// Refused: no kernel fits a curve to a chain.
    pub fn fitted_chain_curve(chain: &[Vec3], closed: bool, handles: usize, image: Option<&[usize]>) -> Result<ChainCurve> {
        refused("Form chain curve")
    }

    /// Refused: no kernel carries a chain on a curve.
    pub fn chain_curve_through(
        chain: &[Vec3],
        closed: bool,
        image: Option<&[usize]>,
        rest: &[Vec3],
        handles: &[Vec3],
        on_curve: bool,
    ) -> Result<ChainCurve> {
        refused("Form chain curve")
    }

    /// A closed ring of points on its circle.
    #[derive(Clone, Debug, PartialEq)]
    pub struct RingCircle {
        /// The middle of the circle.
        pub center: Vec3,
        /// The unit normal of its plane.
        pub normal: Vec3,
        /// The diameter.
        pub diameter: f64,
        /// Where the ring's points go.
        pub points: Vec<Vec3>,
    }

    /// Refused: no kernel puts a ring on a circle.
    pub fn ring_circle(ring: &[Vec3], diameter: Option<f64>) -> Result<RingCircle> {
        refused("Form ring circle")
    }

    /// Unanswered: no distance.
    pub fn off_circle(center: Vec3, normal: Vec3, diameter: f64, places: &[Vec3]) -> f64 {
        unanswered("form_services::form_cage::off_circle", f64::NAN)
    }

    /// Refused: no kernel places the rings of a bridge.
    pub fn bridge_rings(
        points: &[Vec3],
        faces: &[Vec<usize>],
        strands: &[[usize; 2]],
        joined: &[[usize; 2]],
        segments: usize,
        blend: f64,
    ) -> Result<Vec<Vec3>> {
        refused("Form bridge")
    }

    /// Refused: no kernel checks a primitive.
    pub fn validate(dimensions: [f64; 3], segments: [usize; 3], radii: [f64; 2], path: &[Vec3]) -> Result<()> {
        refused("Form primitive")
    }

    /// Refused: no kernel builds a primitive cage.
    pub fn build(kind: Primitive, dimensions: [f64; 3], segments: [usize; 3], radii: [f64; 2], path: &[Vec3]) -> Result<CageGeometry> {
        refused("Form primitive")
    }

    /// Refused: no kernel builds a radial box.
    pub fn radial_box(size: f64, spans: usize) -> Result<CageGeometry> {
        refused("Form radial box")
    }

    /// Refused: no kernel aims a limit offset.
    pub fn offset_aims(points: &[Vec3], faces: &[Vec<usize>], sharp: &[[usize; 2]], count: usize, distance: f64) -> Result<Vec<Vec3>> {
        refused("Form limit offset aims")
    }

    /// Refused: no kernel bounds the aims of a limit offset.
    pub fn bound_aims(points: &[Vec3], faces: &[Vec<usize>], sharp: &[[usize; 2]], aims: &[Vec3], distance: f64) -> Result<Vec<Vec3>> {
        refused("Form limit offset aims")
    }

    /// Refused: no kernel offsets a limit surface.
    pub fn offset_limit(points: &[Vec3], rows: &[Vec<(usize, f64)>], aims: &[Vec3], distance: f64) -> Result<Vec<Vec3>> {
        refused("Form limit offset")
    }

    /// Unanswered: false.
    pub fn face_opposite_ways(first: [Vec3; 2], second: [Vec3; 2]) -> bool {
        unanswered("form_services::face_opposite_ways", false)
    }

    /// Refused: no kernel measures whether a face's corners lie on one line.
    pub fn on_one_line(corners: &[Vec3]) -> Result<bool> {
        refused("Form face area check")
    }

    /// Refused: no kernel fits a cubic tensor.
    pub fn fit_cubic_tensor(
        samples: &[Vec3],
        parameters: &[f64],
        tangents: &[[Option<Vec3>; 2]; 4],
    ) -> Result<solidcore_nurbs::interpolation::Interpolated<3>> {
        refused("Form cubic tensor fit")
    }

    /// Refused: no kernel fits a start tangent.
    pub fn cubic_start_tangent(parameters: &[f64], points: &[Vec3]) -> Result<Vec3> {
        refused("Form start tangent")
    }

    /// Refused: no kernel builds a ruled strip.
    pub fn ruled_strip(seam: &[[f64; 4]], delta: Vec3) -> Result<Vec<[f64; 4]>> {
        refused("Form ruled strip")
    }

    /// Pull: Form points landed on a target body at an offset.
    pub mod pull {
        use super::super::{Result, refused};
        use crate::stub::unanswered;
        use cad_values::Vec3;

        /// Largest offset from the target a pull accepts, in mm (solidcore's bound).
        pub const MAX_OFFSET: f64 = 1_000.0;

        /// Which side of the target's material a measured point lies on.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Side {
            /// Outside the material (for an open target: off it).
            Outside,
            /// In the material.
            Inside,
            /// On the target, within its modelling tolerance.
            On,
        }

        /// What the caller measured at a point against the target's exact geometry.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct Probe {
            /// The target's point nearest the measured point.
            pub foot: Vec3,
            /// The side of the material the measured point lies on.
            pub side: Side,
            /// The target's outward normal at the foot, where the caller has it.
            pub normal: Option<Vec3>,
        }

        /// The signed distance of a point from the target's material and where it grows fastest.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct Distance {
            /// Distance from the material in mm, negative inside.
            pub value: f64,
            /// Unit direction in which the distance grows fastest.
            pub gradient: Vec3,
        }

        /// How a point is walked to its offset.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub enum Aim {
            /// Along the distance's gradient.
            Nearest,
            /// Along this line, either way.
            Line(Vec3),
        }

        /// A point to land: where its walk starts and how it walks.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct Start {
            /// Where the walk starts.
            pub point: Vec3,
            /// How it walks.
            pub aim: Aim,
        }

        /// Where a point landed.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub enum Landing {
            /// At this point, measured at the offset.
            At(Vec3),
            /// No place at the offset was found; the nearest the walk came is this distance.
            Missed(f64),
            /// The target could not be measured where the walk went.
            Unmeasured,
        }

        /// Unanswered: nothing.
        pub fn signed_distance(point: Vec3, probe: Probe) -> Option<Distance> {
            unanswered("form_services::pull::signed_distance", None)
        }

        /// Unanswered: nothing.
        pub fn side_probe(point: Vec3, foot: Vec3, on_target: f64) -> Option<Vec3> {
            unanswered("form_services::pull::side_probe", None)
        }

        /// Refused: no kernel places a pulled point.
        pub fn first_guess(point: Vec3, foot: Vec3, side: Side, normal: Option<Vec3>, offset: f64, on_target: f64) -> Result<Vec3> {
            refused("Form pull")
        }

        /// Unanswered: nothing.
        pub fn line_probes(crossing: Vec3, direction: Vec3, on_target: f64) -> Option<[Vec3; 2]> {
            unanswered("form_services::pull::line_probes", None)
        }

        /// Unanswered: nothing.
        pub fn line_start(crossing: Vec3, direction: Vec3, ahead: Side, behind: Side, offset: f64, on_target: f64) -> Option<Vec3> {
            unanswered("form_services::pull::line_start", None)
        }

        /// Unanswered: nothing.
        pub fn sheet_line_start(point: Vec3, crossing: Vec3, direction: Vec3, normal: Option<Vec3>, on_target: f64) -> Option<Vec3> {
            unanswered("form_services::pull::sheet_line_start", None)
        }

        /// Refused: no kernel lands pulled points.
        pub fn land<F>(starts: &[Start], offset: f64, tolerance: f64, measure: F) -> Result<Vec<Landing>>
        where
            F: FnMut(&[Vec3]) -> Vec<Option<Probe>>,
        {
            refused("Form pull")
        }

        /// Refused: no kernel tells a landed point's way on.
        pub fn raise_ways<F>(landed: &[Start], offset: f64, measure: F) -> Result<Vec<Option<Vec3>>>
        where
            F: FnMut(&[Vec3]) -> Vec<Option<Probe>>,
        {
            refused("Form pull")
        }

        /// Refused: no kernel takes a cage's normals.
        pub fn point_normals(points: &[Vec3], faces: &[Vec<usize>]) -> Result<Vec<Option<Vec3>>> {
            refused("Form point normals")
        }

        /// Unanswered: nothing.
        pub fn raised(landed: &[Vec3], ways: &[Vec3], raises: &[f64]) -> Vec<Vec3> {
            unanswered("form_services::pull::raised", Vec::new())
        }

        /// Unanswered: NaN.
        pub fn largest_move(from: &[Vec3], to: &[Vec3]) -> f64 {
            unanswered("form_services::pull::largest_move", f64::NAN)
        }

        /// Unanswered: no way.
        pub fn way_between(from: Vec3, to: Vec3) -> Option<Vec3> {
            unanswered("form_services::pull::way_between", None)
        }

        /// Unanswered: false.
        pub fn crosses_target(from: Vec3, to: Vec3, crossings: &[Vec3], on_target: f64) -> bool {
            unanswered("form_services::pull::crosses_target", false)
        }

        /// Unanswered: nothing.
        pub fn lever(rest: &[(usize, Vec3)], moved: &[(usize, Vec3)], inverse: Option<(&[usize], &[Vec<f64>])>) -> Vec<(usize, Vec3)> {
            unanswered("form_services::pull::lever", Vec::new())
        }
    }
}

/// Whether a Form keeps an offset from a body over its whole evaluated surface.
pub mod form_clearance {
    use super::{Result, refused};
    use cad_values::Vec3;

    /// The looks to begin with for all answers about one edit (solidcore's bound).
    pub const MAX_LOOKS: usize = 1 << 20;

    /// Why nothing was proved.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Why {
        /// The work allowed was used up.
        WorkLimit,
        /// A face of the body has no form whose control points enclose it.
        TargetSurface,
        /// The body's own tolerance is too coarse for the offset and tolerance asked.
        TargetTolerance,
        /// The side of the material a part of the surface lies on was not decided.
        Side,
        /// The body is a sheet: at an offset of nothing it has no side to keep to.
        Sheet,
    }

    /// Proved kept, measured broken, or neither.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Answer {
        /// Proved for the whole surface asked about.
        Kept,
        /// A point of the surface was measured that does not keep it.
        Broken,
        /// Neither.
        Unproven(Why),
    }

    /// What is asked of the surface.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Want {
        /// The distance to keep from the material; negative: how deep to stay in it.
        pub offset: f64,
        /// How much of it may be missing.
        pub tolerance: f64,
    }

    /// How a Form stands against a body.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Clearance {
        /// Proved kept, measured broken, or neither.
        pub answer: Answer,
        /// Of the places measured the one that keeps the offset least: its signed distance and where.
        pub least: Option<(f64, Vec3)>,
    }

    /// The raises found.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Raises {
        /// Each raise in mm, none negative.
        pub raises: Vec<f64>,
        /// Whether nothing too low was found with them.
        pub enough: bool,
        /// How often the whole surface was looked at.
        pub rounds: usize,
    }

    /// A Form's control cage: the surface is its Catmull-Clark limit.
    #[derive(Clone, Debug, PartialEq)]
    pub struct FormCage {
        /// Control points in millimetres, in the Form's own space.
        pub points: Vec<Vec3>,
        /// The Form's origin and axes in the body's space.
        pub placement: (Vec3, [Vec3; 3]),
        /// Faces as cycles of point indices, wound alike.
        pub faces: Vec<Vec<usize>>,
        /// Creased edges by their ends, with their sharpness.
        pub edges: Vec<([usize; 2], f64)>,
        /// Creased vertices with their sharpness.
        pub vertices: Vec<(usize, f64)>,
    }

    impl FormCage {
        /// Refused: no kernel tells which faces move with a point.
        pub fn moved_faces(&self, points: &[usize]) -> Result<Vec<usize>> {
            refused("Form clearance")
        }
    }
}

/// Catmull-Clark subdivision: stencils, limits, display normals and trim walls.
pub mod form_subdivision {
    use super::{Result, nan, refused};
    use crate::stub::unanswered;
    use cad_values::Vec3;

    /// One edge of a subdivision step.
    #[derive(Clone, Copy, Debug)]
    pub struct StepEdge {
        /// Canonical endpoint identities.
        pub vertices: [usize; 2],
        /// One or two adjacent face identities in encounter order.
        pub faces: [Option<usize>; 2],
        /// Authored edge sharpness before decay.
        pub sharpness: f64,
    }

    /// A trim wall's preview: its top, normals and the controls it moves.
    pub struct TrimWallGeometry {
        /// The wall's top stations.
        pub top: Vec<Vec3>,
        /// The normals along it.
        pub normals: Vec<Vec3>,
        /// The two controls it moves.
        pub controls: [Vec3; 2],
    }

    /// Refused: no kernel subdivides.
    pub fn step_points(points: &[Vec3], faces: &[Vec<usize>], edges: &[StepEdge], incident: &[Vec<usize>], corners: &[f64]) -> Result<Vec<Vec3>> {
        refused("Form subdivision")
    }

    /// Refused: no kernel makes a step's faces.
    pub fn step_faces(faces: &[Vec<usize>], points: usize, edges: usize, edge: impl Fn(usize, usize) -> Option<usize>) -> Result<Vec<Vec<usize>>> {
        refused("Form subdivision")
    }

    /// Refused: no kernel makes display normals.
    pub fn vertex_normals(points: &[Vec3], triangles: &[[u32; 3]]) -> Result<Vec<Vec3>> {
        refused("Form display normals")
    }

    /// Refused: no kernel takes a centroid.
    pub fn centroid(points: impl ExactSizeIterator<Item = Vec3>) -> Result<Vec3> {
        refused("Form centroid")
    }

    /// Unanswered: false.
    pub fn extrusion_delta(delta: Vec3) -> bool {
        unanswered("form_services::extrusion_delta", false)
    }

    /// Unanswered: NaN.
    pub fn decay_sharpness(sharpness: f64) -> f64 {
        unanswered("form_services::decay_sharpness", f64::NAN)
    }

    /// Unanswered: a vector of NaN.
    pub fn crease_limit(point: Vec3, neighbors: [Vec3; 2]) -> Vec3 {
        unanswered("form_services::crease_limit", nan())
    }

    /// Unanswered: a vector of NaN.
    pub fn smooth_limit(point: Vec3, neighbors: impl IntoIterator<Item = Vec3>, diagonals: impl IntoIterator<Item = Vec3>, valence: usize) -> Vec3 {
        unanswered("form_services::smooth_limit", nan())
    }

    /// Unanswered: nothing.
    pub fn star_tangents(derivatives: &[Vec3]) -> Vec<Vec3> {
        unanswered("form_services::star_tangents", Vec::new())
    }

    /// Unanswered: false.
    pub fn converged_limit(current: Vec3, previous: Vec3) -> bool {
        unanswered("form_services::converged_limit", false)
    }

    /// Unanswered: a net of NaN.
    pub fn regular_bezier(net: [Vec3; 16]) -> [Vec3; 16] {
        unanswered("form_services::regular_bezier", [nan(); 16])
    }

    /// Unanswered: nothing.
    pub fn regular_net(
        faces: &[Vec<usize>],
        edges: &[StepEdge],
        incident: &[Vec<usize>],
        sharp: impl Fn(usize) -> bool,
        face: usize,
    ) -> Option<[usize; 16]> {
        unanswered("form_services::regular_net", None)
    }

    /// Refused: no kernel checks a trim wall.
    pub fn validate_trim_wall_delta(delta: Vec3) -> Result<()> {
        refused("Form trim wall")
    }

    /// Refused: no kernel moves a trim wall.
    pub fn move_trim_wall(delta: Vec3, offset: Vec3) -> Result<Vec3> {
        refused("Form trim wall")
    }

    /// Refused: no kernel builds a trim wall.
    pub fn trim_wall(base: &[Vec3], controls: [Vec3; 2], delta: Vec3) -> Result<TrimWallGeometry> {
        refused("Form trim wall")
    }
}

/// Match: continuation, stations and residuals.
pub mod form_match {
    use super::{Result, refused};
    use crate::stub::unanswered;
    use cad_values::Vec3;

    /// One boundary station of a Match.
    #[derive(Clone, Copy, Debug)]
    pub struct Station {
        /// Across-boundary direction in chart coordinates.
        pub across: [f64; 2],
        /// Whether the target has a tangent-plane condition here.
        pub differential: bool,
        /// Direction sign for the oriented target tangent.
        pub direction: f64,
        /// Whether this station fixes all three positional components.
        pub vertex: bool,
    }

    /// Mirrored displacement columns; the stub makes none.
    #[derive(Clone, Debug)]
    pub struct MirrorColumns(crate::stub::Never);

    impl MirrorColumns {
        /// Refused: no kernel pairs mirrored columns.
        pub fn new(partners: Vec<usize>, normal: Normal) -> Result<MirrorColumns> {
            refused("Match mirror columns")
        }
    }

    /// The mirror plane's normal as [`MirrorColumns::new`] takes it: the kernel's vector in the
    /// solidcore build, so callers convert with `.into()` in both builds.
    #[derive(Clone, Copy, Debug)]
    pub struct Normal(pub Vec3);

    impl From<Vec3> for Normal {
        fn from(v: Vec3) -> Normal {
            Normal(v)
        }
    }

    /// Evaluated source or support derivatives.
    #[derive(Clone, Copy, Debug)]
    pub struct Jet {
        /// Surface position.
        pub point: Vec3,
        /// First partial derivative along U.
        pub du: Vec3,
        /// First partial derivative along V.
        pub dv: Vec3,
        /// Second partial derivative along U.
        pub duu: Vec3,
        /// Mixed second partial derivative.
        pub duv: Vec3,
        /// Second partial derivative along V.
        pub dvv: Vec3,
    }

    /// Exact coordinates and the support differential at a target station.
    #[derive(Clone, Copy, Debug)]
    pub struct Target {
        /// Whether the station is a corner.
        pub corner: bool,
        /// Boundary position.
        pub point: Vec3,
        /// Boundary tangent before orientation.
        pub tangent: Vec3,
        /// Oriented support normal.
        pub normal: Vec3,
        /// Support surface derivatives.
        pub support: Jet,
    }

    /// Refused: no kernel continues control rows.
    pub fn quadratic_extension(point: Vec3, inward: Vec3, second: Vec3) -> Result<Vec3> {
        refused("Match continuation")
    }

    /// Unanswered: false.
    pub fn retain_station(point: Vec3, target: Vec3, position_tolerance: f64) -> bool {
        unanswered("form_services::retain_station", false)
    }

    /// The stub searches nothing: the target at the interval's start.
    pub fn closest<T, E>(
        point: Vec3,
        interval: [f64; 2],
        at: impl Fn(f64) -> std::result::Result<T, E>,
        position: impl Fn(&T) -> Vec3,
    ) -> std::result::Result<T, E> {
        unanswered("form_services::closest", at(interval[0]))
    }

    /// Refused: no kernel measures a Match residual.
    pub fn residual(jet: Jet, target: Target, order: usize, diagonal: f64) -> Result<[f64; 3]> {
        refused("Match residual")
    }

    /// Refused: no kernel solves a Match step.
    pub fn step(
        samples: impl ExactSizeIterator<Item = (Station, Target, Jet, Jet)>,
        response: &[Vec<[f64; 6]>],
        mirror: Option<&MirrorColumns>,
        order: usize,
        curvature_tolerance: f64,
        diagonal: f64,
    ) -> Result<Vec<Vec3>> {
        refused("Match step")
    }
}

/// The Form curve checks.
pub mod form_curves {
    use crate::stub::unanswered;
    use cad_values::Vec3;

    /// Unanswered: nothing.
    pub fn selection_normal(du: Vec3, dv: Vec3) -> Option<Vec3> {
        unanswered("form_services::selection_normal", None)
    }

    /// Unanswered: false.
    pub fn stations_agree(a: Vec3, b: Vec3, tolerance: f64) -> bool {
        unanswered("form_services::stations_agree", false)
    }
}
