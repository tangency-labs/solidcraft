//! The plan of a blend carried on past its edges' ends: for an application that builds an
//! equal chamfer or a constant round the blend executives refuse or fail at an edge ending on
//! a narrow round or cove the blend is wider than, by carrying the blend's section along the
//! whole of the edge's line as a prism and cutting the part's material within it from a convex
//! edge, or adding the air within it to a concave one.
//!
//! Not upstream (solidcore's). [`plan`] measures each edge's wedge ([`straight_wedge`]) and
//! lays out its section square to the edge, the prism's extent along the edge's line, and the
//! points the application finds its pieces and faces by: all the geometry is here, the
//! application only extrudes, intersects, cuts and joins. The section is the triangle of the
//! edge's line and the lines the chamfer's distance in along each face, or for a round the
//! region between the edge's line, the two contact lines (the radius times the cotangent of
//! half the faces' angle in along each face) and the round's arc, whose centre lies on the
//! bisector at the radius over the sine of that half angle. Only an edge one of whose ends
//! meets a curved face, along whose own faces the blend's band fits, gets a plan ([`fits`]):
//! anything else is the executives' to refuse or settle. Two edges whose lines come within
//! their sections' reaches of each other get no plan: their prisms would cut into each other's
//! band, which the blend executives settle and the prisms do not. Two edges on one line between
//! faces in the same two planes, at one size, carry one prism and are planned
//! (tangency-labs/solidcraft#12316). One connected piece can cover several picked spans.
//! A bore or a rib can also connect the piece to unpicked spans. Keep the extension
//! on a side only if all of them remain sharp ([`RunLimits::preserves_stops`]).
//!
//! The prism is not carried on past an end of a convex edge where a face of the edge goes on
//! past that end across the edge's line (the edge's other face has left it and turned back
//! beside it, the face's corner at the vertex a whole turn): the part stands solid past that
//! end, and the blend ends at the vertex, in the plane square to the edge
//! ([`RunOut::makes_end_face`]).
//!
//! [`plan_past_swallowed_edges`] plans a convex chain whose mitred bands swallow a short edge of
//! it, the prisms cut together from the part as it was ([`RunOut::cut_together`]): the mitre of
//! the chain's blends is the union of what their prisms take off.
//!
//! [`plan_past_swallowed_strip`] plans the two long edges of a narrow flat strip blended wider
//! than the strip, only where nothing stands on the part within what the blends take off, so that
//! is known in closed form but for the part's own openings ([`RunOut::takes`]).
//!
//! [`plan_past_narrow_side`] plans a convex round wider than a flat face beside its edge whose
//! far edge is concave (the side of a low step, the face beyond it the floor the step stands
//! on): the round keeps that far edge, the ball touching it and tangent to the edge's other face
//! ([`RunOutSection::PastSide`] ending at the far edge), or with the far edge rolled past, is
//! trimmed at its crease with the floor's plane carried on under the step. Rolled past, the
//! narrow face can also be the flat top of a boss that sticks out of a flat wall by less than the
//! radius, its edge an arc: the round's section is then turned about the arc's axis and cut off by
//! the wall's plane carried on through the boss ([`RunOut::about`], [`WallCut`],
//! solidcraft#22150).
//!
//! [`plan_to_square_ends`] plans a convex round that stops at the planes its edge ends on, where a
//! face in such a plane covers only part of the round's end: a slab on part of a block's top.
//!
//! A concave edge's fill ends where the faces at the edge's ends, carried on, close it. Where
//! those faces are extrusions along one of the edge's faces' normals (a section extruded, its
//! coves split between a block and an upright on it among them), the part within a slab just
//! behind that face, proved a uniform prism along the normal ([`slab_is_prism`]), moved past
//! the face by its depth is the part with them carried on exactly ([`RunOut::backing_slabs`],
//! tangency-labs/solidcraft#22821).

use crate::blend::band_islands::islands_in_band;
use crate::blend::carried_face::{face_normal_at, plane_normal};
use crate::blend::chamfer_section;
use crate::blend::chamfer_side::outward;
use crate::blend::fill_past_rim::{exact_implicit_of, exact_ruling, Ruling, SQUARE};
use crate::blend::fillet_executive::session::edge_section;
use crate::blend::fillet_overflow::outward_plane;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::straight_wedge::{
    flat_wedge, straight_along, straight_wedge, StraightWedge, CORNER,
};
use crate::error::SolidError;
use crate::eval::Frame;
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::{brep_approx_tol_3d, brep_zone_tol_3d, SmallTopoType};
use crate::kernel::CancelToken;
use crate::math::det;
use crate::math::Vec2;
use crate::math::EFF_ZERO;
use crate::prism::profile::{halves, height, point_of, Loop2, Region2, Seg2, H2};
use crate::prism::sheet::planar_face_regions;
use crate::query::api_queries::{
    edge_bounding_box, edge_closest_point, face_bounding_box, face_get_boundary_loops,
};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::query::face::p1::point_on_face;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::procedural_blend::chamfer::ChamferSize;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel, Point3, Result, Vec3};

mod leaning;
pub use leaning::{leaning_columns, stands_leaning, LeaningColumn};

/// The blend a run-out carries on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutKind {
    /// An equal chamfer: the distance back along both faces.
    Chamfer,
    /// A constant round: its radius.
    Round,
}

/// A blend's section square to its edge, in the plan's frame (x along [`RunOut::x`], y along
/// [`RunOut::y`], from the edge's start), counterclockwise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RunOutSection {
    /// A chamfer's triangle: the edge, then the contact points on the first and second faces.
    Triangle([[f64; 2]; 3]),
    /// A round's section: the arc of `radius` about `centre` from the contact point `t0` on
    /// the first face, at angle `start`, through `sweep` (radians) to the contact point `t1`
    /// on the second face, then the lines through the three points of `behind` back to `t0`:
    /// a strip a tenth of the section's reach deep behind both faces, round the edge. The
    /// strip keeps the section from closing in a knife edge where the arc touches each face,
    /// which the booleans do not settle; it lies in the air beside a convex edge's faces, and
    /// behind a concave edge's. Openings there need not be material: the caller must keep
    /// their void using [`RunOut::backing_strip`], after joining the buffered fill.
    Round {
        /// The contact point on the first face.
        t0: [f64; 2],
        /// The contact point on the second face.
        t1: [f64; 2],
        /// The arc's centre.
        centre: [f64; 2],
        /// The arc's radius.
        radius: f64,
        /// The angle of `t0` about the centre.
        start: f64,
        /// The arc's turn from `t0` to `t1`.
        sweep: f64,
        /// Behind the second face at `t1`, behind both faces at the edge, and behind the first
        /// face at `t0`.
        behind: [[f64; 2]; 3],
    },
    /// A chamfer's section rolled past a narrow face beside its edge and trimmed at the floor
    /// across its far edge ([`crate::blend::rim_run_out`]): the edge, the contact on the kept
    /// face, where the chamfer's line meets the floor's line, and the far edge, counterclockwise.
    Quad([[f64; 2]; 4]),
    /// A round's section past a narrow face beside its edge ([`plan_past_narrow_side`]): the arc
    /// of `radius` about `centre` from `start` through `sweep` (radians), then the lines through
    /// the first `lines` points of `then`, back to the arc's start. The loop holds the corner
    /// of the edge, runs along the face it keeps to the arc's start, along the arc to where it
    /// ends on the far edge or the floor's plane (and on along that plane to the far edge), and
    /// closes through the air behind the faces: no line of it lies on a face of the part but
    /// that crease. Where something stands off the narrow face, the loop closes along that face
    /// instead ([`RunOut::flush_with_side`]).
    PastSide {
        /// The arc's centre.
        centre: [f64; 2],
        /// The arc's radius.
        radius: f64,
        /// The angle of the arc's start about the centre.
        start: f64,
        /// The arc's turn.
        sweep: f64,
        /// The arc's end, where the first line starts.
        end: [f64; 2],
        /// The points the loop runs through after the arc's end, in order; the last joins the
        /// arc's start.
        then: [[f64; 2]; 5],
        /// How many of `then` the loop runs through.
        lines: usize,
    },
}

/// One edge's run-out. Obtain it from [`plan`], [`plan_past_narrow_ends`],
/// [`plan_past_swallowed_edges`], [`plan_past_narrow_side`] or [`plan_to_square_ends`]:
/// the end limits depend on both the body's edges and the full selection.
/// The private limits prevent construction by struct literal or struct update.
/// Call the planner again when the selection or the body changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunOut {
    /// Original selection index for a cut from [`plan_overlapping_rounds`].
    pub round_pick: Option<usize>,
    /// The section's plane's origin: the edge's start.
    pub origin: Point3,
    /// The section's x direction: into the first face, square to the edge.
    pub x: Vec3,
    /// The section's y direction: square to x and the edge, on the second face's side; x × y
    /// runs along the edge.
    pub y: Vec3,
    /// The section.
    pub section: RunOutSection,
    /// Start of the full prism along x × y from the origin: before the part, or 0, the edge's
    /// start, where the run ends square there ([`RunOut::makes_end_face`],
    /// [`plan_to_square_ends`]).
    pub from: f64,
    /// End of the full prism along x × y from the origin: past the part, or the edge's length
    /// where the run ends square at the edge's end.
    pub to: f64,
    /// Whether the run ends at the edge's start, and at its end, in a flat face of its own
    /// ([`RunOut::makes_end_face`]).
    makes_end_face: [bool; 2],
    /// Each end of the picked group and the range to keep sharp beyond it.
    stops: [Option<Stop>; 2],
    /// For a round past a strip, the lines of the two edges it replaces.
    strip_stops: Option<[LineStops; 2]>,
    /// For a concave edge, the stops with the edges of loose solids on the
    /// line counted too, where they differ ([`RunOut::short_of_loose`]).
    loose_stops: Option<[Option<Stop>; 2]>,
    /// The picks this one prism carries, along x × y from the origin. Stopped
    /// short of either end it would leave part of a pick sharp.
    picks: [f64; 2],
    /// The picks on the edge's line that this prism can run on through, its own among them, along
    /// x × y from the origin: no unpicked edge lies between them ([`bound_run`]).
    run: [f64; 2],
    /// Whether a preceding pick can carry the same section through to this edge.
    pub shared: bool,
    /// A point within the section at the edge's middle, halfway from the edge to the blend's
    /// face: the pieces holding it are the blend's.
    pub inside: Point3,
    /// The middle of the blend's face in the section at the edge's middle: the face the blend
    /// makes holds it.
    pub face_point: Point3,
    /// Whether the edge is concave: the section is air to add, not material to cut.
    pub concave: bool,
    /// On each of the edge's faces, a point a hundredth of the section's reach in from the
    /// edge's middle: the faces a concave edge's fill is backed by are found by them.
    pub backs: [Point3; 2],
    /// How far the section reaches from the edge along each face: how far a concave edge's
    /// faces are moved out to back its fill.
    pub reach: f64,
    /// How far in from the edge the blend's band runs on each of the edge's faces: the whole width
    /// of a face narrower than the band ([`plan_past_narrow_side`]), where a pin can stand as well
    /// as on the other (tangency-labs/solidcraft#46313). `None` where the run-out has no band.
    pub bands: [Option<f64>; 2],
    /// The tolerance the points are found within: a billionth of the part's size.
    pub tolerance: f64,
    /// Whether the edge is one of a convex chain whose mitred bands swallow an edge of it
    /// ([`plan_past_swallowed_edges`]): the pieces of every edge's prism are found in the part
    /// as it was before any of them is cut, and all are cut, so a piece a neighbour's cut took
    /// part of is still the blend's.
    pub cut_together: bool,
    /// What the blend takes of the part within the prism, where the plan knows it
    /// ([`plan_past_swallowed_strip`]).
    pub takes: Option<Takes>,
    /// The faces its picks end on, each pick's start and end, for a strip's blends whose
    /// volume is not known ([`plan_past_overlapping_strips`]), and for a chamfer that keeps the foot
    /// of a step ([`plan_past_narrow_side`]).
    pick_ends: [Option<[PickEnd; 2]>; 2],
    /// How near an end face's plane a vertex is on it ([`Takes::on_end`]).
    on_end: f64,
    /// Where set, the edge is a whole circle about this axis ([`crate::blend::rim_run_out`]), or
    /// the arcs of one circle round a boss's top that [`Self::wall`] cuts off:
    /// the section is turned a whole turn about it, not carried along the edge's line, and
    /// [`RunOut::from`] and [`RunOut::to`] are not read.
    pub about: Option<RevolveAxis>,
    /// With [`Self::about`], for the arcs round a boss's top ([`plan_past_narrow_side`]): the wall
    /// that cuts the turned section off. `None` where the whole turn is the blend's.
    pub wall: Option<WallCut>,
    /// For a round past a narrow face ([`plan_past_narrow_side`]): how it is built where
    /// something stands off that face ([`RunOut::flush_with_side`]). `None` for a turned section
    /// ([`RunOut::about`]): the air past its narrow face is no straight prism.
    side: Option<SideClosing>,
}

/// The narrow face a round runs past.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SideClosing {
    /// The round's section closed along the face.
    flush: RunOutSection,
    /// Into the face from the edge.
    into: Vec3,
    /// The face's outward normal.
    out: Vec3,
}

/// The air past the plane of the narrow face a round runs past: the region `region` of `frame`
/// (x along the edge, y into the face) between `levels` along the frame's normal. It starts a
/// ten thousandth of the section's reach off the plane.
#[derive(Debug, Clone)]
pub struct SideAir {
    /// The face's plane.
    pub frame: Frame,
    /// Along the whole prism, and past the whole section each way from the edge.
    pub region: Region2,
    /// Lower first.
    pub levels: [f64; 2],
}

/// An axis a run-out's section is turned about ([`RunOut::about`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RevolveAxis {
    /// A point of the axis.
    pub origin: Point3,
    /// Its unit direction.
    pub direction: Vec3,
}

/// The flat wall that cuts a turned section off ([`RunOut::wall`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WallCut {
    /// The corners, in order, of a rectangle in the wall's plane that reaches past the turned
    /// section on every side.
    pub corners: [Point3; 4],
    /// The wall's outward unit normal: only what lies on this side of its plane is taken off.
    pub out: Vec3,
    /// How far along [`Self::out`] the turned section can reach from the wall.
    pub depth: f64,
}

/// One piece of a run-out's section in space ([`RunOut::section_pieces`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SectionPiece {
    /// The line from `start` to `end`.
    Line {
        /// Its start.
        start: Point3,
        /// Its end.
        end: Point3,
    },
    /// The arc about `centre`, right-handed about the unit `axis` from the unit `reference`
    /// through the angles `start` to `end` (`end > start`).
    Arc {
        /// Its centre.
        centre: Point3,
        /// The unit axis it turns about.
        axis: Vec3,
        /// The unit direction of angle 0.
        reference: Vec3,
        /// Its radius.
        radius: f64,
        /// Its start angle.
        start: f64,
        /// Its end angle.
        end: f64,
    },
}

impl RunOut {
    /// The straight concave round's overlap behind its supports, in its section's frame.
    /// This strip is for the boolean join, not part of the round: any of it that was air
    /// before the join must be air afterwards. Close it through the edge instead of the arc,
    /// so restoring that void never cuts the round between its supports or makes a
    /// standalone section with a knife edge at either contact.
    #[must_use]
    pub fn backing_strip(&self) -> Option<(Frame, Region2)> {
        if !self.concave || self.about.is_some() {
            return None;
        }
        let RunOutSection::Round { t0, t1, behind, .. } = self.section else {
            return None;
        };
        let [b0, b1, b2] = behind;
        let corners = [t0, [0.0, 0.0], t1, b0, b1, b2].map(|[x, y]| Vec2::new(x, y));
        Some((
            Frame {
                origin: [self.origin.x, self.origin.y, self.origin.z],
                x_axis: [self.x.x, self.x.y, self.x.z],
                y_axis: [self.y.x, self.y.y, self.y.z],
            },
            Region2 {
                outer: Loop2 {
                    segs: corners
                        .iter()
                        .zip(corners.iter().cycle().skip(1))
                        .map(|(&a, &b)| Seg2::Line { a, b })
                        .collect(),
                },
                holes: Vec::new(),
            },
        ))
    }

    /// The section's loop in space, in the order the section runs: for a prism's or a turn's
    /// profile, the application reading no coordinates of its own.
    #[must_use]
    pub fn section_pieces(&self) -> Vec<SectionPiece> {
        let at = |p: [f64; 2]| self.origin + self.x * p[0] + self.y * p[1];
        let normal = self.x.cross(self.y);
        let line = |a: [f64; 2], b: [f64; 2]| SectionPiece::Line {
            start: at(a),
            end: at(b),
        };
        let arc = |centre: [f64; 2], radius: f64, start: f64, sweep: f64| {
            // a clockwise arc turns right-handed about the reversed normal, its angles negated
            if sweep >= 0.0 {
                SectionPiece::Arc {
                    centre: at(centre),
                    axis: normal,
                    reference: self.x,
                    radius,
                    start,
                    end: start + sweep,
                }
            } else {
                SectionPiece::Arc {
                    centre: at(centre),
                    axis: normal * -1.0,
                    reference: self.x,
                    radius,
                    start: -start,
                    end: -(start + sweep),
                }
            }
        };
        match self.section {
            RunOutSection::Triangle([a, b, c]) => vec![line(a, b), line(b, c), line(c, a)],
            RunOutSection::Round {
                t0,
                t1,
                centre,
                radius,
                start,
                sweep,
                behind,
            } => {
                let [b0, b1, b2] = behind;
                vec![
                    arc(centre, radius, start, sweep),
                    line(t1, b0),
                    line(b0, b1),
                    line(b1, b2),
                    line(b2, t0),
                ]
            }
            RunOutSection::PastSide {
                centre,
                radius,
                start,
                sweep,
                end,
                then,
                lines,
            } => {
                let mut pieces = vec![arc(centre, radius, start, sweep)];
                let mut from = end;
                for &p in then.iter().take(lines) {
                    pieces.push(line(from, p));
                    from = p;
                }
                pieces
            }
            RunOutSection::Quad([a, b, c, d]) => {
                vec![line(a, b), line(b, c), line(c, d), line(d, a)]
            }
        }
    }
}

/// What a blend whose prism runs on past its edge's ends takes of the part: the material within
/// the prism between the flat faces the edge ends on, known in closed form where that is solid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Takes {
    /// The volume of the section between the two end faces.
    pub volume: f64,
    /// What that volume is out by where the faces round it are each out by the plan's tolerance
    /// ([`RunOut::tolerance`]): next to nothing of a section of a millimetre, more than
    /// [`TAKES_WITHIN`] of one a few thousandths across.
    pub error: f64,
    /// Whether no edge of the faces round the section but its own lies within it. Where one does,
    /// an opening (a hole, a pocket, a slot) goes down from there, and less than `volume` is the
    /// part's: nothing rises from those faces.
    pub plain: bool,
    /// A point of each end face and its outward normal, the face at the edge's start first.
    pub ends: [(Point3, Vec3); 2],
    /// How near an end face's plane a vertex is on it: the part's zone tolerance, within which its
    /// booleans take two points for one.
    pub on_end: f64,
}

impl Takes {
    /// Whether the material with its corners at `points` lies between the end faces (`true`) or
    /// past one of them, where the prism meets the part again further along (`false`). `None`
    /// where it reaches through an end face: that is not what the blend takes.
    #[must_use]
    pub fn between_ends(&self, points: &[Point3]) -> Option<bool> {
        let out = |(e, n): (Point3, Vec3), p: Point3| (p - e).dot(n);
        let all = |test: &dyn Fn(Point3) -> bool| points.iter().all(|&p| test(p));
        if points.is_empty() {
            return None;
        }
        if all(&|p| self.ends.iter().all(|&e| out(e, p) <= self.on_end)) {
            return Some(true);
        }
        self.ends
            .iter()
            .any(|&e| all(&|p| out(e, p) >= -self.on_end))
            .then_some(false)
    }

    /// Whether the pieces of the part's material between the end faces, of these `volumes`, are
    /// together what the blend takes:
    /// the closed form ([`TAKES_WITHIN`], [`Takes::error`]), or less where an opening goes down into it or
    /// (`hollow`) the part has a void that may lie there.
    #[must_use]
    pub fn are(&self, volumes: &[f64], hollow: bool) -> bool {
        let volume: f64 = volumes.iter().sum();
        (volume - self.volume).abs() <= TAKES_WITHIN * self.volume + self.error
            || (volume > 0.0 && volume < self.volume && (!self.plain || hollow))
    }
}

/// How near its closed form the volume of a cut's piece must be, relative to it
/// ([`Takes::are`]), besides [`Takes::error`]: the piece's faces are planes and a cylinder, so
/// the rest of the difference is the rounding of the volumes' own sums.
const TAKES_WITHIN: f64 = 1e-7;

/// One of a convex edge's flat faces that holds the whole blend's band
/// (tangency-labs/solidcraft#36291): what the part has standing on it within the band.
#[derive(Debug, Clone)]
pub struct BandFace {
    /// The face's plane: x along the edge from its start, y into the face.
    pub frame: Frame,
    /// The levels along the frame's normal (`x × y`) from the face's plane out, past the whole
    /// section.
    pub outside: [f64; 2],
    /// The levels, or the distances in from the edge, from past the whole section on one side
    /// of the face's plane, or of the edge, to past it on the other.
    pub across: [f64; 2],
    /// How far in from the edge the band runs.
    pub width: f64,
}

impl RunOut {
    /// Whether the plan knows the faces the picks of this run-out end on: then it takes nothing
    /// past them ([`Self::within_picks`], [`Self::pick_span`]).
    #[must_use]
    pub fn knows_its_ends(&self) -> bool {
        matches!(self.pick_ends, [Some(_), _])
    }

    /// This run-out with its run from `from` to `to`, where an unpicked edge on its line stopped it
    /// short ([`RunLimits::extent_for`]). It ends square there, as the prism does, and not on the face
    /// its pick ends on.
    #[must_use]
    pub fn stopped_at(&self, [from, to]: [f64; 2]) -> Self {
        let along = self.x.cross(self.y);
        let mut run = Self { from, to, ..*self };
        for end in run.pick_ends.iter_mut().flatten().flatten() {
            let (at, out) = (end.at(), end.out());
            let stopped = if out.dot(along) > 0.0 {
                to < self.to
            } else {
                from > self.from
            };
            if stopped {
                *end = PickEnd::Open { at, out };
            }
        }
        run
    }

    /// A convex cut from the original part has both ends of its picked
    /// edge among its corners. Even the point halfway to the arc can lie
    /// outside the material when the section runs far past a narrow side.
    #[must_use]
    pub fn holds_pick(&self, points: &[Point3]) -> bool {
        let along = self.x.cross(self.y);
        self.picks.into_iter().all(|d| {
            let end = self.origin + along * d;
            points.iter().any(|p| (*p - end).length() <= self.tolerance)
        })
    }

    /// Whether the material with its corners at `points` lies between the faces the picks of
    /// this run-out end on, as far as the longer of two. Past them it is another part's of the
    /// prism's line: a blend ends with its edge, or runs on to the wall of the round hole the edge
    /// ends at ([`PickEnd::holds`]). `false` where those faces are not known.
    #[must_use]
    pub fn within_picks(&self, points: &[Point3]) -> bool {
        let along = self.x.cross(self.y);
        let ends: Vec<PickEnd> = self.pick_ends.iter().flatten().flatten().copied().collect();
        !ends.is_empty()
            && points.iter().all(|&p| {
                // the two picks of a strip need not run the same way
                [along, -along].into_iter().all(|way| {
                    ends.iter()
                        .any(|e| e.out().dot(way) > 0.0 && e.holds(p, self.on_end))
                })
            })
    }

    /// Where this run-out's one pick starts and ends along the prism, if the flat faces it ends on
    /// are square to it: past an end that is open ([`PickEnd::Open`]) as far as the prism does.
    /// `None` for a round that carries two picks, or where the faces are not known or slant.
    #[must_use]
    pub fn pick_span(&self) -> Option<[f64; 2]> {
        let [Some(ends), None] = self.pick_ends else {
            return None;
        };
        let along = self.x.cross(self.y);
        let (mut from, mut to) = (self.from, self.to);
        for end in ends {
            match end {
                PickEnd::Flat((e, n)) => {
                    let out = n.dot(along);
                    if (out.abs() - 1.0).abs() > ONE_PRISM_ANGLE {
                        return None;
                    }
                    let at = (e - self.origin).dot(along);
                    if out > 0.0 {
                        to = to.min(at);
                    } else {
                        from = from.max(at);
                    }
                }
                PickEnd::Open { .. } => {}
                PickEnd::Hole { .. } => return None,
            }
        }
        (to - from > self.tolerance).then_some([from, to])
    }

    /// The faces of the edge that hold the band ([`RunOut::bands`]), as planes.
    #[must_use]
    pub fn band_faces(&self) -> Vec<BandFace> {
        let Some((_, along)) = self.x.cross(self.y).length_and_unit() else {
            return Vec::new();
        };
        let into = self.backs.map(|q| {
            let d = q - self.origin;
            (d - along * d.dot(along)).length_and_unit().map(|(_, u)| u)
        });
        let [Some(i0), Some(i1)] = into else {
            return Vec::new();
        };
        let deep = 4.0 * self.reach;
        [(self.bands[0], i0, i1), (self.bands[1], i1, i0)]
            .into_iter()
            .filter_map(|(band, i, other)| {
                Some(BandFace {
                    frame: Frame {
                        origin: [self.origin.x, self.origin.y, self.origin.z],
                        x_axis: [along.x, along.y, along.z],
                        y_axis: [i.x, i.y, i.z],
                    },
                    // the material of a convex edge lies on the other face's side of this one
                    outside: if along.cross(i).dot(other) < 0.0 {
                        [0.0, deep]
                    } else {
                        [-deep, 0.0]
                    },
                    across: [-deep, deep],
                    width: band?,
                })
            })
            .collect()
    }
}

impl RunOut {
    /// For a round past a narrow face: the air past that face's plane, and this run-out with
    /// its section closed along the face. The round takes nothing past the plane, but the
    /// section of [`plan_past_narrow_side`] closes through the air there, and so takes what
    /// stands off the face (tangency-labs/solidcraft#36434). Where a piece to cut reaches into
    /// that air, the run-out returned is the one to build. `None` for every other run-out, and
    /// for the one returned.
    #[must_use]
    pub fn flush_with_side(&self) -> Option<(SideAir, Self)> {
        let side = self.side?;
        let (_, along) = self.x.cross(self.y).length_and_unit()?;
        let [near, deep] = [self.reach * 1e-4, self.reach * 4.0];
        let ring = [
            [self.from, -deep],
            [self.to, -deep],
            [self.to, deep],
            [self.from, deep],
        ]
        .map(|[x, y]| crate::math::Point2::new(x, y));
        let air = SideAir {
            frame: Frame {
                origin: [self.origin.x, self.origin.y, self.origin.z],
                x_axis: [along.x, along.y, along.z],
                y_axis: [side.into.x, side.into.y, side.into.z],
            },
            region: Region2 {
                outer: Loop2 {
                    segs: ring
                        .iter()
                        .zip(ring.iter().cycle().skip(1))
                        .map(|(&a, &b)| Seg2::Line { a, b })
                        .collect(),
                },
                holes: Vec::new(),
            },
            levels: if along.cross(side.into).dot(side.out) > 0.0 {
                [near, deep]
            } else {
                [-deep, -near]
            },
        };
        let flush = Self {
            section: side.flush,
            side: None,
            ..*self
        };
        Some((air, flush))
    }
}

/// The regions, in `frame`'s coordinates, of `b`'s faces that lie in the frame's plane within
/// `tolerance`, read exactly ([`planar_face_regions`]).
///
/// # Errors
/// The kernel's errors from the topology walk and the read.
pub fn regions_in_plane(
    k: &Kernel,
    b: &mut Brep,
    frame: &Frame,
    tolerance: f64,
) -> Result<Vec<Region2>> {
    let there = faces_in_plane(k, b, frame, tolerance)?;
    Ok(planar_face_regions(k, b, frame, tolerance, |f, _| Ok(there.contains(&f)))?.regions)
}

/// The flat faces of `b` that lie in `frame`'s plane within `tolerance`.
///
/// # Errors
/// The kernel's errors from the topology walk.
fn faces_in_plane(k: &Kernel, b: &mut Brep, frame: &Frame, tolerance: f64) -> Result<Vec<FaceId>> {
    let mut there = Vec::new();
    for f in b.face_list().to_vec() {
        let mut level = true;
        for e in face_edges(b, f)? {
            let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
            for v in ends.into_iter().flatten() {
                level = level && height(frame, vertex::point(b, v)?).abs() <= tolerance;
            }
        }
        if level && plane_normal(k, b, f, tolerance)?.is_some() {
            there.push(f);
        }
    }
    Ok(there)
}

/// A slab of the part behind one of a concave edge's faces, square to that face's outward
/// normal (tangency-labs/solidcraft#22821): the region over the rectangle `rect` in the plane
/// through `origin` spanned by `x` (the edge) and `y`, between the `levels` along `x × y` (the
/// face's outward normal) from `origin`, just behind the face. Where the part
/// within it is a uniform prism along the normal ([`slab_is_prism`]), the faces at the edge's
/// ends are extrusions along it, and that piece of the part moved by `shift` (the normal times
/// the depth) is the part with those faces carried on past the face, as far as the blend
/// reaches: the fill of the edge's air ends where they close it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackingSlab {
    /// The slab's plane's origin: the edge's start, a thousandth of the reach behind the face.
    pub origin: Point3,
    /// Along the edge.
    pub x: Vec3,
    /// Square to the edge and the normal: `x × y` is the face's outward normal.
    pub y: Vec3,
    /// The slab's rectangle in `(x, y)`, counterclockwise: along `x` the prism's extent, along
    /// `y` the prism's length each way.
    pub rect: [[f64; 2]; 4],
    /// The slab's levels along the normal, lower first: its depth behind the plane, twice the
    /// blend's reach ([`RunOut::shallow_backing_slabs`]: a tenth over it) so that moved by it the
    /// slab covers the blend's section (which lies within one reach of the edge), and 0.
    pub levels: [f64; 2],
    /// The move that carries the slab past the face: the normal times the depth.
    pub shift: Vec3,
}

impl RunOut {
    /// The slabs behind a concave edge's two faces ([`BackingSlab`]), the first face's first;
    /// none for a convex edge, and none for a face whose normal is not found.
    #[must_use]
    pub fn backing_slabs(&self) -> Vec<BackingSlab> {
        self.slabs(2.0 * self.reach)
    }

    /// [`RunOut::backing_slabs`] only as deep as the blend needs (tangency-labs/solidcraft#38494):
    /// moved by its depth, a slab still covers the section, within one reach of the edge, with a
    /// tenth of the reach over. The part is a uniform prism in one where an opening's floor lies
    /// deeper than that and not as deep as twice the reach.
    #[must_use]
    pub fn shallow_backing_slabs(&self) -> Vec<BackingSlab> {
        self.slabs(1.1 * self.reach)
    }

    /// The slabs of [`RunOut::backing_slabs`], `depth` deep.
    fn slabs(&self, depth: f64) -> Vec<BackingSlab> {
        if !self.concave {
            return Vec::new();
        }
        let Some((_, along)) = self.x.cross(self.y).length_and_unit() else {
            return Vec::new();
        };
        // the second face's direction in from the edge, in the section's frame
        let second = match self.section {
            RunOutSection::Triangle(corners) => corners[2],
            RunOutSection::Round { t1, .. } => t1,
            // only convex edges are planned past a narrow side
            RunOutSection::PastSide { .. } | RunOutSection::Quad(_) => return Vec::new(),
        };
        let Some((_, t2)) = (self.x * second[0] + self.y * second[1]).length_and_unit() else {
            return Vec::new();
        };
        // the faces' outward normals, out of the material into the air between them: the
        // first's towards the second face's side, the second's towards the first's
        let mut normals = vec![self.y];
        if let Some((_, n2)) = (self.x - t2 * self.x.dot(t2)).length_and_unit() {
            normals.push(n2);
        }
        let gap = self.reach * 1e-3;
        normals
            .into_iter()
            .map(|d| BackingSlab {
                origin: self.origin - d * gap,
                x: along,
                y: d.cross(along),
                rect: {
                    let across = (self.to - self.from).abs();
                    [
                        [self.from, -across],
                        [self.to, -across],
                        [self.to, across],
                        [self.from, across],
                    ]
                },
                levels: [-depth, 0.0],
                shift: d * depth,
            })
            .collect()
    }

    /// The faces of `b` at the vertices on the edge's line from the first picked end the fill can
    /// run through to the last, the edge's own two among them.
    fn faces_at_ends(&self, b: &Brep) -> Result<Vec<FaceId>> {
        let along = self.x.cross(self.y);
        let [from, to] = self.run;
        let mut at_ends: Vec<FaceId> = Vec::new();
        for v in b.vertex_list().to_vec() {
            let p = vertex::point(b, v)? - self.origin;
            let t = p.dot(along);
            if p.cross(along).length() <= self.tolerance
                && t >= from - self.tolerance
                && t <= to + self.tolerance
            {
                for f in vertex::faces(b, v)? {
                    if !at_ends.contains(&f) {
                        at_ends.push(f);
                    }
                }
            }
        }
        Ok(at_ends)
    }

    /// Whether the slab `s`'s face has an opening of its own (or a boss) within the blend, clear
    /// of the edge (tangency-labs/solidcraft#38494, review): a hole in the wall just above the
    /// floor. Only a backing made of that face shows where such an opening is, so the face is to
    /// back the fill, whatever else it closes.
    ///
    /// Read off the edges of `b` that lie in the face's plane, those of any face in it. Edges joined
    /// to one that has a vertex on the blended edge's line are the face's outline and the
    /// openings that cut the edge. Any other that comes within the blend's reach of the line,
    /// between the ends of the picks the fill can run through, bounds an opening of its own. An edge
    /// is read at 65 places, and what lies between them is taken in by a hundredth of the length
    /// they show: a circle's bulge past a chord is a five-thousandth of its circumference.
    ///
    /// # Errors
    /// Those of the topology walks and of evaluating the edges.
    pub fn opening_clear_of_edge(&self, k: &Kernel, b: &Brep, s: &BackingSlab) -> Result<bool> {
        const STEPS: u32 = 64;
        let Some((_, normal)) = s.x.cross(s.y).length_and_unit() else {
            return Ok(false);
        };
        let along = self.x.cross(self.y);
        let [from, to] = self.run;
        let near = brep_zone_tol_3d(k, b, SmallTopoType::default()).max(self.tolerance);
        // each edge in the plane: its vertices, and whether it comes within the blend
        let mut edges: Vec<([Option<VertexId>; 2], bool)> = Vec::new();
        let mut outline: Vec<VertexId> = Vec::new();
        for &e in b.edge_list() {
            let held = b.edge(e)?;
            let Some(curve) = held.curve.as_ref() else {
                continue;
            };
            let mut points = Vec::new();
            for i in 0..=STEPS {
                let t = held.interval.evaluate(f64::from(i) / f64::from(STEPS));
                let p = curve.evaluate_point(k, t)? - self.origin;
                if p.dot(normal).abs() > near {
                    break;
                }
                points.push(p);
            }
            if points.len() <= STEPS as usize {
                continue; // it leaves the plane
            }
            let shown: f64 = points
                .iter()
                .zip(points.iter().skip(1))
                .map(|(p, q)| (*q - *p).length())
                .sum();
            let past = near + 0.01 * shown;
            let within = points.iter().any(|p| {
                let t = p.dot(along);
                p.cross(along).length() < self.reach + past && t > from - past && t < to + past
            });
            let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
            for v in ends.into_iter().flatten() {
                let p = vertex::point(b, v)? - self.origin;
                if p.cross(along).length() <= near && !outline.contains(&v) {
                    outline.push(v);
                }
            }
            edges.push((ends, within));
        }
        // the edges joined to the line's, vertex by vertex
        let mut next = 0;
        while let Some(&v) = outline.get(next) {
            next += 1;
            for (ends, _) in &edges {
                if ends.contains(&Some(v)) {
                    for w in ends.iter().flatten() {
                        if !outline.contains(w) {
                            outline.push(*w);
                        }
                    }
                }
            }
        }
        Ok(edges
            .iter()
            .any(|(ends, within)| *within && !ends.iter().flatten().any(|v| outline.contains(v))))
    }

    /// Whether each of a concave edge's two faces, moved out to back the fill, would close an
    /// opening the edge ends on (tangency-labs/solidcraft#38494), in the order of
    /// [`RunOut::backs`]. A hole drilled square into one face, beside the other and cutting into
    /// it, ends on a ceiling there. Moved out, that other face takes the ceiling with it, over
    /// the hole's mouth: the fill above the ceiling's level would cover the hole. The face the
    /// hole is drilled into carries the hole's wall on along the hole's own axis, so it is the
    /// backing that shows where the fill ends.
    ///
    /// `true` for a face where a cylinder at a picked end runs along the other face's outward
    /// normal and is bounded by a face looking against that normal, an end of that boundary over
    /// the edge by more than the tolerance and by less than the blend's reach. A ceiling at the
    /// reach or higher is clear of the fill. An end on a flat wall is not judged: it runs along
    /// both faces' normals, and does not say which way the opening was cut. All of it is read
    /// from the exact surfaces and edges. A face with an opening of its own beside the edge
    /// ([`RunOut::opening_clear_of_edge`]) is `false` too: the fill would cover that one without it.
    ///
    /// # Errors
    /// Those of the topology walks and of reading the surfaces, the normals and the vertices.
    pub fn backs_close_an_opening(&self, k: &Kernel, b: &mut Brep) -> Result<[bool; 2]> {
        let mut closes = [false; 2];
        let slabs = self.backing_slabs();
        let normals: Vec<Vec3> = slabs
            .iter()
            .filter_map(|s| s.x.cross(s.y).length_and_unit().map(|(_, n)| n))
            .collect();
        let [first, second] = normals.as_slice() else {
            return Ok(closes);
        };
        let at_ends = self.faces_at_ends(b)?;
        // each face with the way out of the other one
        for (closed, up) in closes.iter_mut().zip([*second, *first]) {
            for &wall in &at_ends {
                if !matches!(exact_ruling(k, b, wall)?, Some(r @ Ruling::Axis { .. }) if r.holds(up))
                {
                    continue;
                }
                for e in face_edges(b, wall)? {
                    let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
                    let mut over = false;
                    for v in ends.into_iter().flatten() {
                        let level = (vertex::point(b, v)? - self.origin).dot(up);
                        over =
                            over || (level > self.tolerance && level < self.reach - self.tolerance);
                    }
                    if !over {
                        continue;
                    }
                    let middle = b.edge(e)?.interval.evaluate(0.5);
                    for f in edge::faces(b, e, None)? {
                        if f == wall {
                            continue;
                        }
                        if let Some(u) = edge::edgeuse_of_face(b, e, Some(f))? {
                            let (_, out) = outward(k, b, u, middle)?;
                            *closed = *closed || out.dot(up) < -SQUARE;
                        }
                    }
                }
            }
        }
        for (closed, s) in closes.iter_mut().zip(&slabs) {
            *closed = *closed && !self.opening_clear_of_edge(k, b, s)?;
        }
        Ok(closes)
    }

    /// Whether the slab `s` of `b` shows everything the faces at the picked edges' ends do behind
    /// the slab's face (tangency-labs/solidcraft#38092). The slab starts a thousandth of the
    /// reach behind that face, so an opening let into the face less deep than that is not in it:
    /// a hole beside a wall that only nicks the wall. The part within the slab is then a uniform
    /// prism, and moved past the face it would fill the opening. `false` where a face at such an
    /// end reaches behind the slab's face by more than the zone tolerance and not into the slab
    /// by more than that.
    ///
    /// The depth is that of the face's tight box once `b`, the caller's own copy of the part, is
    /// turned so that the normal is z.
    ///
    /// # Errors
    /// Those of the topology walks, the turn and the faces' boxes.
    pub fn slab_shows_ends(&self, k: &mut Kernel, b: &mut Brep, s: &BackingSlab) -> Result<bool> {
        use crate::topology::proto_topology::p1::api_transform::{api_rotate, TransformObject};
        let Some((_, normal)) = s.x.cross(s.y).length_and_unit() else {
            return Ok(false);
        };
        let up = Vec3::new(0.0, 0.0, 1.0);
        let across = normal.cross(up);
        let axis = match across.length_and_unit() {
            Some((sine, axis)) if sine > EFF_ZERO => axis,
            // along z already, or against it
            _ => Vec3::new(1.0, 0.0, 0.0),
        };
        let degrees = det::atan2(across.length(), normal.dot(up)).to_degrees();
        let gap = (self.origin - s.origin).dot(normal);
        let zone = brep_zone_tol_3d(k, b, SmallTopoType::default());
        let at_ends = self.faces_at_ends(b)?;
        api_rotate(
            k,
            Some(TransformObject::Brep(&mut *b)),
            self.origin,
            axis,
            degrees,
        )?;
        for f in at_ends {
            let depth = self.origin.z - face_bounding_box(k, b, f, true)?.min().z;
            if depth > zone && depth <= gap + zone {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Where `piece`, a piece of the part within this convex edge's prism that its cut takes
    /// away, runs on along the edge's line instead of falling away from the blend: where it
    /// lies against a flat face that runs along the line off the planes the section's sides
    /// along the part lie in (the edge's two faces, and a chamfer's own face). There the prism
    /// would cut a slit along that face as far as the part goes. Such a face is
    ///
    /// - a side of the strip a round's section keeps behind its faces
    ///   ([`RunOutSection::Round`]): material stands in the strip, which is to lie in the air;
    /// - a wall wholly past an end of the edge, which the part steps back to by less than the
    ///   blend's reach, where the piece comes to a blunt end beyond it
    ///   ([`Self::ends_bluntly`]). A piece that thins out to nothing along such a wall is the
    ///   blend running out of the part by itself. A wall that lies beside the edge, at least in
    ///   part, is within the blend's band there, which the plan has judged: a strip the blend
    ///   swallows ([`onto_faces_beyond`]), or a slot in a face of the edge.
    ///
    /// A face crossing the line (an end the prism runs out through), a curved face and the
    /// round's own arc are not such faces. None for a section past a narrow side, which runs
    /// along the face it keeps by design ([`plan_past_narrow_side`]).
    ///
    /// # Errors
    /// Those of the topology walks and of the surfaces' planarity test.
    pub fn runs_on(&self, k: &Kernel, piece: &Brep) -> Result<RunsOn> {
        let mut on = RunsOn::default();
        let Some((_, along)) = self.x.cross(self.y).length_and_unit() else {
            return Ok(on);
        };
        // the section's sides that lie in a plane of the part: a point and a direction each
        // and the strip's sides
        let between = |p: [f64; 2], q: [f64; 2]| (p, [q[0] - p[0], q[1] - p[1]]);
        let (sides, strip): (Vec<Side>, Vec<Side>) = match self.section {
            RunOutSection::Triangle([o, a, c]) => {
                (vec![between(o, a), between(o, c), between(a, c)], vec![])
            }
            RunOutSection::Round { t0, t1, behind, .. } => (
                vec![([0.0; 2], t0), ([0.0; 2], t1)],
                vec![
                    between(t1, behind[0]),
                    between(behind[0], behind[1]),
                    between(behind[1], behind[2]),
                    between(behind[2], t0),
                ],
            ),
            RunOutSection::PastSide { .. } | RunOutSection::Quad(_) => return Ok(on),
        };
        let approx = brep_approx_tol_3d(k, piece, SmallTopoType::default());
        let near = brep_zone_tol_3d(k, piece, SmallTopoType::default())
            .max(self.tolerance)
            .max(self.reach * 1e-7);
        let length = self.edge_length(along);
        for &f in piece.face_list() {
            let Some(n) = plane_normal(k, piece, f, approx)? else {
                continue;
            };
            if n.dot(along).abs() > ALONG_THE_LINE {
                continue;
            }
            // the face's offset across the line, and its extent along it
            let mut offset = None;
            let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
            for v in crate::topology::face::p4::vertices(piece, f, None, false, None)? {
                let from_start = vertex::point(piece, v)? - self.origin;
                offset.get_or_insert_with(|| n.dot(from_start));
                low = low.min(from_start.dot(along));
                high = high.max(from_start.dot(along));
            }
            let Some(offset) = offset else {
                continue;
            };
            let n2 = [n.dot(self.x), n.dot(self.y)];
            let on_one_of = |sides: &[Side]| {
                sides.iter().any(|&(p, d)| {
                    let len = det::hypot(d[0], d[1]);
                    len > 0.0
                        && (n2[0] * d[0] + n2[1] * d[1]).abs() <= ALONG_THE_LINE * len
                        && (n2[0] * p[0] + n2[1] * p[1] - offset).abs() <= near
                })
            };
            if on_one_of(&sides) {
                continue;
            }
            let in_strip = on_one_of(&strip);
            if low >= length - near {
                on.past_end =
                    on.past_end || in_strip || self.ends_bluntly(k, piece, along, low, near)?;
            } else if high <= near {
                on.past_start = on.past_start
                    || in_strip
                    || self.ends_bluntly(k, piece, along * -1.0, -high, near)?;
            } else if in_strip {
                on.beside = true;
            }
        }
        Ok(on)
    }

    /// Whether `piece` comes to a blunt end along `on` (the edge's direction or its opposite)
    /// further than `from` along it from the edge's start: a face there looks out along `on` by
    /// more than [`BLUNT`] at one of its corners. A piece without one thins out to nothing under
    /// faces that slope gently across the line. A face whose normal is not found counts as
    /// blunt.
    ///
    /// # Errors
    /// Those of the topology walks and of the faces' normals.
    fn ends_bluntly(
        &self,
        k: &Kernel,
        piece: &Brep,
        on: Vec3,
        from: f64,
        near: f64,
    ) -> Result<bool> {
        for &f in piece.face_list() {
            for v in crate::topology::face::p4::vertices(piece, f, None, false, None)? {
                let at = vertex::point(piece, v)?;
                if (at - self.origin).dot(on) <= from + near {
                    continue;
                }
                if face_normal_at(k, piece, f, at, near)?.is_none_or(|n| n.dot(on) > BLUNT) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// This run-out ended square to the edge at each of the edge's ends past which the part
    /// runs on (`on`, [`Self::runs_on`]): the blend stops at the end of its edge there, with a
    /// flat face, and is carried on past the other end as before. `None` where the part runs on
    /// beside the edge itself.
    #[must_use]
    pub fn ended_where(&self, on: RunsOn) -> Option<Self> {
        if on.beside {
            return None;
        }
        let (_, along) = self.x.cross(self.y).length_and_unit()?;
        let mut ended = *self;
        if on.past_start {
            ended.from = 0.0;
        }
        if on.past_end {
            ended.to = self.edge_length(along);
        }
        Some(ended)
    }

    /// The edge's length: twice as far along it as its middle, where [`Self::inside`] lies.
    fn edge_length(&self, along: Vec3) -> f64 {
        2.0 * (self.inside - self.origin).dot(along)
    }
}

/// Where a run-out's cut meets a flat face running along the edge's line off the blend's own
/// sides ([`RunOut::runs_on`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunsOn {
    /// Wholly before the edge's start.
    pub past_start: bool,
    /// Wholly past the edge's end.
    pub past_end: bool,
    /// Beside the edge itself, at least in part: material in the section's strip there.
    pub beside: bool,
}

impl RunsOn {
    /// Whether there is any such face.
    #[must_use]
    pub fn any(self) -> bool {
        self.past_start || self.past_end || self.beside
    }

    /// The faces of either.
    #[must_use]
    pub fn or(self, other: Self) -> Self {
        Self {
            past_start: self.past_start || other.past_start,
            past_end: self.past_end || other.past_end,
            beside: self.beside || other.beside,
        }
    }
}

/// The greatest cosine between a flat face's normal and a run-out's line for
/// [`RunOut::runs_on`] to take the face as running along the line, and between its normal and a
/// side of the section for it to lie in that side's plane: about a ten-thousandth of a degree.
const ALONG_THE_LINE: f64 = 2e-6;

/// A side of a run-out's section: a point on it and its direction.
type Side = ([f64; 2], [f64; 2]);

/// How far a face's outward normal turns along a run-out's line (the cosine of the angle between
/// them) for [`RunOut::ends_bluntly`] to take the piece as ending on it: a face steeper than 30
/// degrees across the line. A round thins out only under a slope well below that.
const BLUNT: f64 = 0.5;

/// Whether `b`, the part within slab `s`, is a uniform prism along the slab's normal, within
/// `b`'s own tolerance: each of its faces is a wall or a cap.
///
/// A wall runs straight along the normal within `b`'s approximation tolerance, half its zone
/// tolerance (the kernel's bound on how far the face strays across the normal,
/// [`crate::prism::measure::face_straying`]): it lies within that of a surface swept along the
/// normal, and so does the wall moved along the normal by the slab's `shift`, which therefore
/// meets the wall it carries on within the zone tolerance, however far it is moved. A cap lies in
/// a plane (within the approximation tolerance) whose tilt from square to the normal, over the
/// face's size, is within the zone tolerance, and has every vertex within the zone tolerance of
/// the same one of the slab's two levels. `false` for a body with no faces.
///
/// # Errors
/// Those of the topology walks and of a face's tight bounding box.
pub fn slab_is_prism(k: &Kernel, b: &Brep, s: &BackingSlab) -> Result<bool> {
    let normal = s.x.cross(s.y);
    let caps = s.levels.map(|level| s.origin + normal * level);
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::default());
    let approx = brep_approx_tol_3d(k, b, SmallTopoType::default());
    let faces = b.face_list();
    if faces.is_empty() {
        return Ok(false);
    }
    for &f in faces {
        if crate::prism::measure::face_straying(k, b, f, normal).is_some_and(|x| x <= approx) {
            continue;
        }
        // a cap: a plane square to the normal over its size, every vertex at the one level
        let Some(n) = plane_normal(k, b, f, approx)? else {
            return Ok(false);
        };
        let bounds = face_bounding_box(k, b, f, true)?;
        let tilt = n.cross(normal).length() * (bounds.max() - bounds.min()).length();
        if tilt.is_nan() || tilt > zone {
            return Ok(false);
        }
        let mut off = [0.0_f64; 2];
        for v in crate::topology::face::p4::vertices(b, f, None, false, None)? {
            let at = vertex::point(b, v)?;
            for (o, &c) in off.iter_mut().zip(&caps) {
                *o = o.max((at - c).dot(normal).abs());
            }
        }
        if off.iter().all(|&o| o > zone) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The run-outs of `edges` of `b`, `each` the chamfer's distance or the round's radius of each
/// (`kind`): `None` where an edge has no wedge ([`straight_wedge`]), a size is not positive and
/// finite, the faces are too close to flat or to folded for the section, no face at an edge's
/// ends is curved or a face of the edge is too narrow for the blend's contact line ([`fits`]),
/// or two edges' lines come within their sections' reaches of each other and they do not carry
/// one prism ([`one_prism`]). A convex edge's run ends square at an end past which a face of the
/// edge goes on ([`RunOut::makes_end_face`]).
///
/// # Errors
/// The kernel's errors from the wedges, the edges at their ends and the bounding box.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
) -> Result<Option<Vec<RunOut>>> {
    plan_ending(k, b, edges, kind, each, false)
}

/// [`plan`] only where an edge ends on a flat face narrower than its band that turns into a
/// curved face ([`narrow_end_into_curve`]): the blend executives build such an edge's blend
/// capped by a wall in that face's plane, so the run-out goes before them, not after a refusal.
///
/// # Errors
/// As [`plan`].
pub fn plan_past_narrow_ends(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
) -> Result<Option<Vec<RunOut>>> {
    plan_ending(k, b, edges, kind, each, true)
}

/// The run-outs of convex `edges` whose mitred bands swallow one of them, cut together
/// ([`RunOut::cut_together`]); `None` where that is not the case.
///
/// Where two rounds or chamfers meet at a sharp side edge, the Mitre runs each on until they
/// cross: what each takes off is its wedge's prism, and the corner is where the prisms overlap.
/// Along a chain of such edges a short edge between two others can have its band crossed whole
/// by theirs: on a face it shares with both, the line its band ends on (`reach` in from the edge)
/// meets the neighbours' lines in reverse order, the line from the one at its start crossing it
/// past where the line from the one at its end does. Its band is then swallowed there and the
/// neighbours' bands meet each other across it, which the corners of a chain do not build. As
/// with any mitre, the blend is still what the prisms take off together: the part less the pieces
/// of every edge's prism, found in the part as it was. That is decided here from the lines alone,
/// before anything is built, in the frame of the shared face's plane. Likewise two parallel
/// edges of a flat strip whose bands into it together reach past its width
/// ([`overlapping_strips`]): the strip is swallowed and the two blends meet each other in a crease
/// along it, what their prisms take off together; neither band need end on the strip. Two rounds
/// of one radius on such a strip and nothing else roll off it onto the faces beyond instead, one
/// round of their corner ([`onto_faces_beyond`]).
///
/// A plan is made only where that construction is the Mitre's: every edge is straight between
/// flat faces and convex, with only convex edges at its ends ([`straight_wedge`]); its band lies on
/// its own two faces but a swallowed strip ([`band_on_its_faces`]); no vertex has all its edges picked (a corner the
/// blend closes with a ball or a setback, not a mitre), and no face either (a polygon the bands
/// can take whole, which the executives size); and two edges whose lines come within
/// their sections' reaches of each other are joined through picked edges meeting at vertices
/// (one chain) or share a swallowed strip, unless they carry one prism ([`one_prism`]).
///
/// # Errors
/// The kernel's errors from the wedges, the topology walks and the bounding box.
pub fn plan_past_swallowed_edges(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
) -> Result<Option<Vec<RunOut>>> {
    plan_swallowed(k, b, edges, kind, each, true)
}

/// [`plan_past_swallowed_edges`] for a chain's short edge alone: `None` where two bands overlap
/// on a strip and no edge of the chain is swallowed.
///
/// # Errors
/// The kernel's errors from the wedges, the topology walks and the bounding box.
pub fn plan_past_swallowed_chain(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
) -> Result<Option<Vec<RunOut>>> {
    plan_swallowed(k, b, edges, kind, each, false)
}

/// [`plan_past_swallowed_edges`], with bands that overlap on a strip planned only if `on_strips`.
fn plan_swallowed(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
    on_strips: bool,
) -> Result<Option<Vec<RunOut>>> {
    if edges.len() < 2 || edges.len() != each.len() {
        return Ok(None);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let tolerance = (size * 1e-9).max(1e-9);
    let mut wedges = Vec::new();
    for &e in edges {
        match straight_wedge(k, b, e, tolerance)? {
            Some(w) if !w.concave => wedges.push(w),
            _ => return Ok(None),
        }
    }
    let mut plans = Vec::new();
    for (w, &d) in wedges.iter().zip(each) {
        let Some(p) = one(w, kind, d, size, tolerance) else {
            return Ok(None);
        };
        plans.push(p);
    }
    let strips = if on_strips {
        overlapping_strips(&wedges, &plans, tolerance)
    } else {
        Vec::new()
    };
    if !swallows(&wedges, &plans, tolerance) && strips.is_empty() {
        return Ok(None);
    }
    for (i, (w, p)) in wedges.iter().zip(&plans).enumerate() {
        // a strip the band shares with a parallel neighbour's is the neighbour's too: the band
        // need not end on it
        let skip: Vec<FaceId> = strips
            .iter()
            .filter(|&&(a, c, _)| a == i || c == i)
            .map(|&(_, _, f)| f)
            .collect();
        if !band_on_its_faces_impl(
            k,
            b,
            w,
            p.reach,
            tolerance,
            &skip,
            kind == RunOutKind::Chamfer && !strips.is_empty(),
        )? {
            return Ok(None);
        }
        for v in w.vertices {
            let mut all_picked = true;
            for other in vertex::edges(b, v, None)? {
                all_picked = all_picked && edges.contains(&other);
            }
            if all_picked {
                return Ok(None);
            }
        }
    }
    if whole_face_picked(b, &wedges, edges)? {
        return Ok(None);
    }
    let chain = chains(&wedges);
    for (i, ((a, pa), &da)) in wedges.iter().zip(&plans).zip(each).enumerate() {
        for (j, ((c, pc), &dc)) in wedges.iter().zip(&plans).zip(each).enumerate().skip(i + 1) {
            let apart = line_distance(a.start, a.along, c.start, c.along);
            if apart <= pa.reach + pc.reach + tolerance
                && !one_prism([a, c], [da, dc], apart, tolerance)
                && chain.get(i) != chain.get(j)
                && !strips.iter().any(|&(x, y, _)| (x, y) == (i, j))
            {
                return Ok(None);
            }
        }
    }
    for ((p, w), &section) in plans.iter_mut().zip(&wedges).zip(each) {
        // The chain exemption above allows different sections even on
        // one line. Each must leave the other's span for its own cut.
        let group: Vec<_> = wedges
            .iter()
            .zip(each)
            .filter_map(|(other, &d)| {
                let apart = line_distance(w.start, w.along, other.start, other.along);
                one_prism([w, other], [section, d], apart, tolerance).then_some(*other)
            })
            .collect();
        bound_run(k, b, &group, w, p)?;
        p.cut_together = true;
    }
    // Two rounds of one radius and nothing else roll off the strip onto
    // the faces beyond it. Their one prism must respect both picked runs.
    if kind == RunOutKind::Round {
        if let ([(0, 1, strip)], [a, c], [ra, rc], [pa, pc]) =
            (strips.as_slice(), wedges.as_slice(), each, plans.as_slice())
        {
            if (ra - rc).abs() <= tolerance {
                if let Some(mut p) = onto_faces_beyond(k, b, [a, c], *strip, *ra, size, tolerance)?
                {
                    // The corner can itself continue as a straight edge.
                    // Its line starts at the prism's origin and has a's length.
                    bound_run(k, b, &[*a], a, &mut p)?;
                    p.limit_to_strip([a, c], [pa, pc]);
                    return Ok(Some(vec![p]));
                }
            }
        }
    }
    Ok(Some(plans))
}

/// A face picked all the way round can shrink to a point where its
/// rails meet. The blend executives size and close that polygon even
/// when the opposite rails run off the faces beside it.
fn whole_face_picked(b: &Brep, wedges: &[StraightWedge], edges: &[EdgeId]) -> Result<bool> {
    let mut seen = std::collections::BTreeSet::new();
    for f in wedges.iter().flat_map(|w| w.faces) {
        if seen.insert(f) && face_edges(b, f)?.iter().all(|e| edges.contains(e)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A round of [`plan_overlapping_rounds`]: its edge's length and ends, how
/// far its rails lie from the edge, and whether it runs off an end face by
/// more than a taken-up edge's length may be off.
struct CornerRound {
    length: f64,
    vertices: [VertexId; 2],
    reach: f64,
    missed: bool,
    radius: f64,
}

/// How far a round may leave its flat side, in mm, over the strip it leaves
/// of the edge beside it for that strip to be a hair. Rounds built on such a
/// strip came out wrong up to 1e-5 on blocks from 2 to 400 mm.
const HAIR_SAG: f64 = 2e-5;

/// Whether two rounds `at` one vertex meet there so that one takes up the
/// other's edge and the corner still rounds smoothly, so that it is no
/// overlap to cut. The round that takes it up ends at its far end within
/// `within`, where no other pick is: the edge can be rounded first and what is
/// left of the other after it. Two picks that take up each other are none:
/// whichever is rounded first leaves nothing of the other. Nor is a pick whose
/// own round leaves only a hair of the pick beside it: the second round would
/// have to be built on that strip. `picks_at` counts the picks at a vertex.
fn taken_up_smoothly(
    rounds: &[CornerRound],
    at: &[usize],
    [tolerance, within]: [f64; 2],
    picks_at: impl Fn(VertexId) -> usize,
) -> bool {
    let &[a, c] = at else {
        return false;
    };
    let (Some(a), Some(c)) = (rounds.get(a), rounds.get(c)) else {
        return false;
    };
    let uses_up = |r: &CornerRound, p: &CornerRound| r.reach + tolerance >= p.length;
    let (p, r) = match (uses_up(c, a), uses_up(a, c)) {
        (true, false) => (a, c),
        (false, true) => (c, a),
        _ => return false,
    };
    // Over a strip `w` wide a round leaves its flat side by w^2 / 2r.
    let left = r.length - p.reach;
    !a.missed
        && !c.missed
        && (r.reach - p.length).abs() <= within
        && left * left > 2.0 * p.radius * HAIR_SAG
        && p.vertices.iter().any(|&v| picks_at(v) == 1)
}

/// Whether all the other rounds at a corner of three or more picks end at the
/// far end of one of them, within `within`. They then roll on round that
/// pick's own round. Cut together they would meet in a crease there, so the
/// blend executives make that corner or refuse it. Past that end the crease is
/// the corner's shape.
fn rolls_round_a_pick(rounds: &[CornerRound], at: &[usize], within: f64) -> bool {
    at.len() > 2
        && at.iter().any(|&c| {
            rounds.get(c).is_some_and(|p| {
                at.iter().filter(|&&i| i != c).all(|&i| {
                    rounds
                        .get(i)
                        .is_some_and(|r| (r.reach - p.length).abs() <= within)
                })
            })
        })
}

/// Convex rounds whose original sections must be cut together. Building
/// an overflowing round first can move the other round onto its cylinder
/// or consume the other pick entirely.
///
/// The section lies inside the triangle from the edge to its two contacts.
/// With square ends its reach therefore bounds the distance of the cut
/// from the picked segment. Two disjoint segments can be within the sum
/// of those reaches even if no edge connects them. At a shared vertex a
/// rail can also reach the far end of the other pick, or run past it.
/// Where it lands on that end and the corner still rounds smoothly
/// ([`taken_up_smoothly`]), it is not cut here.
///
/// Without overflow the band check still owns the full round and its
/// size limit. Equal rounds at a three-edge corner need a corner ball, and
/// where two of them roll on round the third nothing is cut here either
/// ([`rolls_round_a_pick`]).
///
/// # Errors
/// The kernel's errors from the wedges, the topology walks and the bounding box.
pub fn plan_overlapping_rounds(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
) -> Result<Option<Vec<RunOut>>> {
    // These cuts intersect prisms with the original material. On a sheet
    // even a straight seam can end at an edge with no material side.
    if edges.len() < 2
        || edges.len() != each.len()
        || !crate::topology::brep::p2::is_manifold_solid(b)?
    {
        return Ok(None);
    }
    let Some((wedges, mut plans, tolerance)) =
        straight_sections(k, b, edges, RunOutKind::Round, each)?
    else {
        return Ok(None);
    };
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::default()).max(tolerance);
    // Each end of an edge may lie the body's tolerance off, so its length twice that.
    let within = zone.max(2.0 * zone.clamp(1e-6, 5e-5));
    let mut ends = std::collections::BTreeMap::<VertexId, Vec<usize>>::new();
    let mut rounds = Vec::new();
    for (idx, ((w, p), &r)) in wedges.iter().zip(&plans).zip(each).enumerate() {
        for v in w.vertices {
            // No face ends the edge where it is only cut in two. A round run past that end
            // would take the next piece of the edge with it, whatever was asked there.
            if vertex::faces(b, v)?.iter().all(|f| w.faces.contains(f)) {
                return Ok(None);
            }
            ends.entry(v).or_default().push(idx);
        }
        let Some(missed) = ends_square(k, b, w, p.reach, [tolerance, zone, within])? else {
            return Ok(None);
        };
        rounds.push((w, p.reach, missed, r));
    }
    let corner: Vec<CornerRound> = rounds
        .iter()
        .map(|&(w, reach, missed, radius)| CornerRound {
            length: (w.end - w.start).length(),
            vertices: w.vertices,
            reach,
            missed: missed == EndMiss::Off,
            radius,
        })
        .collect();
    if ends
        .values()
        .any(|at| rolls_round_a_pick(&corner, at, within))
    {
        return Ok(None);
    }
    let smooth: std::collections::BTreeSet<VertexId> = ends
        .iter()
        .filter(|(_, at)| {
            // Beside a round that runs off elsewhere the steps have no way on.
            let others_fit = corner
                .iter()
                .enumerate()
                .all(|(i, r)| at.contains(&i) || !r.missed);
            others_fit
                && taken_up_smoothly(&corner, at, [tolerance, within], |v| {
                    ends.get(&v).map_or(0, Vec::len)
                })
        })
        .map(|(&v, _)| v)
        .collect();
    // A round that ends on a pick it takes up does not run off the face there.
    let rounds: Vec<_> = rounds
        .into_iter()
        .map(|(w, reach, missed, r)| {
            let missed = match missed {
                EndMiss::Held => false,
                EndMiss::Barely => !w.vertices.iter().any(|v| smooth.contains(v)),
                EndMiss::Off => true,
            };
            (w, reach, missed, r)
        })
        .collect();
    // A common ball must be clipped as a sphere, even when it extends
    // beyond an end face. Intersecting cylinders would leave a sharp tip.
    // An ordinary unequal three-edge corner whose own rounds still fit must
    // also keep its certified setback fill instead of being cut as prisms
    // just because a distant edge overflows.
    for at in ends.values() {
        match at.as_slice() {
            [] | [_] | [_, _] => {}
            [i, j, l] => {
                let (Some(&(_, _, _, ri)), Some(&(_, _, _, rj)), Some(&(_, _, _, rl))) =
                    (rounds.get(*i), rounds.get(*j), rounds.get(*l))
                else {
                    return Ok(None);
                };
                let equal = (ri - rj).abs() <= tolerance && (ri - rl).abs() <= tolerance;
                let swallows = at.iter().any(|&a| {
                    rounds.get(a).is_some_and(|&(_, ra, missed, _)| {
                        missed
                            || at.iter().any(|&c| {
                                c != a
                                    && rounds.get(c).is_some_and(|&(wc, _, _, _)| {
                                        ra + tolerance >= (wc.end - wc.start).length()
                                    })
                            })
                    })
                });
                if equal || !swallows {
                    return Ok(None);
                }
            }
            _ => return Ok(None),
        }
    }
    let mut overlap = false;
    for (i, &(a, ra, first, _)) in rounds.iter().enumerate() {
        k.check_cancelled("blend::run_out::plan_overlapping_rounds")?;
        for &(c, rc, second, _) in rounds.iter().skip(i + 1) {
            if let Some(v) = a.vertices.iter().find(|v| c.vertices.contains(v)) {
                // At a mitre the original edges already meet. A rail that
                // reaches the far end leaves no edge for the second pass.
                overlap |= first
                    || second
                    || (!smooth.contains(v)
                        && (ra + tolerance >= (c.end - c.start).length()
                            || rc + tolerance >= (a.end - a.start).length()));
            } else if first || second {
                let closest = crate::geom::geom_utility::p2::segment_segment_closest_point(
                    a.start, a.end, c.start, c.end, tolerance,
                )?;
                let [gap, _] = closest.distances;
                overlap |= ra + rc > gap + tolerance;
            }
            // A ball rolling off a strip onto the faces beyond it is
            // planned separately, as a single round of their corner.
            if swallowed_strip([a, c], ra + rc, tolerance).is_some() {
                return Ok(None);
            }
        }
    }
    if !overlap || whole_face_picked(b, &wedges, edges)? {
        return Ok(None);
    }
    for (i, p) in plans.iter_mut().enumerate() {
        if !convex_within(k, b, p, tolerance)? {
            return Ok(None);
        }
        p.cut_together = true;
        p.round_pick = Some(i);
    }
    // Make the shorter cuts before the longer ones can take their edges.
    plans.sort_by(|a, b| a.reach.total_cmp(&b.reach));
    Ok(Some(plans))
}

/// [`plan_past_swallowed_edges`] where bands overlap on a strip ([`swallowed_strips`]) and what
/// they take is not known in closed form ([`plan_past_swallowed_strip`]): strips side by side
/// round a prism, or one that a notch splits. Two rounds of one radius that roll off their strip onto
/// the faces beyond it as one ([`rolls_off_one`]) are not left meeting in a crease. Each run-out knows the faces its picks end on,
/// which its pieces may not reach past ([`RunOut::within_picks`]). `None` where there is no such
/// strip or plan, or a pick does not end on one flat face or the wall of
/// a round hole at each end ([`pick_end`]).
///
/// # Errors
/// The kernel's errors from the wedges, the topology walks and the bounding box.
pub fn plan_past_overlapping_strips(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
) -> Result<Option<Vec<RunOut>>> {
    if swallowed_strips(k, b, edges, kind, each)?.is_empty() {
        return Ok(None);
    }
    let Some(mut plans) = plan_past_swallowed_edges(k, b, edges, kind, each)? else {
        return Ok(None);
    };
    let on_end = brep_zone_tol_3d(k, b, SmallTopoType::default());
    let mut found = Vec::new();
    for (&e, &size) in edges.iter().zip(each) {
        let tolerance = plans.first().map_or(0.0, |p| p.tolerance);
        let Some(w) = straight_wedge(k, b, e, tolerance)? else {
            return Ok(None);
        };
        let [v0, v1] = w.vertices;
        let (Some(f0), Some(f1)) = (end_face(b, &w, v0)?, end_face(b, &w, v1)?) else {
            return Ok(None);
        };
        let (Some(start), Some(end)) = (
            pick_end(k, b, (f0, w.start, -w.along), tolerance)?,
            pick_end(k, b, (f1, w.end, w.along), tolerance)?,
        ) else {
            return Ok(None);
        };
        found.push(PickOnLine {
            origin: w.start,
            along: w.along,
            size,
            ends: [start, end],
        });
    }
    let tolerance = plans.first().map_or(0.0, |p| p.tolerance);
    let ends: Vec<[PickEnd; 2]> = (0..found.len())
        .filter_map(|i| past_holes(&found, i, tolerance))
        .collect();
    // one round of the corner past a strip carries both its picks
    if let ([p], &[a, c]) = (plans.as_mut_slice(), ends.as_slice()) {
        p.pick_ends = [Some(a), Some(c)];
        p.on_end = on_end.max(p.tolerance);
        return Ok(Some(plans));
    }
    if plans.len() != ends.len()
        || (kind == RunOutKind::Round
            && rolls_off_one(k, b, edges, each, |pair| {
                over_one_length(&ends, pair, on_end)
            })?)
    {
        return Ok(None);
    }
    for (p, planes) in plans.iter_mut().zip(ends) {
        p.pick_ends = [Some(planes), None];
        p.on_end = on_end.max(p.tolerance);
    }
    Ok(Some(plans))
}

/// Whether the two picks `pair` (by place in `ends`, the faces each one ends on) run over the same
/// length: along the first, each of its ends is level with an end of the other, within `on`. Where
/// a notch cuts one of them short, no one ball rounds both, and each keeps its own round.
fn over_one_length(ends: &[[PickEnd; 2]], [i, j]: [usize; 2], on: f64) -> bool {
    let (Some([a0, a1]), Some([c0, c1])) = (ends.get(i), ends.get(j)) else {
        return true;
    };
    let Some((_, along)) = (a1.at() - a0.at()).length_and_unit() else {
        return true;
    };
    let level = |p: &PickEnd, q: &PickEnd| (p.at() - q.at()).dot(along).abs() <= on;
    (level(a0, c0) && level(a1, c1)) || (level(a0, c1) && level(a1, c0))
}

/// Whether two of `edges`, a pair (by place) that `of` holds for, rounded at one radius overlap on a strip between them whose corner has
/// room for one round instead: the faces beyond the strip reach as far as its contact lines, clear
/// of the round of their other edge where that is asked too. In a prism whose uprights are all
/// rounded wider than any ball fits between its sides, there is no such room.
fn rolls_off_one(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
    of: impl Fn([usize; 2]) -> bool,
) -> Result<bool> {
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    let kind = RunOutKind::Round;
    let Some((wedges, tolerance)) = convex_bands(k, b, edges, kind, each)? else {
        return Ok(false);
    };
    for (n, (i, a, ra)) in wedges.iter().enumerate() {
        for (j, c, rc) in wedges.iter().skip(n + 1) {
            let (Some(&r), Some(&other)) = (each.get(*i), each.get(*j)) else {
                continue;
            };
            if (r - other).abs() > tolerance || !of([*i, *j]) {
                continue;
            }
            let Some((_, corner)) = swallowed_strip([a, c], ra + rc, tolerance) else {
                continue;
            };
            let Some(round) = one(&corner.wedge(a), kind, r, size, tolerance) else {
                continue;
            };
            let mut room = true;
            for (face, into) in corner.faces.into_iter().zip(corner.into) {
                let mut far = 0.0_f64;
                for e in face_edges(b, face)? {
                    for p in edge_hull(k, b, e, tolerance)? {
                        far = far.max((p - corner.corner).dot(into));
                    }
                }
                // less what the round of the face's other edge takes, where that is asked too
                for (m, w, reach) in &wedges {
                    if m != i
                        && m != j
                        && w.faces.contains(&face)
                        && w.along.cross(a.along).length() <= ONE_PRISM_ANGLE
                    {
                        far = far.min((w.start - corner.corner).dot(into) - reach);
                    }
                }
                room = room && far >= round.reach - tolerance;
            }
            if room {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The pairs of `edges` (by place, the lower first) that are the two long edges of a narrow flat
/// strip whose bands into it, at the sizes `each`, together reach past its width: parallel, the
/// strip between them, the faces beyond it making a corner past it ([`beyond_corner`]). An edge
/// between two such faces is in the narrower one's pair only: the wider one's other edge is
/// blended as any edge beside the strip is.
///
/// # Errors
/// The kernel's errors from the wedges and the bounding box.
pub fn swallowed_strips(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
) -> Result<Vec<[usize; 2]>> {
    let Some((wedges, tolerance)) = convex_bands(k, b, edges, kind, each)? else {
        return Ok(Vec::new());
    };
    let mut strips: Vec<(f64, [usize; 2])> = Vec::new();
    for (n, (i, a, ra)) in wedges.iter().enumerate() {
        for (j, c, rc) in wedges.iter().skip(n + 1) {
            if swallowed_strip([a, c], ra + rc, tolerance).is_some() {
                let width = line_distance(a.start, a.along, c.start, c.along);
                strips.push((width, [*i, *j]));
            }
        }
    }
    // stable: of two strips of one width, the one asked first
    strips.sort_by(|(a, _), (b, _)| a.total_cmp(b));
    let mut pairs: Vec<[usize; 2]> = Vec::new();
    for (_, pair) in strips {
        if !pairs.iter().flatten().any(|x| pair.contains(x)) {
            pairs.push(pair);
        }
    }
    Ok(pairs)
}

/// The first of `edges` (by place) that a round built without it (`dropped`) leaves sharp: it is one of
/// the two long edges of a narrow flat strip ([`swallowed_strips`]), and its own round would
/// take off material the round of the other leaves, or one ball rounds both ([`rolls_off_one`]).
/// An edge the other's round takes with all that its own would is gone; otherwise the other's
/// round ends in a crease where the edge was (tangency-labs/solidcraft#36478).
///
/// # Errors
/// The kernel's errors from the wedges and the bounding box.
pub fn leaves_sharp(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
    dropped: &[bool],
) -> Result<Option<usize>> {
    let kind = RunOutKind::Round;
    let gone = |i: usize| dropped.get(i) == Some(&true);
    let pairs = swallowed_strips(k, b, edges, kind, each)?;
    if !pairs.iter().any(|&[i, j]| gone(i) != gone(j)) {
        return Ok(None);
    }
    // of a dropped edge and one still rounded: a strip elsewhere has no part in it
    for lost in (0..edges.len()).filter(|&i| gone(i)) {
        let with_kept = |[i, j]: [usize; 2]| (i == lost && !gone(j)) || (j == lost && !gone(i));
        if rolls_off_one(k, b, edges, each, with_kept)? {
            return Ok(Some(lost));
        }
    }
    let Some((wedges, tolerance)) = convex_bands(k, b, edges, kind, each)? else {
        return Ok(None);
    };
    let band = |i: usize| wedges.iter().find(|(at, ..)| *at == i);
    for [i, j] in pairs {
        if gone(i) == gone(j) {
            continue;
        }
        let (lost, kept) = if gone(i) { (i, j) } else { (j, i) };
        let (Some((_, a, ta)), Some((_, c, tc))) = (band(lost), band(kept)) else {
            continue;
        };
        let (Some(&ra), Some(&rc)) = (each.get(lost), each.get(kept)) else {
            continue;
        };
        if !round_holds([c, a], [*tc, *ta], [rc, ra], tolerance) {
            return Ok(Some(lost));
        }
    }
    Ok(None)
}

/// Whether every one of `rounds` that meets the edge `lost` at one of its ends stops on a face they
/// share at `lost`'s far end, or before it, and one does. The first of `edges` is `lost`, the others are
/// the rounds' with their radii `each`. `false` where one runs on past the far end and so takes `lost`
/// along whole, and where one of the edges is no straight convex one between flat faces.
///
/// # Errors
/// The kernel's errors from the wedges and the bounding box.
pub fn rounds_end_within(k: &Kernel, b: &mut Brep, edges: &[EdgeId], each: &[f64]) -> Result<bool> {
    let Some((wedges, tolerance)) = convex_bands(k, b, edges, RunOutKind::Round, each)? else {
        return Ok(false);
    };
    let Some(((0, a, _), rounds)) = wedges.split_first() else {
        return Ok(false);
    };
    if wedges.len() != edges.len() {
        return Ok(false);
    }
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::default()).max(tolerance);
    let length = (a.end - a.start).length();
    let mut met = false;
    for (_, c, reach) in rounds {
        let shared = c
            .faces
            .iter()
            .zip(c.into)
            .find(|(f, _)| a.faces.contains(f));
        // the contact line lies `reach` square to `c`: this far along `a`
        let across = shared.map_or(0.0, |(_, into)| a.along.dot(into).abs());
        if across <= ONE_PRISM_ANGLE || !a.vertices.iter().any(|v| c.vertices.contains(v)) {
            continue;
        }
        if *reach > (length + zone) * across {
            return Ok(false);
        }
        met = true;
    }
    Ok(met)
}

/// Whether the round of radius `rc` of the convex edge `c`, its contact lines `tc` from the edge,
/// takes off all that the round (`ra`, `ta`) of the edge `a` beside it on a strip would. That is so
/// where nothing of `a`'s arc is in `c`'s ball: neither its contact line on the face beyond the
/// strip nor, where that lies on the arc, its point nearest the ball's centre.
fn round_holds(
    [c, a]: [&StraightWedge; 2],
    [tc, ta]: [f64; 2],
    [rc, ra]: [f64; 2],
    tolerance: f64,
) -> bool {
    let across = |v: Vec3| v - c.along * v.dot(c.along);
    let centre = |w: &StraightWedge, t: f64, r: f64| {
        let ([into, _], [normal, _]) = (w.into, w.normals);
        w.start + into * t - normal * r
    };
    let before_contacts = |w: &StraightWedge, t: f64, p: Point3| {
        let mut into = w.into.iter();
        into.all(|&i| (p - w.start).dot(i) <= t + tolerance)
    };
    let (ball, own) = (centre(c, tc, rc), centre(a, ta, ra));
    let taken =
        |p: Point3| across(p - ball).length() >= rc - tolerance && before_contacts(c, tc, p);
    let Some(beyond) = a.faces.iter().position(|f| !c.faces.contains(f)) else {
        return false;
    };
    let Some(&into) = a.into.get(beyond) else {
        return false;
    };
    let nearest = across(ball - own)
        .length_and_unit()
        .map(|(_, to)| own + to * ra)
        .filter(|&p| before_contacts(a, ta, p));
    taken(a.start + into * ta) && nearest.is_none_or(taken)
}

/// Whether a band of `edges` overlaps, on a face they share, the band of a parallel edge it is
/// not in one of `pairs` with ([`swallowed_strips`]): blended after them, what it takes has to be
/// measured.
///
/// # Errors
/// The kernel's errors from the wedges and the bounding box.
pub fn overlaps_past_pairs(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
    pairs: &[[usize; 2]],
) -> Result<bool> {
    let Some((wedges, tolerance)) = convex_bands(k, b, edges, kind, each)? else {
        return Ok(false);
    };
    for (n, (i, a, ra)) in wedges.iter().enumerate() {
        for (j, c, rc) in wedges.iter().skip(n + 1) {
            let apart = line_distance(a.start, a.along, c.start, c.along);
            if !pairs.contains(&[*i, *j])
                && a.along.cross(c.along).length() <= ONE_PRISM_ANGLE
                && a.faces.iter().any(|f| c.faces.contains(f))
                && apart > tolerance
                && ra + rc > apart + tolerance
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// An edge's place among those asked, its wedge and how far its band reaches.
type Band = (usize, StraightWedge, f64);

/// The straight convex ones of `edges` between flat faces and the tolerance they were read at;
/// `None` for a part without a size.
fn convex_bands(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
) -> Result<Option<(Vec<Band>, f64)>> {
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) || edges.len() != each.len() {
        return Ok(None);
    }
    let tolerance = (size * 1e-9).max(1e-9);
    let mut wedges = Vec::new();
    for (i, (&e, &d)) in edges.iter().zip(each).enumerate() {
        if let Some(w) = straight_wedge(k, b, e, tolerance)? {
            if let (false, Some(p)) = (w.concave, one(&w, kind, d, size, tolerance)) {
                wedges.push((i, w, p.reach));
            }
        }
    }
    Ok(Some((wedges, tolerance)))
}

/// The prism of each of `edges`' blends at the sizes `each`, wherever the edge ends: `None` unless
/// all are straight convex edges between flat faces ([`straight_wedge`]). What they take together
/// ([`RunOut::cut_together`]) is what blends that run on past their edges' ends until they leave
/// the part take: a check of blends built otherwise, not a plan.
///
/// # Errors
/// The kernel's errors from the wedges and the bounding box.
pub fn bars(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
) -> Result<Option<Vec<RunOut>>> {
    let Some((_, mut plans, _)) = straight_sections(k, b, edges, kind, each)? else {
        return Ok(None);
    };
    for p in &mut plans {
        p.cut_together = true;
    }
    Ok(Some(plans))
}

/// Straight convex wedges, their sections and the tolerance used to read them.
type Sections = (Vec<StraightWedge>, Vec<RunOut>, f64);

fn straight_sections(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
) -> Result<Option<Sections>> {
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) || edges.len() != each.len() {
        return Ok(None);
    }
    let tolerance = (size * 1e-9).max(1e-9);
    let mut wedges = Vec::new();
    let mut plans = Vec::new();
    for (&e, &d) in edges.iter().zip(each) {
        let Some(w) = straight_wedge(k, b, e, tolerance)? else {
            return Ok(None);
        };
        let (false, Some(p)) = (w.concave, one(&w, kind, d, size, tolerance)) else {
            return Ok(None);
        };
        wedges.push(w);
        plans.push(p);
    }
    Ok(Some((wedges, plans, tolerance)))
}

/// Whether two parts' volumes are one, within [`SAME_VOLUME`] of them.
#[must_use]
pub fn same_volume(a: f64, b: f64) -> bool {
    (a - b).abs() <= SAME_VOLUME * a.abs().max(b.abs())
}

/// The relative difference [`same_volume`] allows: a flat-faced part's volume comes out of the
/// booleans and of the executives to a few units in the last places, a blend that stops at its
/// edge's end where the bar runs on differs by far more.
const SAME_VOLUME: f64 = 1e-9;

/// The flat strip between the parallel edges `a` and `c`, and the corner the faces beyond it make,
/// where bands that together reach `reach` into it overlap there. Past a full round between
/// parallel faces there is no such corner: the blends are the executives' to refuse.
fn swallowed_strip(
    [a, c]: [&StraightWedge; 2],
    reach: f64,
    tolerance: f64,
) -> Option<(FaceId, BeyondCorner)> {
    if a.along.cross(c.along).length() > ONE_PRISM_ANGLE {
        return None;
    }
    let apart = line_distance(a.start, a.along, c.start, c.along);
    if apart <= tolerance || reach <= apart + tolerance {
        return None;
    }
    let strip = *a.faces.iter().find(|f| c.faces.contains(f))?;
    Some((strip, beyond_corner([a, c], strip, tolerance)?))
}

/// A volume in closed form, and what it is out by ([`Takes::error`]).
#[derive(Debug, Clone, Copy, Default)]
struct Taken {
    volume: f64,
    error: f64,
}

impl Taken {
    /// The volume of a section of `area` that is `length` long where its centroid is, its outline
    /// no longer than `outline` and no line of it longer than `longest`, its faces each out by
    /// `tolerance`. `None` where that is no volume.
    fn of(area: f64, length: f64, [outline, longest]: [f64; 2], tolerance: f64) -> Option<Self> {
        let volume = area * length;
        (volume.is_finite() && volume > 0.0).then_some(Self {
            volume,
            error: tolerance * (outline * longest + 2.0 * area),
        })
    }
}

/// The run-outs of the two long edges of a narrow flat strip whose bands into the strip together
/// reach past its width, so that the strip is swallowed; `None` where that is not the case or
/// the prisms would not take just what the blends do.
///
/// Two rounds of one radius whose ball rolls off the strip onto the faces beyond it are one round
/// of their corner ([`onto_faces_beyond`]). Any other two blends meet each other in a crease along
/// the strip: what their prisms take off together, each found in the part as it was
/// ([`RunOut::cut_together`]). Blends of more edges are not planned.
///
/// A prism runs on along its edge's line until it leaves the part, so a plan is made only where
/// the blend's section, from one flat end face to the other, is the part's own but for openings:
///
/// - the two picked edges end on the same two flat faces, each of their vertices joining three
///   edges, all convex ([`shared_ends`], [`straight_wedge`]), and those faces do not meet within
///   the section;
/// - on the strip, the faces beyond it and the end faces, every edge that comes within the section
///   is one the part falls away at ([`falls_away_within`]): a hole, a pocket or a slot may go down
///   there, but nothing stands there (a boss would be left floating);
/// - each face beyond holds the blend's whole contact line ([`holds_contact_line`]).
///
/// What the prism holds between the end faces is then what the blend takes ([`Takes`]).
///
/// # Errors
/// The kernel's errors from the wedges, the topology walks and the bounding box.
pub fn plan_past_swallowed_strip(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
) -> Result<Option<Vec<RunOut>>> {
    let (&[ea, ec], &[da, dc]) = (edges, each) else {
        return Ok(None);
    };
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let tolerance = (size * 1e-9).max(1e-9);
    let (Some(a), Some(c)) = (
        straight_wedge(k, b, ea, tolerance)?,
        straight_wedge(k, b, ec, tolerance)?,
    ) else {
        return Ok(None);
    };
    if a.concave || c.concave {
        return Ok(None);
    }
    let (Some(pa), Some(pc)) = (
        one(&a, kind, da, size, tolerance),
        one(&c, kind, dc, size, tolerance),
    ) else {
        return Ok(None);
    };
    let Some((strip, corner)) = swallowed_strip([&a, &c], pa.reach + pc.reach, tolerance) else {
        return Ok(None);
    };
    let Some(ends) = shared_ends(k, b, [&a, &c], tolerance)? else {
        return Ok(None);
    };
    let faces = [
        strip,
        corner.faces[0],
        corner.faces[1],
        ends[0].0,
        ends[1].0,
    ];
    let ends = ends.map(|(_, at, n)| (at, n));
    let on_end = brep_zone_tol_3d(k, b, SmallTopoType::default()).max(tolerance);
    let section = StripSection::of([&a, &c], &corner);
    let rolled = kind == RunOutKind::Round && (da - dc).abs() <= tolerance;
    if rolled && section.rolls_off(da, tolerance) {
        let Some(mut p) = onto_faces_beyond(k, b, [&a, &c], strip, da, size, tolerance)? else {
            return Ok(None);
        };
        let Some(Taken { volume, error }) = section.round(da, &ends, tolerance) else {
            return Ok(None);
        };
        let chord = section.chord(
            section.corner,
            [section.into[0] * p.reach, section.into[1] * p.reach],
        );
        let Some(plain) = falls_away_within(k, b, &faces, &[chord], 8, tolerance)? else {
            return Ok(None);
        };
        p.takes = Some(Takes {
            volume,
            error,
            plain,
            ends,
            on_end,
        });
        return Ok(Some(vec![p]));
    }
    let mut chords = Vec::new();
    for ((w, face), (i, reach)) in [&a, &c]
        .into_iter()
        .zip(corner.faces)
        .zip([pa.reach, pc.reach].into_iter().enumerate())
    {
        let Some(&into) = corner.into.get(i) else {
            return Ok(None);
        };
        let length = (w.end - w.start).length();
        let inset = reach.min(length * 0.5);
        let along = [inset, length - inset];
        if !holds_contact_line(k, b, w, face, into, along, reach, tolerance)? {
            return Ok(None);
        }
        let Some((at, into)) = section.wedge(i) else {
            return Ok(None);
        };
        chords.push(section.chord(at, into.map(|v| v * reach)));
    }
    let Some(plain) = falls_away_within(k, b, &faces, &chords, 8, tolerance)? else {
        return Ok(None);
    };
    let takes = match kind {
        RunOutKind::Chamfer => section.chamfers([da, dc], &ends, tolerance),
        RunOutKind::Round => section.rounds([da, dc], &ends, tolerance),
    };
    let Some(takes) = takes else {
        return Ok(None);
    };
    let mut plans = vec![pa, pc];
    for (p, Taken { volume, error }) in plans.iter_mut().zip(takes) {
        p.cut_together = true;
        p.takes = Some(Takes {
            volume,
            error,
            plain,
            ends,
            on_end,
        });
    }
    Ok(Some(plans))
}

/// The run-outs of chamfers of narrow flat strips' long edges and of other edges, all found in the
/// part as it was and cut together ([`RunOut::cut_together`]): each strip's pair by
/// [`plan_past_swallowed_strip`], every other edge by [`bar_between_ends`]. For edges the strips'
/// chamfers take away, which no later turn finds (a strip's end edge, chamfered wider than the
/// strip). `None` where there is no such strip, for rounds, whose corners are balls and not the
/// prisms' meeting, or where one of the edges has no such plan.
///
/// # Errors
/// The kernel's errors from the wedges, the topology walks and the bounding box.
pub fn plan_past_swallowed_strips(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
) -> Result<Option<Vec<RunOut>>> {
    if kind != RunOutKind::Chamfer {
        return Ok(None);
    }
    let pairs = swallowed_strips(k, b, edges, kind, each)?;
    if pairs.is_empty() {
        return Ok(None);
    }
    let mut plans = Vec::new();
    for &[i, j] in &pairs {
        let (Some(&ei), Some(&ej), Some(&di), Some(&dj)) =
            (edges.get(i), edges.get(j), each.get(i), each.get(j))
        else {
            return Ok(None);
        };
        let Some(pair) = plan_past_swallowed_strip(k, b, &[ei, ej], kind, &[di, dj])? else {
            return Ok(None);
        };
        plans.extend(pair);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    let tolerance = (size * 1e-9).max(1e-9);
    for (i, (&e, &d)) in edges.iter().zip(each).enumerate() {
        if pairs.iter().flatten().any(|&p| p == i) {
            continue;
        }
        let Some(bar) = bar_between_ends(k, b, e, d, size, tolerance)? else {
            return Ok(None);
        };
        plans.push(bar);
    }
    Ok(Some(plans))
}

/// The run-out of a chamfer `d` of the one edge `e`, where what it takes is known ([`Takes`]), as
/// [`plan_past_swallowed_strip`] knows it for a strip's: the edge is straight and convex between
/// flat faces that hold the chamfer's contact lines, each of its vertices joins three edges, the
/// faces it ends on are flat and do not meet within the section, and the part falls away at every
/// edge of those four faces that comes within it. `None` otherwise.
///
/// # Errors
/// The kernel's errors from the wedge and the topology walks.
fn bar_between_ends(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    d: f64,
    size: f64,
    tolerance: f64,
) -> Result<Option<RunOut>> {
    let Some(w) = straight_wedge(k, b, e, tolerance)? else {
        return Ok(None);
    };
    let (false, Some(mut p)) = (w.concave, one(&w, RunOutKind::Chamfer, d, size, tolerance)) else {
        return Ok(None);
    };
    let [v0, v1] = w.vertices;
    let (Some(f0), Some(f1)) = (end_face(b, &w, v0)?, end_face(b, &w, v1)?) else {
        return Ok(None);
    };
    if f0 == f1 {
        return Ok(None);
    }
    let Some(ends) = end_planes(k, b, &w, [f0, f1], tolerance)? else {
        return Ok(None);
    };
    let length = (w.end - w.start).length();
    let inset = d.min(length * 0.5);
    for (&face, &into) in w.faces.iter().zip(&w.into) {
        if !holds_contact_line(k, b, &w, face, into, [inset, length - inset], d, tolerance)? {
            return Ok(None);
        }
    }
    let [i0, i1] = w.into;
    let Some((_, back)) = (-(i0 + i1)).length_and_unit() else {
        return Ok(None);
    };
    let faces = [w.faces[0], w.faces[1], f0, f1];
    // the edge's own five: itself and the two others at each of its vertices
    let chord = (w.start + i0 * d, back);
    let Some(plain) = falls_away_within(k, b, &faces, &[chord], 5, tolerance)? else {
        return Ok(None);
    };
    let mut longest = 0.0_f64;
    for q in [w.start, w.start + i0 * d, w.start + i1 * d] {
        match length_between(q, w.along, &ends) {
            Some(l) if l > tolerance => longest = longest.max(l),
            _ => return Ok(None),
        }
    }
    let centroid = w.start + (i0 + i1) * (d / 3.0);
    let Some(l) = length_between(centroid, w.along, &ends) else {
        return Ok(None);
    };
    let outline = 2.0 * d + (i1 - i0).length() * d;
    let area = 0.5 * d * d * i0.cross(i1).length();
    let Some(Taken { volume, error }) = Taken::of(area, l, [outline, longest], tolerance) else {
        return Ok(None);
    };
    p.cut_together = true;
    p.takes = Some(Takes {
        volume,
        error,
        plain,
        ends,
        on_end: brep_zone_tol_3d(k, b, SmallTopoType::default()).max(tolerance),
    });
    Ok(Some(p))
}

/// How far the line through `q` along `along` runs between the planes `ends`, the first behind it.
fn length_between(q: Point3, along: Vec3, ends: &[EndPlane; 2]) -> Option<f64> {
    let at = |(e, n): EndPlane| {
        let slope = along.dot(n);
        (slope.abs() > 1e-6).then(|| (e - q).dot(n) / slope)
    };
    Some(at(ends[1])? - at(ends[0])?)
}

/// A plane along a strip that a blend's section lies on one side of: a point of it, and its
/// normal towards that side.
type Chord = (Point3, Vec3);

/// Whether the part falls away at every edge of the flat `faces` that comes within one of the
/// sections past `chords`: `None` where it does not, something standing there. Otherwise whether
/// those edges are only the section's `own` in number (a strip's four, and the four the faces
/// beyond it end on), nothing going down there either.
///
/// The part falls away at a sharp convex edge. At a tangent one it does where the face past it
/// stays behind the flat face's plane (a hole's rounded rim, not a boss's filleted foot).
fn falls_away_within(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    chords: &[Chord],
    own: usize,
    tolerance: f64,
) -> Result<Option<bool>> {
    let mut near: Vec<EdgeId> = Vec::new();
    for &face in faces {
        for e in face_edges(b, face)? {
            if near.contains(&e) {
                continue;
            }
            let points = edge_hull(k, b, e, tolerance)?;
            if !chords
                .iter()
                .any(|&(at, n)| points.iter().any(|&p| (p - at).dot(n) > tolerance))
            {
                continue;
            }
            near.push(e);
            if is_concave_edge(k, b, e)? {
                return Ok(None);
            }
            let Some(u0) = edge::blend_edgeuse(k, b, e)? else {
                return Ok(None);
            };
            let Some(u1) = eu1::radial(b, u0)? else {
                return Ok(None);
            };
            let mid = b.edge(e)?.interval.evaluate(0.5);
            let (f0, n0) = outward(k, b, u0, mid)?;
            let (f1, n1) = outward(k, b, u1, mid)?;
            if n0.cross(n1).length() > TANGENT_EDGE {
                continue;
            }
            let (other, normal) = if f0 == face { (f1, n0) } else { (f0, n1) };
            let Some(on) = points.first() else {
                return Ok(None);
            };
            let past = box_corners(&face_bounding_box(k, b, other, true)?);
            if past.iter().any(|&p| (p - *on).dot(normal) > tolerance) {
                return Ok(None);
            }
        }
    }
    Ok(Some(near.len() == own))
}

/// The least sine between the normals either side of an edge for it to be sharp
/// ([`falls_away_within`]).
const TANGENT_EDGE: f64 = 1e-3;

/// Points whose hull holds edge `e`: its ends where it is straight, else its box's corners.
fn edge_hull(k: &Kernel, b: &mut Brep, e: EdgeId, tolerance: f64) -> Result<Vec<Point3>> {
    if let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) {
        let straight = match edge::curve(b, e)? {
            Some(c) => c.is_linear(k, tolerance, false)?.linear,
            None => false,
        };
        if straight {
            return Ok(vec![vertex::point(b, s)?, vertex::point(b, t)?]);
        }
    }
    Ok(box_corners(&edge_bounding_box(k, b, e, true)?).to_vec())
}

/// The eight corners of `of`.
fn box_corners(of: &Extent3d) -> [Point3; 8] {
    let (l, h) = (of.min, of.max);
    [
        Point3::new(l.x, l.y, l.z),
        Point3::new(h.x, l.y, l.z),
        Point3::new(l.x, h.y, l.z),
        Point3::new(h.x, h.y, l.z),
        Point3::new(l.x, l.y, h.z),
        Point3::new(h.x, l.y, h.z),
        Point3::new(l.x, h.y, h.z),
        Point3::new(h.x, h.y, h.z),
    ]
}

/// A flat end face of a strip: a point of it, and its outward normal.
type EndPlane = (Point3, Vec3);

/// The one face besides `w`'s own two at its vertex `v`, where only three edges meet there.
fn end_face(b: &mut Brep, w: &StraightWedge, v: VertexId) -> Result<Option<FaceId>> {
    if vertex::edges(b, v, None)?.len() != 3 {
        return Ok(None);
    }
    let others: Vec<FaceId> = vertex::faces(b, v)?
        .into_iter()
        .filter(|f| !w.faces.contains(f))
        .collect();
    Ok(match others.as_slice() {
        &[f] => Some(f),
        _ => None,
    })
}

/// The planes of the faces `at` that `w` starts and ends on, their normals out of the part, away
/// from the edge; `None` where one is not flat.
fn end_planes(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    at: [FaceId; 2],
    tolerance: f64,
) -> Result<Option<[EndPlane; 2]>> {
    let (Some(n0), Some(n1)) = (
        plane_normal(k, b, at[0], tolerance)?,
        plane_normal(k, b, at[1], tolerance)?,
    ) else {
        return Ok(None);
    };
    let n0 = if n0.dot(w.along) > 0.0 { -n0 } else { n0 };
    let n1 = if n1.dot(w.along) < 0.0 { -n1 } else { n1 };
    Ok(Some([(w.start, n0), (w.end, n1)]))
}

/// A pick of [`plan_past_overlapping_strips`]: its line, its blend's size, and what it starts and
/// ends on.
struct PickOnLine {
    origin: Point3,
    along: Vec3,
    size: f64,
    ends: [PickEnd; 2],
}

/// What the pick `i` of `picks` ends on at its start and its end, where it goes on across a round
/// hole into a pick of its line and size on the hole's other side taken with that one, and so on:
/// the two are one edge the hole was drilled through, and a blend wider than the hole passes beside
/// it from one to the other.
fn past_holes(picks: &[PickOnLine], i: usize, tolerance: f64) -> Option<[PickEnd; 2]> {
    let own = picks.get(i)?;
    let across = |end: PickEnd| {
        picks.iter().find_map(|q| {
            if (q.size - own.size).abs() > tolerance
                || q.along.cross(own.along).length() > ONE_PRISM_ANGLE
                || line_distance(own.origin, own.along, q.origin, q.along) > tolerance
            {
                return None;
            }
            let [start, last] = q.ends;
            if end.is_across(&start, tolerance) {
                Some(last)
            } else {
                end.is_across(&last, tolerance).then_some(start)
            }
        })
    };
    // each step goes on to another pick
    let last = |end: PickEnd| picks.iter().fold(end, |on, _| across(on).unwrap_or(on));
    Some(own.ends.map(last))
}

/// What a pick ends on.
#[derive(Debug, Clone, Copy, PartialEq)]
enum PickEnd {
    /// A flat face.
    Flat(EndPlane),
    /// The wall of a round hole that cuts the edge off.
    Hole {
        /// The edge's end.
        at: Point3,
        /// The unit direction along the edge out of its end, into the hole.
        out: Vec3,
        /// A point of the hole's axis.
        origin: Point3,
        /// The axis' unit direction.
        axis: Vec3,
        /// The hole's radius.
        radius: f64,
    },
    /// Nothing the plan knows: the blend goes as far as its prism does.
    Open {
        /// The edge's end.
        at: Point3,
        /// The unit direction along the edge out of its end.
        out: Vec3,
    },
}

impl PickEnd {
    /// Whether `other` is an edge's end on the other side of the round hole this one is at.
    fn is_across(&self, other: &Self, tolerance: f64) -> bool {
        let (
            Self::Hole {
                at,
                out,
                origin,
                axis,
                radius,
            },
            Self::Hole {
                at: p,
                out: o,
                origin: q,
                axis: a,
                radius: r,
            },
        ) = (*self, *other)
        else {
            return false;
        };
        (r - radius).abs() <= tolerance
            && a.cross(axis).length() <= ONE_PRISM_ANGLE
            && line_distance(origin, axis, q, a) <= tolerance
            && o.dot(out) < 0.0
            && (p - at).dot(out) > 0.0
    }

    /// The edge's end on it.
    fn at(&self) -> Point3 {
        match *self {
            Self::Flat((e, _)) => e,
            Self::Hole { at, .. } | Self::Open { at, .. } => at,
        }
    }

    /// Out of the part, away from the edge.
    fn out(&self) -> Vec3 {
        match *self {
            Self::Flat((_, n)) => n,
            Self::Hole { out, .. } | Self::Open { out, .. } => out,
        }
    }

    /// Whether a blend that ends here can have a corner at `p`, within `on`: not past the flat
    /// face. Beside the end of an edge at a hole the wall curves away, and the blend runs on to
    /// it, so past the edge's end its corners are on the wall. One that is not shows that the
    /// prism got past the hole.
    fn holds(&self, p: Point3, on: f64) -> bool {
        match *self {
            Self::Flat((e, n)) => (p - e).dot(n) <= on,
            Self::Hole {
                at,
                out,
                origin,
                axis,
                radius,
            } => {
                let d = p - origin;
                (p - at).dot(out) <= on || ((d - axis * d.dot(axis)).length() - radius).abs() <= on
            }
            Self::Open { .. } => true,
        }
    }
}

/// What a pick that leaves the part at `at` along the unit `out` through `face` ends on: a flat
/// face or a round hole's wall. `None` for any other
/// face. A boss's wall is none: the edge there is concave, so the pick has no wedge
/// ([`straight_wedge`]).
fn pick_end(
    k: &Kernel,
    b: &Brep,
    (face, at, out): (FaceId, Point3, Vec3),
    tolerance: f64,
) -> Result<Option<PickEnd>> {
    if let Some(n) = plane_normal(k, b, face, tolerance)? {
        let n = if n.dot(out) < 0.0 { -n } else { n };
        return Ok(Some(PickEnd::Flat((at, n))));
    }
    let Some(Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    }) = exact_implicit_of(k, b, face)?
    else {
        return Ok(None);
    };
    let d = at - origin;
    let into_hole = (d - axis * d.dot(axis)).dot(out) < 0.0;
    Ok((tan_angle == 0.0 && into_hole).then_some(PickEnd::Hole {
        at,
        out,
        origin,
        axis,
        radius,
    }))
}

/// The flat faces the parallel edges `a` and `c` of a strip both end on, at `a`'s start and at its
/// end, each with a point of it and its outward normal: each vertex of theirs joins three edges only, so the face there is the one beside the
/// strip and the edge's other face. `None` where they do not share them.
fn shared_ends(
    k: &Kernel,
    b: &mut Brep,
    [a, c]: [&StraightWedge; 2],
    tolerance: f64,
) -> Result<Option<[(FaceId, Point3, Vec3); 2]>> {
    let [a0, a1] = a.vertices;
    let [c0, c1] = if a.along.dot(c.along) > 0.0 {
        c.vertices
    } else {
        [c.vertices[1], c.vertices[0]]
    };
    let (Some(f0), Some(f1)) = (end_face(b, a, a0)?, end_face(b, a, a1)?) else {
        return Ok(None);
    };
    if f0 == f1 || end_face(b, c, c0)? != Some(f0) || end_face(b, c, c1)? != Some(f1) {
        return Ok(None);
    }
    let ends = end_planes(k, b, a, [f0, f1], tolerance)?;
    Ok(ends.map(|[(p0, n0), (p1, n1)]| [(f0, p0, n0), (f1, p1, n1)]))
}

/// The section of a strip and the faces beyond it, square to its edges `a` and `c`, in the plane
/// through `a`'s start.
struct StripSection {
    origin: Point3,
    along: Vec3,
    /// Into the strip from `a`, and into the part from the strip.
    axes: [Vec3; 2],
    /// `a`'s and `c`'s points.
    at: [Vec2; 2],
    /// The directions from them into the faces beyond.
    into: [Vec2; 2],
    /// The point the faces beyond meet at.
    corner: Vec2,
}

impl StripSection {
    fn of([a, c]: [&StraightWedge; 2], beyond: &BeyondCorner) -> Self {
        let down = -beyond.strip_normal;
        let mut across = a.along.cross(down);
        if across.dot(c.start - a.start) < 0.0 {
            across = -across;
        }
        let flat = |v: Vec3| Vec2::new(v.dot(across), v.dot(down));
        Self {
            origin: a.start,
            along: a.along,
            axes: [across, down],
            at: [Vec2::new(0.0, 0.0), flat(c.start - a.start)],
            into: beyond.into.map(flat),
            corner: flat(beyond.corner - a.start),
        }
    }

    /// The point of edge `i`, and the directions from it into the strip and the face beyond.
    fn wedge(&self, i: usize) -> Option<(Vec2, [Vec2; 2])> {
        let (p, q) = (*self.at.get(i)?, *self.at.get(1_usize.checked_sub(i)?)?);
        let across = q - p;
        let width = (across.x * across.x + across.y * across.y).sqrt();
        (width > 0.0).then_some(())?;
        Some((p, [across * (1.0 / width), *self.into.get(i)?]))
    }

    /// The plane through the contact points `to` away from `p`, facing `p`.
    fn chord(&self, p: Vec2, to: [Vec2; 2]) -> Chord {
        let line = to[1] - to[0];
        let mut n = Vec2::new(line.y, -line.x);
        if n.x * to[0].x + n.y * to[0].y > 0.0 {
            n *= -1.0;
        }
        let n = n * (1.0 / (n.x * n.x + n.y * n.y).sqrt());
        let at = p + to[0];
        let [across, down] = self.axes;
        (
            self.origin + across * at.x + down * at.y,
            across * n.x + down * n.y,
        )
    }

    /// Whether the ball of radius `r` on the faces beyond is clear of the strip and touches them
    /// past its edges: the round is the corner's, as if the strip were not there.
    fn rolls_off(&self, r: f64, tolerance: f64) -> bool {
        let [i0, i1] = self.into;
        let half = 0.5 * det::acos((i0.x * i1.x + i0.y * i1.y).clamp(-1.0, 1.0));
        let (sin_h, tan_h) = (det::sin(half), det::tan(half));
        let sum = i0 + i1;
        let len = (sum.x * sum.x + sum.y * sum.y).sqrt();
        if !(sin_h > 1e-9 && tan_h > 1e-9 && len > 1e-9) {
            return false;
        }
        let past = |p: Vec2| {
            let d = p - self.corner;
            r / tan_h >= (d.x * d.x + d.y * d.y).sqrt() + tolerance
        };
        let centre = self.corner + sum * (r / sin_h / len);
        self.at.iter().all(|&p| past(p)) && centre.y >= r - tolerance
    }

    /// How long the part is along the edges at `p`, between the end faces.
    fn length(&self, p: Vec2, ends: &[EndPlane; 2]) -> Option<f64> {
        let q = self.origin + self.axes[0] * p.x + self.axes[1] * p.y;
        length_between(q, self.along, ends)
    }

    /// The volume over the region of `area` about `centroid` within the hull of `hull`: the end
    /// faces being flat, its length is the one at the centroid. The region's outline is at most
    /// twice the hull's: a round's arc is no longer than its two contact lengths together. `None`
    /// where the ends meet within the hull, or the region has no area.
    fn volume(
        &self,
        area: f64,
        centroid: Vec2,
        hull: &[Vec2],
        ends: &[EndPlane; 2],
        tolerance: f64,
    ) -> Option<Taken> {
        let mut longest = 0.0_f64;
        let mut round = 0.0;
        for (&p, &q) in hull.iter().zip(hull.iter().cycle().skip(1)) {
            let l = self.length(p, ends)?;
            if l <= tolerance {
                return None;
            }
            longest = longest.max(l);
            round += (q - p).length();
        }
        let length = self.length(centroid, ends)?;
        Taken::of(area, length, [2.0 * round, longest], tolerance)
    }

    /// What the round of radius `r` of the corner beyond takes: the kite of the corner, the two
    /// contact points and the round's centre, less the round's sector, less the triangle of the
    /// corner and the strip, which the part does not have.
    fn round(&self, r: f64, ends: &[EndPlane; 2], tolerance: f64) -> Option<Taken> {
        let [i0, i1] = self.into;
        let half = 0.5 * det::acos((i0.x * i1.x + i0.y * i1.y).clamp(-1.0, 1.0));
        let (sin_h, tan_h) = (det::sin(half), det::tan(half));
        let sum = i0 + i1;
        let len = (sum.x * sum.x + sum.y * sum.y).sqrt();
        if !(sin_h > 1e-9 && tan_h > 1e-9 && len > 1e-9) {
            return None;
        }
        let bisector = sum * (1.0 / len);
        let t = r / tan_h;
        let to_centre = r / sin_h;
        let (k, contacts) = (self.corner, [self.corner + i0 * t, self.corner + i1 * t]);
        // half the arc's angle: the contact radii are square to the faces
        let turn = std::f64::consts::FRAC_PI_2 - half;
        let centre = k + bisector * to_centre;
        // the kite is two right triangles, its centroid on the bisector: the mean of theirs
        let foot = t * det::cos(half);
        let kite = (r * t, k + bisector * ((to_centre + foot) / 3.0));
        let sector = (
            turn * r * r,
            centre - bisector * (2.0 * r * det::sin(turn) / (3.0 * turn)),
        );
        let gone = polygon(&[k, self.at[0], self.at[1]]);
        let area = kite.0 - sector.0 - gone.0;
        let moment = kite.1 * kite.0 - sector.1 * sector.0 - gone.1 * gone.0;
        if area <= 0.0 || area.is_nan() {
            return None;
        }
        let hull = [k, contacts[0], contacts[1]];
        self.volume(area, moment * (1.0 / area), &hull, ends, tolerance)
    }

    /// What each of the two chamfers takes of the part as it is: its triangle, cut by the face
    /// beyond the other edge. `None` where one takes the other's edge on the face beyond too: then
    /// only one of the two is left to see.
    fn chamfers(&self, d: [f64; 2], ends: &[EndPlane; 2], tolerance: f64) -> Option<[Taken; 2]> {
        let mut out = [Taken::default(); 2];
        for (i, slot) in out.iter_mut().enumerate() {
            let j = 1 - i;
            let (p, q) = (*self.at.get(i)?, *self.at.get(j)?);
            let (ip, iq) = (*self.into.get(i)?, *self.into.get(j)?);
            let (dp, dq) = (*d.get(i)?, *d.get(j)?);
            let along_strip = (q - p) * (1.0 / (q - p).length());
            let on_strip = p + along_strip * dp;
            let on_face = p + ip * dp;
            // the other chamfer's edge on its face, on the part's side of this chamfer's line
            let line = on_face - on_strip;
            let side = |x: Vec2| line.x * (x.y - on_strip.y) - line.y * (x.x - on_strip.x);
            let other = side(q + iq * dq) / line.length();
            let mine = side(p) / line.length();
            if other * mine >= 0.0 || other.abs() <= tolerance {
                return None;
            }
            // the part's side of the other face: where `p` is
            let within = |x: Vec2| {
                let s = iq.x * (x.y - q.y) - iq.y * (x.x - q.x);
                let own = iq.x * (p.y - q.y) - iq.y * (p.x - q.x);
                if own < 0.0 {
                    -s
                } else {
                    s
                }
            };
            let ring = clipped(&[p, on_strip, on_face], within);
            let (area, centroid) = polygon(&ring);
            *slot = self.volume(area, centroid, &ring, ends, tolerance)?;
        }
        Some(out)
    }

    /// What each of the two rounds of radii `r` takes of the part as it is: the region between
    /// its edge, its two faces and its arc, cut by the face beyond the other edge.
    ///
    /// Every ray from the edge leaves the region once, at the arc or at that face, so its area and
    /// moment are integrals over the ray's direction. The direction is taken by the arc's own
    /// angle, which is smooth at the contact points too, and the interval the two meet in is split
    /// where they do.
    fn rounds(&self, r: [f64; 2], ends: &[EndPlane; 2], tolerance: f64) -> Option<[Taken; 2]> {
        const STEPS: u32 = 64;
        let mut out = [Taken::default(); 2];
        for (i, slot) in out.iter_mut().enumerate() {
            let (p, [i0, i1]) = self.wedge(i)?;
            let (q, [_, beyond]) = self.wedge(1_usize.checked_sub(i)?)?;
            let r = *r.get(i)?;
            let half = 0.5 * det::acos((i0.x * i1.x + i0.y * i1.y).clamp(-1.0, 1.0));
            let (sin_h, tan_h) = (det::sin(half), det::tan(half));
            let sum = i0 + i1;
            let len = (sum.x * sum.x + sum.y * sum.y).sqrt();
            if !(sin_h > 1e-9 && tan_h > 1e-9 && len > 1e-9) {
                return None;
            }
            let (to_centre, reach) = (r / sin_h, r / tan_h);
            // the bisector, and square to it on the second face's side
            let u = sum * (1.0 / len);
            let mut v = Vec2::new(-u.y, u.x);
            if v.x * i1.x + v.y * i1.y < 0.0 {
                v *= -1.0;
            }
            // the other face's plane, its normal away from this edge
            let mut n = Vec2::new(-beyond.y, beyond.x);
            let mut room = n.x * (q.x - p.x) + n.y * (q.y - p.y);
            if room < 0.0 {
                n *= -1.0;
                room = -room;
            }
            // at the arc's angle `t` from the bisector: the ray's direction, how far the arc and
            // that face are along it, and the direction's turn for the arc's
            let ray = |t: f64| {
                let s = (sin_h * det::sin(t)).clamp(-1.0, 1.0);
                let c = (1.0 - s * s).sqrt();
                let d = u * c + v * s;
                let arc = to_centre * c - r * det::cos(t);
                let away = n.x * d.x + n.y * d.y;
                let wall = if away > 0.0 {
                    room / away
                } else {
                    f64::INFINITY
                };
                (d, arc, wall, sin_h * det::cos(t) / c)
            };
            let step = std::f64::consts::PI / f64::from(STEPS);
            let (mut area, mut moment) = (0.0, Vec2::new(0.0, 0.0));
            for n in 0..STEPS {
                let lo = -std::f64::consts::FRAC_PI_2 + step * f64::from(n);
                let hi = lo + step;
                let inner = |t: f64| {
                    let (_, arc, wall, _) = ray(t);
                    arc < wall
                };
                let mut split = hi;
                if inner(lo) != inner(hi) {
                    let (mut a, mut b) = (lo, hi);
                    for _ in 0..60 {
                        let m = 0.5 * (a + b);
                        if inner(m) == inner(lo) {
                            a = m;
                        } else {
                            b = m;
                        }
                    }
                    split = b;
                }
                for (from, to) in [(lo, split), (split, hi)] {
                    let w = 0.5 * (to - from);
                    for (x, weight) in GAUSS {
                        let (d, arc, wall, turn) = ray(from + w * (1.0 + x));
                        let far = arc.min(wall);
                        let part = weight * w * turn * far * far;
                        area += 0.5 * part;
                        moment += d * (part * far / 3.0);
                    }
                }
            }
            if area <= 0.0 || !area.is_finite() {
                return None;
            }
            let hull = [p, p + i0 * reach, p + i1 * reach];
            let centroid = p + moment * (1.0 / area);
            *slot = self.volume(area, centroid, &hull, ends, tolerance)?;
        }
        Some(out)
    }
}

/// The nodes and weights of the 5-point Gauss rule on (-1, 1).
const GAUSS: [(f64, f64); 5] = [
    (-0.906_179_845_938_664, 0.236_926_885_056_189_08),
    (-0.538_469_310_105_683_1, 0.478_628_670_499_366_47),
    (0.0, 0.568_888_888_888_888_9),
    (0.538_469_310_105_683_1, 0.478_628_670_499_366_47),
    (0.906_179_845_938_664, 0.236_926_885_056_189_08),
];

/// The part of the convex polygon `ring` where `within` (linear) is not negative.
fn clipped(ring: &[Vec2], within: impl Fn(Vec2) -> f64) -> Vec<Vec2> {
    let mut out = Vec::new();
    for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        let (sa, sb) = (within(a), within(b));
        if sa >= 0.0 {
            out.push(a);
        }
        if (sa > 0.0 && sb < 0.0) || (sa < 0.0 && sb > 0.0) {
            out.push(a + (b - a) * (sa / (sa - sb)));
        }
    }
    out
}

/// The area of the convex polygon `ring`, either way round, and its centroid.
fn polygon(ring: &[Vec2]) -> (f64, Vec2) {
    let Some(&o) = ring.first() else {
        return (0.0, Vec2::new(0.0, 0.0));
    };
    let (mut twice, mut moment) = (0.0, Vec2::new(0.0, 0.0));
    for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        // about a corner of it, so a polygon far from the origin loses nothing
        let (a, b) = (a - o, b - o);
        let cross = a.x * b.y - a.y * b.x;
        twice += cross;
        moment += (a + b) * cross;
    }
    if twice == 0.0 || !twice.is_finite() {
        return (0.0, o);
    }
    (0.5 * twice.abs(), o + moment * (1.0 / (3.0 * twice)))
}

/// The corner the faces beyond a strip make ([`beyond_corner`]).
struct BeyondCorner {
    /// A point of the line where the two faces' planes meet, square to `a`'s start.
    corner: Point3,
    /// How far back from `a` along its face the corner lies.
    back: f64,
    /// How far back from `c` along its face the corner lies.
    ahead: f64,
    /// Each edge's other face.
    faces: [FaceId; 2],
    /// The direction into each of those faces from its edge.
    into: [Vec3; 2],
    /// Their outward normals.
    normals: [Vec3; 2],
    /// The strip's outward normal.
    strip_normal: Vec3,
}

impl BeyondCorner {
    /// The wedge of the two faces at the corner, along the edge `a` of the strip.
    fn wedge(&self, a: &StraightWedge) -> StraightWedge {
        StraightWedge {
            edge: a.edge,
            start: self.corner,
            end: self.corner + (a.end - a.start),
            along: a.along,
            into: self.into,
            normals: self.normals,
            faces: self.faces,
            vertices: a.vertices,
            concave: false,
        }
    }
}

/// The convex corner the faces beyond `strip` (each of `a`'s and `c`'s other face) make past it:
/// their planes meet behind both edges, each face against the other's outward normal. `None`
/// where they make none (faces parallel, as a box end's sides, or turning away), where the
/// blends of the strip's edges are the executives' (a full round, or refused past it).
fn beyond_corner(
    [a, c]: [&StraightWedge; 2],
    strip: FaceId,
    tolerance: f64,
) -> Option<BeyondCorner> {
    // each edge's other face, the direction into it from the edge and its outward normal, and
    // the strip's outward normal
    let beyond = |w: &StraightWedge| -> Option<(FaceId, Vec3, Vec3, Vec3)> {
        let s = w.faces.iter().position(|&f| f == strip)?;
        let o = 1 - s;
        Some((
            *w.faces.get(o)?,
            *w.into.get(o)?,
            *w.normals.get(o)?,
            *w.normals.get(s)?,
        ))
    };
    let ((fa, ia, na, ns), (fc, ic, nc, _)) = (beyond(a)?, beyond(c)?);
    // the corner: back from `a` along its face, on the other face's plane
    let den = ia.dot(nc);
    if !(den.abs() > 1e-9 && den.is_finite()) {
        return None;
    }
    let back = (a.start - c.start).dot(nc) / den;
    let corner = a.start - ia * back;
    let ahead = (c.start - corner).dot(ic);
    if ia.dot(nc) >= 0.0 || ic.dot(na) >= 0.0 || back <= tolerance || ahead <= tolerance {
        return None;
    }
    Some(BeyondCorner {
        corner,
        back,
        ahead,
        faces: [fa, fc],
        into: [ia, ic],
        normals: [na, nc],
        strip_normal: ns,
    })
}

/// The round of radius `r` a ball rolling off the flat `strip` between the parallel convex edges
/// `a` and `c` makes on the faces beyond it (each edge's other face): the round of the line
/// where those faces' planes meet, as if the strip were not there. `None` where those faces do
/// not meet in a convex corner past the strip, the round's contact lines do not lie on them
/// past the strip's edges ([`holds_contact_line`]), or its ball would reach the strip (the strip
/// is not wholly within what the round takes off).
#[allow(clippy::too_many_arguments)]
fn onto_faces_beyond(
    k: &Kernel,
    b: &mut Brep,
    [a, c]: [&StraightWedge; 2],
    strip: FaceId,
    r: f64,
    size: f64,
    tolerance: f64,
) -> Result<Option<RunOut>> {
    let Some(beyond) = beyond_corner([a, c], strip, tolerance) else {
        return Ok(None);
    };
    let virtual_wedge = beyond.wedge(a);
    let BeyondCorner {
        corner,
        back,
        ahead,
        faces: [fa, fc],
        into: [ia, ic],
        strip_normal: ns,
        ..
    } = beyond;
    let length = (a.end - a.start).length();
    let Some(mut p) = one(&virtual_wedge, RunOutKind::Round, r, size, tolerance) else {
        return Ok(None);
    };
    let t = p.reach;
    if t < back + tolerance || t < ahead + tolerance {
        return Ok(None);
    }
    let inset = t.min(length * 0.5);
    for (face, into) in [(fa, ia), (fc, ic)] {
        if !holds_contact_line(
            k,
            b,
            &virtual_wedge,
            face,
            into,
            [inset, length - inset],
            t,
            tolerance,
        )? {
            return Ok(None);
        }
    }
    // the ball clear of the strip: its centre at least r behind the strip's plane
    let RunOutSection::Round { centre, .. } = p.section else {
        return Ok(None);
    };
    let centre3 = p.origin + p.x * centre[0] + p.y * centre[1];
    if (centre3 - a.start).dot(ns) > -(r - tolerance) {
        return Ok(None);
    }
    // a point within what the round takes off: on the bisector at the edge's middle, halfway
    // from the strip to the round's face
    let mid = corner + a.along * (length * 0.5);
    let Some((_, bisector)) = (ia + ic).length_and_unit() else {
        return Ok(None);
    };
    let towards = bisector.dot(ns);
    if !(towards.abs() > 1e-9 && towards.is_finite()) {
        return Ok(None);
    }
    let to_strip = (a.start - mid).dot(ns) / towards;
    let to_face = (p.face_point - mid).dot(bisector);
    p.inside = mid + bisector * (0.5 * (to_strip + to_face));
    Ok(Some(p))
}

/// Whether the band of one of `wedges` (planned as `plans`) is swallowed by its neighbours'
/// ([`plan_past_swallowed_edges`]): on a face it shares with a picked edge at each of its ends,
/// its band's line crosses the start neighbour's later along it, by more than `tolerance`, than
/// it crosses the end neighbour's. Lines that cross at one point (the band narrowed to nothing,
/// a round exactly as large as that) are not swallowed: that limit is the executives'.
fn swallows(wedges: &[StraightWedge], plans: &[RunOut], tolerance: f64) -> bool {
    for (i, (w, p)) in wedges.iter().zip(plans).enumerate() {
        for (&face, (&into, &normal)) in w.faces.iter().zip(w.into.iter().zip(&w.normals)) {
            let from = w.start + into * p.reach;
            let crossing = |v: VertexId| -> Option<f64> {
                wedges
                    .iter()
                    .zip(plans)
                    .enumerate()
                    .filter(|&(j, (o, _))| j != i && o.vertices.contains(&v))
                    .find_map(|(_, (o, q))| {
                        let at = o.faces.iter().position(|&f| f == face)?;
                        let o_into = *o.into.get(at)?;
                        line_crossing(from, w.along, o.start + o_into * q.reach, o.along, normal)
                    })
            };
            let [start, end] = w.vertices;
            if let (Some(t0), Some(t1)) = (crossing(start), crossing(end)) {
                if t0 > t1 + tolerance {
                    return true;
                }
            }
        }
    }
    false
}

/// The flat faces two of `wedges` (planned as `plans`) share whose bands on it overlap
/// ([`plan_past_swallowed_edges`]): the two edges parallel, the face a strip between them as wide
/// as their lines lie apart, and the bands' reaches into it together more than that by more than
/// `tolerance`. Each such strip, with the two wedges' indices (the lower first).
fn overlapping_strips(
    wedges: &[StraightWedge],
    plans: &[RunOut],
    tolerance: f64,
) -> Vec<(usize, usize, FaceId)> {
    let mut strips = Vec::new();
    for (i, (a, pa)) in wedges.iter().zip(plans).enumerate() {
        for (j, (c, pc)) in wedges.iter().zip(plans).enumerate().skip(i + 1) {
            if a.along.cross(c.along).length() > ONE_PRISM_ANGLE {
                continue;
            }
            for &face in &a.faces {
                if !c.faces.contains(&face) {
                    continue;
                }
                let apart = line_distance(a.start, a.along, c.start, c.along);
                // only where the faces beyond make a corner past the strip: past a full round
                // between parallel faces the blends are the executives' to refuse
                if apart > tolerance
                    && pa.reach + pc.reach > apart + tolerance
                    && beyond_corner([a, c], face, tolerance).is_some()
                {
                    strips.push((i, j, face));
                }
            }
        }
    }
    strips
}

/// Where along the line through `p` along unit `u` it crosses the line through `q` along `v`,
/// both in the plane of unit normal `n`: the distance from `p`, or `None` for lines too near
/// parallel to cross.
fn line_crossing(p: Point3, u: Vec3, q: Point3, v: Vec3, n: Vec3) -> Option<f64> {
    let den = u.cross(v).dot(n);
    if !(den.abs() > 1e-9 && den.is_finite()) {
        return None;
    }
    let t = (q - p).cross(v).dot(n) / den;
    t.is_finite().then_some(t)
}

/// The chain each of `wedges` is in: wedges sharing a vertex are in one chain, numbered by the
/// first wedge of it.
fn chains(wedges: &[StraightWedge]) -> Vec<usize> {
    let mut chain: Vec<usize> = (0..wedges.len()).collect();
    // relabel until stable: each pass joins every pair sharing a vertex to the lower label, and
    // a chain of n wedges settles within n passes
    for _ in 0..wedges.len() {
        let mut moved = false;
        for (i, a) in wedges.iter().enumerate() {
            for (j, c) in wedges.iter().enumerate().skip(i + 1) {
                if !a.vertices.iter().any(|v| c.vertices.contains(v)) {
                    continue;
                }
                let (Some(&ci), Some(&cj)) = (chain.get(i), chain.get(j)) else {
                    continue;
                };
                let low = ci.min(cj);
                if ci != cj {
                    for x in &mut chain {
                        if *x == ci || *x == cj {
                            *x = low;
                        }
                    }
                    moved = true;
                }
            }
        }
        if !moved {
            break;
        }
    }
    chain
}

/// The run-outs of convex constant rounds `edges` (radii `each`) each wider than a flat face
/// beside it whose far edge is concave: `None` where that is not the case.
///
/// A step `h` high stands on a floor; its top edge rounded `r > h` would put the round's
/// contact line on the step's side `t` down from the edge, under the floor. The executives
/// refuse that ("the blend runs off a face into the material"). Two rounds answer it, as the
/// blend's [`EdgeOverflow`](crate) asks for a round wider than its wall:
///
/// - `keep_edges`: the ball touches the far edge (the step's foot) and stays tangent to the
///   edge's other face (the step's top), so the round ends on the foot and the foot stays where
///   it is. Its centre lies `r` in from the kept face, `r` from the foot's line.
/// - otherwise the round rolls past the foot on the side carried on, tangent to both faces as
///   if the side went on, and is trimmed at its crease with the floor's plane carried on under
///   the step: the side is swallowed, and the floor runs on from the foot to the crease.
///
/// Either way the round takes off only what lies within the wedge of the edge's two faces on
/// the air side of the floor's plane (no cut into the floor). A plan is made only where every
/// edge is straight between flat faces and convex ([`straight_wedge`]); exactly one of its faces
/// is narrower than the round's band, and that face's far side is one straight concave edge
/// parallel to the edge spanning it, between flat faces ([`straight_wedge`] again; for a chamfer
/// the foot can end in an inside corner too, as a pad's does); the edge's
/// other face holds the round's contact line ([`holds_contact_line`]); the ball through the far
/// edge leaves the narrow face only there (`keep_edges`), or the arc meets the floor's plane
/// before the narrow face's line; and no two edges' sections come near each other.
///
/// With `rims`, the edges can also be a lone whole circle (a rim), planned by
/// [`crate::blend::rim_run_out::plan_past_narrow_side`], or, for a round rolled past, the arcs of
/// one circle round the flat top of a boss that sticks out of a flat wall by less than the radius
/// ([`past_narrow_segment`]); without it neither gets a plan. A caller that tries this plan before
/// the executives passes `false`: the executives' own result for a rim (a chamfer carried on as
/// #27668's shelf, say) stands, and these plans are made only once they have refused it.
///
/// # Errors
/// The kernel's errors from the wedges, the topology walks and the bounding box.
pub fn plan_past_narrow_side(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
    keep_edges: bool,
    rims: bool,
) -> Result<Option<Vec<RunOut>>> {
    if edges.is_empty() || edges.len() != each.len() {
        return Ok(None);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let tolerance = (size * 1e-9).max(1e-9);
    if rims && kind == RunOutKind::Round && !keep_edges {
        if let Some(p) = past_narrow_segment(k, b, edges, each, tolerance)? {
            return Ok(Some(vec![p]));
        }
    }
    let mut wedges = Vec::new();
    let mut plans: Vec<RunOut> = Vec::new();
    for (&e, &r) in edges.iter().zip(each) {
        let Some(w) = straight_wedge(k, b, e, tolerance)? else {
            // a whole circular rim: its run-out turned about its axis
            return Ok(match edges {
                [rim] if rims => crate::blend::rim_run_out::plan_past_narrow_side(
                    k,
                    b,
                    &[*rim],
                    kind,
                    r,
                    keep_edges,
                )?
                .map(|p| vec![p]),
                _ => None,
            });
        };
        // a straight edge's chamfer rolled past is main's: its face carried on under the
        // chamfer, the wall beyond keeping a shelf (`docs/generic-blend.md` section 3.4)
        if w.concave || (kind == RunOutKind::Chamfer && !keep_edges) {
            return Ok(None);
        }
        let Some(plain) = one(&w, kind, r, size, tolerance) else {
            return Ok(None);
        };
        let planned = match kind {
            RunOutKind::Round => past_narrow_side(k, b, &w, &plain, r, keep_edges, tolerance)?,
            RunOutKind::Chamfer => chamfer_keeping_far_edge(k, b, &w, &plain, r, tolerance)?,
        };
        let Some(p) = planned else {
            return Ok(None);
        };
        wedges.push(w);
        plans.push(p);
    }
    for (i, (a, pa)) in wedges.iter().zip(&plans).enumerate() {
        for (c, pc) in wedges.iter().zip(&plans).skip(i + 1) {
            let apart = line_distance(a.start, a.along, c.start, c.along);
            if apart <= 2.0 * (pa.reach + pc.reach) + tolerance {
                return Ok(None);
            }
        }
    }
    for (p, w) in plans.iter_mut().zip(&wedges) {
        bound_run(k, b, &wedges, w, p)?;
    }
    Ok(Some(plans))
}

/// The run-out of the round of the arcs `edges` (one circle's, all of one radius in `each`) round
/// the flat top of a boss that sticks out of a flat wall by less than that radius
/// (solidcraft#22150). `None` where that is not the case.
///
/// The top is a segment of the circle: the arcs, and one straight concave edge where the wall
/// rises from it. With the circle's radius `rho` and its axis `d` behind the wall, the top is
/// `rho - d` wide. The ball touches the top's plane on the circle of radius `rho - r` about the
/// axis: where `rho - r < d`, the whole of that circle lies behind the wall, so the ball
/// touches no point of the top and the round takes all of it. As past a straight step
/// ([`plan_past_narrow_side`]), the round is the one on the faces carried on, trimmed at its
/// crease with the wall's plane: the plain round's section turned about the axis, cut off by that
/// plane.
///
/// The boss's side must hold the ball's other contact, `r` down from the top, all along: each edge
/// of the side is one of `edges`, or lies in the wall, or is deeper than `r` (by the hull of its
/// control points, so whole and not sampled). A ball as wide as the circle has no such section
/// (`r < rho`).
///
/// # Errors
/// The kernel's errors from the topology walks and the curves.
fn past_narrow_segment(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
    tolerance: f64,
) -> Result<Option<RunOut>> {
    let (Some(&first), Some(&r)) = (edges.first(), each.first()) else {
        return Ok(None);
    };
    if !(r > tolerance && r.is_finite()) || each.iter().any(|&x| x != r) {
        return Ok(None);
    }
    // the top (flat) and the boss's side (a cylinder square to it), from the first arc
    let mut top = None;
    let mut side = None;
    for f in edge::faces(b, first, None)? {
        match exact_ruling(k, b, f)? {
            Some(Ruling::Plane { .. }) if top.is_none() => top = Some(f),
            Some(Ruling::Axis {
                origin,
                axis,
                radius,
            }) if side.is_none() => side = Some((origin, axis, radius)),
            _ => return Ok(None),
        }
    }
    let (Some(top), Some((origin, axis, rho))) = (top, side) else {
        return Ok(None);
    };
    let (level, up) = outward_plane(k, b, top)?;
    if axis.cross(up).length() > SQUARE || rho <= r + tolerance {
        return Ok(None);
    }
    let centre = origin + up * (level - origin).dot(up);
    // every arc convex, between the top and that cylinder
    let mut sides: Vec<FaceId> = Vec::new();
    for &e in edges {
        if is_concave_edge(k, b, e)? {
            return Ok(None);
        }
        let faces = edge::faces(b, e, None)?;
        let other = match faces.as_slice() {
            [f, g] if *f == top => *g,
            [g, f] if *f == top => *g,
            _ => return Ok(None),
        };
        if !sides.contains(&other) {
            if !on_cylinder(k, b, other, centre, up, rho, tolerance)? {
                return Ok(None);
            }
            sides.push(other);
        }
    }
    // the top's one other edge: the wall's foot
    let feet: Vec<EdgeId> = face_edges(b, top)?
        .into_iter()
        .filter(|e| !edges.contains(e))
        .collect();
    let &[foot] = feet.as_slice() else {
        return Ok(None);
    };
    if !is_concave_edge(k, b, foot)? {
        return Ok(None);
    }
    let mut walls = edge::faces(b, foot, None)?;
    walls.retain(|&w| w != top);
    let &[wall] = walls.as_slice() else {
        return Ok(None);
    };
    if !matches!(exact_ruling(k, b, wall)?, Some(Ruling::Plane { .. })) {
        return Ok(None);
    }
    let (Some(sv), Some(tv)) = (edge::start_vertex(b, foot)?, edge::end_vertex(b, foot)?) else {
        return Ok(None);
    };
    let (s, t) = (vertex::point(b, sv)?, vertex::point(b, tv)?);
    let (_, out) = outward_plane(k, b, wall)?;
    // from the axis square to the foot, out through the boss
    let ahead = out - up * out.dot(up);
    let lean = ahead.length();
    if lean.is_nan() || lean <= CORNER {
        return Ok(None);
    }
    let ahead = ahead * (1.0 / lean);
    let behind = (s - centre).dot(ahead);
    let width = rho - behind;
    if !(width > tolerance && width < r - tolerance) {
        return Ok(None);
    }
    // the side holds the ball's contact on it
    for &f in &sides {
        for e in face_edges(b, f)? {
            if edges.contains(&e) {
                continue;
            }
            let others = edge::faces(b, e, None)?;
            if others.contains(&wall) || others.iter().all(|o| sides.contains(o)) {
                continue;
            }
            match highest(k, b, e, centre, up)? {
                Some(at) if at < -r - tolerance => {}
                _ => return Ok(None),
            }
        }
    }
    // the plain round's section, laid out on the far side of the axis from the boss, so the seam
    // of the turned section lies behind the wall
    let start = centre - ahead * rho;
    let along = ahead.cross(up);
    let w = StraightWedge {
        edge: first,
        start,
        end: start,
        along,
        into: [ahead, -up],
        normals: [up, -ahead],
        faces: [top, wall],
        vertices: [sv, tv],
        concave: false,
    };
    let Some(plain) = one(&w, RunOutKind::Round, r, rho, tolerance) else {
        return Ok(None);
    };
    // on the round's face halfway in across the top, and halfway up from there to the top
    let across = width * 0.5;
    let drop = r - (r * r - (r - across) * (r - across)).sqrt();
    let rim = centre + ahead * (rho - across);
    let (face_point, inside) = (rim - up * drop, rim - up * (drop * 0.5));
    if [face_point, inside]
        .iter()
        .any(|p| (*p - s).dot(out) <= tolerance)
    {
        return Ok(None);
    }
    // the turned section lies within this of the middle of the foot
    let mid = (s + t) * 0.5;
    let far = 2.0 * (mid - centre).length() + 4.0 * (rho + r);
    let Ok(d) = (t - s).unitize() else {
        return Ok(None);
    };
    let q = out.cross(d);
    Ok(Some(RunOut {
        inside,
        face_point,
        about: Some(RevolveAxis {
            origin: centre,
            direction: up,
        }),
        wall: Some(WallCut {
            corners: [
                mid - d * far - q * far,
                mid + d * far - q * far,
                mid + d * far + q * far,
                mid - d * far + q * far,
            ],
            out,
            depth: far,
        }),
        // the bands are read as planes along a straight edge; the top has no edge but the arcs and
        // the wall's foot, and the side holds the contact, so nothing stands within them
        bands: [None; 2],
        ..plain
    }))
}

/// Whether face `f` lies on the cylinder of radius `rho` about the line through `centre` along the
/// unit `axis`, to `tolerance`.
fn on_cylinder(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    centre: Point3,
    axis: Vec3,
    rho: f64,
    tolerance: f64,
) -> Result<bool> {
    Ok(match exact_ruling(k, b, f)? {
        Some(Ruling::Axis {
            origin,
            axis: a,
            radius,
        }) => {
            a.cross(axis).length() <= SQUARE
                && (origin - centre).cross(axis).length() <= tolerance
                && (radius - rho).abs() <= tolerance
        }
        _ => false,
    })
}

/// How far along the unit `up` from `o` the edge `e` reaches at most: its highest control point,
/// whose hull holds it. `None` for a curve with no B-spline form.
fn highest(k: &Kernel, b: &Brep, e: EdgeId, o: Point3, up: Vec3) -> Result<Option<f64>> {
    let Some(c) = edge::create_trimmed_nurbs_curve(k, b, e)? else {
        return Ok(None);
    };
    let Ok(curve) = crate::blend::fillet_corner::p1::nurbs_curve(&c) else {
        return Ok(None);
    };
    Ok(curve
        .canonical()?
        .control_points
        .iter()
        .map(|p| (Point3::new(p.x, p.y, p.z) - o).dot(up))
        .reduce(f64::max)
        .filter(|h| h.is_finite()))
}

/// The far side of the flat face `f` of `w` (into it along `into`): its one edge other than
/// `w`'s that is straight, parallel to `w`'s, at the greatest distance `width` in along `into`,
/// spanning `w`'s edge along its line, and its wedge ([`straight_wedge`]). `None` where there
/// is no such edge, or more than one at that distance.
fn far_side(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    f: FaceId,
    into: Vec3,
    tolerance: f64,
) -> Result<Option<(StraightWedge, f64)>> {
    far_side_read_by(straight_wedge, k, b, w, f, into, tolerance)
}

/// How a far side's wedge is read: [`straight_wedge`], or [`flat_wedge`], which takes the foot of a
/// step that ends on what it stands on too: there the foot meets that of the step's end.
type ReadWedge = fn(&Kernel, &mut Brep, EdgeId, f64) -> Result<Option<StraightWedge>>;

/// [`far_side`], its wedge read by `read`.
fn far_side_read_by(
    read: ReadWedge,
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    f: FaceId,
    into: Vec3,
    tolerance: f64,
) -> Result<Option<(StraightWedge, f64)>> {
    let length = (w.end - w.start).length();
    let mut far: Option<(StraightWedge, f64)> = None;
    let mut ties = 0usize;
    let mut deepest = 0.0_f64;
    for o in face_edges(b, f)? {
        if o == w.edge {
            continue;
        }
        // every vertex of the face: the farthest one names the far side
        for v in [edge::start_vertex(b, o)?, edge::end_vertex(b, o)?]
            .into_iter()
            .flatten()
        {
            deepest = deepest.max((vertex::point(b, v)? - w.start).dot(into));
        }
        let Some(ow) = read(k, b, o, tolerance)? else {
            continue;
        };
        if ow.along.cross(w.along).length() > ONE_PRISM_ANGLE.max(tolerance / length) {
            continue;
        }
        let width = (ow.start - w.start).dot(into);
        if width <= tolerance || width.is_nan() {
            continue;
        }
        // spanning the edge: the far edge's ends, along the edge's line, at or past its ends
        let [s0, s1] = [ow.start, ow.end].map(|p| (p - w.start).dot(w.along));
        let (lo, hi) = (s0.min(s1), s0.max(s1));
        if lo > tolerance || hi < length - tolerance {
            continue;
        }
        match &far {
            Some((_, at)) if (width - at).abs() <= tolerance => ties += 1,
            Some((_, at)) if width < *at => {}
            _ => {
                far = Some((ow, width));
                ties = 0;
            }
        }
    }
    Ok(match far {
        Some((ow, width)) if ties == 0 && width >= deepest - tolerance => Some((ow, width)),
        _ => None,
    })
}

/// A face beside a straight or circular edge narrower than its blend's band, with a concave
/// far side ([`straight_narrow_side`], [`crate::blend::rim_run_out`]): which of the wedge's
/// faces it is, how wide, the outward normal of the floor across its far side, and the edge's
/// other face, which keeps the blend's contact.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NarrowSide {
    /// The index of the narrow face in the wedge's faces.
    pub(crate) n: usize,
    /// How far its far side lies in from the edge.
    pub(crate) width: f64,
    /// The floor's outward normal at the far side, square to the edge.
    pub(crate) floor_out: Vec3,
    /// The edge's other face.
    pub(crate) kept_face: FaceId,
}

/// The face of `w` narrower than `reach` whose far side is one straight concave edge parallel
/// to `w`'s spanning it ([`far_side`]), and the floor across it. `None` where no face, or both,
/// are, or the far side is convex.
fn straight_narrow_side(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    reach: f64,
    tolerance: f64,
) -> Result<Option<NarrowSide>> {
    narrow_side_read_by(straight_wedge, k, b, w, reach, tolerance)
}

/// [`straight_narrow_side`], the far side's wedge read by `read`.
fn narrow_side_read_by(
    read: ReadWedge,
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    reach: f64,
    tolerance: f64,
) -> Result<Option<NarrowSide>> {
    let NarrowSides::One(n, far, width) = narrow_sides(read, k, b, w, reach, tolerance)? else {
        return Ok(None);
    };
    if !far.concave {
        return Ok(None);
    }
    let [narrow_face, kept_face] = if n == 0 {
        w.faces
    } else {
        [w.faces[1], w.faces[0]]
    };
    let floor_out = match far.faces {
        [f, _] if f == narrow_face => far.normals[1],
        [_, f] if f == narrow_face => far.normals[0],
        _ => return Ok(None),
    };
    Ok(Some(NarrowSide {
        n,
        width,
        floor_out,
        kept_face,
    }))
}

/// Whether the kept face of `ns` holds `w`'s blend's contact line `contact` in from the edge
/// ([`holds_contact_line`]).
fn kept_holds(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    ns: &NarrowSide,
    contact: f64,
    tolerance: f64,
) -> Result<bool> {
    let a_in3 = if ns.n == 0 { w.into[1] } else { w.into[0] };
    let length = (w.end - w.start).length();
    let inset = contact.min(length * 0.5);
    holds_contact_line(
        k,
        b,
        w,
        ns.kept_face,
        a_in3,
        [inset, length - inset],
        contact,
        tolerance,
    )
}

/// [`plan_past_narrow_side`] for one edge `w` rounded `r` (`round` its plain run-out, for the
/// frame, the reach and the prism's extent).
fn past_narrow_side(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    round: &RunOut,
    r: f64,
    keep_edges: bool,
    tolerance: f64,
) -> Result<Option<RunOut>> {
    let Some(ns) = straight_narrow_side(k, b, w, round.reach, tolerance)? else {
        return Ok(None);
    };
    let Some((p, contact)) = round_past_side(w, round, r, keep_edges, &ns, tolerance) else {
        return Ok(None);
    };
    if !kept_holds(k, b, w, &ns, contact, tolerance)? {
        return Ok(None);
    }
    Ok(Some(p))
}

/// The section of `w`'s round of radius `r` past its narrow side `ns` (`round` its plain
/// run-out), keeping the far edge or rolled past it ([`plan_past_narrow_side`]), and its contact
/// on the kept face, how far in from the edge; `None` where the construction does not apply.
/// Geometry only: the faces' directions at the edge in the section's frame.
pub(crate) fn round_past_side(
    w: &StraightWedge,
    round: &RunOut,
    r: f64,
    keep_edges: bool,
    ns: &NarrowSide,
    tolerance: f64,
) -> Option<(RunOut, f64)> {
    let RunOutSection::Round {
        centre,
        start: round_start,
        sweep: round_sweep,
        ..
    } = round.section
    else {
        return None;
    };
    let t = round.reach;
    let width = ns.width;
    let split = |pair: [Vec3; 2]| if ns.n == 0 { pair } else { [pair[1], pair[0]] };
    let [[f_in3, a_in3], [f_out3, a_out3]] = [split(w.into), split(w.normals)];
    let g_out3 = ns.floor_out;
    // the frame's coordinates of a direction
    let dir = |v: Vec3| [v.dot(round.x), v.dot(round.y)];
    let a_in = dir(a_in3);
    let a_out = dir(a_out3);
    let f_in = dir(f_in3);
    let f_out = dir(f_out3);
    let g_out = dir(g_out3);
    let foot = [f_in[0] * width, f_in[1] * width];
    let sub = |p: [f64; 2], q: [f64; 2]| [p[0] - q[0], p[1] - q[1]];
    let dot = |p: [f64; 2], q: [f64; 2]| p[0] * q[0] + p[1] * q[1];
    let len = |p: [f64; 2]| dot(p, p).sqrt();
    let angle = |p: [f64; 2], c: [f64; 2]| det::atan2(p[1] - c[1], p[0] - c[0]);
    // the arc: centre, start on the kept face, and where it ends
    let (centre, t0, end, contact) = if keep_edges {
        // the centre r in from the kept face, r from the foot: s along the kept face with
        // (s - foot.a)^2 + (r - depth)^2 = r^2, depth the foot's depth under the kept face
        let fa = dot(foot, a_in);
        let depth = -dot(foot, a_out);
        let under = r * r - (r - depth) * (r - depth);
        if !(depth > tolerance && under > 0.0) {
            return None;
        }
        let s = fa + under.sqrt();
        let t0 = [a_in[0] * s, a_in[1] * s];
        let c = [t0[0] - a_out[0] * r, t0[1] - a_out[1] * r];
        // the circle meets the narrow face's line at the foot and at `other` (the product of
        // the two distances along the line is |c|^2 - r^2): the ball leaves the face only at
        // the foot where the other is not between the edge and the foot
        let other = (dot(c, c) - r * r) / width;
        if other > tolerance && other < width - tolerance {
            return None;
        }
        (c, t0, foot, s)
    } else {
        // the plain round, trimmed where its arc first crosses the floor's plane from the kept
        // face's contact point
        let t0 = [a_in[0] * t, a_in[1] * t];
        let side = |p: [f64; 2]| dot(sub(p, foot), g_out);
        if side(t0) <= tolerance || side(t0).is_nan() {
            return None;
        }
        // the line foot + u g_t, g_t along the floor's line; points with |p - c| = r
        let g_t = [-g_out[1], g_out[0]];
        let rel = sub(foot, centre);
        let (bq, cq) = (dot(rel, g_t), dot(rel, rel) - r * r);
        let disc = bq * bq - cq;
        if disc <= 0.0 || disc.is_nan() {
            return None;
        }
        // the plain arc runs from the first face's contact point through `round_sweep`: from
        // t0 it turns the same way towards the narrow face's (the other way when the kept face
        // is the second), and is trimmed at its first crossing of the floor's line on that way
        let first = (t0[0] - t).abs() <= tolerance * 1e3 && t0[1].abs() <= tolerance * 1e3;
        let (start, toward) = if first {
            (round_start, round_sweep)
        } else {
            (round_start + round_sweep, -round_sweep)
        };
        let mut best: Option<([f64; 2], f64)> = None;
        for u in [-bq - disc.sqrt(), -bq + disc.sqrt()] {
            let q = [foot[0] + g_t[0] * u, foot[1] + g_t[1] * u];
            let mut turn = angle(q, centre) - start;
            // the turn from t0 to q taken the arc's way, within one turn
            while turn * toward < 0.0 {
                turn += std::f64::consts::TAU * toward.signum();
            }
            if turn.abs() >= toward.abs() {
                continue;
            }
            if best.is_none_or(|(_, bt)| turn.abs() < bt.abs()) {
                best = Some((q, turn));
            }
        }
        let (q, _) = best?;
        (centre, t0, q, t)
    };
    let start = angle(t0, centre);
    let mut sweep = angle(end, centre) - start;
    if sweep > std::f64::consts::PI {
        sweep -= std::f64::consts::TAU;
    } else if sweep < -std::f64::consts::PI {
        sweep += std::f64::consts::TAU;
    }
    // the arc bulges towards the edge's corner: its middle nearer the corner than its chord's
    let mid_angle = start + sweep * 0.5;
    let mid = [
        centre[0] + r * det::cos(mid_angle),
        centre[1] + r * det::sin(mid_angle),
    ];
    let chord_mid = [(t0[0] + end[0]) * 0.5, (t0[1] + end[1]) * 0.5];
    if len(mid) >= len(chord_mid) || len(mid).is_nan() {
        return None;
    }
    // the loop after the arc: on along the floor's plane to the foot (rolled past), out into
    // the air past the foot, behind both faces at the edge, behind the kept face at t0
    let h = t * 0.1;
    let unit = |p: [f64; 2]| {
        let l = len(p);
        [p[0] / l, p[1] / l]
    };
    let air = {
        let d = unit([f_out[0] + g_out[0], f_out[1] + g_out[1]]);
        [foot[0] + d[0] * h, foot[1] + d[1] * h]
    };
    let behind_edge = {
        let d = unit([a_out[0] + f_out[0], a_out[1] + f_out[1]]);
        [d[0] * h * 2.0, d[1] * h * 2.0]
    };
    let behind_t0 = [t0[0] + a_out[0] * h, t0[1] + a_out[1] * h];
    // counterclockwise in the frame: where the loop's points (the arc by its ends and middle)
    // turn clockwise, it is run backwards
    let closed = |after: &[[f64; 2]]| {
        let mut then = [[0.0; 2]; 5];
        let mut lines = 0;
        for &p in (!keep_edges).then_some(&foot).into_iter().chain(after) {
            if let Some(slot) = then.get_mut(lines) {
                *slot = p;
                lines += 1;
            }
        }
        let section = RunOutSection::PastSide {
            centre,
            radius: r,
            start,
            sweep,
            end,
            then,
            lines,
        };
        let mut ring = vec![t0, mid, end];
        ring.extend(then.iter().take(lines).copied());
        let twice_area: f64 = ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .map(|(p, q)| p[0] * q[1] - q[0] * p[1])
            .sum();
        if twice_area < 0.0 {
            reversed(section)
        } else {
            section
        }
    };
    let section = closed(&[air, behind_edge, behind_t0, t0]);
    // along the narrow face's line to as high over the kept face as behind_t0 is: the two
    // faces of a convex edge are not one plane, so the line leaves the kept face
    let rise = -dot(f_in, a_out);
    let side = (round.about.is_none() && rise > ONE_PRISM_ANGLE).then(|| SideClosing {
        flush: closed(&[[-f_in[0] * h / rise, -f_in[1] * h / rise], behind_t0, t0]),
        into: f_in3,
        out: f_out3,
    });
    // a point within the section: halfway from the arc's middle to the edge's corner
    let inside2 = [mid[0] * 0.5, mid[1] * 0.5];
    let to3 = |p: [f64; 2]| round.origin + round.x * p[0] + round.y * p[1];
    let half = (w.end - w.start).length() * 0.5;
    let along = round.x.cross(round.y);
    Some((
        RunOut {
            section,
            inside: to3(inside2) + along * half,
            face_point: to3(mid) + along * half,
            reach: t.max(width),
            bands: if ns.n == 0 {
                [None, Some(contact)]
            } else {
                [Some(contact), None]
            },
            side,
            ..*round
        },
        contact,
    ))
}

/// The faces beside a blend's edge that are narrower than the blend: those whose far side
/// ([`far_side`]) is nearer the edge than its band reaches. A face exactly that wide holds it.
enum NarrowSides {
    /// Neither face: the blend fits.
    Fits,
    /// One: face `n` of the wedge, its far side and its width.
    One(usize, Box<StraightWedge>, f64),
    /// Both.
    Both,
}

/// The [`NarrowSides`] of `w` blended `reach` in along its faces, their far sides read by `read`.
fn narrow_sides(
    read: ReadWedge,
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    reach: f64,
    tolerance: f64,
) -> Result<NarrowSides> {
    let mut narrow = NarrowSides::Fits;
    for (i, (&face, &into)) in w.faces.iter().zip(&w.into).enumerate() {
        let Some((ow, width)) = far_side_read_by(read, k, b, w, face, into, tolerance)? else {
            continue;
        };
        if width < reach - tolerance {
            narrow = match narrow {
                NarrowSides::Fits => NarrowSides::One(i, Box::new(ow), width),
                _ => NarrowSides::Both,
            };
        }
    }
    Ok(narrow)
}

/// Whether the equal chamfer `d` of `e`, a straight convex edge between flat faces, is wider
/// than a face beside it: asked to keep the far edge, it then either ends on that edge
/// ([`plan_past_narrow_side`]) or cuts past it. A face is narrower whose far side is, or that
/// reaches nowhere as far in from the edge as the chamfer does, where no one edge is its far side:
/// under a sloping top the foot runs askew to the edge. Where the face goes on with no corner to
/// keep, past a line that splits it ([`goes_on_in_its_plane`]) or into a round
/// ([`ends_on_a_round`]), the chamfer cuts past nothing there. `false` for a chamfer that fits its
/// faces, and for any other edge.
///
/// # Errors
/// The kernel's errors from the wedge, the topology walks and the bounding box.
pub fn chamfer_wider_than_a_face(k: &Kernel, b: &mut Brep, e: EdgeId, d: f64) -> Result<bool> {
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(false);
    }
    let tolerance = (size * 1e-9).max(1e-9);
    // one that ends at a wall or in a corner too, where no chamfer keeps the far edge
    let Some(w) = flat_wedge(k, b, e, tolerance)?.filter(|w| !w.concave) else {
        return Ok(false);
    };
    if !matches!(
        narrow_sides(flat_wedge, k, b, &w, d, tolerance)?,
        NarrowSides::Fits
    ) {
        return Ok(true);
    }
    let ([f0, f1], [i0, i1], [n0, n1]) = (w.faces, w.into, w.normals);
    let (first, second) = ((f0, i0, n0), (f1, i1, n1));
    let mut narrow = Vec::new();
    for sides in [[first, second], [second, first]] {
        let [(face, into, _), _] = sides;
        let Some(regions) = regions_from_edge(k, b, &w, face, into, tolerance)? else {
            continue;
        };
        // the control points hold the outline, so none that far in leaves no point of it there
        let reaches = |s: &Seg2| {
            s.spans().is_none_or(|spans| {
                spans
                    .iter()
                    .flatten()
                    .any(|&q| point_of(q).y >= d - tolerance)
            })
        };
        let mut outlines = regions.iter().flat_map(|r| &r.outer.segs);
        if !regions.is_empty()
            && !outlines.any(reaches)
            && !goes_on_in_its_plane(k, b, &w, face, into, d, tolerance)?
        {
            narrow.push(sides);
        }
    }
    match narrow.as_slice() {
        [] => Ok(false),
        [sides] => Ok(!ends_on_a_round(k, b, &w, *sides, d, tolerance)?),
        _ => Ok(true),
    }
}

/// The flat `face` of `w`, `into` from its edge, and the faces that carry it on in its own plane,
/// each past an edge it shares with one before it: a line that splits one flat face in two.
///
/// # Errors
/// The kernel's errors from the topology walk.
fn with_faces_split_off(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    face: FaceId,
    into: Vec3,
    tolerance: f64,
) -> Result<Vec<FaceId>> {
    let frame = Frame {
        origin: [w.start.x, w.start.y, w.start.z],
        x_axis: [w.along.x, w.along.y, w.along.z],
        y_axis: [into.x, into.y, into.z],
    };
    let level = faces_in_plane(k, b, &frame, tolerance)?;
    let mut found = vec![face];
    let mut next = 0;
    while let Some(&f) = found.get(next) {
        next += 1;
        for e in face_edges(b, f)? {
            let beside = edge::faces(b, e, None)?;
            // more than two faces meet where blocks touch along an edge
            if beside.len() > 2 {
                continue;
            }
            for g in beside {
                if level.contains(&g) && !found.contains(&g) {
                    found.push(g);
                }
            }
        }
    }
    Ok(found)
}

/// Whether a face that carries the flat `face` of `w` on in its plane ([`with_faces_split_off`])
/// reaches `d` in from the edge, anywhere over it. One past the edge's ends does not count: a
/// step's side can go on deeper there.
///
/// # Errors
/// The kernel's errors from the topology walk.
fn goes_on_in_its_plane(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    face: FaceId,
    into: Vec3,
    d: f64,
    tolerance: f64,
) -> Result<bool> {
    let length = (w.end - w.start).length();
    let low = Vec2::new(tolerance, d);
    let high = Vec2::new(length - tolerance, f64::INFINITY);
    let mut faces = with_faces_split_off(k, b, w, face, into, tolerance)?;
    faces.retain(|&f| f != face);
    for f in faces {
        // a face that reaches so far in has its outline there
        let there = loops_in_box(k, b, w, f, into, low, high, tolerance)?;
        if there.is_some_and(|l| l.outer) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A flat face beside an edge, its unit direction in from the edge and its outward unit normal.
type FlatSide = (FaceId, Vec3, Vec3);

/// Whether the chamfer `d` of the convex `w`, wider than the flat face `near` beside it, ends on a
/// round or a cove that face runs into smoothly, and so cuts past no edge on that side.
///
/// The chamfer ends where the ball that touches both its faces does, `d` in on two flat ones. Past
/// the smooth edge the ball touches the round and the `other` face: its centre lies its radius
/// from each. Counted is only a round straight along the edge that holds the end all along, with
/// no corner of it or of the flat face over the edge, where the other face holds the other end.
///
/// # Errors
/// The kernel's errors from the topology walk.
fn ends_on_a_round(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    [near, other]: [FlatSide; 2],
    d: f64,
    tolerance: f64,
) -> Result<bool> {
    let (near, into, out) = near;
    let (other, along_other, out_of_other) = other;
    let length = (w.end - w.start).length();
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::default()).max(tolerance);
    let ball = d * (into - along_other).length() / (into + along_other).length();
    let mut beside = Vec::new();
    for f in with_faces_split_off(k, b, w, near, into, tolerance)? {
        if has_corner_over_edge(b, w, f, into, zone)? {
            return Ok(false);
        }
        for e in face_edges(b, f)? {
            beside.extend(edge::faces(b, e, None)?);
        }
    }
    for face in beside {
        let Some(Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        }) = exact_implicit_of(k, b, face)?
        else {
            continue;
        };
        if tan_angle != 0.0 || axis.cross(w.along).length() * length > tolerance {
            continue;
        }
        let to_origin = origin - w.start;
        let to_axis = to_origin - w.along * to_origin.dot(w.along);
        // a round has its axis inside the part, a cove outside; the flat face is tangent to either
        let bulge = if to_axis.dot(out) < 0.0 { 1.0 } else { -1.0 };
        let apart = radius - bulge * ball;
        if (to_axis.dot(out) + bulge * radius).abs() > zone || apart <= zone {
            continue;
        }
        // from the axis to the ball's centre: a radius under the other face, `reach` in along it
        let under = out_of_other * -ball - to_axis;
        let level = under.dot(along_other);
        let square = level * level - under.dot(under) + apart * apart;
        if square.is_nan() || square < 0.0 {
            continue;
        }
        let reach = -level - bulge * square.sqrt();
        let to_centre = under + along_other * reach;
        let end = w.start + to_axis + to_centre * (radius / apart);
        let mut held = !has_corner_over_edge(b, w, face, into, zone)?;
        for at in [0.0, 0.5, 1.0] {
            let p = end + w.along * (length * at);
            held = held && point_on_face(k, b, face, p, zone)?.is_some();
        }
        // the part lies on the ball's side of the round
        held = held
            && face_normal_at(k, b, face, end, zone)?
                .is_some_and(|n| n.dot(to_centre) * bulge > 0.0);
        if !held {
            continue;
        }
        for f in with_faces_split_off(k, b, w, other, along_other, tolerance)? {
            let run = [zone, length - zone];
            if holds_contact_line(k, b, w, f, along_other, run, reach, tolerance)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether a corner of `face` lies over `w`'s edge: more than `near` in along `into`, and from the
/// planes square to the edge at its ends.
///
/// # Errors
/// The kernel's errors from the topology walk.
fn has_corner_over_edge(
    b: &Brep,
    w: &StraightWedge,
    face: FaceId,
    into: Vec3,
    near: f64,
) -> Result<bool> {
    let length = (w.end - w.start).length();
    for e in face_edges(b, face)? {
        let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
        for v in ends.into_iter().flatten() {
            let p = vertex::point(b, v)? - w.start;
            let at = p.dot(w.along);
            if p.dot(into) > near && at > near && at < length - near {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// [`plan_past_narrow_side`] for one edge `w` chamfered `d` keeping the far edge (`plain` its
/// plain run-out, for the frame and the prism's extent): the chamfer runs from `d` in along the
/// edge's wider face to the narrow face's far edge, the triangle of the edge, that contact and
/// that far edge taken off. `None` where no face beside the edge is narrower than `d` with a
/// straight concave far edge spanning it, the other face does not hold the contact line, or the
/// chamfer would not lie within the wedge of the two faces.
///
/// The chamfer takes nothing past a flat face its edge ends on ([`RunOut::knows_its_ends`]): there
/// a lower part of the step can go on, or other material stand within the prism. Past an end on any
/// other face it runs on as far as the part does, but only where the far edge ends in no other
/// inside corner: a pad on a plate, or a step that ends partway along it, has no plan unless its
/// edge ends on a flat face at each end. What stands against the narrow face keeps its material, as
/// on the other ([`RunOut::bands`]).
fn chamfer_keeping_far_edge(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    plain: &RunOut,
    d: f64,
    tolerance: f64,
) -> Result<Option<RunOut>> {
    let mut side = straight_narrow_side(k, b, w, d, tolerance)?;
    let runs_through = side.is_some();
    if !runs_through {
        side = narrow_side_read_by(flat_wedge, k, b, w, d, tolerance)?;
    }
    let Some(ns) = side else {
        return Ok(None);
    };
    if !kept_holds(k, b, w, &ns, d, tolerance)? {
        return Ok(None);
    }
    let Some(mut p) = chamfer_keeping_side(w, plain, d, &ns) else {
        return Ok(None);
    };
    let mut ends =
        [(w.start, -w.along), (w.end, w.along)].map(|(at, out)| PickEnd::Open { at, out });
    for (end, v) in ends.iter_mut().zip(w.vertices) {
        let Some(f) = end_face(b, w, v)? else {
            continue;
        };
        if let Some(n) = plane_normal(k, b, f, tolerance)? {
            let n = if n.dot(end.out()) < 0.0 { -n } else { n };
            *end = PickEnd::Flat((end.at(), n));
        }
    }
    if !runs_through && ends.iter().any(|e| matches!(e, PickEnd::Open { .. })) {
        return Ok(None);
    }
    p.pick_ends = [Some(ends), None];
    p.on_end = brep_zone_tol_3d(k, b, SmallTopoType::default()).max(tolerance);
    Ok(Some(p))
}

/// The section of `w`'s chamfer of `d` keeping the far edge of its narrow side `ns` (`plain` its
/// plain run-out): the triangle of the edge, the contact `d` in along the kept face and the far
/// edge. Geometry only.
pub(crate) fn chamfer_keeping_side(
    w: &StraightWedge,
    plain: &RunOut,
    d: f64,
    ns: &NarrowSide,
) -> Option<RunOut> {
    let width = ns.width;
    let [a_in3, f_in3] = if ns.n == 0 {
        [w.into[1], w.into[0]]
    } else {
        w.into
    };
    let dir = |v: Vec3| [v.dot(plain.x), v.dot(plain.y)];
    let (a_in, f_in) = (dir(a_in3), dir(f_in3));
    let t0 = [a_in[0] * d, a_in[1] * d];
    let foot = [f_in[0] * width, f_in[1] * width];
    // counterclockwise in the frame
    let turn = t0[0] * foot[1] - t0[1] * foot[0];
    let corners = if turn > 0.0 {
        [[0.0, 0.0], t0, foot]
    } else if turn < 0.0 {
        [[0.0, 0.0], foot, t0]
    } else {
        return None;
    };
    let to3 = |p: [f64; 2]| plain.origin + plain.x * p[0] + plain.y * p[1];
    let along = plain.x.cross(plain.y) * ((w.end - w.start).length() * 0.5);
    let centroid = [(t0[0] + foot[0]) / 3.0, (t0[1] + foot[1]) / 3.0];
    let face_mid = [(t0[0] + foot[0]) * 0.5, (t0[1] + foot[1]) * 0.5];
    Some(RunOut {
        section: RunOutSection::Triangle(corners),
        inside: to3(centroid) + along,
        face_point: to3(face_mid) + along,
        reach: d.max(width),
        bands: if ns.n == 0 {
            [Some(width), Some(d)]
        } else {
            [Some(d), Some(width)]
        },
        ..*plain
    })
}

/// `section` run the other way round ([`RunOutSection::PastSide`] only; others unchanged).
fn reversed(section: RunOutSection) -> RunOutSection {
    let RunOutSection::PastSide {
        centre,
        radius,
        start,
        sweep,
        end,
        then,
        lines,
    } = section
    else {
        return section;
    };
    // the loop's points in order: the arc's start, its end (where the first line starts), then
    // the lines' points, the last the arc's start again; run backwards the arc runs from its end
    // to its start, and the lines from there back through the points to its end
    let arc_start = then.get(lines.wrapping_sub(1)).copied().unwrap_or_else(|| {
        [
            centre[0] + radius * det::cos(start),
            centre[1] + radius * det::sin(start),
        ]
    });
    let mut pts = vec![end];
    pts.extend(then.iter().take(lines).copied());
    // pts: end, p1, ..., pn (= the arc's start); backwards: arc from end to start, then the
    // lines from the arc's start back through p(n-1), ..., p1, end
    let mut back = [[0.0; 2]; 5];
    let mut n = 0;
    for p in pts.iter().rev().skip(1) {
        if let Some(slot) = back.get_mut(n) {
            *slot = *p;
            n += 1;
        }
    }
    RunOutSection::PastSide {
        centre,
        radius,
        start: start + sweep,
        sweep: -sweep,
        end: arc_start,
        then: back,
        lines: n,
    }
}

/// Plan for equal-distance chamfers cut as their half-spaces.
#[non_exhaustive]
pub struct ChamferCutPlan {
    runs: Vec<RunOut>,
    separation: Option<ChamferCutSeparation>,
}

impl ChamferCutPlan {
    /// The runs in pick order and the pair checks to perform against that order, if any.
    /// Check the clipped pieces before applying or reordering the runs.
    pub fn into_parts(self) -> (Vec<RunOut>, Option<ChamferCutSeparation>) {
        (self.runs, self.separation)
    }
}

/// Chamfer pairs with nearby infinite prisms and no shared vertex.
#[non_exhaustive]
pub struct ChamferCutSeparation {
    picks: Vec<(StraightWedge, f64)>,
    tolerance: f64,
}

impl ChamferCutSeparation {
    /// Indices of the pairs that need a proof their clipped pieces are separate.
    pub fn pairs<'a>(
        &'a self,
        stop: Option<&'a CancelToken>,
    ) -> impl Iterator<Item = Result<[usize; 2]>> + 'a {
        self.picks.iter().enumerate().flat_map(move |(i, (a, da))| {
            self.picks
                .iter()
                .enumerate()
                .skip(i + 1)
                .filter_map(move |(j, (b, db))| {
                    if let Some(error) =
                        stop.and_then(|stop| stop.check("blend::run_out::chamfer_cut_pairs").err())
                    {
                        return Some(Err(error));
                    }
                    if a.vertices.iter().any(|v| b.vertices.contains(v)) {
                        return None;
                    }
                    match chamfer_sections_near(a, b, [*da, *db], self.tolerance) {
                        Ok(true) => Some(Ok([i, j])),
                        Ok(false) => None,
                        Err(error) => Some(Err(error)),
                    }
                })
        })
    }
}

/// Whether two distinct chamfer prisms might meet, before clipping them to the body.
fn chamfer_sections_near(
    a: &StraightWedge,
    b: &StraightWedge,
    size: [f64; 2],
    tol: f64,
) -> Result<bool> {
    let apart = line_distance(a.start, a.along, b.start, b.along);
    let reach = size[0] + size[1] + tol;
    if !(apart.is_finite() && reach.is_finite()) {
        return Err(SolidError::invalid_input(
            "blend::run_out::chamfer_cut_pairs",
            "the distance and total reach of the two chamfer sections must be finite",
        ));
    }
    Ok(apart <= reach && !one_prism([a, b], size, apart, tol))
}

/// The run-outs of equal chamfers of convex `edges` (distances `each`) the executives refused,
/// where the part is convex wherever the cut reaches: `None` where that is not the case.
///
/// Between flat faces, with only convex edges at its ends ([`straight_wedge`]), a convex part's
/// material beyond a chamfer's plane near its edge is the part within the chamfer's triangle
/// carried along the edge's line: the half-space the chamfer cuts. So where the chamfer runs on
/// past an end of its edge into a further flat face (its plane crossing that face), cutting that
/// prism trims the further face along the plane, the chamfer the faces' planes and its distance
/// define, which the executives refuse where the rail leaves its face and the blend ends on more
/// than one face. A plan is made only where each edge's band lies on its own two faces along
/// its middle ([`band_on_its_faces`]) and every face at its ends is flat. Where the infinite
/// prisms of distinct cuts may meet, the caller must prove that the pieces clipped to the body
/// are separate, except at a shared vertex where `meeting` allows a mitre.
///
/// Chamfers that meet at a vertex are cut together ([`RunOut::cut_together`]): each one's piece is
/// found in the part as it was, and the part is left with what is within every chamfer's plane.
/// That is what the executives make of them at a smaller distance, the planes meeting in the
/// corner's mitres. They refuse it where a rail between two of the chamfers has no length: three
/// edges at a corner of a plate chamfered by the plate's thickness, whose side faces the chamfers
/// of its top edges take whole.
///
/// The prism runs the part's whole length, so the part must be convex along all of it, not only at
/// the edge's ends: no concave edge and no curved face touches it ([`convex_within`]). Then the
/// part is convex about every point of the piece cut, and so the piece, being connected, is convex:
/// the part's faces and the chamfer's plane alone bound it, and nothing else of the part rests on
/// it. The part past the plane stays in one piece, as only the chamfer's own face, which is
/// connected, joined the two. A post standing on the band, which the cut would leave loose, or a
/// step past a groove across the edge's line, whose own edge it would cut, meets the part in a
/// concave edge there, and the executives' refusal stands.
/// Material in the prism apart from that piece, another arm's past a gap, is not cut: the
/// application takes the piece holding [`RunOut::inside`] alone.
///
/// # Errors
/// The kernel's errors from the wedges, the topology walks and the bounding box.
pub fn plan_chamfer_cut(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
    meeting: bool,
) -> Result<Option<ChamferCutPlan>> {
    chamfer_cut(k, b, edges, each, meeting, None)
}

/// [`plan_chamfer_cut`] for chamfers that meet at a vertex, one or more of them wider than a side
/// beside its edge (solidcraft#40536): its contact line, `each` in from the edge along that side's
/// plane, lies past the side's far edge, and its flat crosses the next side instead
/// ([`crosses_next_side`]). Each chamfer is the flat it is alone, and as the part is convex wherever
/// the cuts reach, what they leave is the part within every chamfer's plane. `None` where no
/// chamfer is so, or where one that is meets no other.
///
/// With `slight` only sides that turn from the narrow one by less than [`SLIGHT_TURN`] count: the
/// executives take such a crease for smooth and roll the chamfer over it as a round, which takes
/// another flat than the one asked for, so this is asked before them. Past a sharper crease they
/// build the flat or refuse it. Without `slight` every turn short of a right angle counts.
///
/// # Errors
/// As [`plan_chamfer_cut`].
pub fn plan_chamfer_cut_past_sides(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
    slight: bool,
) -> Result<Option<ChamferCutPlan>> {
    if edges.len() < 2 {
        return Ok(None);
    }
    let least = if slight {
        det::cos(SLIGHT_TURN)
    } else {
        SQUARE_TURN
    };
    chamfer_cut(k, b, edges, each, true, Some(least))
}

/// The turn between two flat sides below which the executives roll a blend over their edge as over
/// a smooth one: their tangency tolerance, 10 degrees.
const SLIGHT_TURN: f64 = crate::math::PI / 18.0;

/// The cosine of the turn at which a next side counts as square to the narrow one, a rounding error
/// short of a right angle: a chamfer past it, by more than a plate's thickness, stays refused.
const SQUARE_TURN: f64 = 1e-9;

/// Whether the flat of the chamfer `d` of `w`, whose contact line does not lie on both faces of
/// the edge, crosses instead the side next to each face it runs past: a flat face that meets the
/// narrow one in a convex edge and turns from it by an angle whose cosine is at least `least`.
/// Read where the edge's [`band_on_its_faces`] is, at both its ends and its middle, in the section
/// square to the edge there, and the same side all along. The chamfer then takes the narrow side
/// whole across and no side beyond the next.
///
/// # Errors
/// The kernel's errors from the topology walks.
fn crosses_next_side(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    d: f64,
    tolerance: f64,
    least: f64,
) -> Result<bool> {
    let length = (w.end - w.start).length();
    let inset = d.min(length * 0.5);
    let along = [inset, length * 0.5, length - inset];
    for (i, (&face, &normal)) in w.faces.iter().zip(&w.normals).enumerate() {
        let (Some(&into), Some(&other)) = (w.into.get(i), w.into.get(1 - i)) else {
            return Ok(false);
        };
        if holds_contact_line(k, b, w, face, into, [inset, length - inset], d, tolerance)? {
            continue;
        }
        let mut sides: Vec<(FaceId, Vec3, Vec3)> = Vec::new();
        for e in face_edges(b, face)? {
            for f in edge::faces(b, e, None)? {
                if w.faces.contains(&f) || sides.iter().any(|&(g, ..)| g == f) {
                    continue;
                }
                if plane_normal(k, b, f, tolerance)?.is_none() {
                    continue;
                }
                let Some(v) = edge::start_vertex(b, e)? else {
                    continue;
                };
                // outward, whichever way the plane's own normal points
                let at = vertex::point(b, v)?;
                let within = edge::tolerance(b, e)?.max(tolerance);
                let Some(n) = face_normal_at(k, b, f, at, within)? else {
                    continue;
                };
                if n.dot(normal) < least || is_concave_edge(k, b, e)? {
                    continue;
                }
                sides.push((f, n, at));
            }
        }
        let mut crossed = false;
        for (side, n, at) in sides {
            let mut all = true;
            for t in along {
                let foot = w.start + w.along * t;
                let (past, held) = (foot + into * d, foot + other * d);
                let (out, inside) = ((past - at).dot(n), (held - at).dot(n));
                // the flat runs from the point past the narrow side, in the open over the next
                // one, into the part
                all &= out > 0.0 && inside < 0.0 && {
                    let p = past + (held - past) * (out / (out - inside));
                    point_on_face(k, b, side, p, tolerance)?.is_some()
                };
                if !all {
                    break;
                }
            }
            if all {
                crossed = true;
                break;
            }
        }
        if !crossed {
            return Ok(false);
        }
    }
    Ok(true)
}

/// [`plan_chamfer_cut`], and with `past` its cosine of the least turn, [`plan_chamfer_cut_past_sides`].
fn chamfer_cut(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
    meeting: bool,
    past: Option<f64>,
) -> Result<Option<ChamferCutPlan>> {
    if edges.len() != each.len() || edges.is_empty() {
        return Ok(None);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let tolerance = (size * 1e-9).max(1e-9);
    let mut picks = Vec::new();
    let mut plans = Vec::new();
    // the chamfers wider than a side beside their edge, by place in `plans`
    let mut wider = Vec::new();
    for (&e, &d) in edges.iter().zip(each) {
        let Some(w) = straight_wedge(k, b, e, tolerance)? else {
            return Ok(None);
        };
        if w.concave {
            return Ok(None);
        }
        for v in w.vertices {
            for f in vertex::faces(b, v)? {
                if plane_normal(k, b, f, tolerance)?.is_none() {
                    return Ok(None);
                }
            }
        }
        let Some(p) = one(&w, RunOutKind::Chamfer, d, size, tolerance) else {
            return Ok(None);
        };
        if !band_on_its_faces(k, b, &w, p.reach, tolerance, &[])? {
            // (no edge goes on from this one tangentially: that is not a side it runs past)
            let crosses = match past {
                Some(least) => {
                    band_on_its_faces(k, b, &w, p.reach, tolerance, &w.faces)?
                        && crosses_next_side(k, b, &w, d, tolerance, least)?
                }
                None => false,
            };
            if !crosses {
                return Ok(None);
            }
            wider.push(plans.len());
        }
        picks.push((w, d));
        plans.push(p);
    }
    if past.is_some() && wider.is_empty() {
        return Ok(None);
    }
    for p in &plans {
        if !convex_within(k, b, p, tolerance)? {
            return Ok(None);
        }
    }
    let mut together = Vec::new();
    let mut check_separation = false;
    for (i, (a, da)) in picks.iter().enumerate() {
        for (j, (b, db)) in picks.iter().enumerate().skip(i + 1) {
            k.check_cancelled("blend::run_out::plan_chamfer_cut")?;
            if !chamfer_sections_near(a, b, [*da, *db], tolerance)? {
                continue;
            }
            if a.vertices.iter().any(|v| b.vertices.contains(v)) {
                if !meeting {
                    return Ok(None);
                }
                together.extend([i, j]);
            } else {
                check_separation = true;
            }
        }
    }
    if wider.iter().any(|i| !together.contains(i)) {
        return Ok(None);
    }
    for i in together {
        if let Some(p) = plans.get_mut(i) {
            p.cut_together = true;
        }
    }
    Ok(Some(ChamferCutPlan {
        runs: plans,
        separation: check_separation.then_some(ChamferCutSeparation { picks, tolerance }),
    }))
}

/// A chamfer of two sizes on one edge as the half-space it cuts off ([`plan_sized_chamfer_cut`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SizedChamferCut {
    /// The cut.
    pub run: RunOut,
    /// The surfaces of the edge's two faces.
    walls: [Implicit; 2],
    /// Whether the executives have offsets for this chamfer
    /// ([`crate::blend::chamfer_section::offsets`]); where not, they build another size.
    pub held: bool,
}

/// Where along its edge a chamfer's face is read, from the middle: at the middle first, then ever
/// nearer the edge's ends. The chamfer of an edge that meets this one can reach past the middle of a
/// short edge and take the face there.
const ALONG: [f64; 7] = [0.0, -0.5, 0.5, -0.875, 0.875, -0.97, 0.97];

/// Where across it a chamfer's face is read, as parts of the way from one end to the other.
const ACROSS: [f64; 5] = [0.5, 0.25, 0.75, 0.05, 0.95];

/// How far from its plane a chamfer's face can lie, by its width, and still be that chamfer's
/// ([`AcrossChamfer::beside`]).
const OFF_PLANE: f64 = 1e-3;

/// A chamfer asked of an edge beside a round face ([`plan_sized_chamfer_cut`]).
pub struct SizedChamfer {
    /// Its cut, where nothing else of the part is in the way of it.
    pub cut: Option<SizedChamferCut>,
    /// Where it lies; `None` where the faces' curves have no chamfer of that size.
    pub across: Option<AcrossChamfer>,
}

/// Where a chamfer's face lies, at the middle of its edge.
pub struct AcrossChamfer {
    /// The middle of the edge, which the chamfer takes off.
    pub edge: Point3,
    /// Its ends, on the curves of the edge's faces, which can go on past the faces.
    pub ends: [Point3; 2],
    /// From the edge's middle to its end.
    half: Vec3,
    /// The face's unit normal.
    normal: Vec3,
    /// The distance within which a point is on the face.
    near: f64,
}

impl AcrossChamfer {
    /// Points of the chamfer's face, across it at places all along the edge.
    pub fn points(&self) -> impl Iterator<Item = Point3> + '_ {
        let [p, q] = self.ends;
        ALONG.into_iter().flat_map(move |along| {
            ACROSS
                .into_iter()
                .map(move |part| p + (q - p) * part + self.half * along)
        })
    }

    /// By place along the edge, for each point across the chamfer's face there ([`Self::points`]) the
    /// two on either side of it, [`OFF_PLANE`] of the chamfer's width away.
    pub fn beside(&self) -> impl Iterator<Item = [[Point3; 2]; ACROSS.len()]> + '_ {
        let [p, q] = self.ends;
        let off = self.normal * ((q - p).length() * OFF_PLANE);
        ALONG.into_iter().map(move |along| {
            ACROSS.map(|part| {
                let on = p + (q - p) * part + self.half * along;
                [on - off, on + off]
            })
        })
    }

    /// The faces of `b` on the plane of the chamfer's face: the flat ones, and those whose edges all
    /// run in that plane.
    ///
    /// # Errors
    /// The kernel's errors from the topology walk and the curves; a cancel.
    pub fn faces_on_its_plane(&self, k: &Kernel, b: &Brep) -> Result<Vec<FaceId>> {
        let mut faces = Vec::new();
        let [p, _] = self.ends;
        let on = |x: Point3| (x - p).dot(self.normal).abs() <= self.near;
        'faces: for &f in b.face_list() {
            k.check_cancelled("plan_sized_chamfer_cut")?;
            match implicit_on(b, f)? {
                Some(Implicit::Plane { origin, normal }) => {
                    if normal.cross(self.normal).length() <= 1e-6
                        && on(origin_beside(p, origin, normal))
                    {
                        faces.push(f);
                    }
                }
                Some(_) => {}
                None => {
                    let edges = crate::topology::face::edges(b, f, None, false, None)?;
                    if edges.is_empty() {
                        continue;
                    }
                    for e in edges {
                        let Some(curve) = edge::curve(b, e)? else {
                            continue 'faces;
                        };
                        let interval = edge::interval(b, e)?;
                        for i in 0..=READ_ALONG {
                            let t = interval.evaluate(f64::from(i) / f64::from(READ_ALONG));
                            let read = curve.evaluate(k, t, 0, true, true)?;
                            if !read.first().is_some_and(|x| on(*x)) {
                                continue 'faces;
                            }
                        }
                    }
                    faces.push(f);
                }
            }
        }
        Ok(faces)
    }
}

/// The point of the plane through `origin` square to the unit `normal` straight across from `p`.
fn origin_beside(p: Point3, origin: Point3, normal: Vec3) -> Point3 {
    p + normal * (origin - p).dot(normal)
}

/// The plane, cylinder or other analytic surface `f` is on, where its surface is of that kind.
fn implicit_on(b: &Brep, f: FaceId) -> Result<Option<Implicit>> {
    Ok(crate::topology::face::p2::surface(b, f)?
        .and_then(AnalyticSupport::of)
        .map(|a| a.implicit()))
}

impl SizedChamferCut {
    /// Whether face `f` of `b` lies on the surface of one of the edge's two faces: that face, or
    /// one it goes on into where the wall is split along the edge's direction (a cylinder's seam).
    ///
    /// # Errors
    /// The kernel's error from the topology walk.
    pub fn on_a_wall(&self, b: &Brep, f: FaceId) -> Result<bool> {
        let Some(found) = implicit_on(b, f)? else {
            return Ok(false);
        };
        let near = self.run.tolerance.max(1e-7);
        let same = |wall: Implicit| match (wall, found) {
            (
                Implicit::Plane { origin, normal },
                Implicit::Plane {
                    origin: o,
                    normal: n,
                },
            ) => normal.cross(n).length() <= 1e-9 && (o - origin).dot(normal).abs() <= near,
            (
                Implicit::Cone {
                    origin,
                    axis,
                    radius,
                    tan_angle,
                },
                Implicit::Cone {
                    origin: o,
                    axis: a,
                    radius: r,
                    tan_angle: t,
                },
            ) => {
                tan_angle == 0.0
                    && t == 0.0
                    && axis.cross(a).length() <= 1e-9
                    && (radius - r).abs() <= near
                    && (o - origin).cross(axis).length() <= near
            }
            _ => false,
        };
        Ok(self.walls.into_iter().any(same))
    }
}

/// Whether `edge` lies between two faces, one of them a cylinder's and neither of another kind
/// than that or flat: the edges [`plan_sized_chamfer_cut`] may take.
///
/// # Errors
/// The kernel's errors from the topology walk.
pub fn beside_a_round_face(b: &Brep, edge: EdgeId) -> Result<bool> {
    let mut round = false;
    let faces = edge::faces(b, edge, None)?;
    for &f in &faces {
        match implicit_on(b, f)? {
            Some(Implicit::Cone { tan_angle: 0.0, .. }) => round = true,
            Some(Implicit::Plane { .. }) => {}
            _ => return Ok(false),
        }
    }
    Ok(round && faces.len() == 2)
}

/// Whether the chamfer of `size`, the first size along `first`, on `edge` with a round face beside it
/// has both its ends on the faces' curves, each carried on, and no offsets from them that hold it.
/// Larger ones, which run on past the round face, can have them again.
///
/// # Errors
/// The kernel's errors from the topology walks and the section.
pub fn held_by_no_offsets(
    k: &Kernel,
    b: &mut Brep,
    edge: EdgeId,
    first: FaceId,
    size: ChamferSize,
) -> Result<bool> {
    if !beside_a_round_face(b, edge)? {
        return Ok(false);
    }
    let Some(s) = edge_section(k, b, edge, first)? else {
        return Ok(false);
    };
    Ok(s.wedge > 0.0
        && s.wedge < crate::math::PI
        && chamfer_section::ends(s.wedge, s.bends, size).is_some()
        && !matches!(
            chamfer_section::offsets(s.wedge, s.bends, size)?,
            chamfer_section::Section::Fits(_)
        ))
}

/// The chamfer of `size`, the first size along `first`, on the convex straight `edge` with a round
/// face beside it: where it lies, and the cut that makes it (solidcraft#40686). `None` where this
/// is not such an edge.
///
/// The faces beside the edge are each a circle or a line in the section square to it, the same all
/// along ([`edge_section`]), so the chamfer is one plane, through its two ends on those circles
/// ([`crate::blend::chamfer_section::cut`]). The executives hold a chamfer by its offsets from the
/// faces, and some that fit have none. The section cut here is all of the plane's side the edge is
/// on: the application takes the one piece that holds [`RunOut::inside`], and only where it is
/// bounded by the two faces, the chamfer and the edge's two ends, so nothing else of the part is
/// cut with it.
///
/// # Errors
/// The kernel's errors from the topology walks, the section and the bounding box.
pub fn plan_sized_chamfer_cut(
    k: &Kernel,
    b: &mut Brep,
    edge: EdgeId,
    first: FaceId,
    size: ChamferSize,
) -> Result<Option<SizedChamfer>> {
    let (Some(s), Some(t)) = (edge::start_vertex(b, edge)?, edge::end_vertex(b, edge)?) else {
        return Ok(None);
    };
    if s == t || is_concave_edge(k, b, edge)? {
        return Ok(None);
    }
    let (start, end) = (vertex::point(b, s)?, vertex::point(b, t)?);
    let length = (end - start).length();
    if !(length > 0.0 && length.is_finite()) {
        return Ok(None);
    }
    let along = (end - start) * (1.0 / length);
    let part = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(part > 0.0 && part.is_finite()) {
        return Ok(None);
    }
    let tolerance = (part * 1e-9).max(1e-9);
    let straight = match edge::curve(b, edge)? {
        Some(c) => straight_along(c, start, along, tolerance)?,
        None => false,
    };
    if !straight {
        return Ok(None);
    }
    // an edge that goes on tangentially is chamfered with what it goes on into
    for (v, on) in [(s, along * -1.0), (t, along)] {
        for other in vertex::edges(b, v, None)? {
            if other == edge {
                continue;
            }
            if let Some(out) = leaving_tangent(k, b, other, v)? {
                if out.dot(on) >= TANGENT {
                    return Ok(None);
                }
            }
        }
    }
    let Some(section) = edge_section(k, b, edge, first)? else {
        return Ok(None);
    };
    if section
        .bends
        .iter()
        .all(|bend| bend.abs() <= chamfer_section::STRAIGHT)
        || !(section.wedge > 0.0 && section.wedge < crate::math::PI)
    {
        return Ok(None);
    }
    let faces = edge::faces(b, edge, None)?;
    let &[f, g] = faces.as_slice() else {
        return Ok(None);
    };
    let sides = if f == first { [f, g] } else { [g, f] };
    let (Some(f), Some(g)) = (implicit_on(b, f)?, implicit_on(b, g)?) else {
        return Ok(None);
    };
    let walls = [f, g];
    let [x, other] = section.into;
    let across = other - x * other.dot(x);
    let wide = across.length();
    if wide.is_nan() || wide <= CORNER {
        return Ok(None);
    }
    let y = across * (1.0 / wide);
    // x × y runs along the edge: the origin is the end it runs from
    let origin = if x.cross(y).dot(along) > 0.0 {
        start
    } else {
        end
    };
    let Some([p, q]) = chamfer_section::ends(section.wedge, section.bends, size) else {
        return Ok(Some(SizedChamfer {
            cut: None,
            across: None,
        }));
    };
    let line = [q[0] - p[0], q[1] - p[1]];
    let chord = det::hypot(line[0], line[1]);
    let at = |v: [f64; 2]| section.at + x * v[0] + y * v[1];
    let within = (chord * 1e-6).max(tolerance);
    let across = Some(AcrossChamfer {
        edge: section.at,
        ends: [at(p), at(q)],
        half: (end - start) * 0.5,
        normal: (x * -line[1] + y * line[0]) * (1.0 / chord),
        near: within,
    });
    let Some(cut) = chamfer_section::cut(section.wedge, section.bends, size)? else {
        return Ok(Some(SizedChamfer { cut: None, across }));
    };
    let reach = cut
        .feet
        .iter()
        .map(|f| det::hypot(f[0], f[1]))
        .fold(0.0, f64::max);
    let past = part + length + reach;
    let u = [line[0] / chord * past, line[1] / chord * past];
    let n = [-u[1], u[0]];
    let near = [p[0] - u[0], p[1] - u[1]];
    let far = [q[0] + u[0], q[1] + u[1]];
    let quad = [
        near,
        far,
        [far[0] + n[0], far[1] + n[1]],
        [near[0] + n[0], near[1] + n[1]],
    ];
    let on = |part: f64| at([p[0] + line[0] * part, p[1] + line[1] * part]);
    let run = RunOut {
        origin,
        x,
        y,
        section: RunOutSection::Quad(quad),
        from: -past,
        to: length + past,
        makes_end_face: [false; 2],
        stops: [None, None],
        strip_stops: None,
        loose_stops: None,
        round_pick: None,
        picks: [0., length],
        run: [0., length],
        shared: false,
        inside: at(cut.inside),
        face_point: on(0.5),
        concave: false,
        backs: [on(0.0), on(1.0)],
        reach,
        bands: [Some(reach); 2],
        tolerance,
        cut_together: false,
        takes: None,
        pick_ends: [None; 2],
        on_end: tolerance,
        about: None,
        wall: None,
        side: None,
    };
    let sized = SizedChamferCut {
        run,
        walls,
        held: cut.held,
    };
    let (axis, middle) = (x.cross(y), section.at);
    let place = AtEdge {
        ends: [
            (s, (start - origin).dot(axis)),
            (t, (end - origin).dot(axis)),
        ],
        sides: [(sides[0], section.into[0]), (sides[1], section.into[1])],
        taken: |p: Point3| {
            let v = [(p - middle).dot(x), (p - middle).dot(y)];
            cut.takes(section.wedge, section.bends, v, within)
                .then(|| (p - origin).dot(axis))
        },
        near: within,
    };
    let clear = !in_the_way(k, b, edge, &sized, &place)?;
    Ok(Some(SizedChamfer {
        cut: clear.then_some(sized),
        across,
    }))
}

/// Where a chamfer takes material off an edge ([`in_the_way`]).
struct AtEdge<W> {
    /// The edge's two ends, and how far along it each is.
    ends: [(VertexId, f64); 2],
    /// The edge's faces, each with the direction into it square to the edge.
    sides: [(FaceId, Vec3); 2],
    /// How far along the edge a point is, where it is in what the chamfer takes, seen along it.
    taken: W,
    /// The distance within which two places along the edge are one.
    near: f64,
}

/// How many equal parts of an edge's curve [`in_the_way`] reads the ends of.
const READ_ALONG: u32 = 8;

/// Whether another face than the edge's two and the one at each end bounds what `cut` takes off
/// `edge`: a hole's or a pin's with a point there, or whatever a wall that goes on past the end
/// of the edge ends on. Read from the edges alone, so that a chamfer with something in its way
/// costs no boolean of the whole part. An end's face can lean or bulge into the edge's length:
/// only a point before the nearest one read on it counts. What this does not see is left for the
/// cut itself to find.
///
/// # Errors
/// The kernel's errors from the topology walks and the curves; a cancel.
fn in_the_way<W: Fn(Point3) -> Option<f64>>(
    k: &Kernel,
    b: &Brep,
    edge: EdgeId,
    cut: &SizedChamferCut,
    place: &AtEdge<W>,
) -> Result<bool> {
    let mut at_end = [Vec::new(), Vec::new()];
    for ((v, _), found) in place.ends.into_iter().zip(&mut at_end) {
        for other in vertex::edges(b, v, None)? {
            if other == edge {
                continue;
            }
            let faces = edge::faces(b, other, None)?;
            for (side, into) in place.sides {
                if faces.contains(&side)
                    && leaving_tangent(k, b, other, v)?.is_some_and(|out| out.dot(into) < -IN_PLANE)
                {
                    return Ok(true);
                }
            }
            for f in faces {
                if !cut.on_a_wall(b, f)? {
                    found.push(f);
                }
            }
        }
    }
    let [(_, a), (_, z)] = place.ends;
    let up = a < z;
    let (mut from, mut to) = (a.min(z), a.max(z));
    let mut foreign = Vec::new();
    for &e in b.edge_list() {
        k.check_cancelled("plan_sized_chamfer_cut")?;
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        let interval = edge::interval(b, e)?;
        let mut along = Vec::new();
        for i in 0..=READ_ALONG {
            let t = interval.evaluate(f64::from(i) / f64::from(READ_ALONG));
            let read = curve.evaluate(k, t, 0, true, true)?;
            along.extend(read.first().and_then(|p| (place.taken)(*p)));
        }
        if along.is_empty() {
            continue;
        }
        for f in edge::faces(b, e, None)? {
            let [first, last] = at_end.each_ref().map(|found| found.contains(&f));
            let (low, high) = if up { (first, last) } else { (last, first) };
            if low {
                from = along.iter().copied().fold(from, f64::max);
            }
            if high {
                to = along.iter().copied().fold(to, f64::min);
            }
            if !low && !high && !cut.on_a_wall(b, f)? {
                foreign.extend_from_slice(&along);
            }
        }
    }
    Ok(foreign
        .into_iter()
        .any(|at| at > from + place.near && at < to - place.near))
}

/// The run-outs of rounds of radius `each` on convex `edges` that end on planes square to them,
/// for a round whose end no single face covers; `None` where that is not the case.
///
/// A slab that stands on part of a block's top meets the block's upright edge at a corner. A
/// round of that edge wider than the slab's reach past the corner ends partly under the slab and
/// partly on the block's top, which lies in the same plane and faces the other way. The blend
/// executives end a round on one face and fail there. The round itself is plain: between its
/// ends' planes it takes off the part's material within its section, and nothing past them. So
/// the prism runs from one end of the edge to the other and no further.
///
/// A plan is made only where every edge is straight between flat faces and convex
/// ([`flat_wedge`]), each face at its ends that is not its own is flat and square to it,
/// at one end at least such faces miss a contact point of the round ([`ends_square`]), nothing
/// else of the part meets the round's band on the edge's own faces ([`band_is_whole`]), and no
/// two edges' sections come near each other (as [`plan`]).
///
/// # Errors
/// The kernel's errors from the wedges, the topology walks and the bounding box.
pub fn plan_to_square_ends(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
) -> Result<Option<Vec<RunOut>>> {
    let planned = between_square_ends(k, b, edges, each, RunOutKind::Round, false)?;
    Ok(planned.and_then(|(plans, missed)| missed.then_some(plans)))
}

/// The run-outs of equal chamfers (distances `each`) of convex `edges` that end on planes square
/// to them, for chamfers refused because their plane breaks through a wall into the open air
/// behind it (the corner of a rim standing on a plate, chamfered past the rim's inner corner);
/// `None` where that is not the case.
///
/// The chamfer itself is plain there: between its ends' planes it takes off the part's material
/// between its plane and the edge, and nothing past them. Where its plane meets the hollow there
/// is nothing to take, and its face is left in as many pieces as the walls it cuts. A plan is made
/// only where the edges are as [`plan_to_square_ends`] takes them, and where nothing stands in the
/// hollow within the chamfer ([`ends_once_from_the_edge`]): a boss there is no wall of the edge's,
/// and would be cut away with it. [`RunOut::inside`] lies close to the edge ([`NEAR_EDGE`]): the
/// middle of the section may be in the hollow.
///
/// # Errors
/// The kernel's errors from the wedges, the topology walks and the bounding box.
pub fn plan_chamfer_through_walls(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
) -> Result<Option<Vec<RunOut>>> {
    let Some((mut plans, _)) = between_square_ends(k, b, edges, each, RunOutKind::Chamfer, false)?
    else {
        return Ok(None);
    };
    for p in &mut plans {
        if !ends_once_from_the_edge(k, b, p)? {
            return Ok(None);
        }
        let middle = p.origin + p.x.cross(p.y) * (0.5 * (p.from + p.to));
        p.inside = middle + (p.inside - middle) * NEAR_EDGE;
    }
    Ok(Some(plans))
}

/// The run-outs of equal chamfers (distances `each`) of concave `edges` that end on planes square
/// to them, for chamfers refused because one of the edge's faces goes on past the edge's end
/// (a tab under a wall, flush with it, beside a chamfer as wide as the wall): the end faces at the
/// edge then hold only part of the chamfer's end; `None` where that is not the case.
///
/// The chamfer itself is plain there: between its ends' planes it fills the air between its plane
/// and the edge, and nothing past them, so what goes on past an end stays as it was. A plan is made
/// only where the edges are as [`plan_to_square_ends`] takes them but concave, where an end that
/// misses a contact point is open (every face there turned away from the edge, not a wall lower
/// than the chamfer), and where nothing of the part stands in the air to fill
/// ([`ends_once_from_the_edge`]).
///
/// # Errors
/// The kernel's errors from the wedges, the topology walks and the bounding box.
pub fn plan_chamfer_fill_to_square_ends(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
) -> Result<Option<Vec<RunOut>>> {
    let Some((plans, true)) = between_square_ends(k, b, edges, each, RunOutKind::Chamfer, true)?
    else {
        return Ok(None);
    };
    for p in &plans {
        if !ends_once_from_the_edge(k, b, p)? {
            return Ok(None);
        }
    }
    Ok(Some(plans))
}

/// How near the edge [`plan_chamfer_through_walls`] looks for the material its chamfer takes, of the
/// way [`RunOut::inside`] otherwise lies in: within any wall a hundredth of the chamfer thick.
const NEAR_EDGE: f64 = 0.02;

/// The prisms of blends of `kind` and sizes `each` on `edges`, all convex or all `concave`, each
/// from one end of its edge to the other, and whether at some end the faces there miss a contact
/// point of the blend: [`plan_to_square_ends`]'s conditions but that one. `None` where one of them
/// does not hold.
///
/// # Errors
/// The kernel's errors from the wedges, the topology walks and the bounding box.
fn between_square_ends(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
    kind: RunOutKind,
    concave: bool,
) -> Result<Option<(Vec<RunOut>, bool)>> {
    if edges.len() != each.len() || edges.is_empty() {
        return Ok(None);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let tolerance = (size * 1e-9).max(1e-9);
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::default()).max(tolerance);
    let mut wedges = Vec::new();
    let mut plans = Vec::new();
    let mut missed = false;
    for (&e, &r) in edges.iter().zip(each) {
        let Some(w) = flat_wedge(k, b, e, tolerance)? else {
            return Ok(None);
        };
        if w.concave != concave {
            return Ok(None);
        }
        let Some(mut p) = one(&w, kind, r, size, tolerance) else {
            return Ok(None);
        };
        // faces so nearly level that the blend leaves the edge where it is, to the zone tolerance
        let depth = (p.face_point - (w.start + w.end) * 0.5).length();
        if depth.is_nan() || depth <= zone || p.reach <= zone {
            return Ok(None);
        }
        match ends_square(k, b, &w, p.reach, [tolerance, zone, zone])? {
            Some(misses) => missed |= misses != EndMiss::Held,
            None => return Ok(None),
        }
        if !band_on_its_faces(k, b, &w, p.reach, tolerance, &[])? {
            return Ok(None);
        }
        for (&face, &into) in w.faces.iter().zip(&w.into) {
            if !band_is_whole(k, b, &w, face, into, p.reach, tolerance)? {
                return Ok(None);
            }
        }
        [p.from, p.to] = p.picks;
        wedges.push(w);
        plans.push(p);
    }
    if !clear_of_each_other(&wedges, &plans, each, tolerance) {
        return Ok(None);
    }
    Ok(Some((plans, missed)))
}

/// Whether the faces at an edge's ends hold the contact points of its blend ([`ends_square`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum EndMiss {
    /// They hold each of them.
    Held,
    /// They miss one, each by less than `within`.
    Barely,
    /// They miss one by more.
    Off,
}

/// Whether every face at `w`'s ends but its own two is flat and square to it, to the tolerance
/// over the blend's `reach`, and then whether at either end such faces miss a contact point,
/// `reach` in from the edge along one of its faces, and if so by more than `within`. `None` where a face there is not so, or where
/// such a point lies off those faces by less than `zone`: the face's side then runs a hair from
/// the round's, and the strip between them is too thin to hold. `None` too where a face that turns
/// towards a concave edge, a wall across its end, misses such a point: the blend goes on past it.
///
/// # Errors
/// The kernel's errors from the topology walk.
fn ends_square(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    reach: f64,
    [tolerance, zone, within]: [f64; 3],
) -> Result<Option<EndMiss>> {
    let mut missed = EndMiss::Held;
    let ways_out = [w.along * -1.0, w.along];
    for ((v, at), way_out) in w.vertices.into_iter().zip([w.start, w.end]).zip(ways_out) {
        let mut ends = vertex::faces(b, v)?;
        ends.retain(|f| !w.faces.contains(f));
        let mut walled = false;
        for &f in &ends {
            match plane_normal(k, b, f, tolerance)? {
                Some(n) if n.cross(w.along).length() * reach <= tolerance => {
                    if w.concave {
                        // the plane's normal points either way, the face's out of the material
                        let Some(out) = face_normal_at(k, b, f, at, zone)? else {
                            return Ok(None);
                        };
                        walled |= out.dot(way_out) < 0.0;
                    }
                }
                _ => return Ok(None),
            }
        }
        for into in w.into {
            let (mut held, mut near, mut barely) = (false, false, false);
            for &f in &ends {
                let contact = at + into * reach;
                held = held || point_on_face(k, b, f, contact, tolerance)?.is_some();
                near = near || point_on_face(k, b, f, contact, zone)?.is_some();
                barely = barely || point_on_face(k, b, f, contact, within)?.is_some();
            }
            if (near || walled) && !held {
                return Ok(None);
            }
            if !held && missed != EndMiss::Off {
                missed = if barely {
                    EndMiss::Barely
                } else {
                    EndMiss::Off
                };
            }
        }
    }
    Ok(Some(missed))
}

/// Whether nothing of the part meets the band on the planar `face` of `w`, from the edge to
/// `reach` in along `into`, between the edge's ends: each piece of the face's loops lies whole on
/// the edge's line, past the band or on an end's line, by its control points, which hold it. A
/// face the read refuses, or a piece that is not shown to lie so, is no whole band.
///
/// # Errors
/// The kernel's errors from the topology walk.
fn band_is_whole(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    face: FaceId,
    into: Vec3,
    reach: f64,
    tolerance: f64,
) -> Result<bool> {
    let length = (w.end - w.start).length();
    let Some(regions) = regions_from_edge(k, b, w, face, into, tolerance)? else {
        return Ok(false);
    };
    for r in &regions {
        for l in std::iter::once(&r.outer).chain(&r.holes) {
            for s in &l.segs {
                let Some(spans) = s.spans() else {
                    return Ok(false);
                };
                for span in spans {
                    if !span
                        .iter()
                        .all(|q| q[2] > 0.0 && q.iter().all(|x| x.is_finite()))
                    {
                        return Ok(false);
                    }
                    let points: Vec<Vec2> = span.iter().map(|&q| point_of(q)).collect();
                    let all = |beside: &dyn Fn(&Vec2) -> bool| points.iter().all(beside);
                    if !(all(&|p| p.y <= tolerance)
                        || all(&|p| p.y >= reach - tolerance)
                        || all(&|p| p.x <= tolerance)
                        || all(&|p| p.x >= length - tolerance))
                    {
                        return Ok(false);
                    }
                }
            }
        }
    }
    Ok(!regions.is_empty())
}

/// The regions of the planar `face` of `w` in its own plane, x along the edge from its start and
/// y along `into`, or `None` where the read refuses an edge of it.
///
/// # Errors
/// The kernel's errors from the topology walk.
fn regions_from_edge(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    face: FaceId,
    into: Vec3,
    tolerance: f64,
) -> Result<Option<Vec<Region2>>> {
    let frame = Frame {
        origin: [w.start.x, w.start.y, w.start.z],
        x_axis: [w.along.x, w.along.y, w.along.z],
        y_axis: [into.x, into.y, into.z],
    };
    match planar_face_regions(k, b, &frame, tolerance, |f, _| Ok(f == face)) {
        Ok(read) => Ok(Some(read.regions)),
        Err(SolidError::Unsupported { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Whether no two of `wedges`, blended `each` by `plans`, have lines within their sections'
/// reaches of each other, but where they carry one prism ([`one_prism`]).
fn clear_of_each_other(
    wedges: &[StraightWedge],
    plans: &[RunOut],
    each: &[f64],
    tolerance: f64,
) -> bool {
    for (i, ((a, pa), &da)) in wedges.iter().zip(plans).zip(each).enumerate() {
        for ((c, pc), &dc) in wedges.iter().zip(plans).zip(each).skip(i + 1) {
            let apart = line_distance(a.start, a.along, c.start, c.along);
            if apart <= pa.reach + pc.reach + tolerance
                && !one_prism([a, c], [da, dc], apart, tolerance)
            {
                return false;
            }
        }
    }
    true
}

/// The three planes bounding a section's triangular prism, each given by
/// its outward normal and a point on it.
struct Trough([(Vec3, Point3); 3]);

impl Trough {
    /// The triangle up to the chord encloses the cut on the material side
    /// of both faces, since the circular arc bows towards the edge.
    fn of(p: &RunOut) -> Option<Self> {
        let [a, b, c] = match p.section {
            RunOutSection::Triangle(points) => points,
            RunOutSection::Round { t0, t1, .. } => [[0.0; 2], t0, t1],
            _ => return None,
        };
        // counterclockwise: outward is to the right of each side
        let side = |[x0, y0]: [f64; 2], [x1, y1]: [f64; 2]| {
            let (dx, dy) = (x1 - x0, y1 - y0);
            let length = det::sqrt(dx * dx + dy * dy);
            (length > 0.0 && length.is_finite()).then(|| {
                (
                    p.x * (dy / length) - p.y * (dx / length),
                    p.origin + p.x * x0 + p.y * y0,
                )
            })
        };
        Some(Self([side(a, b)?, side(b, c)?, side(c, a)?]))
    }

    /// Whether the segment from `a` to `b` comes within `near` of all three planes' inner sides at
    /// one point of it: it touches the prism.
    fn meets_segment(&self, a: Point3, b: Point3, near: f64) -> bool {
        let (mut from, mut to) = (0.0_f64, 1.0_f64);
        for (n, at) in &self.0 {
            let (da, db) = ((a - *at).dot(*n) - near, (b - *at).dot(*n) - near);
            if da > 0.0 && db > 0.0 {
                return false;
            }
            if da > 0.0 {
                from = from.max(da / (da - db));
            } else if db > 0.0 {
                to = to.min(da / (da - db));
            }
        }
        // (a length that is not a number counts as touching)
        from.is_nan() || to.is_nan() || from <= to
    }

    /// Whether `points` lie wholly on the outer side of one of the three planes, to `near`: what
    /// they hold between them has then nothing within the prism.
    fn is_clear_of(&self, points: &[Point3], near: f64) -> bool {
        self.0
            .iter()
            .any(|(n, at)| points.iter().all(|q| (*q - *at).dot(*n) >= -near))
    }

    /// Whether the box from `min` to `max` may touch the prism: `false` only where it lies wholly
    /// more than `near` outside one of the three planes.
    fn may_meet_box(&self, min: Point3, max: Point3, near: f64) -> bool {
        !self.0.iter().any(|(n, at)| {
            let least = Point3::new(
                if n.x > 0.0 { min.x } else { max.x },
                if n.y > 0.0 { min.y } else { max.y },
                if n.z > 0.0 { min.z } else { max.z },
            );
            (least - *at).dot(*n) > near
        })
    }
}

/// Whether the part is convex wherever `p`'s prism touches it, by its whole length: every face
/// that may touch it is flat, and every edge that touches it is a straight one between two faces,
/// and not concave. Whatever is not shown counts as not convex.
///
/// # Errors
/// The kernel's errors from the topology lookups, the boxes and the edges' curves.
fn convex_within(k: &Kernel, b: &mut Brep, p: &RunOut, tolerance: f64) -> Result<bool> {
    const OP: &str = "blend::run_out::convex_within";
    let Some(trough) = Trough::of(p) else {
        return Ok(false);
    };
    for f in b.face_list().to_vec() {
        k.check_cancelled(OP)?;
        if plane_normal(k, b, f, tolerance)?.is_none() {
            let held = face_bounding_box(k, b, f, false)?;
            if trough.may_meet_box(held.min, held.max, tolerance) {
                return Ok(false);
            }
        }
    }
    for e in b.edge_list().to_vec() {
        k.check_cancelled(OP)?;
        let faces = edge::faces(b, e, None)?;
        let mut flat = true;
        for &f in &faces {
            flat &= plane_normal(k, b, f, tolerance)?.is_some();
        }
        if !flat {
            // of a curved face, found clear of the prism above
            continue;
        }
        let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
            return Ok(false);
        };
        let straight = match edge::curve(b, e)? {
            Some(c) => c.is_linear(k, tolerance, false)?.linear,
            None => false,
        };
        if !straight {
            return Ok(false);
        }
        let (start, end) = (vertex::point(b, s)?, vertex::point(b, t)?);
        if trough.meets_segment(start, end, tolerance)
            && (faces.len() != 2 || is_concave_edge(k, b, e)?)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the part's material within `p`'s prism ends only once on every way square out from the
/// edge: first the material at the edge, then the open, and nothing past it. That is so where no
/// face within the prism turns its outward side to the edge: at each point `q` of it, the outward
/// normal `n` has `n . (q - e) >= 0`, `e` being the edge's point square across from `q`.
///
/// - A flat face is judged at its edges' control points, which hold it: the product is linear on
///   it. One whose plane, or whose edges, stay clear of the prism has no part in it.
/// - A round wall about an axis along the edge, hollow side in (a rounded inner corner), has
///   `n` towards its axis `c`: `(c - q) . (q - e) >= 0` holds `q` in the circle on `e` and `c`
///   as a diameter. That circle is convex, so a wall whose boundary lies in it does too.
/// - Any other curved face whose box may touch the prism is not judged: `false`.
///
/// # Errors
/// The kernel's errors from the topology lookups, the boxes and the edges' curves.
fn ends_once_from_the_edge(k: &Kernel, b: &mut Brep, p: &RunOut) -> Result<bool> {
    const OP: &str = "blend::run_out::ends_once_from_the_edge";
    let tolerance = p.tolerance;
    let (Some(trough), RunOutSection::Triangle(corners)) = (Trough::of(p), &p.section) else {
        return Ok(false);
    };
    let along = p.x.cross(p.y);
    let across = |v: Vec3| v - along * v.dot(along);
    let prism =
        [p.from, p.to].map(|h| corners.map(|[x, y]| p.origin + p.x * x + p.y * y + along * h));
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::default()).max(tolerance);
    for f in b.face_list().to_vec() {
        k.check_cancelled(OP)?;
        let mut hull = Vec::new();
        for e in face_edges(b, f)? {
            hull.extend(edge_hull(k, b, e, tolerance)?);
        }
        let flat = plane_normal(k, b, f, tolerance)?.is_some();
        let clear = if flat {
            trough.is_clear_of(&hull, tolerance)
                || hull
                    .iter()
                    .all(|q| (*q - p.origin).dot(along) <= p.from + tolerance)
                || hull
                    .iter()
                    .all(|q| (*q - p.origin).dot(along) >= p.to - tolerance)
        } else {
            let held = face_bounding_box(k, b, f, false)?;
            !trough.may_meet_box(held.min, held.max, tolerance)
        };
        if clear {
            continue;
        }
        let mut on_it = None;
        for e in face_edges(b, f)? {
            if let Some(v) = edge::start_vertex(b, e)? {
                on_it = Some(vertex::point(b, v)?);
                break;
            }
        }
        let Some(at) = on_it else {
            return Ok(false);
        };
        let Some(out) = face_normal_at(k, b, f, at, zone)? else {
            return Ok(false);
        };
        let turned_away = if flat {
            let past = |q: &Point3| (*q - at).dot(out);
            prism.iter().flatten().all(|q| past(q) >= -tolerance)
                || prism.iter().flatten().all(|q| past(q) <= tolerance)
                || hull
                    .iter()
                    .all(|q| across(out).dot(*q - p.origin) >= -tolerance)
        } else if let Some(Implicit::Cone {
            origin,
            axis,
            tan_angle,
            ..
        }) = exact_implicit_of(k, b, f)?
        {
            tan_angle == 0.0
                && axis.cross(along).length() * (p.to - p.from) <= tolerance
                && across(at - origin).dot(out) < 0.0
                && hull
                    .iter()
                    .all(|q| across(origin - *q).dot(*q - p.origin) >= 0.0)
        } else {
            false
        };
        if !turned_away {
            return Ok(false);
        }
    }
    Ok(true)
}

/// [`plan`], or with `narrow_only` [`plan_past_narrow_ends`].
fn plan_ending(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
    narrow_only: bool,
) -> Result<Option<Vec<RunOut>>> {
    if edges.len() != each.len() || edges.is_empty() {
        return Ok(None);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let tolerance = (size * 1e-9).max(1e-9);
    let mut wedges = Vec::new();
    for &e in edges {
        match straight_wedge(k, b, e, tolerance)? {
            Some(w) => wedges.push(w),
            None => return Ok(None),
        }
    }
    let mut plans = Vec::new();
    let mut narrow = false;
    for (w, &d) in wedges.iter().zip(each) {
        let Some(p) = one(w, kind, d, size, tolerance) else {
            return Ok(None);
        };
        let crosses = narrow_only
            && match kind {
                RunOutKind::Chamfer => narrow_end(k, b, w, p.reach, tolerance)?,
                RunOutKind::Round => round_crosses_seam(k, b, w, p.reach, tolerance)?,
            };
        if !fits(k, b, w, p.reach, tolerance, crosses)? {
            return Ok(None);
        }
        // the fill would close a hole's mouth, or bury a boss, without a word: the executives
        // refuse such a round
        if crosses && kind == RunOutKind::Round && feature_in_band(k, b, w, d, p.reach)? {
            return Ok(None);
        }
        narrow |= crosses;
        plans.push(p);
    }
    if narrow_only && !narrow {
        return Ok(None);
    }
    if !clear_of_each_other(&wedges, &plans, each, tolerance) {
        return Ok(None);
    }
    for (p, w) in plans.iter_mut().zip(&wedges) {
        // a concave edge's fill ends where its faces, carried on, close it
        if !w.concave {
            let [at_start, at_end] = faces_go_on_past_ends(k, b, w, p.reach, tolerance)?;
            if at_start {
                p.from = 0.0;
            }
            if at_end {
                p.to = (w.end - w.start).length();
            }
            p.makes_end_face = [at_start, at_end];
        }
        bound_run(k, b, &wedges, w, p)?;
    }
    Ok(Some(plans))
}

/// Where to end the prism if its connected piece reaches any edge in the range.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stop {
    end: f64,
    range: [f64; 2],
}

/// Keep the obstacle's own line for the check after cutting. Only the
/// limits of the prism (`Stop::end`) are measured along the run-out's axis.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LineStops {
    origin: Point3,
    along: Vec3,
    stops: [Option<Stop>; 2],
}

/// The spans from the original part which this cut must leave intact.
/// Build them for one cut at a time with [`RunOut::limits`].
#[derive(Debug)]
pub struct RunLimits {
    from: f64,
    to: f64,
    tolerance: f64,
    lines: Vec<ProtectedLine>,
}

#[derive(Debug)]
struct ProtectedLine {
    origin: Point3,
    along: Vec3,
    stops: [Vec<Obstacle>; 2],
}

#[derive(Debug)]
struct Obstacle {
    probe: Point3,
    end: f64,
    keep: [f64; 2],
}

#[derive(Clone, Copy)]
enum Span {
    /// An uncertain straight edge must still limit a cut.
    Obstacle,
    /// Sharing a cut or proving an edge survived needs the whole curve.
    Certified,
}

/// An edge on the line in increasing order of distance along it. A rib may
/// rule the edge out as a [`straight_wedge`] without taking it off the line.
fn line_span(
    need: Span,
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    origin: Point3,
    along: Vec3,
    tol: f64,
) -> Result<Option<[f64; 2]>> {
    let (Some(a), Some(z)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
        return Ok(None);
    };
    let (u, v) = (vertex::point(b, a)? - origin, vertex::point(b, z)? - origin);
    if u == v || !(u.cross(along).length() <= tol && v.cross(along).length() <= tol) {
        return Ok(None);
    }
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    k.check_cancelled("run_out")?;
    let obstacle = matches!(need, Span::Obstacle);
    let own = edge::interval(b, e)?;
    // A straight carrier is straight on every trim. Otherwise the edge can
    // still be straight while its spline bends beyond the trim.
    let on_line = if straight_along(curve, origin, along, tol)? {
        true
    } else if matches!(curve.kind(), crate::curve::curve::CurveKind::BSpline(_))
        && curve.natural_interval() != own
    {
        match edge::create_trimmed_nurbs_curve(k, b, e)? {
            // Trimming can itself snap an end to a nearby knot. A shortened
            // part may guard a cut but cannot prove the whole edge straight.
            // A bend in it is still a bend of the edge.
            Some(part) => {
                let got = part.natural_interval();
                let covers = got.min() <= own.min() && got.max() >= own.max();
                ((covers || obstacle) && straight_along(&part, origin, along, tol)?)
                    || (obstacle && part.may_be_linear(k, tol)?)
            }
            // With no part to read, only a point off the line rules it out.
            None => {
                obstacle
                    && edge_midpoint(k, b, e)?
                        .is_none_or(|p| (p - origin).cross(along).length() <= tol)
            }
        }
    } else {
        obstacle && curve.may_be_linear(k, tol)?
    };
    if !on_line {
        return Ok(None);
    }
    let (a, z) = (u.dot(along), v.dot(along));
    Ok(Some([a.min(z), a.max(z)]))
}

/// The one solid this edge bounds, when the topology says which one.
/// Keep an uncertain span as an obstacle. A cavity's shell belongs to
/// the same material as the outside, even though its void is different.
fn material(b: &Brep, e: EdgeId) -> Result<Option<crate::topology::RegionId>> {
    let mut solid = None;
    for id in edge::regions(b, e, None)? {
        let Some(id) = id else {
            return Ok(None);
        };
        match b.region(id)?.is_void() {
            1 => {}
            0 if solid.is_none() && Some(id) != b.infinite_region() => solid = Some(id),
            _ => return Ok(None),
        }
    }
    Ok(solid)
}

/// The nearest unpicked span on either side of one run, if present.
#[derive(Clone, Copy)]
struct RunEnds {
    before: f64,
    after: f64,
    stops: [Option<Stop>; 2],
}

impl RunEnds {
    fn keep(&mut self, p: &RunOut, length: f64, [a, z]: [f64; 2]) {
        // At a virtual corner an unpicked edge may begin before the longer
        // pick ends. A cut that reaches it cannot take the pick and leave
        // the overlap sharp: stopped there, it no longer covers the pick
        // ([`RunOut::covers_picks`]).
        let overlaps = z > p.tolerance && a < length - p.tolerance;
        if z <= p.tolerance && z > self.before {
            self.before = z;
            self.stops[0] = Some(Stop {
                end: 0.,
                range: [p.from, z],
            });
        } else if (overlaps || a >= length - p.tolerance) && a < self.after {
            self.after = a;
            self.stops[1] = Some(Stop {
                end: if overlaps { a } else { length },
                range: [a, p.to],
            });
        }
    }

    /// Extend the cut to every pick between those spans.
    fn include(&mut self, [a, z]: [f64; 2]) -> bool {
        let mid = 0.5 * (a + z);
        if !(self.before < mid && mid < self.after) {
            return false;
        }
        if let Some(stop) = &mut self.stops[0] {
            stop.end = stop.end.min(a);
        }
        if let Some(stop) = &mut self.stops[1] {
            stop.end = stop.end.max(z);
        }
        true
    }
}

/// A bore or rib can split one straight edge into several. Find the first
/// unpicked span on either side, then all picks between them. Those picks
/// carry one section ([`one_prism`]), in either direction and any pick order.
fn bound_run(
    k: &Kernel,
    b: &Brep,
    wedges: &[StraightWedge],
    w: &StraightWedge,
    p: &mut RunOut,
) -> Result<()> {
    let length = (w.end - w.start).length();
    let along = p.x.cross(p.y);
    let own = material(b, w.edge)?;
    let apart = |e: EdgeId| -> Result<bool> {
        Ok(matches!((own, material(b, e)?), (Some(l), Some(r)) if l != r))
    };
    let on_line = |need, e| line_span(need, k, b, e, p.origin, along, p.tolerance);
    let mut ends = RunEnds {
        before: p.from,
        after: p.to,
        stops: [None, None],
    };
    // A loose solid cannot split a through selection. Only a fill
    // could weld it on. Keep the shorter limits too for that case.
    let mut short = p.concave.then_some(ends);
    for &e in b.edge_list() {
        if e == w.edge {
            continue;
        }
        let Some(span) = on_line(Span::Obstacle, e)? else {
            continue;
        };
        if !apart(e)? {
            if wedges.iter().any(|q| q.edge == e) {
                continue;
            }
            ends.keep(p, length, span);
        }
        if let Some(other) = short.as_mut() {
            other.keep(p, length, span);
        }
    }
    let mut earlier = true;
    for q in wedges {
        if q.edge == w.edge {
            earlier = false;
            continue;
        }
        let Some(span) = on_line(Span::Certified, q.edge)? else {
            continue;
        };
        if apart(q.edge)? {
            continue;
        }
        if ends.include(span) {
            p.shared |= earlier;
            let ([from, to], [a, z]) = (p.run, span);
            p.run = [from.min(a), to.max(z)];
        }
        if let Some(other) = short.as_mut() {
            other.include(span);
        }
    }
    p.stops = ends.stops;
    p.loose_stops = short.map(|s| s.stops).filter(|stops| *stops != p.stops);
    Ok(())
}

impl RunOut {
    fn line_stops(&self) -> LineStops {
        LineStops {
            origin: self.origin,
            along: self.x.cross(self.y),
            stops: self.stops,
        }
    }

    fn protected_lines(&self) -> impl Iterator<Item = LineStops> + '_ {
        std::iter::once(self.line_stops())
            .chain(self.strip_stops.iter().flatten().copied())
            .filter(|line| line.stops.iter().any(Option::is_some))
    }

    /// The two picks on a strip need not run in the same direction. Put
    /// their limits in the frame of the corner's prism. It has to carry
    /// both ([`RunOut::covers_picks`]), so an unpicked span past the longer
    /// pick stops it at that pick's end, whichever line it is on.
    fn limit_to_strip(&mut self, edges: [&StraightWedge; 2], runs: [&Self; 2]) {
        let along = self.x.cross(self.y);
        let at = |p: Point3| (p - self.origin).dot(along);
        let [mut from, mut to] = self.picks;
        for t in edges.iter().flat_map(|w| [at(w.start), at(w.end)]) {
            (from, to) = (from.min(t), to.max(t));
        }
        let tolerance = self.tolerance;
        let limited = |mut line: LineStops| {
            let place = |t: f64| at(line.origin) + line.along.dot(along) * t;
            // Each stop's end, and the near end of the span it is for.
            let [before, after] = line.stops;
            let mut ends = [
                before.map(|s| (s, place(s.end), place(s.range[1]))),
                after.map(|s| (s, place(s.end), place(s.range[0]))),
            ];
            if line.along.dot(along) < 0. {
                ends.reverse();
            }
            let [before, after] = ends;
            line.stops = [
                before.map(|(s, end, near)| Stop {
                    end: if near <= from + tolerance { from } else { end },
                    ..s
                }),
                after.map(|(s, end, near)| Stop {
                    end: if near >= to - tolerance { to } else { end },
                    ..s
                }),
            ];
            line
        };
        self.stops = limited(self.line_stops()).stops;
        self.strip_stops = Some(runs.map(|run| limited(run.line_stops())));
        self.picks = [from, to];
    }

    /// Whether the run ends at the edge's start, and at its end, in the plane square to the
    /// edge there ([`RunOut::from`] or [`RunOut::to`] is that end): a face of the edge goes on
    /// past it ([`faces_go_on_past_ends`]), so the prism's flat face there is the blend's end.
    /// Not at the ends of [`plan_to_square_ends`] and [`plan_chamfer_through_walls`], square to
    /// the edge too: they lie in the planes of the part's own faces there.
    #[must_use]
    pub fn makes_end_face(&self) -> [bool; 2] {
        self.makes_end_face
    }

    /// Whether the prism over `[from, to]` takes every pick it is for. Which
    /// stops limit it depends on what the picked piece reaches
    /// ([`RunLimits::extent_for`]), so only the caller can tell.
    #[must_use]
    pub fn covers_picks(&self, [from, to]: [f64; 2]) -> bool {
        let [a, z] = self.picks;
        from <= a + self.tolerance && to >= z - self.tolerance
    }

    /// Whether a straight edge could be lost to this run.
    #[must_use]
    pub fn has_stops(&self) -> bool {
        self.protected_lines().next().is_some()
    }

    /// The same run with the edges of loose solids on its line as stops
    /// too: for a fill whose through run was built and welds such a solid.
    /// Where such an edge overlaps the pick it no longer covers it
    /// ([`RunOut::covers_picks`]). `None` where no such edge changes its
    /// stops, and for a run already stopped so.
    #[must_use]
    pub fn short_of_loose(&self) -> Option<Self> {
        self.loose_stops.map(|stops| Self {
            stops,
            loose_stops: None,
            shared: false,
            ..*self
        })
    }

    /// The section's interior point carried to the plane at `end` along the
    /// edge. On a stopped run this identifies the flat face the prism made.
    #[must_use]
    pub fn end_point(&self, end: f64) -> Point3 {
        let along = self.x.cross(self.y);
        let mid = (self.inside - self.origin).dot(along);
        self.inside + along * (end - mid)
    }

    /// Unpicked edges on the same solid bound the group sharing a cut.
    /// A pick past such an edge has its own cut. On the body used for
    /// planning, find every span beyond those stops, including any
    /// on loose pieces, so the result can be checked against them.
    ///
    /// # Errors
    /// Errors reading the edges or a missing span on the supplied part.
    pub fn limits(&self, k: &Kernel, b: &Brep) -> Result<RunLimits> {
        let mut lines = Vec::new();
        for line in self.protected_lines() {
            let mut stops = [Vec::new(), Vec::new()];
            for &e in b.edge_list() {
                let Some([a, z]) = line_span(
                    Span::Obstacle,
                    k,
                    b,
                    e,
                    line.origin,
                    line.along,
                    self.tolerance,
                )?
                else {
                    continue;
                };
                for (spans, stop) in stops.iter_mut().zip(line.stops) {
                    let Some(Stop { end, range: [u, v] }) = stop else {
                        continue;
                    };
                    if a >= u && z <= v {
                        if let Some(probe) = edge_midpoint(k, b, e)? {
                            spans.push(Obstacle {
                                probe,
                                end,
                                keep: [a, z],
                            });
                        }
                    }
                }
            }
            if stops
                .iter()
                .zip(line.stops)
                .any(|(s, stop)| stop.is_some() && s.is_empty())
            {
                return Err(SolidError::invalid_input(
                    "run_out",
                    "missing protected span",
                ));
            }
            lines.push(ProtectedLine {
                origin: line.origin,
                along: line.along,
                stops,
            });
        }
        Ok(RunLimits {
            from: self.from,
            to: self.to,
            tolerance: self.tolerance,
            lines,
        })
    }
}

impl RunLimits {
    /// Limit a side only when the picked component reaches a span
    /// beyond it. An opening may have split the material in two.
    ///
    /// # Errors
    /// The caller's errors classifying the protected spans.
    pub fn extent_for<E>(
        &self,
        mut reaches: impl FnMut(Point3) -> std::result::Result<bool, E>,
    ) -> std::result::Result<[f64; 2], E> {
        let (mut from, mut to) = (self.from, self.to);
        for line in &self.lines {
            let [before, after] = &line.stops;
            for stop in before {
                if reaches(stop.probe)? {
                    from = from.max(stop.end);
                    break;
                }
            }
            for stop in after {
                if reaches(stop.probe)? {
                    to = to.min(stop.end);
                    break;
                }
            }
        }
        Ok([from, to])
    }

    /// Keep each protected span as it was immediately before this cut.
    /// A neighbouring mitre can already have trimmed its far end. For
    /// curves that only sampled as straight, require the same definition.
    ///
    /// # Errors
    /// The kernel's errors reading the two bodies.
    pub fn preserves_stops(&self, k: &Kernel, original: &Brep, b: &Brep) -> Result<bool> {
        for line in &self.lines {
            if !line.preserved(k, original, b, self.tolerance)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

impl ProtectedLine {
    fn preserved(&self, k: &Kernel, original: &Brep, b: &Brep, tolerance: f64) -> Result<bool> {
        let span =
            |need, body: &Brep, e| line_span(need, k, body, e, self.origin, self.along, tolerance);
        let mut spans = Vec::new();
        for &e in b.edge_list() {
            if let Some(extent) = span(Span::Certified, b, e)? {
                spans.push(extent);
            }
        }
        // A cut may insert a vertex but must not open a gap. Only
        // the original ends get the tolerance.
        spans.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]));
        let covered = |u: f64, v: f64| {
            let mut through = u;
            for &[a, z] in &spans {
                if a > through {
                    break;
                }
                if z >= v {
                    return true;
                }
                through = through.max(z);
            }
            false
        };
        'edge: for &e in original.edge_list() {
            let Some([a, z]) = span(Span::Obstacle, original, e)? else {
                continue;
            };
            for stop in self.stops.iter().flatten() {
                let [u, v] = stop.keep;
                if z <= u || a >= v {
                    continue;
                }
                let Some(curve) = edge::curve(original, e)? else {
                    return Ok(false);
                };
                if span(Span::Certified, original, e)?.is_some() {
                    // Keep even a piece lying wholly in an end's tolerance zone.
                    let (lo, hi) = (a.max(u + tolerance), z.min(v - tolerance));
                    let kept = if lo < hi {
                        covered(lo, hi)
                    } else {
                        covered(a.max(u), z.min(v))
                    };
                    if !kept {
                        return Ok(false);
                    }
                } else {
                    let interval = edge::interval(original, e)?;
                    for &other in b.edge_list() {
                        k.check_cancelled("run_out")?;
                        if edge::curve(b, other)?.is_some_and(|c| curve.same_definition(c))
                            && edge::interval(b, other)? == interval
                        {
                            continue 'edge;
                        }
                    }
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

/// Whether two wedges blended `d` carry one prism: their edges lie on one line (`apart` the
/// lines' distance), between faces in the same two planes, at one size.
fn one_prism([a, c]: [&StraightWedge; 2], d: [f64; 2], apart: f64, tolerance: f64) -> bool {
    let same = |u: Vec3, v: Vec3| (u - v).length() <= ONE_PRISM_ANGLE;
    let [m, n] = [a.normals, c.normals];
    apart <= tolerance
        && a.along.cross(c.along).length() <= ONE_PRISM_ANGLE
        && a.concave == c.concave
        && (d[0] - d[1]).abs() <= tolerance
        && ((same(m[0], n[0]) && same(m[1], n[1])) || (same(m[0], n[1]) && same(m[1], n[0])))
}

/// The most two unit directions may differ by for [`one_prism`] to take them as one.
const ONE_PRISM_ANGLE: f64 = 1e-9;

/// [`plan`] for one wedge `w`, `d` the distance or radius, `size` the part's.
pub(crate) fn one(
    w: &StraightWedge,
    kind: RunOutKind,
    d: f64,
    size: f64,
    tolerance: f64,
) -> Option<RunOut> {
    if !(d > 0.0 && d.is_finite()) {
        return None;
    }
    // the frame: x into one face, y square to it on the other face's side, x × y along the
    // edge, so the section runs counterclockwise in it: the face whose direction in turns
    // counterclockwise about the edge into the other's is taken first
    let [i0, i1] = if w.along.dot(w.into[0].cross(w.into[1])) < 0.0 {
        [w.into[1], w.into[0]]
    } else {
        w.into
    };
    let y = w.along.cross(i0);
    // the direction into the second face, in the frame
    let (c, s) = (i1.dot(i0), i1.dot(y));
    let bisector = i0 + i1;
    let bis_len = bisector.length();
    if !(bis_len > 0.0 && bis_len.is_finite()) {
        return None;
    }
    let bisector = bisector * (1.0 / bis_len);
    // the section, how far along the bisector from the edge the blend's face lies, and how far
    // the section reaches from the edge along each face
    let (section, face_at, reach) = match kind {
        RunOutKind::Chamfer => {
            let section = RunOutSection::Triangle([[0.0, 0.0], [d, 0.0], [d * c, d * s]]);
            // the chamfer's line between the two contact points crosses the bisector at its
            // middle
            (section, ((i0 + i1) * (d / 2.0)).length(), d)
        }
        RunOutKind::Round => {
            // half the angle between the faces: the angle between the directions in
            let half = 0.5 * det::acos(c.clamp(-1.0, 1.0));
            let (sin_h, tan_h) = (det::sin(half), det::tan(half));
            if !(sin_h > 1e-9 && tan_h > 1e-9) {
                return None;
            }
            let t = d / tan_h;
            let centre_at = d / sin_h;
            let centre = [centre_at * bisector.dot(i0), centre_at * bisector.dot(y)];
            let (t0, t1) = ([t, 0.0], [t * c, t * s]);
            let angle = |p: [f64; 2]| det::atan2(p[1] - centre[1], p[0] - centre[0]);
            let start = angle(t0);
            // the arc between the contact points that faces the edge: the shorter one, its
            // angle that between the faces' normals
            let mut sweep = angle(t1) - start;
            if sweep > std::f64::consts::PI {
                sweep -= std::f64::consts::TAU;
            } else if sweep < -std::f64::consts::PI {
                sweep += std::f64::consts::TAU;
            }
            // the strip behind the faces: square to each face, away from the wedge between
            // them
            let h = t * 0.1;
            let (m0, m1) = ([0.0, -h], [-s * h, c * h]);
            let behind = [
                [t1[0] + m1[0], t1[1] + m1[1]],
                [m0[0] + m1[0], m0[1] + m1[1]],
                [t0[0] + m0[0], t0[1] + m0[1]],
            ];
            let section = RunOutSection::Round {
                t0,
                t1,
                centre,
                radius: d,
                start,
                sweep,
                behind,
            };
            (section, centre_at - d, t)
        }
    };
    if !(reach.is_finite() && face_at.is_finite() && face_at > 0.0) {
        return None;
    }
    let length = (w.end - w.start).length();
    let past = size + length + reach;
    let mid = (w.start + w.end) * 0.5;
    Some(RunOut {
        origin: w.start,
        x: i0,
        y,
        section,
        from: -past,
        to: length + past,
        makes_end_face: [false; 2],
        stops: [None, None],
        strip_stops: None,
        loose_stops: None,
        round_pick: None,
        picks: [0., length],
        run: [0., length],
        shared: false,
        inside: mid + bisector * (face_at / 2.0),
        face_point: mid + bisector * face_at,
        concave: w.concave,
        backs: [mid + i0 * (reach * 0.01), mid + i1 * (reach * 0.01)],
        reach,
        bands: [Some(reach); 2],
        tolerance,
        cut_together: false,
        takes: None,
        pick_ends: [None; 2],
        on_end: tolerance,
        about: None,
        wall: None,
        side: None,
    })
}

/// Whether the run-out is the blend `w` asks for: a face at one of the edge's ends that is not
/// one of its two faces is curved (the narrow round or cove the blend is wider than), and each
/// of the edge's two faces holds the blend's contact line, `reach` in from the edge, along the
/// edge from `reach` past its start to `reach` before its end (from its middle on an edge
/// shorter than twice that): the blend's band lies on the edge's own faces, and only what its
/// ends meet is too narrow for it. The contact line is tested whole ([`holds_contact_line`]):
/// no point of it is sampled. A face narrower than the band is the blend executives'
/// refusal to give, with the largest size that fits; an edge ending on flat faces only is
/// theirs to settle, except, with `narrow_counts` ([`plan_past_narrow_ends`]), a flat end face
/// narrower than the band that turns into a curved face ([`narrow_end_into_curve`]): the band
/// runs past that face onto the curved one, as it would at a curved end.
fn fits(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    reach: f64,
    tolerance: f64,
    narrow_counts: bool,
) -> Result<bool> {
    Ok((narrow_counts || ends_curved(k, b, w, tolerance)?)
        && band_on_its_faces(k, b, w, reach, tolerance, &[])?)
}

/// For each end of the convex edge `w` (its start, its end), whether a face of the edge goes on
/// past that end across the edge's line. It does where the face's other edge at that vertex
/// leaves the vertex back along the edge (within [`TANGENT`] of the edge's own direction from
/// the vertex: the two meet in a cusp) and bends off the edge's line to the side the face does
/// not lie on beside the edge: by its curvature at the vertex ([`leaving_bend`]) it is more
/// than `tolerance` off the line one `reach` on. Beside the edge the face lies on its own side
/// of the edge's line alone, so the sliver between the two edges is not the face's and the
/// face lies beyond the other edge: its corner at the vertex is a whole turn less that sliver,
/// and it holds the edge's line past the vertex with both sides of it.
///
/// The edge ends there although its face does not: the edge's other face has left it and turned
/// back beside it (a post touching the wall along a line, the air between the two walls closing
/// to a point at the end). [`straight_wedge`] reads the knife edge between those two walls as
/// tangent, not concave, yet the part does not fall away past such an end: it stands solid
/// under the face, and the section carried on would cut a groove in it along the edge's line
/// that no blend of the edge takes (tangency-labs/solidcore#3795). The blend ends at that
/// vertex instead, in the plane square to its edge ([`RunOut::makes_end_face`]), as the blend
/// corner's End does where a rail never reaches its side edge and that edge is nearest the rail
/// at the vertex. It is the vertex's event: neither the blend's size nor what lies in the face
/// past the vertex changes it. An other edge with no curvature there, or none within the
/// tolerance, decides nothing, and the end is carried on as before.
fn faces_go_on_past_ends(
    k: &Kernel,
    b: &Brep,
    w: &StraightWedge,
    reach: f64,
    tolerance: f64,
) -> Result<[bool; 2]> {
    let mut goes_on = [false; 2];
    // the way the edge leaves its start and its end
    let leaves = [w.along, w.along * -1.0];
    for ((held, v), leave) in goes_on.iter_mut().zip(w.vertices).zip(leaves) {
        for other in vertex::edges(b, v, None)? {
            if other == w.edge {
                continue;
            }
            let Some(out) = leaving_tangent(k, b, other, v)? else {
                continue;
            };
            if out.dot(leave) < TANGENT {
                continue;
            }
            let Some(bend) = leaving_bend(k, b, other, v)? else {
                continue;
            };
            let faces = edge::faces(b, other, None)?;
            for (face, into) in w.faces.iter().zip(&w.into) {
                // how far into the face from the edge's line the other edge is, one reach on
                let off = 0.5 * bend.dot(*into) * reach * reach;
                if faces.contains(face) && off < -tolerance {
                    *held = true;
                }
            }
        }
    }
    Ok(goes_on)
}

/// The curvature vector of `e` at its end on `v`: square to its tangent there, towards its
/// centre of curvature, as long as its curvature. `None` where the edge has no curve or its
/// derivative there vanishes.
pub(crate) fn leaving_bend(k: &Kernel, b: &Brep, e: EdgeId, v: VertexId) -> Result<Option<Vec3>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let interval = edge::interval(b, e)?;
    let at_start = edge::start_vertex(b, e)? == Some(v);
    let t = if at_start {
        interval.min()
    } else {
        interval.max()
    };
    // on the edge's own side of a knot at its end: from the start the span that begins there
    let derivatives = curve.evaluate(k, t, 2, at_start, true)?;
    let (Some(&d1), Some(&d2)) = (derivatives.get(1), derivatives.get(2)) else {
        return Ok(None);
    };
    let len = d1.length();
    if !(len > EFF_ZERO && len.is_finite()) {
        return Ok(None);
    }
    let speed = len * len;
    let across = d2 - d1 * (d2.dot(d1) / speed);
    Ok(Some(across * (1.0 / speed)))
}

/// A face at one of the edge's ends, other than its two supports, is curved.
/// The caller has already checked narrow planar ends for the requested blend kind.
fn ends_curved(k: &Kernel, b: &mut Brep, w: &StraightWedge, tolerance: f64) -> Result<bool> {
    for v in w.vertices {
        for f in vertex::faces(b, v)? {
            if !w.faces.contains(&f) && plane_normal(k, b, f, tolerance)?.is_none() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// [`fits`]' second test: no other edge goes on from `w` tangentially at its ends, and each of
/// its two faces holds the blend's contact line `reach` in from the edge
/// ([`holds_contact_line`]).
fn band_on_its_faces(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    reach: f64,
    tolerance: f64,
    skip: &[FaceId],
) -> Result<bool> {
    band_on_its_faces_impl(k, b, w, reach, tolerance, skip, false)
}

/// [`band_on_its_faces`], optionally allowing a chamfer beside a swallowed strip to run past a
/// narrow convex side face onto a flat face beyond it ([`chamfer_lands_past_convex_side`]).
fn band_on_its_faces_impl(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    reach: f64,
    tolerance: f64,
    skip: &[FaceId],
    allow_past_convex_chamfer: bool,
) -> Result<bool> {
    // an edge another edge goes on from tangentially (the section of an earlier round running
    // out along a face of it) is not one a narrow round or cove cuts across: the prism would
    // cross that round in a crease, so it is the executives' to settle or refuse
    for (v, on) in w.vertices.into_iter().zip([w.along * -1.0, w.along]) {
        for other in vertex::edges(b, v, None)? {
            if other == w.edge {
                continue;
            }
            if let Some(out) = leaving_tangent(k, b, other, v)? {
                if out.dot(on) >= TANGENT {
                    return Ok(false);
                }
            }
        }
    }
    let length = (w.end - w.start).length();
    let inset = reach.min(length * 0.5);
    let [f0, f1] = w.faces;
    let [i0, i1] = w.into;
    for (face, into, other_into) in [(f0, i0, i1), (f1, i1, i0)] {
        if skip.contains(&face) {
            continue;
        }
        if holds_contact_line(
            k,
            b,
            w,
            face,
            into,
            [inset, length - inset],
            reach,
            tolerance,
        )? {
            continue;
        }
        if allow_past_convex_chamfer
            && chamfer_lands_past_convex_side(
                k,
                b,
                w,
                (face, into, other_into),
                reach,
                inset,
                length,
                tolerance,
            )?
        {
            continue;
        }
        return Ok(false);
    }
    Ok(true)
}

/// Whether `w`'s symmetric chamfer of distance `reach` crosses a narrow flat face `face` (into it
/// along `into`, with `other_into` into `w`'s other face) over a straight parallel convex far edge
/// (and, if needed, further such narrow convex faces) and lands cleanly on a flat face beyond it
/// within the chamfer hypotenuse.
///
/// Never crosses a concave far edge (which would groove into a wall) or a face with inner loops.
#[allow(clippy::too_many_arguments)]
fn chamfer_lands_past_convex_side(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    (face, into, other_into): (FaceId, Vec3, Vec3),
    reach: f64,
    inset: f64,
    length: f64,
    tolerance: f64,
) -> Result<bool> {
    const MAX_CONVEX_STEPS: usize = 8;
    let e1 = into;
    let e2 = w.along.cross(e1);
    let to_2d = |v: Vec3| Vec2::new(v.dot(e1), v.dot(e2));
    let p_side = Vec2::new(reach, 0.0);
    let p_other = to_2d(other_into) * reach;
    let ab = p_side - p_other;
    let bis = to_2d(into + other_into);
    let bis_len = det::hypot(bis.x, bis.y);
    if !(bis_len > 1e-9 && bis_len.is_finite()) {
        return Ok(false);
    }
    let bis = bis * (1.0 / bis_len);
    let hyp_offset = p_side.x * bis.x + p_side.y * bis.y;
    let p0 = w.start + w.along * inset;
    let p1 = w.start + w.along * (length - inset);
    let cross2 = |u: Vec2, v: Vec2| u.x * v.y - u.y * v.x;

    let mut curr_w = *w;
    let mut curr_face = face;
    let mut curr_into = into;
    let mut visited = Vec::new();

    for _ in 0..MAX_CONVEX_STEPS {
        visited.push(curr_face);
        if face_get_boundary_loops(b, curr_face)?.edge_counts.len() != 1 {
            return Ok(false);
        }
        let Some((far, _width)) = far_side(k, b, &curr_w, curr_face, curr_into, tolerance)? else {
            return Ok(false);
        };
        if far.concave {
            return Ok(false);
        }
        let (beyond, beyond_into) = match far.faces {
            [f, g] if f == curr_face => (g, far.into[1]),
            [g, f] if f == curr_face => (g, far.into[0]),
            _ => return Ok(false),
        };
        if visited.contains(&beyond) || w.faces.contains(&beyond) {
            return Ok(false);
        }
        let e = to_2d(far.start - w.start);
        if e.x * bis.x + e.y * bis.y >= hyp_offset - tolerance {
            return Ok(false);
        }
        let dir = to_2d(beyond_into);
        let denom = cross2(dir, ab);
        if denom.abs() <= 1e-9 * reach {
            return Ok(false);
        }
        let ae = p_other - e;
        let s = cross2(ae, ab) / denom;
        let t = cross2(ae, dir) / denom;
        if !(s > tolerance && t > tolerance / reach && t < 1.0 - tolerance / reach) {
            return Ok(false);
        }
        let u0 = (p0 - far.start).dot(far.along);
        let u1 = (p1 - far.start).dot(far.along);
        let along = [u0.min(u1), u0.max(u1)];
        if holds_contact_line(k, b, &far, beyond, beyond_into, along, s, tolerance)? {
            return Ok(true);
        }
        curr_w = far;
        curr_face = beyond;
        curr_into = beyond_into;
    }
    Ok(false)
}

/// Whether the planar `face` of `w` holds the whole contact line `reach` in from the edge along
/// `into` (the unit direction into the face, square to the edge), from `along[0]` to `along[1]`
/// along the edge: read in the face's own plane, in the frame of the edge's start, the edge's
/// direction and `into`, the face's region (its loops read exactly,
/// [`crate::prism::sheet::planar_face_regions`]) holds both ends of the line and no loop of it
/// comes within half the tolerance of the line ([`segment_in_region`]), the line taken `tolerance` nearer
/// the edge so that a face exactly as wide as the band holds it; on an edge no longer than twice
/// `reach` the line is one point, found on the face ([`point_on_face`]). A face that holds no region of
/// the frame's plane, a hold that is not decided, or a region the read refuses (an edge not
/// read exactly in the plane) holds no contact line.
///
/// # Errors
/// The kernel's errors from the topology walk.
#[allow(clippy::too_many_arguments)]
pub(super) fn holds_contact_line(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    face: FaceId,
    into: Vec3,
    along: [f64; 2],
    reach: f64,
    tolerance: f64,
) -> Result<bool> {
    // an edge no longer than twice the reach: the line is the one point at its middle
    if along[1] - along[0] <= tolerance {
        let p = w.start + w.along * along[0] + into * reach;
        return Ok(point_on_face(k, b, face, p, tolerance)?.is_some());
    }
    let Some(regions) = regions_from_edge(k, b, w, face, into, tolerance)? else {
        return Ok(false);
    };
    // the line taken `tolerance` in from the face's far side, as far as the points of the plan
    // are found within: a band as wide as its face (its contact line on the face's far edge)
    // fits, as a point on that edge is on the face; an opening wider than that crosses it; a loop
    // within half that of the line meets it
    let y = (reach - tolerance).max(0.0);
    let (a, z) = (Vec2::new(along[0], y), Vec2::new(along[1], y));
    Ok(regions
        .iter()
        .any(|r| segment_in_region(r, a, z, tolerance / 2.0) == Some(true)))
}

/// The loops of a flat face that come into a rectangle of its plane ([`loops_in_box`]).
pub(super) struct InBox {
    /// Whether an outer loop does.
    pub outer: bool,
    /// The bounds of each hole's loop that does: its control points' least and greatest.
    pub holes: Vec<(Vec2, Vec2)>,
}

/// The loops of the planar `face` that come within half the tolerance of the rectangle from
/// `low` to `high`, read in the face's own plane in the frame of `w`'s edge start, the edge's
/// direction and `into`, as [`holds_contact_line`] reads it. `None` where the face holds a loop
/// that is not read exactly in that plane, or where one is not decided.
///
/// # Errors
/// The kernel's errors from the topology walk.
#[allow(clippy::too_many_arguments)]
pub(super) fn loops_in_box(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    face: FaceId,
    into: Vec3,
    low: Vec2,
    high: Vec2,
    tolerance: f64,
) -> Result<Option<InBox>> {
    let frame = Frame {
        origin: [w.start.x, w.start.y, w.start.z],
        x_axis: [w.along.x, w.along.y, w.along.z],
        y_axis: [into.x, into.y, into.z],
    };
    let regions = match planar_face_regions(k, b, &frame, tolerance, |f, _| Ok(f == face)) {
        Ok(read) => read.regions,
        Err(SolidError::Unsupported { .. }) => return Ok(None),
        Err(e) => return Err(e),
    };
    if regions.is_empty() {
        return Ok(None);
    }
    let near = tolerance / 2.0;
    let (low, high) = (low - Vec2::new(near, near), high + Vec2::new(near, near));
    let mut met = InBox {
        outer: false,
        holes: Vec::new(),
    };
    for region in &regions {
        for (hole, l) in
            std::iter::once((false, &region.outer)).chain(region.holes.iter().map(|h| (true, h)))
        {
            let mut comes_in = false;
            let mut least = Vec2::new(f64::INFINITY, f64::INFINITY);
            let mut most = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
            for s in &l.segs {
                let Some(spans) = s.spans() else {
                    return Ok(None);
                };
                for span in spans {
                    for p in span.iter().map(|&q| point_of(q)) {
                        least = Vec2::new(least.x.min(p.x), least.y.min(p.y));
                        most = Vec2::new(most.x.max(p.x), most.y.max(p.y));
                    }
                    if !comes_in {
                        let Some(clear) = clear_of_box(span, low, high) else {
                            return Ok(None);
                        };
                        comes_in = !clear;
                    }
                }
            }
            if comes_in {
                if hole {
                    met.holes.push((least, most));
                } else {
                    met.outer = true;
                }
            }
        }
    }
    Ok(Some(met))
}

/// Whether the rational Bézier `span` stays out of the rectangle from `low` to `high`: split
/// until each piece's control points (which hold the piece, its weights being positive) lie all
/// past one side of the rectangle, or an end of a piece (a point of the span) lies in it. None
/// for a weight that is not positive and finite, or a piece still undecided after
/// [`SPLIT_DEPTH`] halvings.
fn clear_of_box(span: Vec<H2>, low: Vec2, high: Vec2) -> Option<bool> {
    let mut todo = vec![(span, 0u32)];
    while let Some((c, depth)) = todo.pop() {
        if c.iter()
            .any(|q| !(q[2] > 0.0 && q.iter().all(|x| x.is_finite())))
        {
            return None;
        }
        let pts: Vec<Vec2> = c.iter().map(|&q| point_of(q)).collect();
        if pts.iter().all(|p| p.x < low.x)
            || pts.iter().all(|p| p.x > high.x)
            || pts.iter().all(|p| p.y < low.y)
            || pts.iter().all(|p| p.y > high.y)
        {
            continue;
        }
        if pts
            .first()
            .into_iter()
            .chain(pts.last())
            .any(|p| p.x >= low.x && p.x <= high.x && p.y >= low.y && p.y <= high.y)
        {
            return Some(false);
        }
        if depth >= SPLIT_DEPTH {
            return None;
        }
        let (l, r) = halves(&c);
        todo.push((l, depth + 1));
        todo.push((r, depth + 1));
    }
    Some(true)
}

/// Whether the segment from `a` to `b` lies wholly in `region`: both ends held by it
/// ([`crate::prism::profile::Loop2::holds`]) and no segment of its loops within `near` of it ([`clear_of_line`]). None
/// where a hold or a segment cannot be decided, or `near` is not positive.
fn segment_in_region(region: &Region2, a: Vec2, b: Vec2, near: f64) -> Option<bool> {
    if !(near.is_finite() && near > 0.0) {
        return None;
    }
    let held = |p: Vec2| -> Option<bool> {
        let mut inside = region.outer.holds(p)?;
        for h in &region.holes {
            inside = inside && !h.holds(p)?;
        }
        Some(inside)
    };
    if !(held(a)? && held(b)?) {
        return Some(false);
    }
    for l in std::iter::once(&region.outer).chain(&region.holes) {
        for s in &l.segs {
            for span in s.spans()? {
                if !clear_of_line(span, a, b, near)? {
                    return Some(false);
                }
            }
        }
    }
    Some(true)
}

/// The most halvings [`clear_of_line`] makes of one span before calling it undecided.
const SPLIT_DEPTH: u32 = 60;

/// Whether the rational Bézier `span` stays farther than `near` from the segment `a`..`b`: split
/// until each piece's control points (which hold the piece, its weights being positive) lie all
/// more than `near` to one side of the segment's line or past one of its ends, or the piece is
/// no bigger than `near` while not so placed (it meets the segment). None for a weight that is
/// not positive and finite, a segment of no length, or a piece still undecided after
/// [`SPLIT_DEPTH`] halvings.
fn clear_of_line(span: Vec<H2>, a: Vec2, b: Vec2, near: f64) -> Option<bool> {
    let d = b - a;
    let len = (d.x * d.x + d.y * d.y).sqrt();
    if !(len.is_finite() && len > 0.0) {
        return None;
    }
    let (u, n) = (d * (1.0 / len), Vec2::new(-d.y / len, d.x / len));
    let mut todo = vec![(span, 0u32)];
    while let Some((c, depth)) = todo.pop() {
        if c.iter()
            .any(|q| !(q[2] > 0.0 && q.iter().all(|x| x.is_finite())))
        {
            return None;
        }
        let pts: Vec<Vec2> = c.iter().map(|&q| point_of(q) - a).collect();
        let side: Vec<f64> = pts.iter().map(|p| p.x * n.x + p.y * n.y).collect();
        let along: Vec<f64> = pts.iter().map(|p| p.x * u.x + p.y * u.y).collect();
        let all = |v: &[f64], f: &dyn Fn(f64) -> bool| v.iter().all(|&x| f(x));
        if all(&side, &|x| x > near)
            || all(&side, &|x| x < -near)
            || all(&along, &|x| x < -near)
            || all(&along, &|x| x > len + near)
        {
            continue;
        }
        let spread = |v: &[f64]| {
            v.iter().fold(f64::NEG_INFINITY, |m, &x| m.max(x))
                - v.iter().fold(f64::INFINITY, |m, &x| m.min(x))
        };
        if spread(&side).max(spread(&along)) <= near {
            return Some(false);
        }
        if depth >= SPLIT_DEPTH {
            return None;
        }
        let (l, r) = halves(&c);
        todo.push((l, depth + 1));
        todo.push((r, depth + 1));
    }
    Some(true)
}

/// A side of the inside corner runs across a flat end wall and on around
/// a tangent bend. The rail is parallel to the picked edge, so its setback
/// is the projection onto `into`, even when the wall cuts the edge obliquely.
/// Past the seam a single planar cap would leave the rib and side disconnected.
/// Require the continuation on the same support, at the actual end of this
/// side, so an unrelated curved neighbour of the wall cannot trigger a fill.
fn round_crosses_seam(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    reach: f64,
    tolerance: f64,
) -> Result<bool> {
    if !w.concave {
        return Ok(false);
    }
    for (v, at) in w.vertices.into_iter().zip([w.start, w.end]) {
        for side in vertex::edges(b, v, None)? {
            if side == w.edge || edge::is_closed(b, side)? {
                continue;
            }
            let faces = edge::faces(b, side, None)?;
            let Some((_, into)) = w
                .faces
                .into_iter()
                .zip(w.into)
                .find(|(f, _)| faces.contains(f))
            else {
                continue;
            };
            let far = if edge::start_vertex(b, side)? == Some(v) {
                edge::end_vertex(b, side)?
            } else {
                edge::start_vertex(b, side)?
            };
            let Some(far) = far else { continue };
            let width = (vertex::point(b, far)? - at).dot(into);
            if width <= tolerance || width + tolerance >= reach {
                continue;
            }
            let Some(&wall) = faces.iter().find(|f| !w.faces.contains(f)) else {
                continue;
            };
            let Some(normal) = plane_normal(k, b, wall, tolerance)? else {
                continue;
            };
            // A square end can keep its cap on the plane, even when it
            // touches another round. Only an oblique side leaves that plane
            // when the rail crosses the straight seam of the end wall.
            if normal.dot(into).abs() <= IN_PLANE {
                continue;
            }
            // At a three-edge vertex the remaining face meets both the
            // wall (along the seam) and the support (along the next side).
            let incident = vertex::edges(b, far, None)?;
            if incident.len() != 3 {
                continue;
            }
            for seam in incident {
                if seam == side {
                    continue;
                }
                let pair = edge::faces(b, seam, None)?;
                if !pair.contains(&wall) {
                    continue;
                }
                let Some(&bend) = pair.iter().find(|&&f| f != wall) else {
                    continue;
                };
                let Some(curve) = edge::curve(b, seam)? else {
                    continue;
                };
                if crate::blend::fillet_executive::session::straight_seam(
                    k,
                    curve,
                    &edge::interval(b, seam)?,
                    tolerance,
                )?
                .is_some()
                    && plane_normal(k, b, bend, tolerance)?.is_none()
                    && crate::blend::fillet_solver::p1::test_manifold_tangent_rollover(
                        k,
                        b,
                        seam,
                        det::acos(TANGENT),
                    )?
                    .0
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Whether a hole, a pocket, a boss or a rib stands in the band of the round of `radius` along
/// `w`, `reach` wide on each of its faces: a loop of a face other than the one the edge is in
/// comes nearer the edge than `reach` (a through hole's or a wide pocket's too, which are no
/// islands), or an island does whose rim joins the edge's own loop ([`islands_in_band`]).
/// [`fits`] has already found every loop clear of the contact line, so a loop reaching into the
/// band lies wholly in it, and one point of each edge decides.
fn feature_in_band(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    radius: f64,
    reach: f64,
) -> Result<bool> {
    for face in w.faces {
        let loops = face_get_boundary_loops(b, face)?;
        let mut rest = loops.edges.as_slice();
        for n in loops.edge_counts {
            let (own, after) = rest.split_at_checked(n).unwrap_or((rest, &[]));
            rest = after;
            if own.contains(&w.edge) {
                continue;
            }
            for &e in own {
                let Some(curve) = edge::curve(b, e)? else {
                    continue;
                };
                let p = curve.evaluate_point(k, edge::interval(b, e)?.evaluate(0.5))?;
                if edge_closest_point(k, b, w.edge, p)?.closest.distance < reach {
                    return Ok(true);
                }
            }
        }
    }
    Ok(!islands_in_band(k, b, &[(w.edge, radius)])?.is_empty())
}

/// How far beside a face's outline, and behind the face, [`beside_outline`] puts its points: this
/// share of the round's reach. The strip that backs a fill is a tenth of the reach thick.
const BESIDE: f64 = 1e-3;

/// Points just behind the two flat faces of the edge `e`, on both sides of the outline `e` is part
/// of, where that outline is nearer `e` than `reach`. Those in the open before a round is added
/// along `e` stay open after it, whether a wall or a notch ends the round there: one that ends up
/// inside the part is in a slot the round has covered and partly filled. [`feature_in_band`] does
/// not see such a slot where it is open at the end of the edge, since its rim is then part of the
/// edge's own outline. Empty where `e` is not a straight edge between flat faces.
///
/// # Errors
/// The kernel's errors from the topology lookups and evaluations.
pub fn beside_outline(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    reach: f64,
    tolerance: f64,
) -> Result<Vec<Point3>> {
    /// Places looked at along each edge of the outline, in the middle of as many equal parts.
    const PLACES: u32 = 8;
    let mut points = Vec::new();
    let Some(w) = straight_wedge(k, b, e, tolerance)? else {
        return Ok(points);
    };
    let by = BESIDE * reach;
    for (face, normal) in w.faces.into_iter().zip(w.normals) {
        let loops = face_get_boundary_loops(b, face)?;
        let mut rest = loops.edges.as_slice();
        for n in loops.edge_counts {
            let (own, after) = rest.split_at_checked(n).unwrap_or((rest, &[]));
            rest = after;
            if !own.contains(&e) {
                continue;
            }
            for &side in own {
                if side == e {
                    continue;
                }
                let Some(curve) = edge::curve(b, side)? else {
                    continue;
                };
                let interval = edge::interval(b, side)?;
                for i in 0..PLACES {
                    let t = interval.evaluate((f64::from(i) + 0.5) / f64::from(PLACES));
                    let read = curve.evaluate(k, t, 1, true, true)?;
                    let (Some(&p), Some(&d)) = (read.first(), read.get(1)) else {
                        continue;
                    };
                    let p = Point3::new(p.x, p.y, p.z);
                    let across = normal.cross(d);
                    let length = across.length();
                    if !(length > EFF_ZERO && length.is_finite())
                        || edge_closest_point(k, b, e, p)?.closest.distance >= reach
                    {
                        continue;
                    }
                    let (behind, across) = (p - normal * by, across * (by / length));
                    points.extend([behind + across, behind - across]);
                }
            }
        }
    }
    Ok(points)
}

/// Whether a flat face at an end of `w` is narrower than its band of `reach` and turns into a
/// curved face ([`narrow_end_into_curve`]).
fn narrow_end(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    reach: f64,
    tolerance: f64,
) -> Result<bool> {
    for (v, at) in w.vertices.into_iter().zip([w.start, w.end]) {
        for f in vertex::faces(b, v)? {
            if w.faces.contains(&f) {
                continue;
            }
            if let Some(n) = plane_normal(k, b, f, tolerance)? {
                if narrow_end_into_curve(k, b, w, f, at, n, reach, tolerance)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Whether the flat face `f` (plane normal `n`, not necessarily outward) at the end `at` of `w` is
/// narrower than the blend's band and turns tangentially into a curved face: a contact point,
/// `reach` in from `at` along one of the edge's faces, lies in `f`'s plane (within [`IN_PLANE`])
/// but off `f` (the band runs past `f`'s far edge), and a face sharing an edge with `f` is curved
/// and tangent to `f` along that edge (outward normal matching `f`'s outward normal within
/// [`TANGENT`], as a tab's side running tangentially into the wall it stands out of, not a sharp
/// crease into an overhanging boss). A flat face as wide as the band holds the contact point on
/// its edge, and is the executives' to settle.
#[allow(clippy::too_many_arguments)]
fn narrow_end_into_curve(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    f: FaceId,
    at: Point3,
    n: Vec3,
    reach: f64,
    tolerance: f64,
) -> Result<bool> {
    let mut narrow = false;
    for into in w.into {
        // a direction square to the edge, off `f`'s plane by no more than a sketch's rounding
        // (an end drawn square to its sides only to the solver's precision) is read in the plane
        let off = into.dot(n);
        if off.abs() > IN_PLANE {
            continue;
        }
        let p = at + (into - n * off) * reach;
        if point_on_face(k, b, f, p, tolerance)?.is_none() {
            narrow = true;
        }
    }
    if !narrow {
        return Ok(false);
    }
    let Some(outward) = face_normal_at(k, b, f, at, tolerance)? else {
        return Ok(false);
    };
    for e in face_edges(b, f)? {
        let Some(mid) = edge_midpoint(k, b, e)? else {
            continue;
        };
        for g in edge::faces(b, e, None)? {
            if g != f
                && plane_normal(k, b, g, tolerance)?.is_none()
                && face_normal_at(k, b, g, mid, tolerance)?
                    .is_some_and(|ng| ng.dot(outward) >= TANGENT)
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The midpoint of `e`'s curve over its interval, or `None` when `e` has no curve.
fn edge_midpoint(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<Point3>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let interval = edge::interval(b, e)?;
    Ok(Some(curve.evaluate_point(k, interval.evaluate(0.5))?))
}

/// The greatest sine between a direction and a face's plane for [`narrow_end_into_curve`] to
/// read the direction in the plane: about a twentieth of a degree.
const IN_PLANE: f64 = 1e-3;

/// The least cosine between an edge's line and another edge leaving its end for [`fits`] to
/// take the other edge as going on from it tangentially: within about half a degree.
const TANGENT: f64 = 0.99996;

/// The unit tangent of `e` at its end on `v`, pointing away from `v`, or `None` where the edge
/// has no curve or its derivative there vanishes.
fn leaving_tangent(k: &Kernel, b: &Brep, e: EdgeId, v: VertexId) -> Result<Option<Vec3>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let interval = edge::interval(b, e)?;
    let at_start = edge::start_vertex(b, e)? == Some(v);
    let t = if at_start {
        interval.min()
    } else {
        interval.max()
    };
    let derivatives = curve.evaluate(k, t, 1, true, true)?;
    let Some(&d) = derivatives.get(1) else {
        return Ok(None);
    };
    let d = if at_start { d } else { d * -1.0 };
    let len = d.length();
    if !(len > EFF_ZERO && len.is_finite()) {
        return Ok(None);
    }
    Ok(Some(d * (1.0 / len)))
}

/// A revolved run-out's closed 3D profile in the half-plane `(centre, radial, axis)` placed in
/// the missing-arc air gap, whose 360-degree revolution about `(centre, axis)` cuts the exact
/// convex chamfer cone or round torus inside the rod (`rho <= R, t <= 0`) without coplanar faces
/// on the cylinder wall (`rho = R`) or end plane (`t = 0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RevolvedRunOutSection {
    /// Extended right triangle `[a_ext, b_ext, c_ext]` in model space whose hypotenuse passes
    /// through `(R, -d)` and `(R - d, 0)` while `a_ext -> b_ext` lies strictly in `rho > R` and
    /// `b_ext -> c_ext` lies strictly in `t > 0`.
    Triangle([Point3; 3]),
    /// Quarter-circle arc from `a` (`(R, -r)`) to `c` (`(R - r, 0)`) in model space, closed
    /// through three air-collar corners `collar` strictly outside material.
    Round {
        /// Arc centre in model space (`(R - r, -r)` in the profile half-plane).
        arc_centre: Point3,
        /// Unit normal of the profile half-plane (`radial × axis`).
        arc_axis: Vec3,
        /// Unit zero-angle direction in the profile half-plane (`radial`).
        arc_reference: Vec3,
        /// Arc radius `r`.
        arc_radius: f64,
        /// Start angle in radians (`0.0`).
        arc_start: f64,
        /// End angle in radians (`pi / 2`).
        arc_end: f64,
        /// Contact on the cylinder wall `(R, -r)` in model space.
        a: Point3,
        /// Contact on the end plane `(R - r, 0)` in model space.
        c: Point3,
        /// Air-collar corners in model space closing the profile strictly outside material.
        collar: [Point3; 3],
    },
}

/// One coaxial circular-arc group's revolved run-out: a convex chamfer or round on an open
/// circular arc (or co-circular open arcs on the same circle, such as a seam-split arc or a
/// double-D rod end) between a cylinder and a perpendicular end plane where the part falls away
/// past the arcs' ends (e.g. a flat cut up to the rod's end) and the blend reaches or runs past
/// that end cut (`d >= R - h`).
#[derive(Debug, Clone, PartialEq)]
pub struct RevolvedRunOut {
    /// Centre of the circular rim on the end plane.
    pub centre: Point3,
    /// Unit axis pointing out of the rod through the end plane (`t <= 0` is material).
    pub axis: Vec3,
    /// Closed 3D profile in model space to revolve 360 degrees about `(centre, axis)`.
    pub section: RevolvedRunOutSection,
    /// Points strictly inside the blend's cut region (one per picked arc, at each arc's middle):
    /// only connected components of `body ∩ cutter` holding at least one of these points are cut.
    pub insides: Vec<Point3>,
    /// Points on the middle of the new blend face (one per picked arc), for face identification.
    pub face_points: Vec<Point3>,
    /// Tolerance for face-point matching.
    pub tolerance: f64,
}

/// One candidate open convex circular arc between a cylinder face and a perpendicular end plane.
struct CircularRimArc {
    edge: EdgeId,
    cyl_face: FaceId,
    plane_face: FaceId,
    vertices: [VertexId; 2],
    centre: Point3,
    axis: Vec3,
    radius: f64,
    u_mid: Vec3,
    size: f64,
}

/// Built revolved run-out together with its cutter axial/radial envelope for inter-group checks.
struct PlannedBand {
    centre: Point3,
    axis: Vec3,
    t_lo: f64,
    t_hi: f64,
    r_out: f64,
    plan: RevolvedRunOut,
}

/// Maximum axial interval and maximum radial distance of `bounds` relative to `(centre, axis)`.
fn box_axial_radial(bounds: &Extent3d, centre: Point3, axis: Vec3) -> (f64, f64, f64) {
    let lo = bounds.min();
    let hi = bounds.max();
    let mut t_min = f64::INFINITY;
    let mut t_max = f64::NEG_INFINITY;
    let mut rho_max = 0.0_f64;
    for x in [lo.x, hi.x] {
        for y in [lo.y, hi.y] {
            for z in [lo.z, hi.z] {
                let d = Point3::new(x, y, z) - centre;
                let t = d.dot(axis);
                t_min = t_min.min(t);
                t_max = t_max.max(t);
                let rho = (d - axis * t).length();
                rho_max = rho_max.max(rho);
            }
        }
    }
    (t_min, t_max, rho_max)
}

/// Exact (or conservative AABB) maximum radial distance of edge `e` from `(centre, axis)`.
fn max_edge_radial(k: &Kernel, b: &Brep, e: EdgeId, centre: Point3, axis: Vec3) -> Result<f64> {
    use crate::curve::curve::CurveKind;
    use crate::query::api_queries::edge_bounding_box;

    let radial_dist = |p: Point3| {
        let d = p - centre;
        (d - axis * d.dot(axis)).length()
    };
    if let Some(curve) = edge::curve(b, e)? {
        match curve.kind() {
            CurveKind::Line(_) => {
                if let (Some(v0), Some(v1)) = edge::start_end_vertices(b, e)? {
                    return Ok(
                        radial_dist(vertex::point(b, v0)?).max(radial_dist(vertex::point(b, v1)?))
                    );
                }
            }
            CurveKind::Ellipse(el) => {
                return Ok(radial_dist(el.position.origin()) + el.radius_x.max(el.radius_y));
            }
            _ => {}
        }
    }
    let hb = edge_bounding_box(k, b, e, true)?;
    Ok(box_axial_radial(&hb, centre, axis).2)
}

/// Plans revolved run-outs for convex open circular arc(s) between a cylinder wall and a
/// perpendicular end plane where the part falls away past the arc ends (such as a flat milled to
/// the end of a rod, tangency-labs/solidcraft#34350).
///
/// Returns `Ok(None)` whenever any picked edge is not a convex open cylinder-plane arc, the size
/// reaches or exceeds the cylinder radius, either face lacks room for the blend's contact line,
/// a hole on the end plane would be clipped, any end vertex continues smoothly or rises into
/// material, or another face protrudes outside the cylinder inside the cutter's axial band.
///
/// # Errors
/// Topology and geometry query errors from `b`.
#[allow(clippy::too_many_lines)]
pub fn plan_revolved(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
) -> Result<Option<Vec<RevolvedRunOut>>> {
    use crate::blend::fill_past_rim::{exact_implicit_of, SQUARE};
    use crate::blend::fillet_solver::p5::is_concave_edge;
    use crate::surface::implicit::Implicit;
    use std::collections::{BTreeMap, BTreeSet};

    if edges.len() != each.len() || edges.is_empty() {
        return Ok(None);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::default());
    let approx = brep_approx_tol_3d(k, b, SmallTopoType::default());
    let tolerance = (size * 1e-9).max(1e-9);

    let mut arcs = Vec::new();
    for (&e, &d) in edges.iter().zip(each) {
        if !(d > zone && d.is_finite() && edge::is_manifold(b, e)?)
            || edge::is_closed(b, e)?
            || is_concave_edge(k, b, e)?
        {
            return Ok(None);
        }
        let (Some(v0), Some(v1)) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        if v0 == v1 {
            return Ok(None);
        }
        let faces = edge::faces(b, e, None)?;
        let [f0, f1] = faces.as_slice() else {
            return Ok(None);
        };
        if f0 == f1 {
            return Ok(None);
        }
        let Some(mid) = edge_midpoint(k, b, e)? else {
            return Ok(None);
        };
        let imp0 = exact_implicit_of(k, b, *f0)?;
        let imp1 = exact_implicit_of(k, b, *f1)?;
        let (cyl_face, plane_face, cyl_origin, cyl_axis, radius) = match (imp0, imp1) {
            (
                Some(Implicit::Cone {
                    origin,
                    axis,
                    radius,
                    tan_angle,
                }),
                Some(Implicit::Plane { .. }),
            ) if tan_angle == 0.0 && radius > zone => (*f0, *f1, origin, axis, radius),
            (
                Some(Implicit::Plane { .. }),
                Some(Implicit::Cone {
                    origin,
                    axis,
                    radius,
                    tan_angle,
                }),
            ) if tan_angle == 0.0 && radius > zone => (*f1, *f0, origin, axis, radius),
            _ => return Ok(None),
        };
        if d >= radius - zone {
            return Ok(None);
        }
        let Some(n_plane) = face_normal_at(k, b, plane_face, mid, approx)? else {
            return Ok(None);
        };
        let Some(n_cyl) = face_normal_at(k, b, cyl_face, mid, approx)? else {
            return Ok(None);
        };
        if cyl_axis.cross(n_plane).length() > SQUARE {
            return Ok(None);
        }
        let axis = n_plane;
        let p0 = vertex::point(b, v0)?;
        let p1 = vertex::point(b, v1)?;
        let centre = cyl_origin + axis * (p0 - cyl_origin).dot(axis);

        // Verify vertices and midpoint lie on the exact rim circle (centre, axis, radius).
        for p in [p0, p1, mid] {
            let rel = p - centre;
            let axial = rel.dot(axis);
            let radial = (rel - axis * axial).length();
            if axial.abs() > zone || (radial - radius).abs() > zone {
                return Ok(None);
            }
        }
        // Cylinder must hold material inside (a rod, outward normal pointing radially away from axis).
        let mid_rad = (mid - centre) - axis * (mid - centre).dot(axis);
        let Some((_, u_mid)) = mid_rad.length_and_unit() else {
            return Ok(None);
        };
        if u_mid.dot(n_cyl) <= 1.0 - 1e-4 {
            return Ok(None);
        }

        // Contact arcs must lie on both trimmed faces at the edge's middle.
        let mid_cyl = centre + u_mid * radius - axis * d;
        if point_on_face(k, b, cyl_face, mid_cyl, zone)?.is_none() {
            return Ok(None);
        }
        let mid_plane = centre + u_mid * (radius - d);
        if point_on_face(k, b, plane_face, mid_plane, zone)?.is_none() {
            return Ok(None);
        }

        // Any hole loop on the end plane must stay strictly inside the remaining end disc `R - d`.
        let outer_edges = crate::topology::face::p4::edges(b, plane_face, None, true, None)?;
        let all_edges = crate::topology::face::p4::edges(b, plane_face, None, false, None)?;
        for he in all_edges {
            if outer_edges.contains(&he) {
                continue;
            }
            let rho_max = max_edge_radial(k, b, he, centre, axis)?;
            if rho_max >= radius - d - zone {
                return Ok(None);
            }
        }

        // Any outer-loop edge other than the picked arc(s) whose neighbour face rises above
        // the end plane (such as a boss standing on the end face flush with the flat cut)
        // must also stay strictly inside `R - d`.
        for &oe in &outer_edges {
            if edges.contains(&oe) {
                continue;
            }
            let mut rises_above = false;
            for f in edge::faces(b, oe, None)? {
                if f == plane_face {
                    continue;
                }
                let fb = face_bounding_box(k, b, f, true)?;
                let (_, f_tmax, _) = box_axial_radial(&fb, centre, axis);
                if f_tmax > zone {
                    rises_above = true;
                    break;
                }
            }
            if rises_above {
                let rho_max = max_edge_radial(k, b, oe, centre, axis)?;
                if rho_max >= radius - d - zone {
                    return Ok(None);
                }
            }
        }

        arcs.push(CircularRimArc {
            edge: e,
            cyl_face,
            plane_face,
            vertices: [v0, v1],
            centre,
            axis,
            radius,
            u_mid,
            size: d,
        });
    }

    // Group co-circular arcs sharing centre, axis, radius, and blend size.
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (idx, arc) in arcs.iter().enumerate() {
        let existing = groups.iter_mut().find(|g| {
            g.first().and_then(|&i| arcs.get(i)).is_some_and(|rep| {
                (rep.centre - arc.centre).length() <= zone
                    && (rep.axis - arc.axis).length() <= SQUARE
                    && (rep.radius - arc.radius).abs() <= zone
                    && (rep.size - arc.size).abs() <= tolerance
            })
        });
        if let Some(g) = existing {
            g.push(idx);
        } else {
            groups.push(vec![idx]);
        }
    }

    let all_faces = b.face_list().to_vec();
    let mut built: Vec<PlannedBand> = Vec::new();

    for group in groups {
        let Some(rep) = group.first().and_then(|&i| arcs.get(i)) else {
            return Ok(None);
        };
        let (centre, axis, radius, d) = (rep.centre, rep.axis, rep.radius, rep.size);

        let mut vertex_arcs: BTreeMap<VertexId, Vec<usize>> = BTreeMap::new();
        let mut group_faces: BTreeSet<FaceId> = BTreeSet::new();
        for &idx in &group {
            let Some(arc) = arcs.get(idx) else {
                return Ok(None);
            };
            group_faces.insert(arc.cyl_face);
            group_faces.insert(arc.plane_face);
            for v in arc.vertices {
                vertex_arcs.entry(v).or_default().push(idx);
            }
        }

        // Open end vertices have degree 1 within the picked group.
        let mut open_ends: Vec<(VertexId, usize)> = Vec::new();
        for (&v, incident) in &vertex_arcs {
            match incident.as_slice() {
                [idx] => open_ends.push((v, *idx)),
                [_, _] => {}
                _ => return Ok(None),
            }
        }
        if open_ends.len() < 2 {
            return Ok(None);
        }

        let mut flat_normals = Vec::new();
        let mut any_overflow = false;
        for &(v, arc_idx) in &open_ends {
            let Some(arc) = arcs.get(arc_idx) else {
                return Ok(None);
            };
            let Some(leave_e) = leaving_tangent(k, b, arc.edge, v)? else {
                return Ok(None);
            };
            let t_out = leave_e * -1.0;

            // No other edge may continue tangentially past `v`.
            for other in vertex::edges(b, v, None)? {
                if other == arc.edge {
                    continue;
                }
                if let Some(out) = leaving_tangent(k, b, other, v)? {
                    if out.dot(t_out) >= TANGENT {
                        return Ok(None);
                    }
                }
            }

            // Find the non-picked side face meeting `v` across the end plane's side edge; continuing
            // along the circle past `v` must exit that face into air (`n_flat · t_out > 0`) and the
            // face must not overhang outward past the end plane (`n_flat · axis <= IN_PLANE`).
            // At least one open end's side face must lie at or inside the blend's radial depth
            // (`(v_pt - centre) · u_flat >= radius - d - zone`), so ordinary blends whose contact
            // circle still meets the side face stay on the blend session.
            let v_pt = vertex::point(b, v)?;
            let mut found_exit = false;
            for f in vertex::faces(b, v)? {
                if f == arc.cyl_face || f == arc.plane_face {
                    continue;
                }
                let Some(n_flat) = face_normal_at(k, b, f, v_pt, approx)? else {
                    return Ok(None);
                };
                if n_flat.dot(t_out) <= IN_PLANE || n_flat.dot(axis) > IN_PLANE {
                    return Ok(None);
                }
                if let Some((_, u_flat)) = (n_flat - axis * n_flat.dot(axis)).length_and_unit() {
                    let h = (v_pt - centre).dot(u_flat);
                    if h >= radius - d - zone {
                        any_overflow = true;
                    }
                }
                group_faces.insert(f);
                flat_normals.push(n_flat);
                found_exit = true;
            }
            if !found_exit {
                return Ok(None);
            }
        }
        if !any_overflow {
            return Ok(None);
        }

        let m = (0.1 * d).min(0.25 * (radius - d)).max(2.0 * zone);
        if m >= 0.5 * (radius - d) {
            return Ok(None);
        }
        let m_comp = m * std::f64::consts::FRAC_1_SQRT_2;
        let t_lo = match kind {
            RunOutKind::Chamfer => -d - m_comp - zone,
            RunOutKind::Round => -d - zone,
        };
        let t_hi = match kind {
            RunOutKind::Chamfer => m_comp + zone,
            RunOutKind::Round => m + zone,
        };
        let r_out = match kind {
            RunOutKind::Chamfer => radius + m_comp + zone,
            RunOutKind::Round => radius + m + zone,
        };

        // Ensure no unrelated face protrudes outside the cylinder inside the cutter's axial band,
        // or rises above the end plane inside the cutter's radial collar.
        let collar_r_min = (radius - d - m_comp - zone).max(0.0);
        for &f in &all_faces {
            if group_faces.contains(&f) {
                continue;
            }
            let fb = face_bounding_box(k, b, f, true)?;
            let (f_tmin, f_tmax, f_rmax) = box_axial_radial(&fb, centre, axis);
            if (f_tmax >= t_lo && f_tmin <= t_hi && f_rmax > radius + zone)
                || (f_tmax > zone && f_tmin <= t_hi && f_rmax >= collar_r_min)
            {
                return Ok(None);
            }
        }

        // Place the 360-degree revolution seam in a missing-arc air gap.
        let flat_sum = flat_normals
            .iter()
            .fold(Vec3::ZERO, |acc, &n| acc + (n - axis * n.dot(axis)));
        let radial = if let Some((_, dir)) = flat_sum.length_and_unit() {
            dir
        } else if let Some((_, dir)) = flat_normals
            .first()
            .and_then(|&n| (n - axis * n.dot(axis)).length_and_unit())
        {
            dir
        } else {
            rep.u_mid * -1.0
        };
        let at_half_plane = |rho: f64, t: f64| centre + radial * rho + axis * t;

        let section = match kind {
            RunOutKind::Chamfer => RevolvedRunOutSection::Triangle([
                at_half_plane(radius + m_comp, -d - m_comp),
                at_half_plane(radius + m_comp, m_comp),
                at_half_plane(radius - d - m_comp, m_comp),
            ]),
            RunOutKind::Round => RevolvedRunOutSection::Round {
                arc_centre: at_half_plane(radius - d, -d),
                arc_axis: radial.cross(axis),
                arc_reference: radial,
                arc_radius: d,
                arc_start: 0.0,
                arc_end: std::f64::consts::FRAC_PI_2,
                a: at_half_plane(radius, -d),
                c: at_half_plane(radius - d, 0.0),
                collar: [
                    at_half_plane(radius - d, m),
                    at_half_plane(radius + m, m),
                    at_half_plane(radius + m, -d),
                ],
            },
        };

        let mut insides = Vec::new();
        let mut face_points = Vec::new();
        for &idx in &group {
            let Some(arc) = arcs.get(idx) else {
                return Ok(None);
            };
            let (in_off, face_off) = match kind {
                RunOutKind::Chamfer => (0.25 * d, 0.5 * d),
                RunOutKind::Round => {
                    let diag =
                        d * (std::f64::consts::SQRT_2 - 1.0) * std::f64::consts::FRAC_1_SQRT_2;
                    (0.5 * diag, diag)
                }
            };
            insides.push(centre + arc.u_mid * (radius - in_off) - axis * in_off);
            face_points.push(centre + arc.u_mid * (radius - face_off) - axis * face_off);
        }

        built.push(PlannedBand {
            centre,
            axis,
            t_lo,
            t_hi,
            r_out,
            plan: RevolvedRunOut {
                centre,
                axis,
                section,
                insides,
                face_points,
                tolerance,
            },
        });
    }

    // Reject groups whose cutter volumes may overlap: for coaxial groups compare their actual
    // axial bands in a common frame; for non-coaxial groups require disjoint bounding spheres.
    for (gi, a) in built.iter().enumerate() {
        for b in built.iter().skip(gi + 1) {
            let delta = b.centre - a.centre;
            let axial = delta.dot(a.axis);
            let radial_offset = (delta - a.axis * axial).length();
            let coaxial = a.axis.cross(b.axis).length() <= SQUARE && radial_offset <= zone;
            if coaxial {
                let sign = if a.axis.dot(b.axis) >= 0.0 { 1.0 } else { -1.0 };
                let p1 = axial + sign * b.t_lo;
                let p2 = axial + sign * b.t_hi;
                let (b_lo, b_hi) = (p1.min(p2), p1.max(p2));
                if !(a.t_hi < b_lo - zone || b_hi < a.t_lo - zone) {
                    return Ok(None);
                }
            } else {
                let bound_a = det::hypot(a.r_out, a.t_lo.abs().max(a.t_hi.abs()));
                let bound_b = det::hypot(b.r_out, b.t_lo.abs().max(b.t_hi.abs()));
                if delta.length() <= bound_a + bound_b + zone {
                    return Ok(None);
                }
            }
        }
    }

    Ok(Some(built.into_iter().map(|b| b.plan).collect()))
}

/// The least distance between the line through `p` along unit `u` and the line through `q`
/// along unit `v`.
fn line_distance(p: Point3, u: Vec3, q: Point3, v: Vec3) -> f64 {
    let between = q - p;
    let normal = u.cross(v);
    let n = normal.length();
    if n > 1e-12 {
        (between.dot(normal) / n).abs()
    } else {
        // parallel: the part of `between` square to the lines
        (between - u * between.dot(u)).length()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::create_box;

    /// The wedge of `b`'s edge from (0, 0, 10) to (18, 0, 10), and its top face (z = 10) with
    /// the direction into it.
    fn top_front(k: &Kernel, b: &mut Brep) -> Result<(StraightWedge, FaceId, Vec3)> {
        let near = |p: Point3, q: Point3| (p - q).length() < 1e-9;
        let (a, z) = (Point3::new(0.0, 0.0, 10.0), Point3::new(18.0, 0.0, 10.0));
        let mut found = None;
        for e in b.edges().ids().collect::<Vec<_>>() {
            let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
                continue;
            };
            let (p, q) = (vertex::point(b, s)?, vertex::point(b, t)?);
            if (near(p, a) && near(q, z)) || (near(p, z) && near(q, a)) {
                found = Some(e);
            }
        }
        let e = found.ok_or_else(|| SolidError::invalid_input("test", "no top front edge"))?;
        let w = straight_wedge(k, b, e, 1e-9)?
            .ok_or_else(|| SolidError::invalid_input("test", "no wedge"))?;
        let i = usize::from(w.normals[0].z < 0.5);
        Ok((w, w.faces[i], w.into[i]))
    }

    #[test]
    fn chamfer_pair_scan_polls_even_when_the_pair_is_skipped() -> Result<()> {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::default(), 18.0, 10.0, 10.0)?;
        let (w, _, _) = top_front(&k, &mut b)?;
        let separation = ChamferCutSeparation {
            picks: vec![(w, 0.5), (w, 0.5)],
            tolerance: 1e-8,
        };
        assert!(separation.pairs(None).next().is_none());
        let spent = CancelToken::with_fuel(0);
        assert!(matches!(
            separation.pairs(Some(&spent)).next(),
            Some(Err(SolidError::OutOfFuel { .. }))
        ));
        Ok(())
    }

    #[test]
    fn chamfer_pair_rejects_non_finite_distance_or_reach() -> Result<()> {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::default(), 18.0, 10.0, 10.0)?;
        let (w, _, _) = top_front(&k, &mut b)?;
        assert!(chamfer_sections_near(&w, &w, [f64::MAX; 2], 1e-8).is_err());

        let mut invalid = w;
        invalid.start.x = f64::NAN;
        assert!(chamfer_sections_near(&w, &invalid, [0.5; 2], 1e-8).is_err());
        Ok(())
    }

    /// An edge that ends at a knot of its curve, where the curve goes on with another curvature
    /// (a parabola running tangent into a line), bends as its own span does, at either end.
    #[test]
    fn an_edges_bend_at_a_knot_is_its_own_spans() -> Result<()> {
        use crate::curve::curve::Curve;
        use crate::geom::extent1d::Extent1d;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 18.0, 10.0, 10.0)?;
        let (w, _, _) = top_front(&k, &mut b)?;
        // x = 2 t, and y = (1 - t)^2 up to the double knot t = 1, y = 0 past it
        let controls = [(0.0, 1.0), (1.0, 0.0), (2.0, 0.0), (3.0, 0.0), (4.0, 0.0)]
            .into_iter()
            .map(|(x, y)| CPoint::new(x, y, 0.0, NOW))
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0];
        let spline = NurbCurve::new(controls, 2, knots).unwrap();
        b.edge_mut(w.edge)?.curve = Some(Curve::from(BSplineCurve::from_nurb(spline, 3, false)));
        let [start, end] = [
            edge::start_vertex(&b, w.edge)?.unwrap(),
            edge::end_vertex(&b, w.edge)?.unwrap(),
        ];
        // the curvature of the parabola at the knot, y'' / x'^2 = 2 / 4; the line has none
        for (from, to, v, want) in [(0.0, 1.0, end, 0.5), (1.0, 2.0, start, 0.0)] {
            let mut own = Extent1d::default();
            own.set_min_max(from, to)?;
            b.edge_mut(w.edge)?.interval = own;
            let bend = leaving_bend(&k, &b, w.edge, v)?.unwrap();
            let off = (bend - Vec3::new(0.0, want, 0.0)).length();
            assert!(off < 1e-12, "{from} to {to}: {bend:?}");
        }
        Ok(())
    }

    /// A short excursion between the samples of `is_linear` does not cover the line.
    #[test]
    fn straight_span_requires_the_whole_curve() -> Result<()> {
        use crate::curve::curve::Curve;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 18.0, 10.0, 10.0)?;
        let (w, _, _) = top_front(&k, &mut b)?;
        let span = |b: &Brep| line_span(Span::Certified, &k, b, w.edge, w.start, w.along, 1e-9);
        assert!(span(&b)?.is_some());
        for height in [0.0, 0.01] {
            let controls = [0.0, 0.4, 0.415, 0.43, 1.0]
                .into_iter()
                .enumerate()
                .map(|(i, t)| {
                    let p = w.start + (w.end - w.start) * t;
                    CPoint::new(p.x, if i == 2 { height } else { 0.0 }, p.z, NOW)
                })
                .collect();
            let knots = vec![0.0, 0.0, 0.4, 0.415, 0.43, 1.0, 1.0];
            let spline = NurbCurve::new(controls, 1, knots).unwrap();
            let curve = Curve::from(BSplineCurve::from_nurb(spline, 3, false));
            b.edge_mut(w.edge)?.interval = curve.natural_interval();
            b.edge_mut(w.edge)?.curve = Some(curve);
            assert_eq!(span(&b)?.is_some(), height == 0.0, "bend {height}");
            assert!(line_span(Span::Obstacle, &k, &b, w.edge, w.start, w.along, 1e-9)?.is_some());
        }
        Ok(())
    }

    /// Trimming to an end just past a knot can drop the sliver between them.
    /// That must neither hide a straight edge nor take a bent one for straight.
    #[test]
    fn trim_snapping_does_not_change_straightness() -> Result<()> {
        use crate::curve::curve::Curve;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 18.0, 10.0, 10.0)?;
        let (w, _, _) = top_front(&k, &mut b)?;
        let carrier = |points: &[(f64, f64)], knots: Vec<f64>| {
            let controls = points
                .iter()
                .map(|&(t, y)| {
                    let p = w.start + (w.end - w.start) * t;
                    CPoint::new(p.x, y, p.z, NOW)
                })
                .collect();
            let spline = NurbCurve::new(controls, 1, knots).unwrap();
            Curve::from(BSplineCurve::from_nurb(spline, 3, false))
        };
        let own = carrier(&[(0.0, 0.0), (1.0, 0.0)], vec![0.0, 0.0, 1.0, 1.0]).natural_interval();
        for eps in [1e-12, 1e-10, 1e-9, 1e-8, 1e-7] {
            let knot = 1.0 - eps;
            // The bulge is within the edge, the tail past its end.
            for (bulge, tail) in [(0.0, 0.0), (3.0, 0.0), (0.0, 3.0)] {
                let curve = carrier(
                    &[(0.0, 0.0), (0.5, bulge), (knot, 0.0), (2.0, tail)],
                    vec![0.0, 0.0, 0.5, knot, 2.0, 2.0],
                );
                b.edge_mut(w.edge)?.interval = own;
                b.edge_mut(w.edge)?.curve = Some(curve);
                let short = edge::create_trimmed_nurbs_curve(&k, &b, w.edge)?
                    .is_some_and(|part| part.natural_interval().max() < own.max());
                assert!(short || eps > 1e-12, "the fixture lost its snap");
                let on = |need| -> Result<bool> {
                    let span = line_span(need, &k, &b, w.edge, w.start, w.along, 1e-9)?;
                    Ok(span.is_some())
                };
                let got = [on(Span::Certified)?, on(Span::Obstacle)?];
                if tail == 0.0 {
                    assert_eq!(got, [bulge == 0.0; 2], "eps {eps} bulge {bulge}");
                } else if short {
                    // The dropped sliver was not read: guarded, not proved.
                    assert_eq!(got, [false, true], "eps {eps} tail {tail}");
                }
            }
        }
        Ok(())
    }

    /// The contact line 1 mm in from an 18 mm box's top front edge, from x = 1 to x = 17, is
    /// held by the top face whole; with a 0.2 mm pocket across it at x 8.4 to 8.6, between the
    /// whole millimetres the line was once tried at, it is not. A band as wide as the face (its
    /// contact line on the face's far edge, 10 mm in) still fits, as on the face; one 0.1 mm
    /// wider does not.
    #[test]
    fn an_opening_across_the_contact_line_between_whole_millimetres_is_found() -> Result<()> {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 18.0, 10.0, 10.0)?;
        let (w, face, into) = top_front(&k, &mut b)?;
        assert!(holds_contact_line(
            &k,
            &mut b,
            &w,
            face,
            into,
            [1.0, 17.0],
            1.0,
            1e-9
        )?);
        let line = |b: &mut Brep, reach: f64| {
            holds_contact_line(&k, b, &w, face, into, [1.0, 17.0], reach, 1e-9)
        };
        assert!(line(&mut b, 10.0)?);
        assert!(!line(&mut b, 10.1)?);

        let pocket = create_box(&mut k, Point3::new(8.4, 0.5, 9.0), 0.2, 1.0, 2.0)?;
        let mut cut = crate::boolean::api_brep::boolean(
            &mut k,
            b,
            pocket,
            crate::geom::a_object::BooleanOperation::Difference,
        )?
        .result;
        let (w, face, into) = top_front(&k, &mut cut)?;
        // the top face still holds the line at every whole millimetre: only the whole line
        // meets the pocket
        for x in 1..=17 {
            let p = Point3::new(f64::from(x), 1.0, 10.0);
            assert!(point_on_face(&k, &mut cut, face, p, 1e-9)?.is_some(), "{x}");
        }
        assert!(!holds_contact_line(
            &k,
            &mut cut,
            &w,
            face,
            into,
            [1.0, 17.0],
            1.0,
            1e-9
        )?);
        Ok(())
    }

    /// A slab through `origin` along the normal `x × y`, between levels -10 and 0.
    fn slab(origin: Point3, x: Vec3, y: Vec3) -> BackingSlab {
        BackingSlab {
            origin,
            x,
            y,
            rect: [[-50.0, -50.0], [50.0, -50.0], [50.0, 50.0], [-50.0, 50.0]],
            levels: [-10.0, 0.0],
            shift: x.cross(y) * 10.0,
        }
    }

    #[test]
    fn a_box_is_a_prism_along_its_edges_and_not_askew() -> Result<()> {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0)?;
        // along z: four walls straight, the top and bottom at the slab's two levels
        let along_z = slab(
            Point3::new(0.0, 0.0, 10.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        assert!(slab_is_prism(&k, &b, &along_z)?);
        // tilted between x and z: the walls stray across it, the caps are not square to it
        let h = 0.5_f64.sqrt();
        let askew = slab(
            Point3::new(10.0, 0.0, 10.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(-h, 0.0, h),
        );
        assert!(!slab_is_prism(&k, &b, &askew)?);
        // along z, but levels that miss the box's top and bottom: not this slab's prism
        let shifted = slab(
            Point3::new(0.0, 0.0, 12.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        assert!(!slab_is_prism(&k, &b, &shifted)?);
        Ok(())
    }

    /// A box turned about x so that its top edge leans `lean` across z.
    fn leaning_box(k: &mut Kernel, lean: f64) -> Result<Brep> {
        use crate::topology::proto_topology::p1::api_transform::{api_rotate, TransformObject};
        let mut b = create_box(k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0)?;
        let degrees = det::asin(lean / 10.0).to_degrees();
        let (o, x) = (Point3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
        api_rotate(k, Some(TransformObject::Brep(&mut b)), o, x, degrees)?;
        Ok(b)
    }

    #[test]
    fn a_leaning_box_is_a_prism_only_within_its_own_tolerance() -> Result<()> {
        let mut k = Kernel::default();
        let along_z = slab(
            Point3::new(0.0, 0.0, 10.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let upright = leaning_box(&mut k, 0.0)?;
        let zone = brep_zone_tol_3d(&k, &upright, SmallTopoType::default());
        assert!(zone > 0.0 && zone < 1e-3, "{zone}");
        // leaning a thousandth of its tolerance: its walls moved along z still meet within it
        let slight = leaning_box(&mut k, zone * 1e-3)?;
        assert!(slab_is_prism(&k, &slight, &along_z)?);
        // leaning fifty times its tolerance: its walls moved past the face by the slab's
        // depth would open a gap wider than the tolerance the part keeps
        let leaning = leaning_box(&mut k, zone * 50.0)?;
        assert!(!slab_is_prism(&k, &leaning, &along_z)?);
        Ok(())
    }

    /// #30526: a flat end face narrower than the chamfer that meets a curved cylinder at a sharp
    /// concave crease (not tangentially) must not be planned by [`plan_past_narrow_ends`].
    #[test]
    fn narrow_end_meeting_curved_boss_at_sharp_crease_is_not_run_out() -> Result<()> {
        use crate::primitive::api_primitives::create_cylinder;
        use crate::topology::brep::mirror::transform_matrix;

        let mut k = Kernel::default();
        let shaft = create_box(&mut k, Point3::new(-6.5, -6.75, -33.0), 13.0, 13.5, 29.0)?;
        let mut rod = create_cylinder(&mut k, Point3::new(0.0, 0.0, -7.5), 7.5, 15.0)?;
        let rot = [
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        transform_matrix(&mut k, &mut rod, &rot, true)?;
        let mut part = crate::boolean::api_brep::boolean(
            &mut k,
            rod,
            shaft,
            crate::geom::a_object::BooleanOperation::Union,
        )?
        .result;
        // Find the four upright edges at x = +-6.5, y = +-6.75.
        let mut upright = Vec::new();
        for e in part.edges().ids().collect::<Vec<_>>() {
            let (Some(s), Some(t)) = (edge::start_vertex(&part, e)?, edge::end_vertex(&part, e)?)
            else {
                continue;
            };
            let (p, q) = (vertex::point(&part, s)?, vertex::point(&part, t)?);
            if (p.x - q.x).abs() < 1e-9 && (p.y - q.y).abs() < 1e-9 && (p.z - q.z).abs() > 20.0 {
                upright.push(e);
            }
        }
        assert_eq!(upright.len(), 4);
        for d in [0.45, 0.7, 1.0] {
            let planned =
                plan_past_narrow_ends(&k, &mut part, &upright, RunOutKind::Chamfer, &[d; 4])?;
            assert!(
                planned.is_none(),
                "d={d}: sharp concave boss crease must not trigger plan_past_narrow_ends"
            );
        }
        Ok(())
    }

    /// A narrow flat end face tangent to a cylinder still qualifies for [`plan_past_narrow_ends`]
    /// even when its raw surface plane normal points inward (opposite to its outward face normal).
    #[test]
    fn narrow_end_tangent_to_cylinder_with_inward_raw_plane_normal_is_run_out() -> Result<()> {
        use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
        use crate::primitive::api_primitives::create_cylinder;
        use crate::topology::face::p1::swap_uv;
        use crate::topology::face::p2::outer_faceuse;

        let mut k = Kernel::default();
        // Cylinder centered at (0, 0) of radius 5, height 10, unioned with a tangent tab extending
        // to x = 6 across y in [-5, 5]. Swap UV on the y = +5 flat tangent face so its raw plane
        // normal points inward (outer faceuse = OrientType::Opposite) while the y = -5 face keeps
        // an outward raw plane normal (OrientType::Same).
        let cyl = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0, 10.0)?;
        let tab = create_box(&mut k, Point3::new(0.0, -5.0, 0.0), 6.0, 10.0, 10.0)?;
        let mut part = crate::boolean::api_brep::boolean(
            &mut k,
            cyl,
            tab,
            crate::geom::a_object::BooleanOperation::Union,
        )?
        .result;
        let tol = brep_zone_tol_3d(&k, &part, SmallTopoType::default());
        let mut flipped_one = false;
        for f in part.faces().ids().collect::<Vec<_>>() {
            let Some(n) = plane_normal(&k, &part, f, tol)? else {
                continue;
            };
            if n.y.abs() < 0.99 {
                continue;
            }
            if !flipped_one {
                swap_uv(&k, &mut part, f)?;
                flipped_one = true;
            }
        }
        assert!(flipped_one, "expected tangent flat side face");
        let mut saw_inward_raw_normal = false;
        for f in part.faces().ids().collect::<Vec<_>>() {
            let Some(n) = plane_normal(&k, &part, f, tol)? else {
                continue;
            };
            if n.y.abs() < 0.99 {
                continue;
            }
            if let Some(fu) = outer_faceuse(&part, f)? {
                if part.faceuse(fu)?.orientation == OrientType::Opposite {
                    saw_inward_raw_normal = true;
                }
            }
        }
        assert!(
            saw_inward_raw_normal,
            "test setup must include a tangent flat face whose raw plane normal points inward"
        );
        // Chamfering the top horizontal edge at (x = 6, y in [-5, 5], z = 10) with distance 7
        // (wider than the 6 mm flat end faces y = +-5) must trigger run-out past both tangent
        // flat ends — including the one whose raw plane normal points inward.
        let mut top_front = None;
        for e in part.edges().ids().collect::<Vec<_>>() {
            let (Some(s), Some(t)) = (edge::start_vertex(&part, e)?, edge::end_vertex(&part, e)?)
            else {
                continue;
            };
            let (p, q) = (vertex::point(&part, s)?, vertex::point(&part, t)?);
            if (p.x - 6.0).abs() < 1e-6
                && (q.x - 6.0).abs() < 1e-6
                && (p.z - 10.0).abs() < 1e-6
                && (q.z - 10.0).abs() < 1e-6
            {
                top_front = Some(e);
            }
        }
        let top_front =
            top_front.ok_or_else(|| SolidError::invalid_input("test", "no top edge"))?;
        let w = straight_wedge(&k, &mut part, top_front, tol)?
            .ok_or_else(|| SolidError::invalid_input("test", "no wedge"))?;
        // Check narrow_end_into_curve directly on BOTH y = +5 and y = -5 flat tangent faces.
        let mut checked_inward = false;
        let mut checked_outward = false;
        for (v, at) in w.vertices.into_iter().zip([w.start, w.end]) {
            for f in vertex::faces(&part, v)? {
                if w.faces.contains(&f) {
                    continue;
                }
                let Some(n) = plane_normal(&k, &part, f, tol)? else {
                    continue;
                };
                if n.y.abs() < 0.99 {
                    continue;
                }
                assert!(
                    narrow_end_into_curve(&k, &mut part, &w, f, at, n, 7.0, tol)?,
                    "narrow flat end tangent to cylinder must qualify regardless of raw plane sign"
                );
                let fu = outer_faceuse(&part, f)?
                    .ok_or_else(|| SolidError::invalid_input("test", "no outer faceuse"))?;
                if part.faceuse(fu)?.orientation == OrientType::Opposite {
                    checked_inward = true;
                } else {
                    checked_outward = true;
                }
            }
        }
        assert!(checked_inward && checked_outward);
        Ok(())
    }

    #[test]
    fn plan_revolved_handles_flat_rod_and_rejects_oversize_hole_and_flange() -> Result<()> {
        use crate::boolean::api_brep::{boolean_difference, boolean_union};
        use crate::primitive::api_primitives::create_cylinder;
        use crate::query::api_queries::edge_closest_point;

        let mut k = Kernel::default();
        let pick_edge = |k: &Kernel, b: &Brep, q: Point3| -> EdgeId {
            b.edge_list()
                .iter()
                .copied()
                .filter_map(|e| {
                    edge_closest_point(k, b, e, q)
                        .ok()
                        .map(|c| (c.closest.distance, e))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, e)| e)
                .unwrap()
        };

        let make_part = |k: &mut Kernel| -> Result<Brep> {
            let rod = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), 1.5, 10.0)?;
            let flat = create_box(k, Point3::new(1.0, -3.0, 2.0), 2.0, 6.0, 9.0)?;
            boolean_difference(k, rod, flat)
        };

        // 1. Standard rod (R = 1.5, z in [0, 10]) with flat x >= 1.0 over z in [2, 10].
        let mut part = make_part(&mut k)?;
        let arc = pick_edge(&k, &part, Point3::new(-1.5, 0.0, 10.0));

        // Ordinary blend below the flat depth (d = 0.4 < R - h = 0.5) stays on the blend session.
        assert!(plan_revolved(&k, &mut part, &[arc], RunOutKind::Chamfer, &[0.4])?.is_none());
        // Exact tangency (d = 0.5 == R - h) and overflow (d = 1.0 > R - h) both plan upfront.
        assert!(plan_revolved(&k, &mut part, &[arc], RunOutKind::Chamfer, &[0.5])?.is_some());

        let plans = plan_revolved(&k, &mut part, &[arc], RunOutKind::Chamfer, &[1.0])?
            .expect("d = 1.0 chamfer must plan");
        assert_eq!(plans.len(), 1);
        assert!((plans[0].centre - Point3::new(0.0, 0.0, 10.0)).length() < 1e-9);
        assert!((plans[0].axis - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-9);
        let RevolvedRunOutSection::Triangle(tri) = plans[0].section else {
            panic!("expected Triangle section");
        };
        assert!(
            tri.iter().all(|p| p.x > 0.0 && p.y.abs() < 1e-9),
            "profile seam should lie in +X air gap: {tri:?}"
        );

        let round_plans = plan_revolved(&k, &mut part, &[arc], RunOutKind::Round, &[1.0])?
            .expect("r = 1.0 round must plan");
        assert_eq!(round_plans.len(), 1);
        assert!(matches!(
            round_plans[0].section,
            RevolvedRunOutSection::Round { .. }
        ));

        // 2. Oversize d >= R (1.5) is rejected.
        assert!(plan_revolved(&k, &mut part, &[arc], RunOutKind::Chamfer, &[1.5])?.is_none());
        assert!(plan_revolved(&k, &mut part, &[arc], RunOutKind::Chamfer, &[2.0])?.is_none());

        // 3. Central hole of radius 0.8 (> R - d = 0.5) on the end face is rejected.
        let hole = create_cylinder(&mut k, Point3::new(0.0, 0.0, -1.0), 0.8, 12.0)?;
        let base_for_hole = make_part(&mut k)?;
        let mut holed = boolean_difference(&mut k, base_for_hole, hole)?;
        let h_arc = pick_edge(&k, &holed, Point3::new(-1.5, 0.0, 10.0));
        assert!(plan_revolved(&k, &mut holed, &[h_arc], RunOutKind::Chamfer, &[1.0])?.is_none());
        // Smaller hole clearance: d = 0.6 leaves R - d = 0.9 > 0.8 -> plans cleanly.
        assert!(plan_revolved(&k, &mut holed, &[h_arc], RunOutKind::Chamfer, &[0.6])?.is_some());

        // 4. Protruding flange (R = 3.0) inside the axial band z in [9.2, 9.6] is rejected.
        let flange = create_cylinder(&mut k, Point3::new(0.0, 0.0, 9.2), 3.0, 0.4)?;
        let mut flanged = boolean_union(&mut k, part, flange)?;
        let f_arc = pick_edge(&k, &flanged, Point3::new(-1.5, 0.0, 10.0));
        assert!(plan_revolved(&k, &mut flanged, &[f_arc], RunOutKind::Chamfer, &[1.0])?.is_none());

        // 5. Coaxial opposite ends on a 2 mm flat-sided rod (R = 1.5, L = 2.0): disjoint 0.6 mm
        // cutter bands (~0.642 mm each) plan cleanly, while overlapping 1.0 mm bands are rejected.
        let short_rod = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 1.5, 2.0)?;
        let short_flat = create_box(&mut k, Point3::new(1.0, -3.0, -1.0), 2.0, 6.0, 4.0)?;
        let mut short = boolean_difference(&mut k, short_rod, short_flat)?;
        let bot_arc = pick_edge(&k, &short, Point3::new(-1.5, 0.0, 0.0));
        let top_arc = pick_edge(&k, &short, Point3::new(-1.5, 0.0, 2.0));
        let both = plan_revolved(
            &k,
            &mut short,
            &[bot_arc, top_arc],
            RunOutKind::Chamfer,
            &[0.6, 0.6],
        )?
        .expect("disjoint opposite-end bands on 2 mm rod must plan");
        assert_eq!(both.len(), 2);
        assert!(plan_revolved(
            &k,
            &mut short,
            &[bot_arc, top_arc],
            RunOutKind::Chamfer,
            &[1.0, 1.0],
        )?
        .is_none());

        Ok(())
    }

    /// A chamfer wider than the side beside it runs out over the next side whichever way that
    /// side's own plane normal points.
    #[test]
    fn a_chamfer_past_a_side_is_planned_whichever_way_the_planes_point() -> Result<()> {
        use crate::curve::curve::Curve;
        use crate::primitive::api_curves::create_line_segment;
        use crate::query::api_queries::edge_closest_point;
        use crate::sweep::api_brep::create_taper_extrude;
        use crate::topology::face::p1::swap_uv;

        let outline = [
            [34.2287, 24.7481],
            [33.4542, 26.6321],
            [27.2470, 33.1332],
            [22.4516, 34.7983],
            [5.5152, 23.8976],
            [5.2110, 22.5073],
            [5.0736, 21.4844],
            [9.7319, 9.0654],
        ];
        // the upright at (5.5152, 23.8976), whose side to the next corner is 1.4232 wide, and
        // the top edge to that corner from the one before
        let picked = [
            Point3::new(5.5152, 23.8976, 6.0),
            Point3::new(0.5 * (22.4516 + 5.5152), 0.5 * (34.7983 + 23.8976), 12.0),
        ];
        let mut k = Kernel::default();
        let mut curves = Vec::new();
        for (a, b) in outline.iter().zip(outline.iter().cycle().skip(1)) {
            curves.push(Curve::from(create_line_segment(
                Vec3::new(a[0], a[1], 0.0),
                Vec3::new(b[0], b[1], 0.0),
            )?));
        }
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let plain = create_taper_extrude(&mut k, &refs, 12.0, 0.0, 3, false)?;
        let faces: Vec<_> = plain.faces().ids().collect();
        for swapped in std::iter::once(None).chain(faces.into_iter().map(Some)) {
            let mut part = create_taper_extrude(&mut k, &refs, 12.0, 0.0, 3, false)?;
            if let Some(f) = swapped {
                let before = plane_normal(&k, &part, f, 1e-9)?;
                swap_uv(&k, &mut part, f)?;
                let after = plane_normal(&k, &part, f, 1e-9)?;
                assert!(
                    matches!((before, after), (Some(a), Some(b)) if a.dot(b) < -0.99),
                    "{f:?} is not turned over"
                );
            }
            let mut edges = Vec::new();
            for p in picked {
                for e in part.edges().ids().collect::<Vec<_>>() {
                    if edge_closest_point(&k, &part, e, p)?.closest.distance < 1e-6 {
                        edges.push(e);
                    }
                }
            }
            assert_eq!(edges.len(), 2);
            let plan = plan_chamfer_cut_past_sides(&k, &mut part, &edges, &[1.43, 1.43], true)?;
            assert!(plan.is_some(), "no plan with {swapped:?} turned over");
        }
        Ok(())
    }

    /// A 20 x 20 prism with a corner cut 1 x 3 and the opposite one cut 3 x 3, each cut's two edges
    /// rounded: 8 and 1 on the first, where the round of 8 takes all that of 1 would, 6 and 6 on the
    /// other, where one ball rounds both. An edge dropped from the first is gone whatever ball fits
    /// the other; one dropped from the other is left sharp.
    #[test]
    fn a_dropped_edge_is_judged_by_its_own_strip() -> Result<()> {
        use crate::curve::curve::Curve;
        use crate::primitive::api_curves::create_line_segment;
        use crate::sweep::api_brep::create_taper_extrude;
        let ring = [
            (1.0, 0.0),
            (20.0, 0.0),
            (20.0, 17.0),
            (17.0, 20.0),
            (0.0, 20.0),
            (0.0, 3.0),
        ];
        let mut k = Kernel::default();
        let mut sides = Vec::new();
        for (i, a) in ring.iter().enumerate() {
            let z = ring[(i + 1) % ring.len()];
            let (a, z) = (Vec3::new(a.0, a.1, 0.0), Vec3::new(z.0, z.1, 0.0));
            sides.push(Curve::from(create_line_segment(a, z)?));
        }
        let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
        let mut b = create_taper_extrude(&mut k, &refs, 20.0, 0.0, 3, false)?;
        let mut picks = Vec::new();
        for (x, y) in [(1.0, 0.0), (0.0, 3.0), (20.0, 17.0), (17.0, 20.0)] {
            for e in b.edges().ids().collect::<Vec<_>>() {
                let (Some(s), Some(t)) = (edge::start_vertex(&b, e)?, edge::end_vertex(&b, e)?)
                else {
                    continue;
                };
                let ends = [vertex::point(&b, s)?, vertex::point(&b, t)?];
                if ends
                    .iter()
                    .all(|p| (p.x - x).abs() + (p.y - y).abs() < 1e-9)
                {
                    picks.push(e);
                }
            }
        }
        assert_eq!(picks.len(), 4);
        let sizes = [8.0, 1.0, 6.0, 6.0];
        for (dropped, sharp) in [
            ([false, true, false, false], None),
            ([true, false, false, false], Some(0)),
            ([false, false, true, false], Some(2)),
            ([false, true, false, true], Some(3)),
        ] {
            let left = leaves_sharp(&k, &mut b, &picks, &sizes, &dropped)?;
            assert_eq!(left, sharp, "dropped {dropped:?}");
        }
        Ok(())
    }

    /// Two or three top edges of a 20 x 30 x 25 block, asked of the one along its 20. A round beside
    /// it stops within it where its radius is 20 or a hair less, and runs past it at 21; of one at each
    /// end both have to stop.
    #[test]
    fn rounds_that_stop_within_an_edge_are_told_from_one_that_runs_past_it() -> Result<()> {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::default(), 20.0, 30.0, 25.0)?;
        let mut picks = Vec::new();
        for middle in [[10.0, 0.0], [0.0, 15.0], [20.0, 15.0], [10.0, 30.0]] {
            for e in b.edges().ids().collect::<Vec<_>>() {
                let (Some(s), Some(t)) = (edge::start_vertex(&b, e)?, edge::end_vertex(&b, e)?)
                else {
                    continue;
                };
                let (s, t) = (vertex::point(&b, s)?, vertex::point(&b, t)?);
                let off = (s.x + t.x - 2.0 * middle[0]).abs() + (s.y + t.y - 2.0 * middle[1]).abs();
                if off + (s.z + t.z - 50.0).abs() < 1e-9 {
                    picks.push(e);
                }
            }
        }
        let &[asked, left, right, across] = picks.as_slice() else {
            panic!("{picks:?}");
        };
        for (rounds, sizes, within) in [
            (vec![left], vec![20.0], true),
            (vec![left], vec![20.0 - 5e-5], true),
            (vec![left], vec![12.0], true),
            (vec![left], vec![21.0], false),
            (vec![left, right], vec![18.0, 18.0], true),
            (vec![left, right], vec![18.0, 21.0], false),
            (vec![across], vec![12.0], false),
        ] {
            let edges: Vec<EdgeId> = std::iter::once(asked).chain(rounds).collect();
            let each: Vec<f64> = std::iter::once(3.0).chain(sizes).collect();
            let got = rounds_end_within(&k, &mut b, &edges, &each)?;
            assert_eq!(got, within, "{each:?}");
        }
        Ok(())
    }
}
