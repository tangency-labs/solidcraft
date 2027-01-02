//! (not upstream) The plan of a convex blend whose contact line on a flat face runs off that
//! face across a concave edge into the wall standing on it: for an application that builds the
//! blend as if the wall's solid were not there, then gives back the body's material within the
//! wall carried on through the face (tangency-labs/solidcore#3466, T-6921).
//!
//! A disc's bottom rim rounded where a boss stands on the bottom face near the rim: the bottom
//! face between the rim and the boss's foot is narrower than the round, so the round's contact
//! line on it would lie inside the boss's foot. The executives refuse the round there ("the
//! blend runs off a face into the material"), and where the boss's foot touches the rim, so
//! the face narrows to a point, as a face that "no blend of any size fits". The round users
//! draw is the round of the disc, kept at its radius, cut off by the boss's wall carried on up
//! into the disc: the boss stays whole, and the round dies out where the wall meets the rim.
//!
//! [`plan`] finds where that applies and measures it. For each flat face beside a picked edge,
//! the concave edges of that face that are not picked and whose other face (the wall) is ruled
//! square to the face (a plane square to it, a cylinder about an axis square to it, or a
//! surface of extrusion along its normal) and which close up into loops are the feet of walls
//! the blend can run into; a loop within the blend's reach of a picked edge is planned as a
//! [`WallColumn`]: the loop's pieces in the face's plane, oriented end to end, and how far the
//! column reaches either side of the face. The application then:
//!
//! 1. sweeps each loop along the face's normal into the walls' side, past the body (the
//!    walls' column below the face), and cuts it from the body: the walls' solid is gone and
//!    the face runs on across their feet;
//! 2. blends the picked edges on that body, as asked;
//! 3. sweeps each loop through the face from below the body to [`WallColumn::above`] into the
//!    face's material (the whole column), and joins the body's material within it back on.
//!
//! The material within a column is then the body's, untouched; outside every column it is the
//! blend on the body without the walls. So the blend keeps its radius and stops on each wall
//! carried on through the face, the trim a blend that overflows a face gets
//! ([`crate::blend::fillet_overflow`]), here across a concave edge.
//!
//! The face the contact line runs off can also be a bore's wall, and the wall it runs into the
//! flat floor of that bore (solidcraft#22150: a slot's rim rounded wider than the strip of the
//! bore between the slot and the floor). The bore is then carried on below its floor
//! ([`WallColumn::bore`]), so the strip runs on, and the body's material below the floor is given
//! back, out past where the round reaches. [`plan_bores`] reads these, apart from [`plan`]: a flat
//! face beside the same edge can have a wall within [`REACH`] that the round stays clear of (the
//! side of a wide groove), so a column of [`plan`]'s does not say that the bore is not the way.
//!
//! A foot left open (tangency-labs/solidcraft#18424). The feet of a wall need not close into a
//! loop: a pocket's cylinder wall that crosses a ledge's rim a few degrees off tangent stands
//! on the ledge along an arc that ends on the rim at both ends, where the ledge narrows to a
//! point, and the rim is the picked edge. Such a foot is planned as the wall's own cylinder
//! carried on whole ([`WallColumn::open_ends`]; a circular cylinder only, each end a vertex of
//! a picked edge of the face, the picked edges within its circle, as a cavity's wall has them:
//! the box cut away is then the one over the whole body, and a post's wall, whose box round
//! the circle would cross the picked edges, is not planned): past the foot's ends the cylinder
//! leaves the ledge's side of the rim, so within the blend's reach the column gives back only
//! what stands behind the wall. The picked edges past those ends lie between other faces than
//! the body without the walls has there (the face below the rim and the wall standing at the
//! ledge's level), so they are no edges of the blend of step 2: [`turns`] names them,
//! and the application blends them after step 3, on the body the first blend left. Each ends
//! at the foot's end as a blend ends alone (`blend_corner::end`'s End: the edge runs on there,
//! a few degrees off tangent, into the edge the wall carried on cut in the face below, so the
//! End is the smooth vertex's, cut square to the edge, or, where it reads that edge as turning
//! towards the blend, the blend run on until it runs out on the wall). The result is the step
//! the two blends' different sections make at the foot's end: the ledge's blend stops on the
//! wall and dies out where the ledge does, and the blend past it ends there.
//!
//! The box cut away for such a foot is the one over the whole body, and the column given back
//! is the body's material outside the wall's circle, all round. So only the picked edges of
//! the planned faces, with those linked to them, are blended in step 2, each linked set as a
//! blend of its own ([`Turns::first`]): the application can then tell which of them the walls
//! given back left nothing of. Every other picked edge is blended after step 3 too
//! ([`Turns::second`]): step 1 cuts away an edge on the walls' side of the face, and step 3
//! gives back, with the column, the material a blend of step 2 took off an edge within it.
//!
//! The same holds beside a loop's column, which reaches [`ABOVE`] sizes into the face's
//! material: through a plate thinner than that, to the edges of its far side. A picked edge that
//! is not in the plane of the column's face, near enough for its blend to lie in the column, is
//! blended after step 3 too, with those it meets in corners. A face of whose picked edges that
//! is so (a plate with a post on each side) has its own columns left to that later blend, which
//! the application builds as it builds a blend asked alone.
//!
//! An open run of planar walls (T-7242). A wall that is a plane need not stand square to the
//! face, and its feet need not close a loop either: an overhang leans out over the face
//! beside the picked edge. The feet of the planes off square to the face are grouped into
//! runs joined end to end, and a run within the blend's reach is planned as a column of
//! half-spaces ([`WallColumn::half_spaces`]): each wall carried on through the face along
//! its own slope, their common part where the walls bound a convex piece of material, their
//! union where the run wraps round a gap. A cylinder about an axis along the face (a round hub
//! that a flat arm runs into) meets it in straight feet too: it joins these runs, carried on as
//! its whole cylinder.
//!
//! Where the two meet on one face. The feet of the walls ruled along the normal are settled
//! first: they are accounted for where each of their chains closes into a loop or is a
//! cylinder's foot carried on, and the loops and cylinders are then planned beside the runs of
//! the planes off square. Where they are not (a chain left open that is no such cylinder's,
//! or feet that run in no chains), no loop and no cylinder of that face is planned, and the
//! planes square to the face join the other open runs; only a run with a wall leaning over the
//! face or round along it is planned. So the foot left open of a cylinder square to the face is
//! planned as a column swept along the normal, as a loop is, and never as a half-space; a planar
//! wall's is planned as a half-space, and only in such a run. [`WallColumn::open`] tells either
//! from a loop's column, and [`WallColumn::leaves_no_room`] tells the walls beside which a
//! blend of any size has no room on the face.
//!
//! A wall standing on a sphere (a ball with a leg, its flat's rim rounded beside the leg) has no
//! one direction to sweep its foot along, so [`plan_on_spheres`] plans it apart, as a
//! [`SphereWall`]: a box round the wall's foot, and how far the wall is carried on into the ball.
//! The application takes the part within the box less the ball as the wall's solid, moves that
//! solid's faces on the sphere inwards (an offset, which extends the walls), and goes on as
//! above. [`sphere_faces`] and [`on_feet`] tell it that the solid it has is the wall's alone.
//!
//! | Rust          | What                                                                 |
//! |---------------|----------------------------------------------------------------------|
//! | [`plan`]      | each wall loop a picked edge's blend can run into, as a column       |
//! | [`plan_bores`] | each bore beside a picked edge carried on below its floor, as a column |
//! | [`turns`]     | the picked edges blended without the walls, and those blended after  |
//! | [`WallColumn`] | the loop's pieces and the column's reach either side of the face    |
//! | [`WallPiece`] | one piece of a loop: a line, a circular arc, or an edge's own NURBS  |
//! | [`HalfSpace`] | one wall of an open run, carried on along its slope or its axis      |
//! | [`EarlierRound`], [`carried_round_edges`] | an earlier round beside such a wall, and the edges it is carried on along |
//! | [`plan_on_spheres`] | each wall loop on a sphere a picked edge's round can run into  |
//! | [`SphereWall`] | the box round the loop and how far the wall is carried on           |
//! | [`sphere_faces`] | the faces of the wall's solid on the sphere, and their outline    |
//! | [`on_feet`]   | whether points of that outline lie on the loop                       |

use crate::blend::blend_refusal::tangent_chain;
use crate::blend::carried_face::face_normal_at;
use crate::blend::fill_past_rim::{exact_implicit_of, exact_ruling, Ruling, SQUARE};
use crate::blend::fillet_executive::session::BAND_CHAIN_TANGENCY;
use crate::blend::fillet_overflow::outward_plane;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::past_opening::join_run_on;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_surface::p1::BSplineSurface;
use crate::query::api_queries::{
    brep_bounding_box, edge_bounding_box, edge_closest_point, face_normal_at_edge,
};
use crate::surface::implicit::Implicit;
use crate::surface::surface::SurfaceKind;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "blend::round_into_wall";

/// How far past a picked edge, in blend sizes, a wall's foot can be for the blend to run into
/// it: the contact line on the face lies the size times the cotangent of half the edge's angle
/// from the edge, at most twice the size for an edge of 53 degrees or more; three sizes take
/// sharper edges too. A loop past it is not planned (its column would give back nothing the
/// blend takes).
pub const REACH: f64 = 3.0;

/// How far the column reaches into the face's material, in blend sizes: past the contact line
/// on the picked edge's other face for an edge of 37 degrees or more (`cot(18.5 deg) = 3`).
pub const ABOVE: f64 = 3.0;

/// Samples along each piece of a loop for the distance to a picked edge (a filter only: a loop
/// planned that the blend does not reach gives back nothing).
const SAMPLES: u32 = 16;

/// One piece of a wall loop in the face's plane, oriented along the loop.
#[derive(Debug, Clone, PartialEq)]
pub enum WallPiece {
    /// The line from `a` to `b` (the foot of a planar wall).
    Line {
        /// Its start.
        a: Point3,
        /// Its end.
        b: Point3,
    },
    /// The arc about `center`, counter-clockwise about the unit `axis` from the unit
    /// `reference` through `sweep` radians (0 < `sweep` <= 2 pi): the foot of a cylinder wall.
    Arc {
        /// The centre, in the face's plane.
        center: Point3,
        /// The axis (along or against the face's normal).
        axis: Vec3,
        /// The direction of the arc's start from the centre.
        reference: Vec3,
        /// The radius.
        radius: f64,
        /// The sweep, radians.
        sweep: f64,
    },
    /// A NURBS curve: the foot of a wall that is a surface of extrusion along the face's
    /// normal, the edge's own curve over its interval (run backwards where the loop does).
    Nurbs {
        /// The degree.
        degree: usize,
        /// The control points, Cartesian, with their weights.
        points: Vec<[f64; 4]>,
        /// The clamped knot vector (points + degree + 1 knots).
        knots: Vec<f64>,
    },
}

/// A wall loop the blend runs into, as the column the application sweeps from it.
#[derive(Debug, Clone, PartialEq)]
pub struct WallColumn {
    /// The flat face the walls stand on.
    pub face: FaceId,
    /// The loop's pieces moved to [`Self::above`] against [`Self::up`] (into the face's
    /// material), each one's end the next one's start, the last's the first's: the start of the
    /// column swept from there along [`Self::up`] to the face.
    pub pieces: Vec<WallPiece>,
    /// The face's outward normal: from the face towards the walls (unit).
    pub up: Vec3,
    /// How far along [`Self::up`] from the face the box below reaches: past the body.
    pub below: f64,
    /// How far against [`Self::up`] (into the face's material) the column reaches.
    pub above: f64,
    /// The box below's outline in the face's plane, a rectangle around the loop grown by the
    /// blend's size, corner to corner.
    pub box_corners: [Point3; 4],
    /// Not the fork's: for an open run of planar walls, a second outline to try where the first
    /// gives nothing ([`Self::drawn_in`]). For walls all square to the face, only [`BESIDE`] of
    /// the size past the walls' feet, so that another opening close beside the walls lies
    /// outside it. For a run with a leaning wall, that of the walls alone where the first is
    /// wider ([`wide_outline`]). `None` for any other column.
    pub beside: Option<[Point3; 4]>,
    /// A point of the loop, for messages.
    pub at: Point3,
    /// How near an edge of the part without the walls is to a picked edge's middle point to be
    /// that edge found again: the larger of the body's tolerance and a millionth of the size.
    pub tolerance: f64,
    /// Not the fork's (T-7366): the walls stand outside the loop, as a cavity's round its
    /// floor, and not inside it, as a boss's: the loop is the face's outline, and the picked
    /// edges lie within it. The box below then reaches over the whole body
    /// ([`Self::box_corners`]), and the column is the body's material outside the loop.
    pub outside: bool,
    /// Not the fork's (SolidCraft #18424): the two vertices a foot left open ends at, each on
    /// a picked edge of [`Self::face`], where the column is the wall's own cylinder carried on
    /// past them ([`Self::pieces`] its whole circle; the wall stands outside it,
    /// [`Self::outside`]). `None` for a foot that closes into a loop and for an open run of
    /// planes ([`Self::half_spaces`]).
    pub open_ends: Option<[VertexId; 2]>,
    /// Not the fork's (T-7242): an open run of feet of walls that are planes, at any slope
    /// (an overhang leaning over the face, a wall whose feet close no loop). Each wall is
    /// carried on through the face along its own slope, as the half-space on its material side
    /// of its plane. The column is the slab below the face within [`Self::box_corners`], cut to
    /// all the run's half-spaces together (the walls of one solid). A round wall whose axis lies
    /// along the face is carried on as its whole cylinder. Empty for a loop and for a cylinder
    /// square to the face carried on ([`Self::open_ends`]).
    pub half_spaces: Vec<HalfSpace>,
    /// The faces of the round walls among [`Self::half_spaces`].
    pub round_walls: Vec<FaceId>,
    /// How [`Self::half_spaces`] make the walls' material: `true` where it is their common
    /// part (the walls bound a convex piece of material, an overhang with its end), `false`
    /// where it is their union (the run wraps round a gap in the material, a window's sides).
    pub convex: bool,
    /// The face is a bore's wall and the column the bore carried on below its floor
    /// (solidcraft#22150): [`Self::pieces`], its circle, swept [`Self::above`] along [`Self::up`]
    /// to the floor is cut from the body, and the body's material in the same slab within this
    /// radius of the bore's axis is given back. [`Self::box_corners`] is the square round that
    /// circle then, and [`Self::below`] is not read.
    pub bore: Option<f64>,
    /// Not the fork's: each picked edge of [`Self::face`] that ends on the foot of an earlier
    /// round carrying one wall on ([`smooth_feet`]) and comes from in front of that wall, with
    /// the wall's place in [`Self::half_spaces`].
    pub into_walls: Vec<(EdgeId, usize)>,
    /// Not the fork's: the rounds made earlier along the walls of [`Self::half_spaces`], each
    /// where it ends beside a picked edge. A round, and a chamfer that stays within them, ends on them
    /// ([`EarlierRound::ends_blend`]), so the walls' material carried on is given the same rounds.
    pub rounds: Vec<EarlierRound>,
}

/// Not the fork's: a round made earlier on the edge between a wall and the face across a picked
/// edge ([`WallColumn::rounds`]). It ends on the face the walls stand on, at that picked edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EarlierRound {
    /// Where the wall's foot carried on meets the picked edge carried on: the sharp edge the
    /// round took off ran through here.
    pub at: Point3,
    /// The direction of that sharp edge into the material of the face the walls stand on (unit).
    pub along: Vec3,
    /// Along the face across the picked edge into the wall's material, and down the wall into the
    /// material (unit, both square to [`Self::along`]).
    pub sides: [Vec3; 2],
    /// The round's radius.
    pub radius: f64,
    /// How far from the picked edge, on the face the walls stand on, the round took the wall's
    /// foot off.
    pub off: f64,
    /// The tangent of half the angle between the outward normals of the two faces at the picked
    /// edge: a ball of radius 1 on both touches them this far from the edge (1 where the edge is
    /// square, more where it is sharper).
    pub spread: f64,
}

