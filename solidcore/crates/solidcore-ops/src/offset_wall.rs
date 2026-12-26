//! Walls between two faces of any surface kind, for an application: which of a body's faces bound
//! a wall, how thick it is and whether one face is the other's offset
//! ([`solidcore::query::offset_wall`]), and whether points lie in such a wall. Ops converts the
//! indices and arrays and sequences the kernel's reading over the candidate pairs; the kernel
//! computes.

use solidcore::query::offset_wall::{
    read_wall_with, sheet_offset_bound, wall_candidates, wall_holds as kernel_wall_holds,
    wall_mid_revolution, FaceSamples, SideReading, WallLimits as KernelLimits, WallReading,
};
use solidcore::surface::offset_wall::{Profile, Relation};
use solidcore::{FaceId, Point3};

use crate::body::Body;
use crate::order::{self, Order};
use crate::session::{run_on, with_body, Answer};
use crate::{Error, Result};

/// What a wall may be ([`solidcore::query::offset_wall::WallLimits`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallLimits {
    /// The thinnest wall (mm).
    pub min_thickness: f64,
    /// The thickest wall (mm).
    pub max_thickness: f64,
    /// The largest angle between the two faces' normals, from straight apart (degrees).
    pub max_draft_degrees: f64,
    /// How far apart two points may be and be one (mm).
    pub slack: f64,
    /// How far the mid-surface may lie from the true one (mm), or with `tolerance_share` the most
    /// it may.
    pub tolerance: f64,
    /// A wall's tolerance as a share of its thickness, at most `tolerance`; 0 for `tolerance`
    /// itself.
    pub tolerance_share: f64,
}

/// How one face of a pair read against the other
/// ([`solidcore::query::offset_wall::SideReading`]).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct WallSide {
    /// Grid points inside the face.
    pub interior: usize,
    /// Of them, those that met the other face.
    pub met: usize,
    /// Of them, those whose ball found no face across within reach.
    pub missed: usize,
    /// Of them, those whose ball touched the other face's surface outside the face.
    pub off: usize,
    /// Of them, those whose two normals lean further apart than the largest draft.
    pub steep: usize,
    /// Of them, those where the wall is thinner than the least thickness.
    pub too_thin: usize,
    /// Of them, those where the wall is thicker than the largest thickness.
    pub too_thick: usize,
    /// Edge points read.
    pub edges: usize,
    /// Of them, those that met the other face.
    pub edges_met: usize,
    /// The largest angle between the two normals over the points read (degrees).
    pub draft_degrees: f64,
}

impl WallSide {
    /// Whether every point read met the other face.
    #[must_use]
    pub const fn whole(&self) -> bool {
        self.interior > 0 && self.met == self.interior && self.edges_met == self.edges
    }
}

/// Whether a wall is an offset wall ([`solidcore::surface::offset_wall::Relation`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WallRelation {
    /// One face is the other's offset by closed form or by definition: `thickness ± bound`.
    Exact {
        /// The wall's thickness.
        thickness: f64,
        /// The certified bound on how far it departs from that.
        bound: f64,
    },
    /// One face is proved within `bound` of the other's offset by `thickness`.
    Certified {
        /// The wall's thickness the proof is about.
        thickness: f64,
        /// The proved bound.
        bound: f64,
    },
    /// Neither.
    Unproved,
}

/// What the kernel read between two faces of a body ([`offset_walls`]).
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetWall {
    /// The two faces (record indices), the lower first.
    pub faces: [usize; 2],
    /// The first face read against the second, and the second against the first.
    pub sides: [WallSide; 2],
    /// The mean, least and greatest thickness the balls gave at points that met.
    pub thickness: Option<[f64; 3]>,
    /// The diameter of the first ball found from the first face, met or not.
    pub nearest: Option<f64>,
    /// A face (record index) between the two, and where.
    pub blocked: Option<(usize, [f64; 3])>,
    /// Balls checked and not proved clear of the other face.
    pub unproved_balls: usize,
    /// A point inside each face that met the other.
    pub inside: [Option<[f64; 3]>; 2],
    /// The holes of each face.
    pub holes: [usize; 2],
    /// The wall's thickness at points of its mid-surface.
    pub field: Vec<([f64; 3], f64)>,
    /// The wall's tolerance (mm).
    pub tolerance: f64,
    /// Whether it is an offset wall.
    pub relation: WallRelation,
    /// The kernel's refusal of the pair, in its words: then nothing else was read.
    pub refused: Option<String>,
}

impl Answer for Vec<OffsetWall> {}

