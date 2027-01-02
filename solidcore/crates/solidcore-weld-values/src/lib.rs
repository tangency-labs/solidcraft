//! The plain data of a weld bead operation: a bead's size and end shape, the edges and joints it
//! runs along (by record indices and places in a list of parts), and what a joint between two
//! parts reads as. They belong to no kernel: `solidcore-ops` re-exports them under its own paths
//! (`bead`) and runs the operation, and an application's kernel interface names them without
//! naming solidcore. The crate computes nothing.
#![forbid(unsafe_code)]
#![deny(clippy::disallowed_methods)]

/// A bead's size on its edge.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Size {
    /// The legs from the edge to the toes, the first along the first face.
    Legs([f64; 2]),
    /// The throat, from the root to the bead's face along the bisector, with equal legs: the
    /// kernel's `equal_legs_for_throat` at the angle between the two faces at the middle of the
    /// edge (`solidcore-ops`' `pair_angle`): `throat / cos(angle / 2)`, plus the dip of a concave face.
    Throat(f64),
}

/// The shape of a span's end (`solidcore-ops`' `weld_body`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum End {
    /// Cut off square to the edge.
    #[default]
    Square,
    /// A 45-degree ramp down to the edge, as long as the bead is high.
    Taper,
    /// Rounded down to the edge within one bead reach.
    Round,
}

/// One edge of a bead call (`solidcore-ops`' `weld_body`), by record indices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    /// The edge's index in the body's record.
    pub edge: usize,
    /// The two faces the bead lies between (record indices, the first leg's first), else the
    /// edge's two faces; an edge with more than two faces needs them (`solidcore-ops`' `inside_corners`).
    pub faces: Option<[usize; 2]>,
    /// The bead's size on this edge.
    pub size: Size,
}

/// One joint of a `solidcore-ops`' `weld_among` call, its parts named by their places in the call's `parts`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Placed {
    /// An edge of one part, as `solidcore-ops`' `weld_body`'s runs.
    Run {
        /// The part's place in `parts`.
        part: usize,
        /// The edge, its faces and its size, by the part's record indices.
        run: Run,
    },
    /// Two faces of two parts along the line where they meet.
    Between(Between),
    /// Two faces of two parts along every edge of one that lies on the other ([`Meet`]).
    Meet(Meet),
}

/// A joint between two parts found from the parts: face `faces[0]` of `parts[0]` and face
/// `faces[1]` of `parts[1]` (record indices) along each edge of one of the faces that lies on the
/// other in an inside corner, straight or curved (a rod or a tube standing on a plate: its foot's
/// circle). An edge that lies on the other face over part of its length only (a web longer than
/// the plate it stands on) is welded where it does, and stops where that part ends
/// (`solidcore-ops`' `meet_read` says which were cut short). The kernel's `joints_found_between`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meet {
    /// The two parts' places in `parts`, the first leg's part first.
    pub parts: [usize; 2],
    /// The two faces, each by its part's record index, the first leg's first.
    pub faces: [usize; 2],
    /// The bead's size on each of the joints.
    pub size: Size,
}

/// A joint between two parts: face `faces[0]` of `parts[0]` and face `faces[1]` of `parts[1]`
/// (record indices), along the straight line `line` (its two ends) where the two faces meet. A
/// joint found from the parts, curved ones included, is a [`Meet`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Between {
    /// The two parts' places in `parts`, the first leg's part first.
    pub parts: [usize; 2],
    /// The two faces, each by its part's record index, the first leg's first.
    pub faces: [usize; 2],
    /// The joint's two ends.
    pub line: [[f64; 3]; 2],
    /// The bead's size on this joint.
    pub size: Size,
}

/// A joint of a [`Meet`] shorter than the edge it lies along: the other part ends first, and the
/// bead stops there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CutShort {
    /// The joint's length, where the edge lies on both faces.
    pub length: f64,
    /// The length of the whole edge.
    pub edge_length: f64,
    /// Whether the joint's start and its end are where a part ends (the bead stops there); an
    /// end that is the edge's own end is not. Spans are fractions of the joint from its start.
    pub ends: [bool; 2],
    /// Whether the joint's start and its end face another stretch of the same edge: a gap in the
    /// joint (a hole, slot or notch in the other part), not that part's end.
    pub gaps: [bool; 2],
}

/// One joint of a [`Meet`] as `solidcore-ops`' `meet_read` reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointRead {
    /// Its start and end, in the order its spans count from.
    pub ends: [[f64; 3]; 2],
    /// Its length along its own curve, between its ends.
    pub length: f64,
}

/// A toe of a joint's bead lying over a hole of its face (`solidcore-ops`' `holes_under`): the
/// joint's index in the joints asked, and the part the hole is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoleUnder {
    /// The joint's index.
    pub joint: usize,
    /// The part's index.
    pub part: usize,
}

/// A toe of a joint's bead that is built though not proved to lie on its face all along
/// (`solidcore-ops`' `weld_body_within`, `weld_among_along`): one place along the joint where the
/// bead may run over an edge of the face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToeUnproved {
    /// The joint's index in the joints asked.
    pub joint: usize,
    /// A point of the face's boundary there; `None` where the place is not known (the proof stopped
    /// at its limit, or failed).
    pub at: Option<[f64; 3]>,
    /// The bead is proved to run into the part there, a rib or a boss under its toe.
    pub runs_into: bool,
}