/// A rectangle's corners and how far it is swept ([`EarlierRound::stock`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stock {
    /// The corners, in order.
    pub corners: [Point3; 4],
    /// The length of the sweep.
    pub length: f64,
}

/// How far back an earlier round starts before the face its wall stands on, and how far to the
/// sides the block it starts on reaches, in its radii ([`EarlierRound::stock`]).
const ROUND_ROOM: f64 = 4.0;

/// How near to square to the round, and how bowed, an edge must be to be its section
/// ([`turns_before_face`]), in its radii.
const SECTION: f64 = 1e-3;

/// How far past the chord of the round's section the corner of [`EarlierRound::parted`] reaches, in
/// the round's radii: past the round, and no further into the material than that.
const PAST_CHORD: f64 = 0.05;

impl EarlierRound {
    /// Whether a blend of `size` at the picked edge ends on this round. A round always does, and
    /// on the wall as well where its line on the face the walls stand on is further from that edge
    /// than the round took the foot off: the end of such a round away from the walls is parted
    /// between the two (`nx1_end/run_on.rs`). A chamfer by one distance past that ends on the wall
    /// alone.
    pub fn ends_blend(&self, size: f64, round: bool, tolerance: f64) -> bool {
        round || self.set_back(size, round) <= self.off + tolerance
    }

    /// Whether such a blend's line stays clear of the round's end, by more than `tolerance`: the
    /// blend then ends on the round alone, and not where the round and the wall meet.
    pub fn holds_blend(&self, size: f64, round: bool, tolerance: f64) -> bool {
        self.set_back(size, round) <= self.off - tolerance
    }

    /// The two blocks the round is carried on with, for such a blend on the face with the outward
    /// normal `up`, both swept along [`Self::along`]. The first is put against the walls'
    /// material, and the round starts back on it: its edge is the round's sharp edge, and it ends
    /// past the face at every corner. The second holds the material twice as far in as the blend
    /// takes any, and ends square to the round.
    pub fn stock(&self, up: Vec3, size: f64, round: bool) -> [Stock; 2] {
        let reach = self.radius * ROUND_ROOM;
        let [across, down] = self.sides;
        let into = -self.along.dot(up);
        // how far the face lies past the round's edge, a unit along either side, where it crosses
        // that edge at a slant
        let rise = [across, down].map(|side| side.dot(up));
        let past = rise.iter().map(|r| r.max(0.0)).sum::<f64>();
        let slant = rise.iter().map(|r| r.abs()).sum::<f64>();
        let square = |from: Point3, side: f64| {
            [
                from,
                from + across * side,
                from + (across + down) * side,
                from + down * side,
            ]
        };
        let back = self.at - self.along * (2.0 * reach);
        let far = (2.0 * self.set_back(size, round) + self.radius * slant) / into;
        let corner = self.at - across * self.radius - down * reach - self.along * reach;
        [
            Stock {
                corners: square(back, reach),
                length: 2.0 * reach + reach * past / into,
            },
            Stock {
                corners: square(corner, 2.0 * reach),
                length: reach + far,
            },
        ]
    }

    /// Two blocks that meet in the section square to the round at `start` along its sharp edge
    /// ([`turns_before_face`]), the second swept against [`Self::along`]. The first is the corner
    /// the round took off, from there to past the face with the outward normal `up`: it lies between
    /// the sharp edge and the lines the round touches its two faces along, and holds nothing else
    /// but material just under the round. The second holds all of the round behind that section
    /// that [`Self::stock`] makes.
    pub fn parted(&self, up: Vec3, start: f64) -> [Stock; 2] {
        let [across, down] = self.sides;
        let section = self.at + self.along * start;
        // the ball touches a face this far from the sharp edge: more than its radius where the
        // edge is sharper than square
        let touch = self.radius * (1.0 + across.dot(down)) / across.cross(down).length();
        let bisector = across + down;
        let inner = touch * 0.5 + self.radius * PAST_CHORD / bisector.length();
        let slant = across.dot(up).abs() + down.dot(up).abs();
        let side = 2.0 * self.radius + touch;
        let from = section - bisector * self.radius;
        [
            Stock {
                corners: [
                    section,
                    section + across * touch,
                    section + bisector * inner,
                    section + down * touch,
                ],
                length: self.radius - start + touch * slant / -self.along.dot(up),
            },
            Stock {
                corners: [
                    from,
                    from + across * side,
                    from + bisector * side,
                    from + down * side,
                ],
                length: self.radius * (2.0 * ROUND_ROOM + 1.0) + start,
            },
        ]
    }

    /// How far from the picked edge such a blend touches its two faces.
    pub fn set_back(&self, size: f64, round: bool) -> f64 {
        if round {
            size * self.spread
        } else {
            size
        }
    }
}

/// How far from square to the face a wall's slope must be to lean over it (one minus the
/// cosine of the angle between the slope and the face's inward normal): about 0.08 degrees.
pub const LEANS: f64 = 1e-6;

/// How far past the feet of walls square to their face the outline [`WallColumn::beside`]
/// reaches, in blend sizes. A blend between such walls ends on them, so any reach past them
/// will do; another opening nearer than this is not told apart.
pub const BESIDE: f64 = 0.125;

