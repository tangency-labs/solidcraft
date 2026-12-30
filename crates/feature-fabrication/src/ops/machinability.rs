//! What a milling cutter can and cannot do to a body ([`analyse`]): the inside corners a round
//! cutter leaves, the faces no setup reaches and the walls too thin to hold. The kernel does the
//! work on the record's exact faces and edges ([`crate::machinability`], which says
//! what each finding means); nothing here computes: a number that has to be told from another (a radius from a limit) is
//! left to the application, which owns its limits.
//!
//! A setup is a direction the cutter comes from, along its axis.

use crate::Result;
use crate::machinability as k;
use cad_values::Vec3;
use solidcraft_kernel::Body;

pub use k::MAX_SETUPS;

/// A concave cylindrical wall whose axis runs along a setup: an inside corner of a radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Round {
    /// The record face.
    pub face: usize,
    /// The radius (mm).
    pub radius: f64,
    /// The unit axis.
    pub axis: [f64; 3],
    /// The first setup the axis runs along, by its index.
    pub setup: usize,
    /// The extent of the wall along its axis (mm).
    pub depth: f64,
    /// A point on the wall's boundary, near its middle.
    pub at: [f64; 3],
}

/// A sharp inside corner along a setup, between two planar faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    /// The record edge.
    pub edge: usize,
    /// The two record faces.
    pub faces: [usize; 2],
    /// The first setup the edge runs along, by its index.
    pub setup: usize,
    /// The edge's length (mm).
    pub length: f64,
    /// The middle of the edge.
    pub at: [f64; 3],
}

/// A face no setup reaches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Undercut {
    /// The record face.
    pub face: usize,
    /// A point on the face's boundary, near its middle.
    pub at: [f64; 3],
}

/// A face the reach test did not judge: it is neither reached nor an undercut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unjudged {
    /// The record face.
    pub face: usize,
    /// The kind of its surface (`cone`, `sphere`, `torus`, `spline` and so on).
    pub surface: &'static str,
    /// A point on the face's boundary, near its middle, when it has a boundary.
    pub at: Option<[f64; 3]>,
}

/// Two opposite parallel planar faces with material between them, closer than the limit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThinWall {
    /// The two record faces.
    pub faces: [usize; 2],
    /// The distance between them (mm).
    pub thickness: f64,
    /// A point in the middle of the wall.
    pub at: [f64; 3],
}

/// Two opposite parallel planar walls facing each other along a reachable setup, with clear air
/// between them (#25862).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    /// The two record faces.
    pub faces: [usize; 2],
    /// The first reachable setup both walls run along, by its index.
    pub setup: usize,
    /// The distance between them (mm).
    pub width: f64,
    /// A point in the middle of the gap.
    pub at: [f64; 3],
}

/// What [`analyse`] found, in record order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// For each judged face, in setup order, (reached, confirmed). The stock underside
    /// counts as confirmed. Orientation alone can give (true, false).
    pub reach: Vec<Option<Vec<(bool, bool)>>>,
    /// The setups as unit directions, in the order given.
    pub setups: Vec<[f64; 3]>,
    /// Whether faces were tested for shadows by every setup (false: judged by orientation
    /// alone, for a body with too many faces or a face a ray cannot be tested against).
    pub shadows: bool,
    /// Whether the thin-wall pass ran to the end (false: too many planar faces; none reported).
    pub thin_walls_checked: bool,
    /// Whether the gap pass ran to the end without an untested surface blocking proof of clear air.
    pub gaps_checked: bool,
    /// The inside corners cut by a round.
    pub rounds: Vec<Round>,
    /// The sharp inside corners.
    pub corners: Vec<Corner>,
    /// The faces no setup reaches.
    pub undercuts: Vec<Undercut>,
    /// The faces that were not judged for reach.
    pub unjudged: Vec<Unjudged>,
    /// The walls thinner than the limit.
    pub thin_walls: Vec<ThinWall>,
    /// The planar wall-to-wall air gaps up to the gap limit along a reachable setup.
    pub gaps: Vec<Gap>,
}

/// The rounds, sharp corners, undercuts, thin walls and gaps of `body` against `setups`
/// (directions the cutter comes from, each made a unit vector), with walls thinner than `min_wall`
/// (mm) and gaps up to `max_gap` (mm) reported. Each face is read as its label says: where a
/// face's NURBS form turns its normal against its label's, the side its shell uses is turned with
/// it; a face whose form does not evaluate has no known side (the shell's `forward` is about the
/// form and may run against the label) and is left out.
///
/// # Errors
/// The kernel's refusal ([`crate::machinability::analyse_body`]): no setups or more than
/// [`MAX_SETUPS`], a setup with no direction, a wall or gap limit outside 0…10⁶ mm, or a body of
/// more than 20000 faces.
pub fn analyse(body: &Body, setups: &[[f64; 3]], min_wall: f64, max_gap: f64) -> Result<Report> {
    let directions: Vec<Vec3> = setups.iter().map(|s| Vec3::from(*s)).collect();
    let found = k::analyse_body(body, &directions, min_wall, max_gap)?;
    Ok(Report {
        setups: found.setups.iter().map(|d| <[f64; 3]>::from(*d)).collect(),
        reach: found.reach,
        shadows: found.shadows,
        thin_walls_checked: found.thin_walls_checked,
        gaps_checked: found.gaps_checked,
        rounds: found
            .rounds
            .iter()
            .map(|r| Round { face: r.face, radius: r.radius, axis: r.axis.into(), setup: r.setup, depth: r.depth, at: r.at.into() })
            .collect(),
        corners: found.corners.iter().map(|c| Corner { edge: c.edge, faces: c.faces, setup: c.setup, length: c.length, at: c.at.into() }).collect(),
        undercuts: found.undercuts.iter().map(|u| Undercut { face: u.face, at: u.at.into() }).collect(),
        unjudged: found.unjudged.iter().map(|u| Unjudged { face: u.face, surface: u.surface, at: u.at.map(<[f64; 3]>::from) }).collect(),
        thin_walls: found.thin_walls.iter().map(|w| ThinWall { faces: w.faces, thickness: w.thickness, at: w.at.into() }).collect(),
        gaps: found.gaps.iter().map(|g| Gap { faces: g.faces, setup: g.setup, width: g.width, at: g.at.into() }).collect(),
    })
}