/// What `solidcore-ops`' `meet_read` reads of a [`Meet`].
#[derive(Clone, Debug, PartialEq)]
pub struct MeetRead {
    /// The angle (radians) between the two faces at the middle of the first joint found.
    pub angle: f64,
    /// The first joint's point at its middle, where [`MeetRead::angle`] is read: on the stretch
    /// the faces really meet along, where a part ends first.
    pub middle: [f64; 3],
    /// The joints found that are cut short where a part ends, in the joints' order.
    pub cut_short: Vec<CutShort>,
    /// The first joint's start and end, in the order its spans count from.
    pub ends: [[f64; 3]; 2],
    /// The first joint's length along its own curve, between [`MeetRead::ends`]: where a part
    /// ends first, only the stretch the faces meet along.
    pub length: f64,
    /// The first joint's points from its start to its end, at `solidcore-ops`' `JOINT_STEPS`
    /// equal steps of its parameter, for placing along it (`chain_point`, `chain_place`).
    pub points: Vec<[f64; 3]>,
    /// How many joints the faces meet along: more than one where an edge meets the other face
    /// along several stretches (an opening in a plate under a web), or along several edges.
    pub joints: usize,
    /// Every joint found, in the joints' order: its ends and its length, as
    /// [`MeetRead::ends`] and [`MeetRead::length`] give the first's.
    pub each: Vec<JointRead>,
    /// The least and the greatest angle between the faces over all the joints: round a tube on
    /// a tube (a saddle) it changes all the way round. A joint whose angle is not read at every
    /// station adds nothing; the first joint's middle angle is always within it.
    pub range: AngleRange,
}

/// The least and the greatest angle (radians) between a joint's two faces along it, each with
/// the point it is read at (the kernel's `FootBlend::angle_range`: read at stations, not
/// enclosed). (#24180 W20.)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AngleRange {
    /// The least angle and where it is read.
    pub least: (f64, [f64; 3]),
    /// The greatest angle and where it is read.
    pub most: (f64, [f64; 3]),
}

/// Why a fillet weld's bead stops short of its edge's end (#24180 W20).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopCause {
    /// The faces open past the weld's limit (135 degrees round a tube on a tube).
    Angle,
    /// A toe at the weld's legs runs off its face, the faces still within the limit.
    LegOffFace,
}

/// Where a bead's stretch stops short of its edge's end, and why (#24180 W20).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeadStop {
    /// The angle (radians) between the faces at the stop, read on the stretch's side of it
    /// as solidcore's `pair_angle` reads it.
    pub angle: f64,
    /// Why the bead stops there.
    pub cause: StopCause,
}

/// A stretch of an edge a bead may run on (solidcore's `bead_stretches`), and its stops
/// (#24180 W20).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeadStretch {
    /// `[from, to]` fractions of the edge's length from the start of its interval, as a
    /// solidcore `BeadSpan`'s.
    pub span: [f64; 2],
    /// The stop at each end; none at an end of the edge itself.
    pub stops: [Option<BeadStop>; 2],
}

/// Where a bead of `solidcore-ops`' `weld_among_within` stops short on one of its joints
/// (#24180 W20).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedStop {
    /// The placed joint's index in the call's `joints`: one notice per placed joint, however many
    /// joints of the kernel's a [`Meet`] gives.
    pub placed: usize,
    /// Where the bead stops, as a fraction of the length of the kernel's joint it stops on, from
    /// its start: the weld's spans are fractions of each of a placed joint's joints alike, so a
    /// span reaches the stop where `from <= at <= to`. `None` where the faces open past the limit
    /// all along that joint, which is left out of the weld.
    pub at: Option<f64>,
    /// The angle there and why the bead stops (`solidcore-ops`' `run_stretches`); for a joint
    /// left out, the limit and [`StopCause::Angle`].
    pub stop: BeadStop,
}

/// A bead's face between the feet: one arc over the whole chord, or two that meet on the
/// chord's middle point, each over its own half-chord at its own sagitta (`> 0` convex, `< 0`
/// concave, 0 a straight half). The halves need not be tangent where they meet; a kink there is
/// allowed. The first half runs from foot 1, the second to foot 2.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BeadFace {
    /// One arc at this sagitta over the chord (solidcore's `BeadDefinition::sagitta`).
    Arc(f64),
    /// Two arcs at these sagittas over the half-chords, foot 1's first.
    Halves([f64; 2]),
}

impl BeadFace {
    /// Every sagitta the face has (an arc's twice).
    #[must_use]
    pub fn sagittas(self) -> [f64; 2] {
        match self {
            Self::Arc(s) => [s, s],
            Self::Halves(s) => s,
        }
    }

    /// Whether every sagitta is 0: the face is the chord.
    #[must_use]
    pub fn is_flat(self) -> bool {
        self.sagittas().iter().all(|&s| s == 0.0)
    }

    /// Whether some part of the face is concave (a negative sagitta).
    #[must_use]
    pub fn any_concave(self) -> bool {
        self.sagittas().iter().any(|&s| s < 0.0)
    }

    /// Whether some part of the face is convex (a positive sagitta).
    #[must_use]
    pub fn any_convex(self) -> bool {
        self.sagittas().iter().any(|&s| s > 0.0)
    }
}

impl From<f64> for BeadFace {
    /// One arc at the sagitta (what a bead's lone `sagitta` has always been).
    fn from(sagitta: f64) -> Self {
        Self::Arc(sagitta)
    }
}