impl WallColumn {
    /// Whether the edge `e`, off the bore's wall, comes within the blend's `size` of the slab
    /// that a bore's column gives back ([`Self::bore`]): a blend of it made before could be
    /// undone there. `false` for any other column.
    ///
    /// # Errors
    /// The kernel's errors reading the edge.
    fn bore_gives_back(&self, k: &Kernel, b: &Brep, e: EdgeId, size: f64) -> Result<bool> {
        if self.bore.is_none() || edge::faces(b, e, None)?.contains(&self.face) {
            return Ok(false);
        }
        for i in 0..=2 * SAMPLES {
            let p = edge_point(k, b, e, f64::from(i) / f64::from(2 * SAMPLES))?;
            let over = (p - self.at).dot(self.up);
            if self.covers(p, size) && !(over > size || over < -self.above - size) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The column with its nearer outline ([`Self::beside`]), where it has one.
    pub fn drawn_in(&self) -> Option<WallColumn> {
        self.beside.map(|box_corners| WallColumn {
            box_corners,
            beside: None,
            ..self.clone()
        })
    }

    /// Whether the blend along the picked edge `e` ends before `p`, a point of that edge: the
    /// edge ends on an earlier round's foot ([`Self::into_walls`]) and `p` lies behind the wall
    /// that round carries on. The blend stops on the wall's plane, and the rest of the edge, up to
    /// the round's foot, stays as it was. Behind another wall's plane it does not: that may run
    /// over free ground.
    pub fn ends_before(&self, e: EdgeId, p: Point3) -> bool {
        self.into_walls.iter().any(|&(q, wall)| {
            q == e
                && self
                    .half_spaces
                    .get(wall)
                    .is_some_and(|h| h.holds(p, self.tolerance))
        })
    }

    /// Whether `p` lies within the column's outline grown by `by`, seen along [`Self::up`]. A
    /// NaN counts as within.
    fn covers(&self, p: Point3, by: f64) -> bool {
        within(&self.box_corners, p, by)
    }

    /// Whether the part's material at `p`, on the column's face, may be given back with it:
    /// within its outline and, where that is one carried on past a leaning wall
    /// ([`wide_outline`]), within the walls' own outline or behind one of the walls. Nothing is
    /// given back deeper in the part than the column reaches ([`Self::above`]).
    fn gives_back(&self, p: Point3) -> bool {
        let too_deep = (p - self.at).dot(self.up) < -(self.above + self.tolerance);
        if too_deep || !self.covers(p, self.tolerance) {
            return false;
        }
        let Some(own) = self.beside.filter(|_| self.leans()) else {
            return true;
        };
        within(&own, p, self.tolerance)
            || self.half_spaces.iter().any(|h| h.holds(p, self.tolerance))
    }

    /// Whether the column of an open run of square walls holds part of an edge of `picked` that
    /// is not on its face, within the blend's `size` of its outline: the body's material given
    /// back in the column would undo that edge's blend.
    ///
    /// # Errors
    /// The kernel's errors reading the edges.
    pub fn holds_another(
        &self,
        k: &Kernel,
        b: &Brep,
        picked: &[EdgeId],
        size: f64,
    ) -> Result<bool> {
        if self.half_spaces.is_empty() || self.leans() {
            return Ok(false);
        }
        for &e in picked {
            if edge::faces(b, e, None)?.contains(&self.face) {
                continue;
            }
            for i in 0..=2 * SAMPLES {
                let p = edge_point(k, b, e, f64::from(i) / f64::from(2 * SAMPLES))?;
                if self.covers(p, size) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Whether every point of `points` (a picked edge's) lies in the plane of the column's face:
    /// the edges that run into the column's walls do.
    fn in_plane(&self, points: &[Point3]) -> bool {
        points
            .iter()
            .all(|&p| (p - self.at).dot(self.up).abs() <= self.tolerance)
    }

    /// Whether the material given back in a loop's column may undo the blend of `size` on an
    /// edge through `points`, or the cut of its box take the edge away: a point within the box's
    /// outline (the loop grown by the size) and no deeper in the part than the size past the
    /// column's end. `false` for the columns of feet that close no loop ([`Self::open`]).
    fn takes_back(&self, points: &[Point3], size: f64) -> bool {
        !self.open()
            && points.iter().any(|&p| {
                (p - self.at).dot(self.up) > -(self.above + size)
                    && within(&self.box_corners, p, 0.0)
            })
    }

    /// Whether a wall of the column leans over its face: a half-space whose slope is more than
    /// [`LEANS`] off square to the face. A column of walls all square to the face (a boss, a
    /// cavity's sides) does not. A round wall whose axis lies along the face counts as leaning:
    /// its slope is that axis.
    pub fn leans(&self) -> bool {
        self.half_spaces
            .iter()
            .any(|h| -h.slope.dot(self.up) < 1.0 - LEANS)
    }

    /// Whether a wall of the column is a cylinder about an axis along the face, carried on as its
    /// whole cylinder ([`Self::half_spaces`]).
    pub fn round(&self) -> bool {
        let mut pieces = self.half_spaces.iter().flat_map(|h| &h.pieces);
        pieces.any(|p| matches!(p, WallPiece::Arc { .. }))
    }

    /// Whether the column holds part of an edge of `picked` that lies above its face, within the
    /// blend's `size` of its outline: the material given back there would undo that edge's blend.
    ///
    /// # Errors
    /// The kernel's errors reading the edges.
    pub fn holds_above(&self, k: &Kernel, b: &Brep, picked: &[EdgeId], size: f64) -> Result<bool> {
        for &e in picked {
            for i in 0..=2 * SAMPLES {
                let p = edge_point(k, b, e, f64::from(i) / f64::from(2 * SAMPLES))?;
                if (p - self.at).dot(self.up) > self.tolerance && self.covers(p, size) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Whether the column is of walls whose feet close no loop on the face: a foot left open,
    /// carried on as its wall's cylinder ([`Self::open_ends`]), or an open run of planar walls
    /// and cylinders along the face, each carried on as itself ([`Self::half_spaces`]). Where
    /// the application's build with such columns fails, the loops' columns alone are what it
    /// built before feet that close no loop were planned.
    pub fn open(&self) -> bool {
        self.open_ends.is_some() || !self.half_spaces.is_empty()
    }

    /// Whether a wall of the column leaves a blend of any size no room on its face beside a
    /// picked edge: a wall leaning over the face ([`Self::leans`]: the face under it narrows
    /// to nothing along its foot), or a wall whose foot ends on the picked edges
    /// ([`Self::open_ends`]: the face narrows to a point between the foot and the edge). A
    /// blend refused as having no room is built into the walls only where one does: beside
    /// walls square to the face on feet that close into loops, that refusal is of the blend's
    /// size alone.
    pub fn leaves_no_room(&self) -> bool {
        self.leans() || self.open_ends.is_some()
    }
}

/// One planar wall of an open run carried on through the face ([`WallColumn::half_spaces`]): a
/// rectangle square to [`Self::slope`], one side along the wall's foot (extended well past its
/// ends) and the rest on the wall's material side, swept along the slope by [`Self::length`]
/// from above the face to below the column. Its side through the foot lies in the wall's plane.
/// For a round wall whose axis lies along the face: its circle, swept along the axis past the
/// column's outline at both ends.
#[derive(Debug, Clone, PartialEq)]
pub struct HalfSpace {
    /// The rectangle's sides, end to end, or the circle.
    pub pieces: Vec<WallPiece>,
    /// In the wall's plane, square to its foot, down through the face (unit); a round wall's
    /// axis.
    pub slope: Vec3,
    /// How far the outline is swept along [`Self::slope`].
    pub length: f64,
}

impl HalfSpace {
    /// Whether `p` lies on the wall's material side of its plane, or within `by` of the plane.
    fn holds(&self, p: Point3, by: f64) -> bool {
        // the rectangle's second side runs from the wall's foot into its material, in the plane
        // square to the slope that the foot lies in: square to the wall
        match self.pieces.get(1) {
            Some(WallPiece::Line { a, b }) => {
                let into = *b - *a;
                (p - *a).dot(into) >= -by * into.length()
            }
            _ => true,
        }
    }
}

/// How a wall stands on the face: its foot a line, an arc of the cylinder about `axis`, or a
/// curve of a surface of extrusion.
#[derive(Debug, Clone, Copy)]
enum Wall {
    Plane,
    Cylinder {
        origin: Point3,
        axis: Vec3,
        radius: f64,
    },
    Extrusion,
}

fn invalid(why: &'static str) -> SolidError {
    SolidError::invalid_input(OP, why)
}

/// How face `w` stands on a face of outward normal `up`, where it is ruled along `up`:
/// a plane holding `up`, a cylinder about an axis along `up` (both read exactly), or a surface
/// of extrusion whose extrusion vector is along `up`. `None` otherwise.
fn wall_of(k: &Kernel, b: &Brep, w: FaceId, up: Vec3) -> Result<Option<Wall>> {
    match exact_ruling(k, b, w)? {
        Some(r @ Ruling::Plane { .. }) => return Ok(r.holds(up).then_some(Wall::Plane)),
        Some(
            r @ Ruling::Axis {
                origin,
                axis,
                radius,
            },
        ) => {
            return Ok(r.holds(up).then_some(Wall::Cylinder {
                origin,
                axis,
                radius,
            }));
        }
        None => {}
    }
    let Some(surface) = crate::topology::face::p2::surface(b, w)? else {
        return Ok(None);
    };
    match surface.kind() {
        SurfaceKind::SurfOfExtrusion(x) => {
            let v = x.extrusion_vector();
            let len = v.length();
            if len > 0.0 && len.is_finite() && (v / len).cross(up).length() <= SQUARE {
                return Ok(Some(Wall::Extrusion));
            }
        }
        SurfaceKind::BSpline(s) if net_is_extrusion(s, up)? => {
            return Ok(Some(Wall::Extrusion));
        }
        _ => {}
    }
    Ok(None)
}

/// Whether the B-spline surface `s` is an extrusion along `up`, read from its net: in one
/// direction it is of degree 1 with two rows of points, each point of the second row the
/// matching point of the first moved by one vector along `up` (to the rounding of the points,
/// relative to the net's size), with the same weight. Every ruling of the surface is then that
/// vector's line, exactly as the net holds it.
fn net_is_extrusion(s: &BSplineSurface, up: Vec3) -> Result<bool> {
    use crate::nurbs::b_spline_surface::p1::SurfParamType;
    use crate::nurbs::math::NOW;
    let (nu, nv, points) = s.control_points()?;
    let at = |i: usize, j: usize| points.get(i * nv + j).copied();
    let cart = |p: crate::nurbs::math::CPoint| {
        let w = if p.w == NOW { 1.0 } else { p.w };
        (Point3::new(p.x / w, p.y / w, p.z / w), p.w)
    };
    let size = points
        .iter()
        .map(|p| (cart(*p).0 - Point3::ZERO).length())
        .fold(0.0_f64, f64::max)
        .max(1.0);
    let tol = 1e-12 * size * 16.0;
    // the pairs of points across the degree-1 direction
    let pairs: Vec<(usize, usize, usize, usize)> = if s.degree(SurfParamType::U) == 1 && nu == 2 {
        (0..nv).map(|j| (0, j, 1, j)).collect()
    } else if s.degree(SurfParamType::V) == 1 && nv == 2 {
        (0..nu).map(|i| (i, 0, i, 1)).collect()
    } else {
        return Ok(false);
    };
    let mut shift: Option<Vec3> = None;
    for (i0, j0, i1, j1) in pairs {
        let (Some(a), Some(b)) = (at(i0, j0), at(i1, j1)) else {
            return Ok(false);
        };
        let ((pa, wa), (pb, wb)) = (cart(a), cart(b));
        if (wa - wb).abs() > tol.max(1e-14 * wa.abs()) {
            return Ok(false);
        }
        let d = pb - pa;
        match shift {
            None => shift = Some(d),
            Some(first) if (d - first).length() > tol => return Ok(false),
            Some(_) => {}
        }
    }
    let Some(d) = shift else {
        return Ok(false);
    };
    let len = d.length();
    Ok(len > tol && (d / len).cross(up).length() <= SQUARE.max(tol / len))
}

/// The edge's curve at the fraction `s` of its interval.
fn edge_point(k: &Kernel, b: &Brep, e: EdgeId, s: f64) -> Result<Point3> {
    let ivl = b.edge(e)?.interval;
    let curve = edge::curve(b, e)?.ok_or_else(|| invalid("a wall's foot without a curve"))?;
    curve.evaluate_point(k, ivl.evaluate(s))
}

/// The piece of the loop along edge `e`, entered at `from` (its start vertex, else its end:
/// `reversed`), on a wall of kind `wall`.
fn piece(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    reversed: bool,
    wall: Wall,
    up: Vec3,
) -> Result<Option<WallPiece>> {
    let (s, t) = if reversed { (1.0, 0.0) } else { (0.0, 1.0) };
    let a = edge_point(k, b, e, s)?;
    let z = edge_point(k, b, e, t)?;
    Ok(match wall {
        Wall::Plane => Some(WallPiece::Line { a, b: z }),
        Wall::Extrusion => nurbs_of(k, b, e, reversed)?,
        Wall::Cylinder {
            origin,
            axis,
            radius,
        } => {
            let center = origin + axis * (a - origin).dot(axis);
            let Ok(reference) = (a - center).unitize() else {
                return Ok(None);
            };
            let mid = edge_point(k, b, e, 0.5)?;
            let closed = edge::is_closed(b, e)?;
            let angle = |n: Vec3, p: Point3| {
                let side = n.cross(reference);
                let v = p - center;
                let a = crate::math::det::atan2(v.dot(side), v.dot(reference));
                if a < 0.0 {
                    a + std::f64::consts::TAU
                } else {
                    a
                }
            };
            let mut found = None;
            for n in [up, -up] {
                let m = angle(n, mid);
                let sweep = if closed {
                    std::f64::consts::TAU
                } else {
                    angle(n, z)
                };
                if sweep > 0.0 && m < sweep {
                    found = Some(WallPiece::Arc {
                        center,
                        axis: n,
                        reference,
                        radius,
                        sweep,
                    });
                    break;
                }
            }
            found
        }
    })
}

/// A loop of wall feet: each edge, with whether the loop runs it from its end to its start.
type Loop = Vec<(EdgeId, bool)>;

/// The edge's curve over its interval as NURBS data, run backwards where `reversed` (its points
/// in reverse order, its knots mirrored in their span); `None` for a curve with no clamped
/// B-spline form.
fn nurbs_of(k: &Kernel, b: &Brep, e: EdgeId, reversed: bool) -> Result<Option<WallPiece>> {
    let Some(c) = edge::create_trimmed_nurbs_curve(k, b, e)? else {
        return Ok(None);
    };
    let Some(bs) = crate::blend::fillet_corner::p1::nurbs_curve(&c).ok() else {
        return Ok(None);
    };
    let can = bs.canonical()?;
    let degree = can.degree;
    let mut knots = Vec::new();
    for (&u, &m) in can.knots.iter().zip(&can.knot_multiplicities) {
        knots.extend(std::iter::repeat_n(u, m));
    }
    let clamped = can.knot_multiplicities.first().is_some_and(|&m| m > degree)
        && can.knot_multiplicities.last().is_some_and(|&m| m > degree);
    if !clamped || knots.len() != can.control_points.len() + degree + 1 {
        return Ok(None);
    }
    let mut points: Vec<[f64; 4]> = can
        .control_points
        .iter()
        .enumerate()
        .map(|(i, p)| [p.x, p.y, p.z, can.weights.get(i).copied().unwrap_or(1.0)])
        .collect();
    if reversed {
        points.reverse();
        let (lo, hi) = (
            knots.first().copied().unwrap_or(0.0),
            knots.last().copied().unwrap_or(0.0),
        );
        knots = knots.iter().rev().map(|u| lo + hi - u).collect();
    }
    Ok(Some(WallPiece::Nurbs {
        degree,
        points,
        knots,
    }))
}

/// `piece` moved by `by`.
fn moved(piece: WallPiece, by: Vec3) -> WallPiece {
    match piece {
        WallPiece::Line { a, b } => WallPiece::Line {
            a: a + by,
            b: b + by,
        },
        WallPiece::Arc {
            center,
            axis,
            reference,
            radius,
            sweep,
        } => WallPiece::Arc {
            center: center + by,
            axis,
            reference,
            radius,
            sweep,
        },
        WallPiece::Nurbs {
            degree,
            points,
            knots,
        } => WallPiece::Nurbs {
            degree,
            points: points
                .into_iter()
                .map(|p| [p[0] + by.x, p[1] + by.y, p[2] + by.z, p[3]])
                .collect(),
            knots,
        },
    }
}

/// The rectangle in the plane through `o` square to `up` around the pieces of `groups` (a NURBS
/// piece within its control points' box, an arc within its circle's), each group's grown by its
/// own length, corner to corner.
fn box_around(groups: &[(&[WallPiece], f64)], o: Point3, up: Vec3) -> Option<[Point3; 4]> {
    let seed = if up.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let x = (seed - up * seed.dot(up)).unitize().ok()?;
    let y = up.cross(x);
    let (mut lx, mut ly, mut hx, mut hy) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    let mut take = |p: Point3, r: f64| {
        let (u, v) = ((p - o).dot(x), (p - o).dot(y));
        lx = lx.min(u - r);
        hx = hx.max(u + r);
        ly = ly.min(v - r);
        hy = hy.max(v + r);
    };
    for &(pieces, grow) in groups {
        for piece in pieces {
            match piece {
                WallPiece::Line { a, b } => {
                    take(*a, grow);
                    take(*b, grow);
                }
                WallPiece::Arc { center, radius, .. } => take(*center, *radius + grow),
                WallPiece::Nurbs { points, .. } => {
                    for p in points {
                        take(Point3::new(p[0], p[1], p[2]), grow);
                    }
                }
            }
        }
    }
    if ![lx, ly, hx, hy].iter().all(|t| t.is_finite()) {
        return None;
    }
    let at = |u: f64, v: f64| o + x * u + y * v;
    Some([at(lx, ly), at(hx, ly), at(hx, hy), at(lx, hy)])
}

/// The points of a picked edge [`encloses`] chooses from.
const EDGE_SAMPLES: u32 = 7;

/// Not the fork's (T-7366): whether the loop `chain` (its edges, each run as `chain` orients
/// it), seen along `up` in the plane through `o`, winds round the point of `points` farthest
/// from it (a picked edge's points: one on the loop, where the edge touches it, decides
/// nothing): the polygon through [`SAMPLES`] points of each edge, by its winding number.
fn encloses(
    k: &Kernel,
    b: &Brep,
    chain: &[(EdgeId, bool)],
    points: &[Point3],
    o: Point3,
    up: Vec3,
) -> Result<bool> {
    let seed = if up.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let Ok(x) = (seed - up * seed.dot(up)).unitize() else {
        return Ok(false);
    };
    let y = up.cross(x);
    let flat = |q: Point3| ((q - o).dot(x), (q - o).dot(y));
    let mut ring = Vec::new();
    for &(g, reversed) in chain {
        for i in 0..SAMPLES {
            let s = f64::from(i) / f64::from(SAMPLES);
            ring.push(flat(edge_point(
                k,
                b,
                g,
                if reversed { 1.0 - s } else { s },
            )?));
        }
    }
    let gap = |q: Point3| {
        let (qx, qy) = flat(q);
        ring.iter()
            .map(|&(rx, ry)| (rx - qx) * (rx - qx) + (ry - qy) * (ry - qy))
            .fold(f64::INFINITY, f64::min)
    };
    let Some(&p) = points.iter().max_by(|a, b| gap(**a).total_cmp(&gap(**b))) else {
        return Ok(false);
    };
    let (px, py) = flat(p);
    let mut winding = 0_i32;
    for (&(ax, ay), &(bx, by)) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        let side = (bx - ax) * (py - ay) - (px - ax) * (by - ay);
        if ay <= py && by > py && side > 0.0 {
            winding += 1;
        } else if ay > py && by <= py && side < 0.0 {
            winding -= 1;
        }
    }
    Ok(winding != 0)
}

/// The edge's start and end vertices (both, else none).
fn ends(b: &Brep, e: EdgeId) -> Result<Option<[VertexId; 2]>> {
    Ok(match edge::start_end_vertices(b, e)? {
        (Some(s), Some(t)) => Some([s, t]),
        _ => None,
    })
}

/// The chains the edges `feet` run in, each as its edges with whether each is run end to
/// start: those that close into loops and, not the fork's (SolidCraft #18424), those left
/// open, each from one free end to the other. `None` where three or more of them meet at a
/// vertex.
fn chains(b: &Brep, feet: &[EdgeId]) -> Result<Option<(Vec<Loop>, Vec<Loop>)>> {
    let mut used = vec![false; feet.len()];
    // the one foot not yet used with an end at `at`, with whether it is run end to start and
    // the vertex it runs on to; `Err(())` where two of them have
    let step = |b: &Brep, used: &[bool], at: VertexId| -> Result<StepFrom> {
        let mut next = None;
        for (i, &e) in feet.iter().enumerate() {
            if used.get(i).copied().unwrap_or(true) {
                continue;
            }
            let Some([s, t]) = ends(b, e)? else {
                return Ok(Err(()));
            };
            let step = if s == at {
                Some((e, false, t))
            } else if t == at {
                Some((e, true, s))
            } else {
                None
            };
            if let Some(step) = step {
                if next.is_some() {
                    return Ok(Err(()));
                }
                next = Some((i, step));
            }
        }
        Ok(Ok(next))
    };
    let (mut closed, mut open) = (Vec::new(), Vec::new());
    for start in 0..feet.len() {
        if used.get(start).copied().unwrap_or(true) {
            continue;
        }
        let Some(&e0) = feet.get(start) else {
            return Ok(None);
        };
        let Some([v0, mut at]) = ends(b, e0)? else {
            return Ok(None);
        };
        if let Some(u) = used.get_mut(start) {
            *u = true;
        }
        let mut chain = vec![(e0, false)];
        // each step takes one edge: at most one per edge
        let mut loose = false;
        while at != v0 {
            let Ok(next) = step(b, &used, at)? else {
                return Ok(None);
            };
            let Some((i, (e, reversed, onto))) = next else {
                loose = true;
                break;
            };
            if let Some(u) = used.get_mut(i) {
                *u = true;
            }
            chain.push((e, reversed));
            at = onto;
        }
        if !loose {
            closed.push(chain);
            continue;
        }
        // left open ahead: the feet behind its start, back to the other free end
        let mut behind = Vec::new();
        let mut head = v0;
        loop {
            let Ok(next) = step(b, &used, head)? else {
                return Ok(None);
            };
            let Some((i, (e, reversed, onto))) = next else {
                break;
            };
            if let Some(u) = used.get_mut(i) {
                *u = true;
            }
            // found leaving `head`: the chain runs it the other way, into `head`
            behind.push((e, !reversed));
            head = onto;
        }
        behind.reverse();
        behind.extend(chain);
        open.push(behind);
    }
    Ok(Some((closed, open)))
}

/// One step of [`chains`]: the next foot's place in the feet, with the foot, whether it is run
/// end to start and the vertex it runs on to; `Ok(None)` at a free end, `Err(())` where the
/// feet do not run in chains there.
type StepFrom = std::result::Result<Option<(usize, (EdgeId, bool, VertexId))>, ()>;

/// How far the cylinders of two walls may differ, in their axes' place in the face's plane and
/// in their radii, relative to one plus the radius, for the walls to be one cylinder: the
/// faces a seam or a vertex parts one cylinder into hold the same numbers, to their rounding.
const SAME_WALL: f64 = 1e-9;

/// A foot left open, as its wall's circle carried on ([`carried_on`]).
struct Carried {
    /// The wall's whole circle in the face's plane.
    circle: WallPiece,
    /// The two vertices the foot ends at.
    ends: [VertexId; 2],
}

/// Not the fork's (SolidCraft #18424): the open chain `chain` of feet on face `f` as the
/// circle of its wall carried on, with the two vertices it ends at: `None` unless each end is
/// a vertex of a picked edge of `f`, every foot's wall is the same circular cylinder and the
/// picked edges of `f` lie within its circle.
///
/// A wall's foot that ends on the blended edge at both ends parts the face from the wall's
/// solid as a loop does: past each end the wall's cylinder carried on leaves the blended
/// edge's side of the face, so the blend on the part without the wall lies within the
/// cylinder's column only where the wall's foot is in its way.
///
/// Only a wall standing outside its circle is carried on (a cavity's, the picked edges within
/// the circle). The picked edges end on the circle, so they pass through any outline drawn
/// round it: the box cut away is then the one over the whole body
/// ([`WallColumn::outside`]), which no picked edge crosses. A wall standing within its circle
/// (a post's, the picked edges running on outside it) would have the box round the circle
/// cut away, whose outline crosses the picked edges: the part without the wall has them split
/// there, the blend through each one's middle ends at the split, short of the column, and the
/// round between the two is not made. Such a foot is not planned.
fn carried_on(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    chain: &[(EdgeId, bool)],
    walls: &[(EdgeId, Wall)],
    picked: &[EdgeId],
    up: Vec3,
) -> Result<Option<Carried>> {
    let (Some(&(first, first_reversed)), Some(&(last, last_reversed))) =
        (chain.first(), chain.last())
    else {
        return Ok(None);
    };
    let (Some([fs, ft]), Some([ls, lt])) = (ends(b, first)?, ends(b, last)?) else {
        return Ok(None);
    };
    let start = if first_reversed { ft } else { fs };
    let end = if last_reversed { ls } else { lt };
    for v in [start, end] {
        let mut on_a_pick = false;
        for &q in picked {
            if edge::faces(b, q, None)?.contains(&f)
                && ends(b, q)?.is_some_and(|vs| vs.contains(&v))
            {
                on_a_pick = true;
                break;
            }
        }
        if !on_a_pick {
            return Ok(None);
        }
    }
    let o = vertex::point(b, start)?;
    let mut one: Option<(Point3, f64)> = None;
    for &(g, _) in chain {
        let Some(&(
            _,
            Wall::Cylinder {
                origin,
                axis,
                radius,
            },
        )) = walls.iter().find(|(e, _)| *e == g)
        else {
            return Ok(None);
        };
        let center = origin + axis * (o - origin).dot(axis);
        match one {
            None => one = Some((center, radius)),
            Some((c, r)) => {
                let same = SAME_WALL * (1.0 + r);
                if (center - c).length() > same || (radius - r).abs() > same {
                    return Ok(None);
                }
            }
        }
    }
    let Some((center, radius)) = one else {
        return Ok(None);
    };
    let Ok(reference) = (o - center).unitize() else {
        return Ok(None);
    };
    // the walls stand outside the circle where the picked edges lie within it: read at the
    // picked edges' point farthest from the circle (their ends are on it)
    let mut far: Option<(f64, bool)> = None;
    for &q in picked {
        if !edge::faces(b, q, None)?.contains(&f) {
            continue;
        }
        for i in 0..EDGE_SAMPLES {
            let s = (f64::from(i) + 0.5) / f64::from(EDGE_SAMPLES);
            let v = edge_point(k, b, q, s)? - center;
            let reach = (v - up * v.dot(up)).length();
            let gap = (reach - radius).abs();
            if far.is_none_or(|(most, _)| gap > most) {
                far = Some((gap, reach < radius));
            }
        }
    }
    if !far.is_some_and(|(_, within)| within) {
        return Ok(None);
    }
    Ok(Some(Carried {
        circle: WallPiece::Arc {
            center,
            axis: up,
            reference,
            radius,
            sweep: std::f64::consts::TAU,
        },
        ends: [start, end],
    }))
}

/// Not the fork's (T-7242): a wall's foot on the face, and the wall standing on it: a plane, or
/// a cylinder about an axis along the face ([`cylinder_along`]).
type Foot = (EdgeId, FaceId);

/// The axis (a point and its direction) and radius of the cylinder wall `w` lies on, read
/// exactly, where the axis lies along a face of outward normal `up`: the wall then meets that
/// face in lines along the axis. `None` otherwise.
fn cylinder_along(
    k: &Kernel,
    b: &Brep,
    w: FaceId,
    up: Vec3,
) -> Result<Option<(Point3, Vec3, f64)>> {
    Ok(match exact_ruling(k, b, w)? {
        Some(Ruling::Axis {
            origin,
            axis,
            radius,
        }) if axis.dot(up).abs() <= SQUARE => Some((origin, axis, radius)),
        _ => None,
    })
}

/// Not the fork's (T-7242): the open runs `feet` (each a foot and its wall) grouped
/// into runs joined end to end at their vertices.
fn runs(b: &Brep, feet: &[Foot]) -> Result<Vec<Vec<Foot>>> {
    let mut groups: Vec<(Vec<VertexId>, Vec<Foot>)> = Vec::new();
    for &(g, w) in feet {
        let ends = ends(b, g)?.map_or_else(Vec::new, |e| e.to_vec());
        // the groups sharing an end with this foot are merged into its group, in their order
        let (joined, mut kept): (Vec<_>, Vec<_>) = groups
            .into_iter()
            .partition(|(vs, _)| ends.iter().any(|v| vs.contains(v)));
        let mut merged = (ends, vec![(g, w)]);
        for (vs, es) in joined.into_iter().rev() {
            merged.0.extend(vs);
            merged.1.extend(es);
        }
        kept.push(merged);
        groups = kept;
    }
    Ok(groups.into_iter().map(|(_, es)| es).collect())
}

/// Whether a foot of `run` meets an edge of `picked` on face `f` at a vertex: the blend runs
/// into the walls at its edge's end, where the walls are carried on to cut it off. A run of
/// walls beside the edge only (the face narrowing along it) is a tapered blend's, not this.
fn run_meets_picked(b: &Brep, run: &[Foot], f: FaceId, picked: &[EdgeId]) -> Result<bool> {
    for &q in picked {
        if !edge::faces(b, q, None)?.contains(&f) {
            continue;
        }
        let Some(qs) = ends(b, q)? else {
            continue;
        };
        for &(g, _) in run {
            if let Some(gs) = ends(b, g)? {
                if gs.iter().any(|v| qs.contains(v)) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Whether every edge of `picked` on face `f` is straight ([`straight`]).
fn picked_edges_straight(k: &Kernel, b: &Brep, f: FaceId, picked: &[EdgeId]) -> Result<bool> {
    for &q in picked {
        if edge::faces(b, q, None)?.contains(&f) && !straight(k, b, q)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Not the fork's (SolidCraft #42122): how far from `a` along the unit vector `d` the line there
/// meets the straight edge between `ends`, both in a plane with the unit normal `up`. `None`
/// where it passes the edge by more than `tolerance`, or runs along it.
fn meets_along(
    a: Point3,
    d: Vec3,
    [start, end]: [Point3; 2],
    up: Vec3,
    tolerance: f64,
) -> Option<f64> {
    let u = (end - start).unitize().ok()?;
    let across = d.cross(u).dot(up);
    if across.abs() < 1e-3 {
        return None;
    }
    let along = (start - a).cross(u).dot(up) / across;
    let t = (a + d * along - start).dot(u);
    (t >= -tolerance && t <= (end - start).length() + tolerance).then_some(along)
}

/// Not the fork's (SolidCraft #42122): whether an earlier blend took the end `at` of the foot `g`
/// off on its way to an edge of `picked`: from there curved faces alone follow each other along
/// `f` to that edge. A foot whose trace ends elsewhere (at the top of a rib below the picked
/// edge), or where a planar wall stands on (a chamfer there), never ran to it.
fn trace_to_picked(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    g: EdgeId,
    mut at: VertexId,
    picked: &[EdgeId],
) -> Result<bool> {
    let on_face = face4::edges(b, f, None, false, None)?;
    let mut from = g;
    for _ in &on_face {
        let mut next = None;
        for &e in &on_face {
            if e != from && !picked.contains(&e) {
                if let Some([s, t]) = ends(b, e)?.filter(|vs| vs.contains(&at)) {
                    next = Some((e, if s == at { t } else { s }));
                }
            }
        }
        let Some((e, far)) = next else {
            return Ok(false);
        };
        let Some(blend) = edge::faces(b, e, None)?.into_iter().find(|&n| n != f) else {
            return Ok(false);
        };
        if outward_plane(k, b, blend).is_ok() {
            return Ok(false);
        }
        for &q in picked {
            if ends(b, q)?.is_some_and(|vs| vs.contains(&far)) {
                return Ok(true);
            }
        }
        (from, at) = (e, far);
    }
    Ok(false)
}

/// Not the fork's: what lies between the end of a wall's foot and a picked edge
/// ([`earlier_blend`]).
enum Between {
    /// No edge of the face leads from the one to the other.
    Nothing,
    /// A round made earlier along the wall.
    Round(EarlierRound),
    /// Any other face: a chamfer, or a round that is no cylinder between two planes.
    Other,
}

/// Not the fork's: the round made earlier along the wall `w` that took the end `v` of its foot
/// `g` on the face `f` (outward normal `up`) off, and ends at the picked edge `q`: the face
/// across the edge of `f` from `v` to an end of `q`, where it is a cylinder about an axis in the
/// material, square to the normals of `w` and of the face across `q` and its radius from both.
/// `at` is where the foot carried on meets the picked edge, and `off` is how far from that edge
/// `v` lies.
#[allow(clippy::too_many_arguments)] // the foot, the wall and the edge it is found from
fn earlier_blend(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    up: Vec3,
    (g, w): Foot,
    v: VertexId,
    q: EdgeId,
    at: Point3,
    off: f64,
    tolerance: f64,
) -> Result<Between> {
    let Some(q_ends) = ends(b, q)? else {
        return Ok(Between::Nothing);
    };
    let mut across = None;
    for e in vertex::edges(b, v, None)? {
        let faces = edge::faces(b, e, None)?;
        if e == g || !faces.contains(&f) {
            continue;
        }
        if ends(b, e)?.is_some_and(|two| two.iter().any(|x| *x != v && q_ends.contains(x))) {
            across = faces.into_iter().find(|&x| x != f);
        }
    }
    let top = edge::faces(b, q, None)?.into_iter().find(|&x| x != f);
    let Some(round) = across else {
        return Ok(Between::Nothing);
    };
    let Some(top) = top else {
        return Ok(Between::Other);
    };
    let Some(Ruling::Axis {
        origin,
        axis,
        radius,
    }) = exact_ruling(k, b, round)?
    else {
        return Ok(Between::Other);
    };
    let mut outs = [Vec3::ZERO; 2];
    for (side, slot) in [w, top].into_iter().zip(&mut outs) {
        let Ok((o, out)) = outward_plane(k, b, side) else {
            return Ok(Between::Other);
        };
        if axis.dot(out).abs() > SQUARE || ((o - origin).dot(out) - radius).abs() > tolerance {
            return Ok(Between::Other);
        }
        *slot = out;
    }
    let Ok(along) = (axis * -axis.dot(up)).unitize() else {
        return Ok(Between::Other);
    };
    // a round along the face itself does not run into its material
    if along.dot(up) > -SQUARE {
        return Ok(Between::Other);
    }
    // square to `along` in each of the two faces, away from the other's outward side
    let [wall_out, top_out] = outs;
    let within = |out: Vec3, other: Vec3| {
        let d = along.cross(out);
        (if d.dot(other) > 0.0 { -d } else { d }).unitize()
    };
    let (Ok(across), Ok(down)) = (within(top_out, wall_out), within(wall_out, top_out)) else {
        return Ok(Between::Other);
    };
    Ok(Between::Round(EarlierRound {
        at,
        along,
        sides: [across, down],
        radius,
        off,
        spread: ((1.0 - up.dot(top_out)) / (1.0 + up.dot(top_out)).max(f64::MIN_POSITIVE)).sqrt(),
    }))
}

/// Not the fork's: the edges of `b`, the walls' material carried on ([`WallColumn`]), that the
/// round `earlier` is carried on along: those on the line through [`EarlierRound::at`] along
/// [`EarlierRound::along`] (within `tolerance`) and those they run on into tangentially. Empty
/// where no edge lies on that line.
///
/// # Errors
/// The kernel's errors reading the edges and walking the chain.
pub fn carried_round_edges(
    k: &Kernel,
    b: &mut Brep,
    earlier: &EarlierRound,
    tolerance: f64,
) -> Result<Vec<EdgeId>> {
    let mut on_line = Vec::new();
    for e in b.edge_list().to_vec() {
        let mut on = true;
        for s in [0.0, 0.5, 1.0] {
            let d = edge_point(k, b, e, s)? - earlier.at;
            on &= (d - earlier.along * d.dot(earlier.along)).length() <= tolerance;
        }
        if on {
            on_line.push(e);
        }
    }
    if on_line.is_empty() {
        return Ok(on_line);
    }
    tangent_chain(k, b, &on_line, BAND_CHAIN_TANGENCY)
}

/// Not the fork's: where along its sharp edge ([`EarlierRound::along`], from
/// [`EarlierRound::at`]) the round `earlier`, carried on in `b`, turns before it reaches the face
/// with the outward normal `up`. The ball touches the next face there while part of its section
/// is still in front of the wall. The round on the part runs on straight to the wall, so the two
/// differ from there on. The section is told by its shape: an arc square to the round, past the
/// block it starts on ([`EarlierRound::stock`]). A round the kernel makes in steps has a fitted
/// arc there, so it is told to [`SECTION`]. `None` where the round turns behind the face, or
/// not at all.
///
/// # Errors
/// The kernel's errors reading the edges.
pub fn turns_before_face(
    k: &Kernel,
    b: &Brep,
    earlier: &EarlierRound,
    up: Vec3,
    tolerance: f64,
) -> Result<Option<f64>> {
    let block = -2.0 * ROUND_ROOM * earlier.radius;
    let mut first: Option<f64> = None;
    for &e in b.edge_list() {
        if edge::curve(b, e)?.is_none() {
            continue;
        }
        let [s, m, t] = [
            edge_point(k, b, e, 0.0)? - earlier.at,
            edge_point(k, b, e, 0.5)? - earlier.at,
            edge_point(k, b, e, 1.0)? - earlier.at,
        ];
        let at = s.dot(earlier.along);
        let square = [m, t]
            .iter()
            .all(|d| (d.dot(earlier.along) - at).abs() <= SECTION * earlier.radius);
        let bowed = (m - (s + t) * 0.5).length() > SECTION * earlier.radius;
        let in_front = [s, m, t].iter().any(|d| d.dot(up) > tolerance);
        if square && bowed && in_front && at > block + tolerance {
            first = Some(first.map_or(at, |f| f.min(at)));
        }
    }
    Ok(first)
}

/// Whether edge `q` is straight: every control point of its curve over its interval on the
/// chord between its ends, to 1e-9 of the chord. The curve lies in the hull of its control
/// points, so none between them is further off; an edge that waves about its chord and crosses
/// it in the middle is not straight.
fn straight(k: &Kernel, b: &Brep, q: EdgeId) -> Result<bool> {
    let a = edge_point(k, b, q, 0.0)?;
    let z = edge_point(k, b, q, 1.0)?;
    let chord = (z - a).length();
    let Ok(d) = (z - a).unitize() else {
        return Ok(false);
    };
    let Some(WallPiece::Nurbs { points, .. }) = nurbs_of(k, b, q, false)? else {
        return Ok(false);
    };
    Ok(points.iter().all(|&[x, y, z, w]| {
        let v = Point3::new(x, y, z) - a;
        w > 0.0 && (v - d * v.dot(d)).length() <= 1e-9 * chord.max(1.0)
    }))
}

/// The edges of face `f` that carry the feet of `run` on smoothly past its ends, on curved faces
/// tangent to the run's wall and then to each other (an earlier round of the wall's edge, in
/// one piece or several), each with its curved face: the wall's solid runs on over them, so the
/// box that takes it away goes round them too. A box ending partway along one would leave a
/// sliver of the round standing beside the picked edges. Only a foot that turns to the material
/// side of the run's wall it started from: one that turns away (a concave fillet to the next
/// wall) bounds material outside the wall's half-space. An edge of `picked` is no foot.
fn smooth_feet(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    run: &[Foot],
    picked: &[EdgeId],
) -> Result<Vec<Foot>> {
    let mut found: Vec<Foot> = Vec::new();
    let on_face = face4::edges(b, f, None, false, None)?;
    // the feet still to be carried on, each found one joining them once
    let mut from = Vec::new();
    for &(g, w) in run {
        if let Ok((o, out)) = outward_plane(k, b, w) {
            from.push((g, w, o, out));
        }
    }
    while let Some((g, wall, o, out)) = from.pop() {
        let on_wall = face4::edges(b, wall, None, false, None)?;
        for v in ends(b, g)?.into_iter().flatten() {
            for &next in &on_face {
                if picked.contains(&next)
                    || run.iter().chain(&found).any(|&(e, _)| e == next)
                    || !ends(b, next)?.is_some_and(|vs| vs.contains(&v))
                {
                    continue;
                }
                let Some(round) = edge::faces(b, next, None)?.into_iter().find(|&n| n != f) else {
                    continue;
                };
                if outward_plane(k, b, round).is_ok() {
                    continue;
                }
                // the same round's foot in a further piece, or a curved face that shares a
                // smooth edge with the wall at the foot's end
                let mut smooth = round == wall;
                for &e in &on_wall {
                    if !smooth
                        && edge::faces(b, e, None)?.contains(&round)
                        && ends(b, e)?.is_some_and(|vs| vs.contains(&v))
                    {
                        smooth = edge::is_tangent_edge(k, b, e, SMOOTH_DEG, false)?;
                    }
                }
                if !smooth {
                    continue;
                }
                let Some(WallPiece::Nurbs { points, .. }) = nurbs_of(k, b, next, false)? else {
                    continue;
                };
                let slack = vertex::corner::xsect_tol_3d_of_brep(k, b);
                if points
                    .iter()
                    .all(|&[x, y, z, _]| (Point3::new(x, y, z) - o).dot(out) <= slack)
                {
                    found.push((next, round));
                    from.push((next, round, o, out));
                }
            }
        }
    }
    Ok(found)
}

/// Whether `p` lies within the rectangle `corners` grown by `by`, seen square to it. A NaN counts
/// as within.
fn within(corners: &[Point3; 4], p: Point3, by: f64) -> bool {
    let [c0, c1, _, c3] = *corners;
    [c1 - c0, c3 - c0].iter().all(|side| {
        let long = side.length();
        let along = (p - c0).dot(*side) / long;
        !(along < -by || along > long + by)
    })
}

/// Whether edge `e` may come within `by` of the rectangle `corners`, seen square to it: not where
/// every control point of its curve, whose hull holds the curve, lies further than that past one
/// same side of it. An edge without a curve may.
fn may_hold(k: &Kernel, b: &Brep, corners: &[Point3; 4], by: f64, e: EdgeId) -> Result<bool> {
    let Some(WallPiece::Nurbs { points, .. }) = nurbs_of(k, b, e, false)? else {
        return Ok(true);
    };
    let [c0, c1, _, c3] = *corners;
    Ok([c1 - c0, c3 - c0].iter().all(|side| {
        let long = side.length();
        let along = |&[x, y, z, _]: &[f64; 4]| (Point3::new(x, y, z) - c0).dot(*side) / long;
        !(points.iter().all(|p| along(p) < -by) || points.iter().all(|p| along(p) > long + by))
    }))
}

/// Where each straight edge of `picked` on face `f` that ends on one of `feet`, carried on past
/// that end, meets the faces beside the two it lies between: where it leaves the body once the
/// walls on `feet` are taken away. The walls themselves are left out.
fn run_out_points(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    picked: &[EdgeId],
    feet: &[Foot],
) -> Result<Vec<Point3>> {
    let mut at_feet = Vec::new();
    for &(g, _) in feet {
        at_feet.extend(ends(b, g)?.into_iter().flatten());
    }
    let mut found = Vec::new();
    for &q in picked {
        let sides = edge::faces(b, q, None)?;
        if !sides.contains(&f) || !straight(k, b, q)? {
            continue;
        }
        let Some([start, end]) = ends(b, q)? else {
            continue;
        };
        let (a, z) = (vertex::point(b, start)?, vertex::point(b, end)?);
        for (v, at, along) in [(start, a, a - z), (end, z, z - a)] {
            if !at_feet.contains(&v) {
                continue;
            }
            let mut beside: Vec<FaceId> = Vec::new();
            for &side in &sides {
                for e in face4::edges(b, side, None, false, None)? {
                    for n in edge::faces(b, e, None)? {
                        if !beside.contains(&n)
                            && !sides.contains(&n)
                            && !feet.iter().any(|&(_, w)| w == n)
                        {
                            beside.push(n);
                        }
                    }
                }
            }
            for n in beside {
                let hits = crate::query::face_line_hits(k, b, n, at, along)?;
                found.extend(hits.iter().filter(|h| h.parameter > 0.0).map(|h| h.point));
            }
        }
    }
    Ok(found)
}

/// The outline of a run of walls `run` with a leaning one, their own `outline` grown by `size`,
/// carried on
///
/// - round the feet `smooth` of the earlier rounds that carry the walls on, and
/// - to where the part ends along the picked edges that run into the walls
///   ([`run_out_points`]), where that is within the blend's reach: a strip of the part left
///   there would be too narrow for the blend.
///
/// `None` where neither carries it on, and where the wider outline could take in what the walls'
/// own does not:
///
/// - another picked edge within the blend's reach, no deeper under the face than the column
///   goes: the material given back could undo its blend. An edge that runs into the walls is
///   none, where it leads out in front of every wall;
/// - the foot of another feature on the face: it would be cut away with the walls, and the blend
///   run on under it.
#[allow(clippy::too_many_arguments)]
fn wide_outline(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    run: &[Foot],
    smooth: &[Foot],
    picked: &[EdgeId],
    outline: &[WallPiece],
    size: f64,
    at: Point3,
    up: Vec3,
) -> Result<Option<[Point3; 4]>> {
    let mut arcs = Vec::new();
    for &(g, _) in smooth {
        arcs.extend(nurbs_of(k, b, g, false)?);
    }
    let feet: Vec<Foot> = run.iter().chain(smooth).copied().collect();
    let mut left = run_out_points(k, b, f, picked, &feet)?;
    let mut past: Vec<WallPiece> = Vec::new();
    let wide = loop {
        let groups = [
            (outline, size),
            (arcs.as_slice(), BESIDE * size),
            (past.as_slice(), size),
        ];
        let Some(grown) = box_around(&groups, at, up) else {
            return Ok(None);
        };
        let (near, far): (Vec<Point3>, Vec<Point3>) = left
            .into_iter()
            .partition(|&p| within(&grown, p, REACH * size));
        if near.is_empty() {
            break grown;
        }
        past.extend(near.into_iter().map(|p| WallPiece::Line { a: p, b: p }));
        left = far;
    };
    if arcs.is_empty() && past.is_empty() {
        return Ok(None);
    }
    let mut at_feet = Vec::new();
    for &(g, _) in &feet {
        at_feet.extend(ends(b, g)?.into_iter().flatten());
    }
    let mut planes = Vec::new();
    for &(_, w) in run {
        planes.push(outward_plane(k, b, w)?);
    }
    for &q in picked {
        if edge::faces(b, q, None)?.contains(&f) {
            let mut into_walls = false;
            for (v, far) in ends(b, q)?.into_iter().flat_map(|[s, t]| [(s, t), (t, s)]) {
                let away = vertex::point(b, far)?;
                into_walls |= at_feet.contains(&v)
                    && planes.iter().all(|&(o, out)| (away - o).dot(out) > 0.0);
            }
            if into_walls {
                continue;
            }
        }
        let deep = match nurbs_of(k, b, q, false)? {
            Some(WallPiece::Nurbs { points, .. }) => points
                .iter()
                .all(|&[x, y, z, _]| (Point3::new(x, y, z) - at).dot(up) < -(ABOVE + REACH) * size),
            _ => false,
        };
        if !deep && may_hold(k, b, &wide, REACH * size, q)? {
            return Ok(None);
        }
    }
    let Some(own) = box_around(&[(outline, size)], at, up) else {
        return Ok(None);
    };
    for g in face4::edges(b, f, None, false, None)? {
        if picked.contains(&g) || feet.iter().any(|&(e, _)| e == g) || !is_concave_edge(k, b, g)? {
            continue;
        }
        if may_hold(k, b, &wide, 0.0, g)? && !may_hold(k, b, &own, 0.0, g)? {
            return Ok(None);
        }
    }
    Ok(Some(wide))
}

/// The angle, in degrees, within which a curved face runs on smoothly from a wall.
const SMOOTH_DEG: f64 = 0.1;

/// Not the fork's (T-7242): the column of an open run of walls standing on face `f` (outward
/// normal `up`), planes at any slope and cylinders about an axis along `f`, each carried on
/// through `f` as itself: a [`WallColumn`] with [`WallColumn::half_spaces`]. The box cut above
/// the face goes round the feet and far enough into the walls' side for the blend. `None` where
/// no foot is within [`REACH`] sizes of a picked edge of `f`, a foot is not straight, a wall lies
/// along `f` (no slope through it), or a cylinder's material is outside it.
#[allow(clippy::too_many_arguments)]
fn half_space_column(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    up: Vec3,
    run: &[Foot],
    picked: &[EdgeId],
    size: f64,
    below: f64,
) -> Result<Option<WallColumn>> {
    let mut width = 2.0 * (REACH + ABOVE) * size;
    // each foot: its ends, direction, the slope and the wall's material side
    let mut walls = Vec::new();
    let tolerance = vertex::corner::xsect_tol_3d_of_brep(k, b).max(1e-6 * size.max(1.0));
    let mut straight = Vec::new();
    let mut rounds = Vec::new();
    for &q in picked {
        if edge::faces(b, q, None)?.contains(&f) && picked_edges_straight(k, b, f, &[q])? {
            straight.push((q, [edge_point(k, b, q, 0.0)?, edge_point(k, b, q, 1.0)?]));
        }
    }
    for &(g, w) in run {
        let a = edge_point(k, b, g, 0.0)?;
        let z = edge_point(k, b, g, 1.0)?;
        let Ok(d) = (z - a).unitize() else {
            return Ok(None);
        };
        // straight: the foot's middle on the chord (a plane's foot on a plane is a line)
        let mid = edge_point(k, b, g, 0.5)?;
        let chord = (z - a).length();
        if ((mid - a) - d * (mid - a).dot(d)).length() > 1e-9 * chord.max(1.0) {
            return Ok(None);
        }
        let mut near = f64::INFINITY;
        for i in 0..=SAMPLES {
            let p = edge_point(k, b, g, f64::from(i) / f64::from(SAMPLES))?;
            for &q in picked {
                if edge::faces(b, q, None)?.contains(&f) {
                    near = near.min(edge_closest_point(k, b, q, p)?.closest.distance);
                }
            }
        }
        // a cylinder's normal along its foot, away from its axis where it holds the material
        let round = cylinder_along(k, b, w, up)?;
        let out = if let Some((origin, axis, _)) = round {
            let from = (mid - origin) - axis * (mid - origin).dot(axis);
            let accept = vertex::corner::xsect_tol_3d_of_brep(k, b);
            match face_normal_at(k, b, w, mid, accept)? {
                Some(out) if out.dot(from) > 0.0 => out,
                _ => return Ok(None),
            }
        } else if let Ok((_, out)) = outward_plane(k, b, w) {
            out
        } else {
            return Ok(None);
        };
        // (SolidCraft #42122) an earlier blend beside a straight picked edge takes the foot's end
        // off, by that blend's size: within REACH, or past it along a round it can be told by, the
        // foot is carried on along its line to the picked edge, as it ran before. Every edge is measured from the foot as it is, so the
        // order they are picked in changes nothing. An end on another foot of the run is the
        // walls' own corner, which no blend took off. A cylinder's foot stays as it is
        let foot = if round.is_none() { ends(b, g)? } else { None };
        let mut free = [foot.is_some(); 2];
        for &(other, _) in run {
            if other != g {
                let theirs = ends(b, other)?;
                for (end, free) in foot.into_iter().flatten().zip(&mut free) {
                    *free &= !theirs.is_some_and(|vs| vs.contains(&end));
                }
            }
        }
        let (mut before, mut past) = (0.0_f64, 0.0_f64);
        for &(q, two) in &straight {
            let Some(along) = meets_along(a, d, two, up, tolerance) else {
                continue;
            };
            let beyond = along - chord;
            let (end, short) = if free[0] && along < 0.0 {
                (foot.map(|[start, _]| start), -along)
            } else if free[1] && beyond > 0.0 {
                (foot.map(|[_, end]| end), beyond)
            } else {
                continue;
            };
            let Some(v) = end else {
                continue;
            };
            let at = a + d * along;
            // square to the picked edge
            let [from, to] = two;
            let along_edge = (to - from).unitize()?;
            let cut = vertex::point(b, v)? - at;
            let off = (cut - along_edge * cut.dot(along_edge)).length();
            match earlier_blend(k, b, f, up, (g, w), v, q, at, off, tolerance)? {
                Between::Round(round) => {
                    near = 0.0;
                    // the round's own width in the wall, which the blend ends within
                    width = width.max(2.0 * (round.radius + size));
                    rounds.push(round);
                }
                Between::Other | Between::Nothing if short > REACH * size => continue,
                // a foot that ends elsewhere, at the top of a rib below the picked edge, never ran to it
                Between::Nothing if !trace_to_picked(k, b, f, g, v, picked)? => continue,
                // a blend within what that face took off the foot may end on it, and the wall
                // behind it is not where it ends
                Between::Other if size <= off + tolerance => return Ok(None),
                Between::Other | Between::Nothing => {}
            }
            before = before.min(along);
            past = past.max(beyond);
        }
        let (a, z) = (a + d * before, z + d * past);
        // the slope: in the wall's plane, square to the foot, down through the face
        let Ok(mut s) = out.cross(d).unitize() else {
            return Ok(None);
        };
        if s.dot(up) > 0.0 {
            s = -s;
        }
        let through = -s.dot(up);
        if through < 1e-3 {
            return Ok(None);
        }
        // the wall's material lies against its outward normal
        // its middle as it is, which the wall's side is read off
        walls.push((a, z, d, s, through, -out, round, near, mid));
    }
    if !walls.iter().any(|w| w.7 <= REACH * size) {
        return Ok(None);
    }
    // the walls' material: where every foot lies on the material side of every other wall,
    // their common part; where every foot lies outside every other wall, their union; a run
    // that does both is not planned. Beside a cylinder, a wall that the blend does not reach and
    // every other foot lies outside of (the floor a hub stands on) only adds to it: left out
    let side = |i: usize, j: usize| -> i8 {
        let (Some(&(a, z, _, _, _, into, round, ..)), Some(&(b0, b1, .., mid))) =
            (walls.get(i), walls.get(j))
        else {
            return 0;
        };
        let side = if let Some((origin, axis, radius)) = round {
            radius - (mid - origin).cross(axis).length()
        } else {
            (mid - a).dot(into)
        };
        let scale = (z - a).length().max((b1 - b0).length()).max(size);
        i8::from(side > 1e-9 * scale) - i8::from(side < -1e-9 * scale)
    };
    let mut kept: Vec<usize> = (0..walls.len()).collect();
    let both = |kept: &[usize]| {
        let sides = || {
            kept.iter()
                .flat_map(|&i| kept.iter().filter(move |&&j| j != i).map(move |&j| (i, j)))
                .map(|(i, j)| side(i, j))
        };
        (sides().any(|s| s > 0), sides().any(|s| s < 0))
    };
    if both(&kept) == (true, true) && walls.iter().any(|w| w.6.is_some()) {
        // how near the picked edges come to each foot, from points on the edges too: the foot's
        // own points can lie far apart
        let mut reached = Vec::new();
        for &(a, z, d, _, _, _, _, near, _) in &walls {
            let mut near = near;
            for &q in picked {
                if !edge::faces(b, q, None)?.contains(&f) {
                    continue;
                }
                for i in 0..=2 * SAMPLES {
                    let p = edge_point(k, b, q, f64::from(i) / f64::from(2 * SAMPLES))?;
                    let along = (p - a).dot(d).max(0.0).min((z - a).length());
                    near = near.min((p - (a + d * along)).length());
                }
            }
            reached.push(near <= REACH * size);
        }
        kept.retain(|&i| {
            reached.get(i).copied().unwrap_or(true)
                || (0..walls.len()).any(|j| j != i && side(i, j) >= 0)
        });
    }
    let (inside, outside) = both(&kept);
    if inside && outside {
        return Ok(None);
    }
    let convex = !outside;
    let round_walls = kept
        .iter()
        .filter(|&&i| walls.get(i).is_some_and(|w| w.6.is_some()))
        .filter_map(|&i| run.get(i).map(|&(_, w)| w))
        .collect();
    let walls: Vec<_> = kept.iter().filter_map(|&i| walls.get(i).copied()).collect();
    let mut outline = Vec::new();
    let mut feet = Vec::new();
    for &(a, z, _, _, _, into, round, ..) in &walls {
        outline.push(WallPiece::Line { a, b: z });
        feet.push(WallPiece::Line { a, b: z });
        let mut beside = |v: Vec3| outline.push(WallPiece::Line { a: a + v, b: z + v });
        if let Some((origin, axis, radius)) = round {
            // across the whole cylinder, no farther than a plane's
            let across = up.cross(axis);
            let middle = (origin - a).dot(across);
            for end in [middle - radius, middle + radius] {
                beside(across * end.max(-width).min(width));
            }
        } else {
            beside(into * width);
        }
    }
    let Some(&(at, ..)) = walls.first() else {
        return Ok(None);
    };
    let Some(mut box_corners) = box_around(&[(&outline, size)], at, up) else {
        return Ok(None);
    };
    let square = walls
        .iter()
        .all(|&(_, _, _, _, through, _, round, ..)| round.is_none() && through >= 1.0 - LEANS);
    // the feet that carry each wall on, `None` where a face or edge beside the walls cannot be
    // read there
    let smooth: Result<Vec<Vec<Foot>>> = kept
        .iter()
        .filter_map(|&i| run.get(i))
        .map(|&foot| smooth_feet(k, b, f, &[foot], picked))
        .collect();
    let smooth = match smooth {
        Err(e) if e.is_cancelled() => return Err(e),
        read => read.ok(),
    };
    // the nearer outline, built with where the first gives nothing: close beside square walls,
    // and beside a leaning one the outline of the walls alone where the first is wider
    let mut beside = None;
    if square {
        beside = box_around(&[(&feet, BESIDE * size)], at, up);
    } else if let (Some(smooth), true) = (&smooth, walls.iter().all(|w| w.6.is_none())) {
        // (a run with a round wall keeps the walls' own outline)
        let smooth = smooth.concat();
        let wide = match wide_outline(k, b, f, run, &smooth, picked, &outline, size, at, up) {
            Ok(wide) => wide,
            Err(e) if e.is_cancelled() => return Err(e),
            // a face or edge beside the walls that cannot be read there: the walls' own
            // outline, which needs none of them
            Err(_) => None,
        };
        if let Some(wide) = wide {
            beside = Some(box_corners);
            box_corners = wide;
        }
    }
    // every half-space reaches well past the box, so their common part within the slab is
    // cut by the walls' planes alone
    let reach = box_corners
        .iter()
        .map(|c| (*c - at).length())
        .fold(0.0_f64, f64::max);
    let wide = 4.0 * reach + width;
    let mut half_spaces = Vec::new();
    for (a, z, d, s, through, into, round, ..) in walls {
        if let Some((origin, axis, radius)) = round {
            let center = origin + axis * ((at - origin).dot(axis) - wide);
            let from = a - center;
            let Ok(reference) = (from - axis * from.dot(axis)).unitize() else {
                return Ok(None);
            };
            half_spaces.push(HalfSpace {
                pieces: vec![WallPiece::Arc {
                    center,
                    axis,
                    reference,
                    radius,
                    sweep: std::f64::consts::TAU,
                }],
                slope: axis,
                length: 2.0 * wide,
            });
            continue;
        }
        // started back along the slope until every corner is above the face, swept past
        // ABOVE sizes below it for every corner
        let rise = wide * into.dot(up);
        let back = (-rise).max(0.0) / through + size / through;
        let length = back + (ABOVE * size + rise.max(0.0) + size) / through;
        let a0 = a + d * -wide + s * -back;
        let z0 = z + d * wide + s * -back;
        half_spaces.push(HalfSpace {
            pieces: vec![
                WallPiece::Line { a: a0, b: z0 },
                WallPiece::Line {
                    a: z0,
                    b: z0 + into * wide,
                },
                WallPiece::Line {
                    a: z0 + into * wide,
                    b: a0 + into * wide,
                },
                WallPiece::Line {
                    a: a0 + into * wide,
                    b: a0,
                },
            ],
            slope: s,
            length,
        });
    }
    let tolerance = vertex::corner::xsect_tol_3d_of_brep(k, b).max(1e-6 * size.max(1.0));
    let mut into_walls = Vec::new();
    for (wall, (feet, half)) in smooth.iter().flatten().zip(&half_spaces).enumerate() {
        let mut at_feet = Vec::new();
        for &(g, _) in feet {
            at_feet.extend(ends(b, g)?.into_iter().flatten());
        }
        for &q in picked {
            let Some([s, t]) = ends(b, q)? else {
                continue;
            };
            if !edge::faces(b, q, None)?.contains(&f) {
                continue;
            }
            for (v, far) in [(s, t), (t, s)] {
                if at_feet.contains(&v) && !half.holds(vertex::point(b, far)?, tolerance) {
                    into_walls.push((q, wall));
                }
            }
        }
    }
    Ok(Some(WallColumn {
        face: f,
        pieces: Vec::new(),
        up,
        below,
        above: ABOVE * size,
        box_corners,
        beside,
        at,
        tolerance,
        outside: false,
        open_ends: None,
        half_spaces,
        round_walls,
        convex,
        bore: None,
        into_walls,
        rounds,
    }))
}

/// How near the loop `chain` of feet on a face comes to `on_face`, the picked edges of that face,
/// at [`SAMPLES`] points along each foot.
fn nearest(k: &Kernel, b: &mut Brep, chain: &[(EdgeId, bool)], on_face: &[EdgeId]) -> Result<f64> {
    let mut near = f64::INFINITY;
    for &(g, _) in chain {
        for i in 0..=SAMPLES {
            let p = edge_point(k, b, g, f64::from(i) / f64::from(SAMPLES))?;
            for &q in on_face {
                near = near.min(edge_closest_point(k, b, q, p)?.closest.distance);
            }
        }
    }
    Ok(near)
}

/// The columns of the bore whose wall is face `f` (solidcraft#22150): one for each flat floor
/// square to its axis that closes it all round, within the blend's reach of a picked edge of `f`
/// ([`WallColumn::bore`]). None where `f` is no cylinder with the material outside it.
fn bore_columns(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    picked: &[EdgeId],
    size: f64,
) -> Result<Vec<WallColumn>> {
    let Some(Ruling::Axis {
        origin,
        axis,
        radius,
    }) = exact_ruling(k, b, f)?
    else {
        return Ok(Vec::new());
    };
    let mut feet = Vec::new();
    let mut floors = Vec::new();
    for g in face4::edges(b, f, None, false, None)? {
        if picked.contains(&g) || !is_concave_edge(k, b, g)? {
            continue;
        }
        let mut others = edge::faces(b, g, None)?;
        others.retain(|w| *w != f);
        let &[floor] = others.as_slice() else {
            continue;
        };
        let square = match exact_ruling(k, b, floor)? {
            Some(Ruling::Plane { normal, .. }) => normal.cross(axis).length() <= SQUARE,
            _ => false,
        };
        if square && wall_faces_its_axis(k, b, f, g, origin, axis)? {
            feet.push(g);
            floors.push(floor);
        }
    }
    if feet.is_empty() {
        return Ok(Vec::new());
    }
    let mut on_face = Vec::new();
    for &q in picked {
        if edge::faces(b, q, None)?.contains(&f) {
            on_face.push(q);
        }
    }
    let mut columns = Vec::new();
    for chain in chains(b, &feet)?
        .map(|(closed, _)| closed)
        .unwrap_or_default()
    {
        if nearest(k, b, &chain, &on_face)? > REACH * size {
            continue;
        }
        let floor = chain
            .first()
            .and_then(|(e, _)| feet.iter().position(|g| g == e))
            .and_then(|i| floors.get(i).copied());
        let Some(floor) = floor else {
            continue;
        };
        let (level, up) = outward_plane(k, b, floor)?;
        let above = ABOVE * size;
        // the bore's centre on the floor, and a direction square to its axis
        let at = origin + axis * (level - origin).dot(axis);
        let seed = if up.x.abs() < 0.9 {
            Vec3::new(1.0, 0.0, 0.0)
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        let Ok(reference) = (seed - up * seed.dot(up)).unitize() else {
            continue;
        };
        // the square round what is given back
        let wide = radius + above;
        let (x, y) = (reference * wide, up.cross(reference) * wide);
        columns.push(WallColumn {
            face: f,
            pieces: vec![WallPiece::Arc {
                center: at - up * above,
                axis: up,
                reference,
                radius,
                sweep: std::f64::consts::TAU,
            }],
            up,
            below: 0.0,
            above,
            box_corners: [at - x - y, at + x - y, at + x + y, at - x + y],
            beside: None,
            at: at + reference * radius,
            tolerance: vertex::corner::xsect_tol_3d_of_brep(k, b).max(1e-6 * size.max(1.0)),
            outside: false,
            open_ends: None,
            half_spaces: Vec::new(),
            round_walls: Vec::new(),
            convex: true,
            bore: Some(wide),
            into_walls: Vec::new(),
            rounds: Vec::new(),
        });
    }
    Ok(columns)
}

/// Whether the cylinder face `f`, at the middle of its edge `g`, faces its axis (through `origin`
/// along `axis`): a bore's wall, not a shaft's.
fn wall_faces_its_axis(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    g: EdgeId,
    origin: Point3,
    axis: Vec3,
) -> Result<bool> {
    let Some(u0) = edge::blend_edgeuse(k, b, g)? else {
        return Ok(false);
    };
    let Some(u1) = crate::topology::edgeuse::p1::radial(b, u0)? else {
        return Ok(false);
    };
    let mid = b.edge(g)?.interval.evaluate(0.5);
    let p = edge_point(k, b, g, 0.5)? - origin;
    let away = p - axis * p.dot(axis);
    for u in [u0, u1] {
        let (face, normal) = crate::blend::chamfer_side::outward(k, b, u, mid)?;
        if face == f {
            return Ok(normal.dot(away) < 0.0);
        }
    }
    Ok(false)
}

/// [`SolidError::InvalidInput`] for no edges or a size not finite and positive.
fn check_asked(picked: &[EdgeId], size: f64) -> Result<()> {
    if picked.is_empty() || !(size.is_finite() && size > 0.0) {
        return Err(invalid("no edges, or a size not finite and positive"));
    }
    Ok(())
}

/// Each bore whose wall lies beside an edge of `picked` and whose flat floor a round of `size` on
/// those edges can run into, as the bore carried on below that floor ([`WallColumn::bore`],
/// solidcraft#22150). Empty where there is none.
///
/// # Errors
/// As [`plan`].
pub fn plan_bores(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    size: f64,
) -> Result<Vec<WallColumn>> {
    check_asked(picked, size)?;
    let mut columns = Vec::new();
    let mut seen: Vec<FaceId> = Vec::new();
    for &e in picked {
        for f in edge::faces(b, e, None)? {
            if !seen.contains(&f) {
                seen.push(f);
                columns.extend(bore_columns(k, b, f, picked, size)?);
            }
        }
    }
    Ok(columns)
}

/// The end points of the edges `picked`.
///
/// # Errors
/// The kernel's errors reading the vertices.
pub fn end_points(b: &Brep, picked: &[EdgeId]) -> Result<Vec<Point3>> {
    let mut points = Vec::new();
    for &e in picked {
        for v in ends(b, e)?.into_iter().flatten() {
            points.push(vertex::point(b, v)?);
        }
    }
    Ok(points)
}

/// Whether `p` is one of the end points `ends` ([`end_points`]), within `tolerance`.
#[must_use]
pub fn is_an_end(p: Point3, ends: &[Point3], tolerance: f64) -> bool {
    ends.iter().any(|&q| (p - q).length() <= tolerance)
}

/// Whether the edges `found` of the body without the walls of `columns` run no further than the
/// picked edges did, whose end points are `picked` ([`end_points`]), but within the columns'
/// outlines, where the body's material is given back: an end elsewhere is that of an edge that
/// was not picked, joined to a picked one where the wall between them was taken away (the next
/// window's, at the same height), and its blend would stay on the body.
///
/// # Errors
/// The kernel's errors reading the vertices.
pub fn run_no_further(
    b: &Brep,
    found: &[EdgeId],
    columns: &[WallColumn],
    picked: &[Point3],
) -> Result<bool> {
    let tolerance = columns.iter().map(|c| c.tolerance).fold(0.0_f64, f64::max);
    Ok(end_points(b, found)?.iter().all(|&p| {
        columns.iter().any(|c| c.covers(p, tolerance)) || is_an_end(p, picked, tolerance)
    }))
}

/// Where along an edge [`edge_samples`] reads it to tell what it lies on.
const ALONG: [f64; 3] = [0.25, 0.5, 0.75];

/// Points inside each edge of `b`, in the order of its edge list, for [`on_picked`]. Empty for
/// an edge without a curve.
///
/// # Errors
/// The kernel's errors reading the edges.
pub fn edge_samples(k: &Kernel, b: &Brep) -> Result<Vec<Vec<Point3>>> {
    b.edge_list()
        .iter()
        .map(|&e| {
            if edge::curve(b, e)?.is_none() {
                return Ok(Vec::new());
            }
            ALONG.iter().map(|&s| edge_point(k, b, e, s)).collect()
        })
        .collect()
}

/// Whether each of `edges`, an edge of the body without the walls as its [`edge_samples`], lies
/// along one of the edges `picked` of the part `b`, within `tolerance`.
///
/// Taking a wall away can part an edge the blend was asked for in more than one: the outline of
/// the box cut away on the face leaves a vertex where it crosses the face's rim. The piece
/// through the picked edge's middle is then not the whole of it (#39360).
///
/// # Errors
/// The kernel's errors reading the edges and measuring the points from them.
pub fn on_picked(
    k: &Kernel,
    b: &Brep,
    picked: &[EdgeId],
    edges: &[Vec<Point3>],
    tolerance: f64,
) -> Result<Vec<bool>> {
    let mut boxes = Vec::new();
    for &e in picked {
        boxes.push((e, edge_bounding_box(k, b, e, false)?));
    }
    let along = |points: &[Point3]| -> Result<bool> {
        for (e, bounds) in &boxes {
            let mut on =
                !points.is_empty() && points.iter().all(|&p| bounds.contains_point(p, tolerance));
            for &p in points {
                on = on
                    && crate::query::edge::closest_point(k, b, *e, p)?
                        .is_some_and(|c| c.distance <= tolerance);
            }
            if on {
                return Ok(true);
            }
        }
        Ok(false)
    };
    edges.iter().map(|points| along(points)).collect()
}

/// The edges `found` of the body `b` without the walls, joined again where taking the walls away
/// parted one picked edge: at each vertex two of them share that is not an end of a picked edge
/// (`picked`, [`end_points`]), as [`join_run_on`] joins them. Whether there was such a vertex:
/// the edges are then to be found again.
///
/// # Errors
/// Those of [`join_run_on`]; the body is then left as the failing step left it.
pub fn join_pieces(
    k: &mut Kernel,
    b: &mut Brep,
    found: &[EdgeId],
    picked: &[Point3],
    tolerance: f64,
) -> Result<bool> {
    let mut seen = Vec::new();
    let mut parted = Vec::new();
    for &e in found {
        let Some([v, w]) = ends(b, e)? else {
            continue;
        };
        if v == w {
            continue;
        }
        for v in [v, w] {
            if !seen.contains(&v) {
                seen.push(v);
            } else if !is_an_end(vertex::point(b, v)?, picked, tolerance) {
                parted.push(v);
            }
        }
    }
    if parted.is_empty() {
        return Ok(false);
    }
    join_run_on(k, b, &parted)?;
    Ok(true)
}

/// How many points of each picked edge [`picked_points`] gives.
const COVER: u32 = 32;

/// Points along each of the edges `picked` of the part `b`, ends left out, but for those where the
/// part's material is given back within an outline of `columns` ([`WallColumn::gives_back`]).
///
/// # Errors
/// The kernel's errors reading the edges.
pub fn picked_points(
    k: &Kernel,
    b: &Brep,
    picked: &[EdgeId],
    columns: &[WallColumn],
) -> Result<Vec<Point3>> {
    let mut points = Vec::new();
    for &e in picked {
        for i in 0..COVER {
            let p = edge_point(k, b, e, (f64::from(i) + 0.5) / f64::from(COVER))?;
            if !columns.iter().any(|c| c.gives_back(p)) {
                points.push(p);
            }
        }
    }
    Ok(points)
}

/// Whether any of `points` ([`picked_points`]) lies on an edge of `b`: of the body blended, where
/// the blend left the picked edge sharp.
///
/// # Errors
/// The kernel's errors reading the edges and measuring the points from them.
pub fn any_on_an_edge(k: &Kernel, b: &Brep, points: &[Point3], tolerance: f64) -> Result<bool> {
    for &e in b.edge_list() {
        if edge::curve(b, e)?.is_none() {
            continue;
        }
        let bounds = edge_bounding_box(k, b, e, false)?;
        for &p in points {
            if bounds.contains_point(p, tolerance)
                && crate::query::edge::closest_point(k, b, e, p)?
                    .is_some_and(|c| c.distance <= tolerance)
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The feet of the walls standing on a flat face, by how each wall stands ([`feet_on`]).
struct Feet {
    /// The feet of walls ruled along the face's normal.
    edges: Vec<EdgeId>,
    /// Each of those feet with its wall.
    walls: Vec<(EdgeId, Wall)>,
    /// The feet among [`Self::edges`] whose wall is a plane.
    planar: Vec<Foot>,
    /// The feet of plane walls at any other slope and, where asked for, of cylinders about an axis
    /// along the face.
    slanted: Vec<Foot>,
}

/// The concave edges of the flat face `f` (outward normal `up`) that are not in `picked`, with
/// the one wall each is the foot of. `round_walls`: also the feet of cylinders about an axis along
/// the face.
fn feet_on(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    up: Vec3,
    picked: &[EdgeId],
    round_walls: bool,
) -> Result<Feet> {
    let mut out = Feet {
        edges: Vec::new(),
        walls: Vec::new(),
        planar: Vec::new(),
        slanted: Vec::new(),
    };
    for g in face4::edges(b, f, None, false, None)? {
        if picked.contains(&g) || !is_concave_edge(k, b, g)? {
            continue;
        }
        let others: Vec<FaceId> = edge::faces(b, g, None)?
            .into_iter()
            .filter(|w| *w != f)
            .collect();
        let [w] = others.as_slice() else {
            continue;
        };
        if let Some(wall) = wall_of(k, b, *w, up)? {
            if matches!(wall, Wall::Plane) {
                out.planar.push((g, *w));
            }
            out.edges.push(g);
            out.walls.push((g, wall));
        } else if outward_plane(k, b, *w).is_ok()
            || (round_walls && cylinder_along(k, b, *w, up)?.is_some())
        {
            out.slanted.push((g, *w));
        }
    }
    Ok(out)
}

/// Each wall loop a blend of `size` on the edges `picked` runs into, as the column the
/// application sweeps from it (the module docs), each wall whose foot is left open with both
/// ends on the picked edges and stands outside its circle, as its cylinder carried on whole
/// ([`WallColumn::open_ends`]), and each open run of walls with one leaning over the face or
/// round along it, as their half-spaces ([`WallColumn::half_spaces`]). Empty where there is
/// none.
///
/// `square_runs`: also open runs of walls all square to the face that a straight picked edge
/// runs into at its end; without it only open runs with a wall leaning over the face or
/// round along it are planned. The application asks for those last, after its other answers to the
/// refusal: they would take the place of a different result there (a tapered blend, the corners of
/// later edges).
///
/// `round_walls`: the cylinders about an axis along the face join the open runs. Without it no
/// foot of theirs is read, and the planes beside them are planned alone. Asked for last too, so
/// that a blend that builds beside those planes stays as it is.
///
/// # Errors
/// [`SolidError::InvalidInput`] for no edges or a size not finite and positive; the kernel's
/// errors reading the faces, edges and surfaces.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    size: f64,
    square_runs: bool,
    round_walls: bool,
) -> Result<Vec<WallColumn>> {
    check_asked(picked, size)?;
    // the body's box, read once the first wall loop is found: a plan that finds none (most
    // calls) costs only the faces' plane tests and their concave edges' wall checks
    let mut corners = None;
    let mut columns: Vec<WallColumn> = Vec::new();
    let mut seen: Vec<FaceId> = Vec::new();
    for &e in picked {
        for f in edge::faces(b, e, None)? {
            if seen.contains(&f) {
                continue;
            }
            seen.push(f);
            let Ok((origin, up)) = outward_plane(k, b, f) else {
                continue;
            };
            // the concave edges of the face not picked whose walls are ruled along its normal;
            // and (T-7242) those whose wall is a plane at any slope or a cylinder about an axis
            // along the face, each with that wall
            let Feet {
                edges: feet,
                mut walls,
                planar,
                slanted,
            } = feet_on(k, b, f, up, picked, round_walls)?;
            if feet.is_empty() && slanted.is_empty() {
                continue;
            }
            // the feet of the walls ruled along the normal are accounted for where each of
            // their chains closes into a loop or (SolidCraft #18424) is a foot left open that
            // is carried on as its wall's cylinder, ending on the picked edges: the loops with
            // those cylinders. `None` where they run in no chains or another foot is left
            // open: no loop and no cylinder of the face is planned then
            let mut found = match chains(b, &feet)? {
                Some((closed, loose)) => {
                    let mut carried = Vec::new();
                    for chain in &loose {
                        match carried_on(k, b, f, chain, &walls, picked, up)? {
                            Some(c) => carried.push(c),
                            None => break,
                        }
                    }
                    (carried.len() == loose.len()).then_some((closed, carried))
                }
                None => None,
            };
            // (#39005) a wall as wide as the face it stands on (a post touching both long rims
            // of a bar) parts that face in two, and its feet close only over both parts: the
            // faces of the picked edges in this face's plane, facing the same way, are one face
            // to the wall
            let mut on = vec![f];
            if found.is_none() && slanted.is_empty() {
                let mut all = (feet.clone(), walls.clone());
                let mut parts = Vec::new();
                let tolerance = vertex::corner::xsect_tol_3d_of_brep(k, b);
                for &q in picked {
                    for g in edge::faces(b, q, None)? {
                        if g == f || parts.contains(&g) {
                            continue;
                        }
                        let Ok((o, n)) = outward_plane(k, b, g) else {
                            continue;
                        };
                        if n.dot(up) <= 0.0
                            || n.cross(up).length() > SQUARE
                            || (o - origin).dot(up).abs() > tolerance
                        {
                            continue;
                        }
                        let more = feet_on(k, b, g, up, picked, round_walls)?;
                        if more.slanted.is_empty() {
                            all.0.extend(more.edges);
                            all.1.extend(more.walls);
                            parts.push(g);
                        }
                    }
                }
                if !parts.is_empty() {
                    if let Some((closed, loose)) = chains(b, &all.0)? {
                        if loose.is_empty() {
                            found = Some((closed, Vec::new()));
                            walls = all.1;
                            seen.extend(parts.iter().copied());
                            on.extend(parts);
                        }
                    }
                }
            }
            // (T-7242) the walls whose feet are not accounted for above, carried on as
            // half-spaces (open runs): the planes off square to the face, the cylinders about
            // an axis along it and, where the feet of the walls ruled along the normal are not
            // accounted for, the planes among those too. A run with a wall leaning over the
            // face or round along it is planned. A run of walls all square to it is planned
            // only when asked (`square_runs`), for straight picked edges on it that run into it
            // at an end: a curved edge's blend there ends square to the edge, short of the walls
            // (tangency-labs/solidcore#3763), so it keeps the executive's answer
            let leaning = slanted.clone();
            let square_runs = square_runs && picked_edges_straight(k, b, f, picked)?;
            let mut open = slanted;
            if found.is_none() {
                open.extend(planar);
            }
            let corners = match corners {
                Some(c) => c,
                None => *corners.insert(brep_bounding_box(k, b, false)?.corners()),
            };
            let below = corners
                .iter()
                .map(|c| (*c - origin).dot(up))
                .fold(0.0_f64, f64::max)
                + size;
            for run in runs(b, &open)? {
                let leans = run.iter().any(|foot| leaning.contains(foot));
                if !(leans || (square_runs && run_meets_picked(b, &run, f, picked)?)) {
                    continue;
                }
                if let Some(column) = half_space_column(k, b, f, up, &run, picked, size, below)? {
                    columns.push(column);
                }
            }
            let Some((found, carried)) = found else {
                continue;
            };
            // the picked edges of this face (or of its parts), at the points the walls' side is
            // read from
            let mut on_face = Vec::new();
            for &q in picked {
                if edge::faces(b, q, None)?.iter().any(|g| on.contains(g)) {
                    on_face.push(q);
                }
            }
            let above = ABOVE * size;
            let tolerance = vertex::corner::xsect_tol_3d_of_brep(k, b).max(1e-6 * size.max(1.0));
            for chain in found {
                // within the blend's reach of a picked edge of this face
                if nearest(k, b, &chain, &on_face)? > REACH * size {
                    continue;
                }
                let mut pieces = Vec::new();
                let mut whole = true;
                for &(g, reversed) in &chain {
                    let Some(&(_, wall)) = walls.iter().find(|(e, _)| *e == g) else {
                        whole = false;
                        break;
                    };
                    let Some(p) = piece(k, b, g, reversed, wall, up)? else {
                        whole = false;
                        break;
                    };
                    pieces.push(p);
                }
                let Some(&(first, _)) = chain.first() else {
                    continue;
                };
                if !whole {
                    continue;
                }
                let at = vertex::point(
                    b,
                    ends(b, first)?.map_or_else(
                        || Err(invalid("a wall's foot without its vertices")),
                        |[s, _]| Ok(s),
                    )?,
                )?;
                // (T-7366) a cavity's walls stand outside its floor's outline: the picked edge
                // lies inside the loop, the walls' solid outside it
                let mut outside = false;
                for &q in &on_face {
                    let mut points = Vec::new();
                    for i in 0..EDGE_SAMPLES {
                        let s = (f64::from(i) + 0.5) / f64::from(EDGE_SAMPLES);
                        points.push(edge_point(k, b, q, s)?);
                    }
                    outside |= encloses(k, b, &chain, &points, at, up)?;
                }
                let around = if outside {
                    // the box below over the whole body
                    corners
                        .iter()
                        .map(|&c| WallPiece::Line { a: c, b: c })
                        .collect()
                } else {
                    pieces.clone()
                };
                let Some(box_corners) = box_around(&[(&around, size)], at, up) else {
                    continue;
                };
                columns.push(WallColumn {
                    face: f,
                    pieces: pieces.into_iter().map(|p| moved(p, up * -above)).collect(),
                    up,
                    below,
                    above,
                    box_corners,
                    beside: None,
                    at,
                    tolerance,
                    outside,
                    open_ends: None,
                    half_spaces: Vec::new(),
                    round_walls: Vec::new(),
                    rounds: Vec::new(),
                    convex: true,
                    bore: None,
                    into_walls: Vec::new(),
                });
            }
            for Carried {
                circle,
                ends: open_ends,
            } in carried
            {
                let [start, _] = open_ends;
                let at = vertex::point(b, start)?;
                // the walls stand outside the circle ([`carried_on`]): the box below over the
                // whole body
                let around: Vec<WallPiece> = corners
                    .iter()
                    .map(|&c| WallPiece::Line { a: c, b: c })
                    .collect();
                let Some(box_corners) = box_around(&[(&around, size)], at, up) else {
                    continue;
                };
                columns.push(WallColumn {
                    face: f,
                    pieces: vec![moved(circle, up * -above)],
                    up,
                    below,
                    above,
                    box_corners,
                    beside: None,
                    at,
                    tolerance,
                    outside: true,
                    open_ends: Some(open_ends),
                    half_spaces: Vec::new(),
                    round_walls: Vec::new(),
                    rounds: Vec::new(),
                    convex: true,
                    bore: None,
                    into_walls: Vec::new(),
                });
            }
        }
    }
    Ok(columns)
}

/// The order the application blends the picked edges in ([`turns`]), each edge by its place in
/// the picked edges.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Turns {
    /// The places of the picked edges blended before all others, on the part as it is, in one
    /// blend: those of a round wall's own rim ([`WallColumn::round_walls`]). Empty where none is
    /// picked.
    pub before: Vec<usize>,
    /// The blends on the part without the walls, before the walls are given back: each the
    /// places of the picked edges of one blend, in order. One blend where no foot is left open
    /// and no bore is carried on.
    pub first: Vec<Vec<usize>>,
    /// The places of the picked edges blended after, on what the first blends left with the
    /// walls given back, in one blend.
    pub second: Vec<usize>,
    /// The columns the first blends are built with: those given, but for those of a face whose
    /// picked edges are all blended after, and each no deeper than its walls' blends need where
    /// edges linked to them lie past those ([`turns`]).
    pub columns: Vec<WallColumn>,
}

/// Not the fork's (SolidCraft #18424): when each of the edges `picked` is blended, for the
/// blend of `size` into the walls of `columns`.
///
/// The picked edges are taken in sets linked through shared vertices (the edges of one set meet
/// in corners, so one blend builds them).
///
/// Where no foot is left open ([`WallColumn::open_ends`]), no wall is round along its face
/// ([`WallColumn::round`]) and no bore is carried on ([`WallColumn::bore`]) the picked edges are
/// blended at once, on the part without the walls ([`Turns::first`], one blend), but for the sets
/// the walls given back would undo: those with an edge that a loop's column may take back
/// ([`WallColumn::takes_back`]) and none in the plane of that column's face. They are blended
/// after ([`Turns::second`]), on the body with its walls: a plate's bottom rim under a post that
/// its top rim's round runs into. A set in the plane of the face of another column is blended
/// after so too, and that column is then left out of [`Turns::columns`]. Where a set has both
/// (a plate's top and bottom rims linked by the upright edge of a corner), no turn parts them, and
/// the column ends midway between the two blends instead ([`end_short`]).
///
/// Where one is, a foot's end links no edges, and
///
/// - A set with an edge of a planned flat face is blended on the part without the walls, as
///   a blend of its own ([`Turns::first`]): those are the blends that run into the walls, and
///   the walls given back can take all of one back while another is left.
/// - A set with an edge past a foot's end is blended after ([`Turns::second`]). At an end of
///   a foot left open the picked chain leaves the flat face: the picked edge past it lies
///   between other faces (the face below and a wall standing at the face's level), which the
///   part without the walls does not have. It ends there as a blend ends alone.
/// - Every other set is blended after too. The box cut away for a foot left open is the one
///   over the whole body, and the column given back is the body's material outside the wall's
///   circle: an edge on the walls' side of the flat face is no edge of the part without the
///   walls, and what a blend takes off an edge within the column there is given back with it.
///   Blended after, on the body with its walls, each is the blend it is alone.
///
/// A bore's wall takes the flat face's place (solidcraft#22150): the edges on it are blended on
/// the bore carried on, and every other set after, on the body with the material below the floor
/// given back. That material reaches past the round, so it can hold an edge of the part's own
/// outside, whose blend of `size` it would undo.
///
/// Beside round walls with no foot left open, the sets with an edge of a planned flat face are
/// one blend together, and the others are blended after. But a set with an edge of the round wall
/// itself, its rim, is blended before ([`Turns::before`]): the blend that stops on the wall bares
/// more of it, and a rim blended after that would run on along what no edge picked was.
///
/// `None` where a set has both an edge of a planned flat face and an edge past a foot's end, or
/// an edge on a bore's wall and one that the bore's column gives back: no order builds both.
///
/// # Errors
/// The kernel's errors reading the edges, their faces and vertices.
pub fn turns(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    columns: &[WallColumn],
    size: f64,
) -> Result<Option<Turns>> {
    let mut steps: Vec<(VertexId, FaceId)> = Vec::new();
    for column in columns {
        for v in column.open_ends.into_iter().flatten() {
            steps.push((v, column.face));
        }
    }
    let sets = linked_sets(b, picked, &steps)?;
    if steps.is_empty() && !columns.iter().any(|c| c.round() || c.bore.is_some()) {
        return turns_beside_loops(k, b, picked, columns, size, sets).map(Some);
    }
    let mut ends_of = Vec::new();
    let mut faces_of = Vec::new();
    for &e in picked {
        ends_of.push(ends(b, e)?);
        faces_of.push(edge::faces(b, e, None)?);
    }
    let on_a_flat_face = |i: usize| {
        faces_of
            .get(i)
            .is_some_and(|fs| columns.iter().any(|c| fs.contains(&c.face)))
    };
    let on_a_round_wall = |i: usize| {
        let mut walls = columns.iter().flat_map(|c| &c.round_walls);
        faces_of
            .get(i)
            .is_some_and(|fs| walls.any(|w| fs.contains(w)))
    };
    let past_an_end = |i: usize| {
        let (Some(Some(vs)), Some(fs)) = (ends_of.get(i), faces_of.get(i)) else {
            return false;
        };
        steps.iter().any(|(v, f)| vs.contains(v) && !fs.contains(f))
    };
    let mut turns = Turns {
        columns: columns.to_vec(),
        ..Turns::default()
    };
    for of in sets {
        if of.iter().any(|&j| on_a_flat_face(j)) {
            if of.iter().any(|&j| past_an_end(j)) {
                return Ok(None);
            }
            for &e in of.iter().filter_map(|&j| picked.get(j)) {
                for column in columns {
                    if column.bore_gives_back(k, b, e, size)? {
                        return Ok(None);
                    }
                }
            }
            turns.first.push(of);
        } else if of.iter().any(|&j| on_a_round_wall(j)) {
            turns.before.extend(of);
        } else {
            turns.second.extend(of);
        }
    }
    // beside round walls alone no foot's end parts the sets: one blend, as where every picked edge
    // is blended at once
    if steps.is_empty() && columns.iter().all(|c| c.bore.is_none()) {
        let mut every: Vec<usize> = turns.first.into_iter().flatten().collect();
        every.sort_unstable();
        turns.first = vec![every];
    }
    turns.before.sort_unstable();
    turns.second.sort_unstable();
    Ok(Some(turns))
}

/// The places of `picked` in sets linked through shared vertices that are not among `steps`, in
/// the order of their first edges.
fn linked_sets(
    b: &Brep,
    picked: &[EdgeId],
    steps: &[(VertexId, FaceId)],
) -> Result<Vec<Vec<usize>>> {
    let mut sets: Vec<(Vec<usize>, Vec<VertexId>)> = Vec::new();
    for (i, &e) in picked.iter().enumerate() {
        let mut at: Vec<VertexId> = ends(b, e)?.into_iter().flatten().collect();
        at.retain(|v| !steps.iter().any(|(s, _)| s == v));
        // the sets this edge joins, made one with it
        let mut of = vec![i];
        sets.retain_mut(|(places, vertices)| {
            let joined = vertices.iter().any(|v| at.contains(v));
            if joined {
                of.append(places);
                at.append(vertices);
            }
            !joined
        });
        of.sort_unstable();
        sets.push((of, at));
    }
    let mut sets: Vec<Vec<usize>> = sets.into_iter().map(|(places, _)| places).collect();
    sets.sort_unstable();
    Ok(sets)
}

/// [`turns`] where no foot is left open, of the picked edges in `sets`.
fn turns_beside_loops(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    columns: &[WallColumn],
    size: f64,
    sets: Vec<Vec<usize>>,
) -> Result<Turns> {
    if columns.iter().all(WallColumn::open) {
        return Ok(Turns {
            before: Vec::new(),
            first: vec![(0..picked.len()).collect()],
            second: Vec::new(),
            columns: columns.to_vec(),
        });
    }
    let mut points = Vec::new();
    for &e in picked {
        let mut of = Vec::new();
        for i in 0..=2 * SAMPLES {
            of.push(edge_point(k, b, e, f64::from(i) / f64::from(2 * SAMPLES))?);
        }
        points.push(of);
    }
    let any = |set: &[usize], is: &dyn Fn(&[Point3]) -> bool| {
        set.iter()
            .any(|&i| points.get(i).is_some_and(|of: &Vec<Point3>| is(of)))
    };
    // whether a set blended before the walls are given back runs into the column's
    let used =
        |c: &WallColumn, first: &[Vec<usize>]| first.iter().any(|set| any(set, &|p| c.in_plane(p)));
    let mut first = sets;
    let mut second: Vec<usize> = Vec::new();
    for c in columns {
        // (the sets that run into this column stay, so one always does)
        if !used(c, &first) {
            continue;
        }
        first.retain(|set| {
            let stays = any(set, &|p| c.in_plane(p)) || !any(set, &|p| c.takes_back(p, size));
            if !stays {
                second.extend(set);
            }
            stays
        });
    }
    let mut kept: Vec<WallColumn> = columns
        .iter()
        .filter(|c| used(c, &first))
        .cloned()
        .collect();
    let mut first: Vec<usize> = first.into_iter().flatten().collect();
    first.sort_unstable();
    let edges: Vec<(EdgeId, &[Point3])> = first
        .iter()
        .filter_map(|&i| Some((*picked.get(i)?, points.get(i)?.as_slice())))
        .collect();
    for c in &mut kept {
        if let Some(depth) = end_short(k, b, c, &edges, size)? {
            let up = c.up * (c.above - depth);
            c.pieces = std::mem::take(&mut c.pieces)
                .into_iter()
                .map(|p| moved(p, up))
                .collect();
            c.above = depth;
        }
    }
    second.sort_unstable();
    Ok(Turns {
        before: Vec::new(),
        first: vec![first],
        second,
        columns: kept,
    })
}

/// How deep a loop's column `c` is to end where the blends of some of `edges` (each with points
/// along it), built with those that run into its walls, lie past them within the column: midway
/// between the two. `None` where none do, and where the two are not told apart.
///
/// A blend of `size` between the column's face and a face ruled along its normal reaches `size`
/// deep: a round's ball, touching both, has its centre `size` under the face, and an equal
/// chamfer's leg is its size. One between such a face and a flat face along the column's own
/// reaches `size` back up from its edge. So nothing is told of other faces, nor beside an edge that
/// runs down through the column between the two, whose blend is given back as deep as the column.
fn end_short(
    k: &Kernel,
    b: &mut Brep,
    c: &WallColumn,
    edges: &[(EdgeId, &[Point3])],
    size: f64,
) -> Result<Option<f64>> {
    let mut nearest = f64::INFINITY;
    for &(_, points) in edges {
        if c.in_plane(points) || !c.takes_back(points, size) {
            continue;
        }
        for &p in points {
            nearest = nearest.min((c.at - p).dot(c.up));
        }
    }
    if !nearest.is_finite() || nearest <= 2.0 * size {
        return Ok(None);
    }
    for &(e, points) in edges {
        if !(c.in_plane(points) || c.takes_back(points, size)) {
            continue;
        }
        for f in edge::faces(b, e, None)? {
            let along = match outward_plane(k, b, f) {
                Ok((_, n)) => n.cross(c.up).length() <= SQUARE,
                Err(_) => false,
            };
            if !along && wall_of(k, b, f, c.up)?.is_none() {
                return Ok(None);
            }
        }
    }
    Ok(Some(0.5 * nearest))
}

/// How far a wall on a sphere is carried on into the ball, in round sizes. The rolling ball of
/// radius `r` touches the sphere from inside, so its centre is `r` under it, and its contact with
/// the flat face lies `r (1 + cos a)` under the sphere at most, `a` the angle of the material at
/// the picked edge (`0 < a < pi`): less than `2 r` for every edge. What the round takes off lies
/// between the sphere, the flat face up to that contact and the ball, and is nowhere deeper: the
/// distance from the sphere's centre has no least value inside that region, the ball's arc stays
/// under the same bound, and along the flat face the depth grows from the edge to the contact.
pub const SPHERE_DEPTH: f64 = 2.0;

/// How far past the wall's foot the box of a [`SphereWall`] reaches, in round sizes: its sides
/// lie on no wall near the sphere. The box is sized from points sampled on the feet and is a
/// choice, not a bound on them: where a foot leaves it, a side of the box cuts the sphere's face
/// within the feet, the outline of [`sphere_faces`] has an edge off the feet, [`on_feet`] says
/// so and the wall is not carried on.
const SPHERE_BOX: f64 = 2.0;

/// A wall standing on a sphere beside a picked edge, for the application to carry on into the
/// ball (the module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct SphereWall {
    /// The spherical face the wall stands on.
    pub face: FaceId,
    /// The sphere's centre.
    pub center: Point3,
    /// The sphere's radius.
    pub radius: f64,
    /// The closed loop of concave edges of [`Self::face`] the wall stands on.
    pub feet: Vec<EdgeId>,
    /// The bottom of the box round the feet, a rectangle square to [`Self::up`].
    pub box_corners: [Point3; 4],
    /// From the sphere's centre through the middle of the feet (unit).
    pub up: Vec3,
    /// The box's height along [`Self::up`]: past the sphere's top within the loop.
    pub height: f64,
    /// The move of the wall's faces on the sphere along their outward normals, which point into
    /// the ball: [`SPHERE_DEPTH`] sizes.
    pub depth: f64,
    /// How near a point is to an edge to lie on it, as [`WallColumn::tolerance`].
    pub tolerance: f64,
}

/// The sphere face `f` lies on exactly, its centre and radius, where the material beside the
/// face's edge `e` lies inside it; `None` for another surface or a hollow.
fn ball_of(k: &Kernel, b: &mut Brep, f: FaceId, e: EdgeId) -> Result<Option<(Point3, f64)>> {
    let Some(Implicit::Sphere { centre, radius }) = exact_implicit_of(k, b, f)? else {
        return Ok(None);
    };
    let Some(outer) = crate::topology::face::p2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let out = face_normal_at_edge(k, b, e, f, outer)?.normal.value;
    let from = edge_point(k, b, e, 0.5)? - centre;
    Ok((radius > 0.0 && out.dot(from) > 0.0).then_some((centre, radius)))
}

/// Each closed loop of wall feet on a sphere that a round of `size` on the convex edges `picked`
/// can run into (within [`REACH`] sizes of a picked edge of that sphere). Only what
/// [`SPHERE_DEPTH`] holds for: the material inside the sphere, a sphere of more than that radius,
/// and a flat face on the other side of each picked edge of it. The loop lies on less than a half
/// of the sphere, so the sphere within it projects within its outline. Empty where there is none.
///
/// # Errors
/// [`SolidError::InvalidInput`] for no edges or a size not finite and positive; the kernel's
/// errors reading the faces, edges and surfaces.
pub fn plan_on_spheres(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    size: f64,
) -> Result<Vec<SphereWall>> {
    if picked.is_empty() || !(size.is_finite() && size > 0.0) {
        return Err(invalid("no edges, or a size not finite and positive"));
    }
    let depth = SPHERE_DEPTH * size;
    let mut out = Vec::new();
    let mut seen: Vec<FaceId> = Vec::new();
    for &e in picked {
        for f in edge::faces(b, e, None)? {
            if seen.contains(&f) {
                continue;
            }
            seen.push(f);
            let Some((center, radius)) = ball_of(k, b, f, e)? else {
                continue;
            };
            if radius <= depth {
                continue;
            }
            // the picked edges of this sphere, each with a flat face on its other side
            let mut rims = Vec::new();
            let mut flat = true;
            for &q in picked {
                let faces = edge::faces(b, q, None)?;
                if faces.contains(&f) {
                    rims.push(q);
                    let mut others = faces.into_iter().filter(|g| *g != f);
                    flat &= others
                        .next()
                        .is_some_and(|g| outward_plane(k, b, g).is_ok())
                        && others.next().is_none();
                }
            }
            if !flat {
                continue;
            }
            let mut feet = Vec::new();
            for g in face4::edges(b, f, None, false, None)? {
                if !picked.contains(&g) && is_concave_edge(k, b, g)? {
                    feet.push(g);
                }
            }
            if feet.is_empty() {
                continue;
            }
            // the feet closing into loops, as `main`'s: none where a chain is left open
            let closed = match chains(b, &feet)? {
                Some((closed, open)) if open.is_empty() => closed,
                _ => Vec::new(),
            };
            for chain in closed {
                let feet: Vec<EdgeId> = chain.into_iter().map(|(g, _)| g).collect();
                if let Some(wall) = sphere_wall(k, b, f, (center, radius), feet, &rims, size)? {
                    out.push(wall);
                }
            }
        }
    }
    Ok(out)
}

/// The [`SphereWall`] of the loop `feet` of face `f`, on the sphere of centre and radius `ball`;
/// `None` where it is past the reach of the picked edges `rims` or on no half of the sphere.
fn sphere_wall(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    ball: (Point3, f64),
    feet: Vec<EdgeId>,
    rims: &[EdgeId],
    size: f64,
) -> Result<Option<SphereWall>> {
    let (center, radius) = ball;
    let mut near = f64::INFINITY;
    // the longest step between samples, added to the box's margin ([`SPHERE_BOX`]: no bound)
    let mut step = 0.0_f64;
    let mut points = Vec::new();
    for &g in &feet {
        let mut last: Option<Point3> = None;
        for i in 0..=SAMPLES {
            let p = edge_point(k, b, g, f64::from(i) / f64::from(SAMPLES))?;
            for &q in rims {
                near = near.min(edge_closest_point(k, b, q, p)?.closest.distance);
            }
            if let Some(last) = last {
                step = step.max((p - last).length());
            }
            last = Some(p);
            points.push(p);
        }
    }
    if near > REACH * size {
        return Ok(None);
    }
    let sum = points
        .iter()
        .fold(Vec3::new(0.0, 0.0, 0.0), |sum, p| sum + (*p - center));
    let Ok(up) = sum.unitize() else {
        return Ok(None);
    };
    let low = points
        .iter()
        .map(|p| (*p - center).dot(up))
        .fold(f64::INFINITY, f64::min);
    if !(low.is_finite() && low > step) {
        return Ok(None);
    }
    let grow = SPHERE_BOX * size + step;
    let outline: Vec<WallPiece> = points
        .iter()
        .map(|&p| WallPiece::Line { a: p, b: p })
        .collect();
    let bottom = center + up * (low - grow);
    let Some(box_corners) = box_around(&[(&outline, grow)], bottom, up) else {
        return Ok(None);
    };
    Ok(Some(SphereWall {
        face: f,
        center,
        radius,
        feet,
        box_corners,
        up,
        height: radius + grow - (low - grow),
        // the wall's solid lies outside the ball: its normals on the sphere point to the centre
        depth: SPHERE_DEPTH * size,
        tolerance: vertex::corner::xsect_tol_3d_of_brep(k, b).max(1e-6 * size.max(1.0)),
    }))
}

/// The faces of `b` on `wall`'s sphere, and the middle of each edge between one of them and a
/// face off the sphere: their outline.
///
/// # Errors
/// The kernel's, reading the faces and edges.
pub fn sphere_faces(k: &Kernel, b: &Brep, wall: &SphereWall) -> Result<(Vec<FaceId>, Vec<Point3>)> {
    let mut on = Vec::new();
    for f in b.face_list().to_vec() {
        if let Some(Implicit::Sphere { centre, radius }) = exact_implicit_of(k, b, f)? {
            if (centre - wall.center).length() <= wall.tolerance
                && (radius - wall.radius).abs() <= wall.tolerance
            {
                on.push(f);
            }
        }
    }
    let mut outline = Vec::new();
    for e in b.edge_list().to_vec() {
        let faces = edge::faces(b, e, None)?;
        if faces.iter().any(|f| on.contains(f)) && !faces.iter().all(|f| on.contains(f)) {
            outline.push(edge_point(k, b, e, 0.5)?);
        }
    }
    Ok((on, outline))
}

/// Whether every one of `points` lies on a foot of `wall`, whose body `b` is.
///
/// # Errors
/// The kernel's, measuring the points from the feet.
pub fn on_feet(k: &Kernel, b: &mut Brep, wall: &SphereWall, points: &[Point3]) -> Result<bool> {
    for &p in points {
        let mut on = false;
        for &g in &wall.feet {
            on = on || edge_closest_point(k, b, g, p)?.closest.distance <= wall.tolerance;
        }
        if !on {
            return Ok(false);
        }
    }
    Ok(true)
}