const fn array(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

const fn side(s: &SideReading) -> WallSide {
    WallSide {
        interior: s.interior,
        met: s.met,
        missed: s.missed,
        off: s.off,
        steep: s.steep,
        too_thin: s.too_thin,
        too_thick: s.too_thick,
        edges: s.edges,
        edges_met: s.edges_met,
        draft_degrees: s.draft_degrees,
    }
}

const fn relation(r: Relation) -> WallRelation {
    match r {
        Relation::Exact { thickness, bound } => WallRelation::Exact { thickness, bound },
        Relation::Certified { thickness, bound } => WallRelation::Certified { thickness, bound },
        Relation::Unproved => WallRelation::Unproved,
    }
}

fn wall(faces: [usize; 2], r: &WallReading, order: &Order) -> OffsetWall {
    let index = |f: FaceId| order.faces.iter().position(|&x| x == f);
    let [first, second] = &r.sides;
    let [in_first, in_second] = r.inside;
    OffsetWall {
        faces,
        sides: [side(first), side(second)],
        thickness: r.thickness,
        nearest: r.nearest(),
        blocked: r.blocked.and_then(|(f, p)| index(f).map(|i| (i, array(p)))),
        unproved_balls: r.unproved_balls,
        inside: [in_first.map(array), in_second.map(array)],
        holes: r.holes,
        field: r.field.iter().map(|&(p, t)| (array(p), t)).collect(),
        tolerance: r.tolerance,
        relation: relation(r.relation),
        refused: None,
    }
}

/// A pair the kernel refused to read, with its words.
fn refused(faces: [usize; 2], words: String) -> OffsetWall {
    OffsetWall {
        faces,
        sides: [WallSide::default(), WallSide::default()],
        thickness: None,
        nearest: None,
        blocked: None,
        unproved_balls: 0,
        inside: [None, None],
        holes: [0, 0],
        field: Vec::new(),
        tolerance: 0.0,
        relation: WallRelation::Unproved,
        refused: Some(words),
    }
}

/// The walls among record faces `faces` of `body` (through `order`): every pair whose boxes come
/// within the largest thickness ([`wall_candidates`]) and that holds a face of `any_of` (all of
/// them when `any_of` is empty) read by the kernel ([`read_wall_with`]), each pair once, the lower
/// index first, in order. A pair with a face that has no surface is left out; one the kernel
/// refuses to read is listed with its words ([`OffsetWall::refused`]). The body's caches may fill;
/// its shape is untouched.
///
/// # Errors
/// [`Error::Argument`] for an index past the faces or one listed twice; the kernel's refusal of
/// the limits (not finite, or out of range) and of the faces; its cancellation.
pub fn offset_walls(
    body: &Body,
    order: &Order,
    faces: &[usize],
    any_of: &[usize],
    limits: &WallLimits,
) -> Result<Vec<OffsetWall>> {
    let mut ids: Vec<FaceId> = Vec::new();
    for &i in faces {
        let f = order::face(order, i)?;
        if ids.contains(&f) {
            return Err(Error::Argument);
        }
        ids.push(f);
    }
    let kl = KernelLimits {
        min_thickness: limits.min_thickness,
        max_thickness: limits.max_thickness,
        max_draft_degrees: limits.max_draft_degrees,
        slack: limits.slack,
        tolerance: limits.tolerance,
        tolerance_share: limits.tolerance_share,
    };
    with_body("offset_wall::offset_walls", body, |k, b| {
        // limits the kernel refuses are the call's error, not every pair's
        kl.check()?;
        let mut out = Vec::new();
        // each face's own points, found once for all the pairs it is in
        let mut samples = FaceSamples::default();
        for [i, j] in wall_candidates(k, b, &ids, kl.max_thickness)? {
            let (Some(&fa), Some(&fb), Some(&ia), Some(&ib)) =
                (ids.get(i), ids.get(j), faces.get(i), faces.get(j))
            else {
                continue;
            };
            if !any_of.is_empty() && !any_of.contains(&ia) && !any_of.contains(&ib) {
                continue;
            }
            // read in the order of the faces' indices, so each side's reading is its face's
            let (faces, fa, fb) = if ia <= ib {
                ([ia, ib], fa, fb)
            } else {
                ([ib, ia], fb, fa)
            };
            // one pair the kernel refuses is said, and the others still read
            match read_wall_with(k, b, fa, fb, &kl, &mut samples) {
                Ok(Some(r)) => out.push(wall(faces, &r, order)),
                Ok(None) => {}
                Err(e) if e.is_cancelled() => return Err(e),
                Err(e) => out.push(refused(faces, e.to_string())),
            }
        }
        out.sort_by_key(|p| p.faces);
        Ok(out)
    })
}

/// Whether every one of `points` lies in the wall `thickness` thick between record faces `faces`
/// of `body` ([`solidcore::query::offset_wall::wall_holds`]): its distances to the two faces'
/// surfaces add up to no more than `thickness + slack`.
///
/// # Errors
/// [`Error::Argument`] for a face index past the faces; the kernel's refusal of a thickness or
/// slack not finite and positive, and of the faces.
pub fn offset_wall_holds(
    body: &Body,
    order: &Order,
    faces: [usize; 2],
    thickness: f64,
    points: &[[f64; 3]],
    slack: f64,
) -> Result<bool> {
    let [a, b] = faces;
    let ids = [order::face(order, a)?, order::face(order, b)?];
    let points: Vec<Point3> = points
        .iter()
        .map(|&[x, y, z]| Point3::new(x, y, z))
        .collect();
    with_body("offset_wall::offset_wall_holds", body, |k, br| {
        kernel_wall_holds(k, br, ids, thickness, &points, slack)
    })
}

/// How far face `sheet_face` of `sheet` (record index in `sheet_order`), made as face `face` of
/// `body` offset by `depth` into its material, lies from that exact offset, proved within `budget`
/// ([`solidcore::query::offset_wall::sheet_offset_bound`]): `None` where it is not proved.
///
/// # Errors
/// [`Error::Argument`] for an index past the faces or one body given twice; the kernel's refusal
/// of `depth` and `budget` (not finite and positive) and of the faces; its cancellation.
pub fn offset_sheet_bound(
    body: &Body,
    order: &Order,
    face: usize,
    sheet: &Body,
    sheet_order: &Order,
    sheet_face: usize,
    depth: f64,
    budget: f64,
) -> Result<Option<f64>> {
    if std::ptr::eq(body, sheet) {
        return Err(Error::Argument);
    }
    let (f, fs) = (
        order::face(order, face)?,
        order::face(sheet_order, sheet_face)?,
    );
    run_on(
        "offset_wall::offset_sheet_bound",
        &[("brep", body), ("sheet", sheet)],
        |k| {
            let (b, s) = (body.lock(), sheet.lock());
            sheet_offset_bound(k, &b, f, &s, fs, depth, budget)
        },
    )
}

/// The whole surface halfway through the analytic wall `thickness` thick whose face `face` of
/// `body` holds (near) `inside` ([`solidcore::query::offset_wall::wall_mid_revolution`]: the
/// concentric sphere, the coaxial cone of the same half-angle, or the torus of the same ring, a
/// cone's over the faces `span` and one thickness past them), made by turning its profile once
/// about its axis ([`crate::sweep::revolve`], no caps): a new surface body, with the point halfway
/// across from `inside`. `None` for a face that is not a sphere, cone or torus, or one the kernel
/// cannot read there.
///
/// # Errors
/// [`Error::Argument`] for an index past the faces; the kernel's refusal of the thickness, the
/// point and the faces, and of the revolve; its cancellation.
pub fn mid_surface(
    body: &Body,
    order: &Order,
    face: usize,
    span: &[usize],
    inside: [f64; 3],
    thickness: f64,
) -> Result<Option<(Body, [f64; 3])>> {
    let f = order::face(order, face)?;
    let span = span
        .iter()
        .map(|&g| order::face(order, g))
        .collect::<Result<Vec<FaceId>>>()?;
    let [x, y, z] = inside;
    let plan = with_body("offset_wall::mid_surface", body, |k, b| {
        wall_mid_revolution(k, b, f, &span, Point3::new(x, y, z), thickness)
    })?;
    let Some((turned, mid)) = plan else {
        return Ok(None);
    };
    let profile = match turned.profile {
        Profile::Line { start, end } => crate::sweep::Curve::Line {
            start: start.to_array(),
            end: end.to_array(),
        },
        Profile::Arc {
            centre,
            normal,
            reference,
            radius,
            start,
            end,
        } => crate::sweep::Curve::Arc {
            center: centre.to_array(),
            axis: normal.to_array(),
            reference: reference.to_array(),
            radius,
            start,
            end,
        },
    };
    let sheet = crate::sweep::revolve(
        &[profile],
        turned.origin.to_array(),
        turned.axis.to_array(),
        std::f64::consts::TAU,
        false,
    )?;
    Ok(Some((sheet, mid.to_array())))
}
