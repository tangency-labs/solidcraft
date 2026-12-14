//! Walls between two faces of a body, read on the body: which faces may face each other across
//! material ([`wall_candidates`]), the evidence that two of them bound one wall and how thick it is
//! ([`read_wall`]), and whether points lie in such a wall ([`wall_holds`]). The geometry is
//! [`crate::surface::offset_wall`]'s (the ball that touches both faces, and whether one face is
//! the other's offset); this reads it at points of the faces and on the body's trims.
//!
//! **The reading.** Each face is read at the centres of a grid of [`GRID`] × [`GRID`] cells over
//! its parameter box, the points that lie on the face itself (inside its trims), and at points
//! along its edges ([`face_edge_points`]). From each point the ball that touches it and the other face's
//! surface is found ([`medial_ball`]). A point inside the face *meets* the other face when the
//! ball touches that face square (not held on a side of its box) at a point of the face itself,
//! the two outward normals lean apart by no more than the largest draft, and the wall there is
//! within the thickness limits. A point of an edge meets it when its ball touches the other face,
//! or that face's surface within one wall's thickness past its edge: a wall's rim, crossed at a
//! slant where the two faces' edges do not lie square across from each other (a cone's end). Both
//! faces are read, each against the other. The grid is evidence of what the faces share and of
//! how the thickness runs, not a bound: what the wall's thickness is proved to be is
//! [`offset_relation`]'s, made only for a pair whose every point met.
//!
//! **Blocked.** The ball at a point that met lies in the material, so no face of the body crosses
//! it. A face crossing the segment from the point along its inward normal within the ball's
//! diameter ([`face_hits`]) is something between the two faces: the pair is reported blocked.
//! At most [`BLOCK_RAYS`] rays a pair, spread over the points that met; at each, the ball is also
//! proved clear of the other face's surface within the wall's tolerance ([`ball_clear_of`]: the
//! local search's contact is the nearest point), and a ball that is not is counted.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::error::{Result, SolidError};
use crate::geom::vector3d::Point3;
use crate::kernel::Kernel;
use crate::math::det;
use crate::query::api_queries::{face_bounding_box, face_normal_at_uv, face_parameters_at_point};
use crate::query::brep::{face_hits, Ray};
use crate::query::face::p1::point_on_face;
use crate::query::face_surface_feet;
use crate::surface::face_evaluation as fe;
use crate::surface::face_surface::FaceSurface;
use crate::surface::offset_wall::{
    ball_clear_of, medial_ball, offset_relation, Ball, Relation, Side,
};
use crate::topology::face::p2::loops;
use crate::topology::loopuse::loop_edges;
use crate::topology::{edge, face};
use crate::{Brep, FaceId};

const OP: &str = "query::offset_wall::read_wall";

/// Cells along each side of a face's parameter box that [`read_wall`] reads it at.
pub const GRID: usize = 17;

/// The most rays [`read_wall`] casts a pair for something between its faces.
pub const BLOCK_RAYS: usize = 25;

/// The most points of a face's edges [`read_wall`] takes.
pub const MAX_EDGE_POINTS: usize = 4096;

/// The points [`face_edge_points`] reads inside each edge.
pub const EDGE_POINTS: u32 = 8;

/// The most samples of a wall's thickness [`WallReading::field`] keeps.
pub const MAX_FIELD: usize = 256;

/// What a wall may be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WallLimits {
    /// The thinnest wall (mm).
    pub min_thickness: f64,
    /// The thickest wall (mm). Balls are sought up to this radius, so a wall up to twice as thick
    /// is still seen (and reported past the limit).
    pub max_thickness: f64,
    /// The largest angle between the two faces' normals, from straight apart (degrees).
    pub max_draft_degrees: f64,
    /// How far apart two points may be and be one (mm).
    pub slack: f64,
    /// How far the mid-surface may lie from the true one (mm), or with `tolerance_share`, the most
    /// it may: an offset wall is proved within twice a wall's tolerance ([`offset_relation`]'s
    /// budget), so its halfway offset is within it.
    pub tolerance: f64,
    /// A wall's tolerance as a share of its thickness, at most `tolerance`; 0 for `tolerance`
    /// itself whatever the thickness ([`WallLimits::tolerance_of`]).
    pub tolerance_share: f64,
}

impl WallLimits {
    fn check(&self) -> Result<()> {
        let ok = self.min_thickness.is_finite()
            && self.min_thickness >= 0.0
            && self.max_thickness.is_finite()
            && self.max_thickness > 0.0
            && self.min_thickness <= self.max_thickness
            && self.max_draft_degrees.is_finite()
            && (0.0..90.0).contains(&self.max_draft_degrees)
            && self.slack.is_finite()
            && self.slack > 0.0
            && self.tolerance.is_finite()
            && self.tolerance > 0.0
            && self.tolerance_share.is_finite()
            && self.tolerance_share >= 0.0;
        if ok {
            Ok(())
        } else {
            Err(SolidError::invalid_input(
                OP,
                "wall limits must be finite: thicknesses 0 <= min <= max with max > 0, a draft \
                 from 0 to under 90 degrees, a positive slack and tolerance, a share not negative",
            ))
        }
    }

    /// The tolerance of a wall `thickness` thick: `tolerance`, or `tolerance_share` of the
    /// thickness when that is less (and the share is not 0).
    #[must_use]
    pub fn tolerance_of(&self, thickness: f64) -> f64 {
        if self.tolerance_share > 0.0 {
            (self.tolerance_share * thickness).min(self.tolerance)
        } else {
            self.tolerance
        }
    }
}

/// How one face of a pair read against the other ([`read_wall`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SideReading {
    /// Grid points inside the face.
    pub interior: usize,
    /// Of them, those that met the other face.
    pub met: usize,
    /// Of them, those whose ball found no face across within reach.
    pub missed: usize,
    /// Of them, those whose ball touched the other face's surface outside the face, or not square
    /// (past its end): the two faces do not cover the same part of the wall there.
    pub off: usize,
    /// Of them, those whose two normals lean further apart than the largest draft.
    pub steep: usize,
    /// Of them, those where the wall is thinner than the least thickness.
    pub too_thin: usize,
    /// Of them, those where the wall is thicker than the largest thickness.
    pub too_thick: usize,
    /// Edge points read.
    pub edges: usize,
    /// Of them, those that met the other face (or its surface within one wall past its edge).
    pub edges_met: usize,
    /// The largest angle between the two normals over the points that met or were steep, from
    /// straight apart (degrees).
    pub draft_degrees: f64,
}

impl SideReading {
    /// Whether every point read met the other face.
    #[must_use]
    pub const fn whole(&self) -> bool {
        self.interior > 0 && self.met == self.interior && self.edges_met == self.edges
    }
}

/// What [`read_wall`] found between two faces.
#[derive(Debug, Clone, PartialEq)]
pub struct WallReading {
    /// The first face read against the second, and the second against the first.
    pub sides: [SideReading; 2],
    /// The wall's thickness at points that met, from both faces: the ball's centre (a point of the
    /// mid-surface) and the diameter. At most [`MAX_FIELD`], spread over the points.
    pub field: Vec<(Point3, f64)>,
    /// The mean, least and greatest diameter of the balls at points that met; `None` with none.
    pub thickness: Option<[f64; 3]>,
    /// The first ball found from the first face, met or not: how far a face across is, for a
    /// pair that is not a wall.
    pub first: Option<Ball>,
    /// A face crossing a ball of the wall, and where: something between the two faces.
    pub blocked: Option<(FaceId, Point3)>,
    /// Of the balls checked for a blockage (at most [`BLOCK_RAYS`]), those not proved clear of the
    /// other face's surface ([`ball_clear_of`], within the wall's tolerance): its contact may not
    /// be the nearest point, and the wall not as thick as read there.
    pub unproved_balls: usize,
    /// A point inside each face that met the other.
    pub inside: [Option<Point3>; 2],
    /// The holes (inner loops) of each face.
    pub holes: [usize; 2],
    /// The wall's tolerance ([`WallLimits::tolerance_of`] its mean thickness; the limits' own
    /// with no point met).
    pub tolerance: f64,
    /// Whether the wall is an offset wall ([`offset_relation`], within twice `tolerance`); asked
    /// only when both faces met everywhere they were read, their holes match and nothing lay
    /// between them, else [`Relation::Unproved`].
    pub relation: Relation,
}

impl WallReading {
    /// How far the first face across was, from the first face: the diameter of the first ball
    /// found ([`WallReading::first`]).
    #[must_use]
    pub fn nearest(&self) -> Option<f64> {
        self.first.map(|b| 2.0 * b.radius)
    }

    /// Whether the two faces met everywhere they were read, have as many holes, and nothing lies
    /// between them: the evidence that they bound one wall whole.
    #[must_use]
    pub fn whole(&self) -> bool {
        let [a, b] = &self.sides;
        let [ha, hb] = self.holes;
        a.whole() && b.whole() && ha == hb && self.blocked.is_none()
    }
}

/// At most `most` of `items`, spread evenly over them in order (all of them when there are no
/// more): a running count, no division.
fn spread<T>(items: &[T], most: usize) -> impl Iterator<Item = &T> {
    let len = items.len();
    let mut acc = len;
    items.iter().filter(move |_| {
        acc += most;
        if acc > len {
            acc -= len;
            true
        } else {
            false
        }
    })
}

/// Face `f`'s surface over its parameter box, and which way its outward normal runs against the
/// surface's normal (read at the middle of the box from the face's outer use). `None` for a face
/// without a surface or an outer use, or one whose normal at the middle is degenerate.
///
/// # Errors
/// The kernel's cancellation, and its refusal of the face.
pub fn wall_face(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<(FaceSurface, f64)>> {
    let Some(s) = face::surface(b, f)? else {
        return Ok(None);
    };
    let Some(fu) = face::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let fs = FaceSurface {
        surface: s.clone_for_evaluation()?,
        uv_domain: face::uv_domain(b, f)?,
        trims: true,
        scale: [1.0, 1.0],
    };
    let mid = fs.uv_domain.mid();
    let (natural, out) = match (
        fe::normal(k, &fs, [mid.x, mid.y]),
        face_normal_at_uv(k, b, f, mid, fu),
    ) {
        (Ok(n), Ok(o)) => (n, o.value),
        (Err(e), _) | (_, Err(e)) if e.is_cancelled() => return Err(e),
        _ => return Ok(None),
    };
    let sign = if natural.dot(out) >= 0.0 { 1.0 } else { -1.0 };
    Ok(Some((fs, sign)))
}

/// Points along the edges of face `f` ([`EDGE_POINTS`] inside each edge, at even fractions of its
/// parameter interval, never its ends), at most [`MAX_EDGE_POINTS`]; and how many holes the face
/// has (its loops past the first). An edge two loops of the face run along (a seam) is read once.
///
/// # Errors
/// The kernel's refusals of the face's topology and of the edges' curves.
pub fn face_edge_points(k: &Kernel, b: &Brep, f: FaceId) -> Result<(Vec<Point3>, usize)> {
    let all = loops(b, f, false, None)?;
    let holes = all.len().saturating_sub(1);
    let mut seen = Vec::new();
    let mut points = Vec::new();
    for l in all {
        for e in loop_edges(b, l)?.into_iter().flatten() {
            if seen.contains(&e) {
                continue;
            }
            seen.push(e);
            let Some(curve) = edge::curve(b, e)? else {
                continue;
            };
            let interval = edge::interval(b, e)?;
            let (lo, hi) = (interval.min(), interval.max());
            for i in 1..=EDGE_POINTS {
                if points.len() >= MAX_EDGE_POINTS {
                    return Ok((points, holes));
                }
                let t = lo + (hi - lo) * (f64::from(i) / (f64::from(EDGE_POINTS) + 1.0));
                points.push(curve.evaluate_point(k, t)?);
            }
        }
    }
    Ok((points, holes))
}

/// The pairs of `faces` (indices into it, the lower first) whose tight boxes come within `reach`
/// of each other on every axis: the only pairs that can bound a wall up to `reach` thick. A sweep
/// along x over the boxes sorted by their least x, so the work grows with the faces and the pairs
/// found, not with every two faces.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `reach` not finite or negative; those of the boxes.
pub fn wall_candidates(
    k: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    reach: f64,
) -> Result<Vec<[usize; 2]>> {
    if !(reach.is_finite() && reach >= 0.0) {
        return Err(SolidError::invalid_input(
            "query::offset_wall::wall_candidates",
            "a reach that is finite and not negative",
        ));
    }
    let mut boxes = Vec::new();
    for (i, &f) in faces.iter().enumerate() {
        k.check_cancelled("query::offset_wall::wall_candidates")?;
        let e = face_bounding_box(k, b, f, true)?;
        boxes.push((i, e));
    }
    boxes.sort_by(|p, q| p.1.min.x.total_cmp(&q.1.min.x));
    let mut out = Vec::new();
    for (n, (i, ei)) in boxes.iter().enumerate() {
        for (j, ej) in boxes.iter().skip(n + 1) {
            if ej.min.x > ei.max.x + reach {
                break;
            }
            let near = ej.min.y <= ei.max.y + reach
                && ei.min.y <= ej.max.y + reach
                && ej.min.z <= ei.max.z + reach
                && ei.min.z <= ej.max.z + reach;
            if near {
                out.push([(*i).min(*j), (*i).max(*j)]);
            }
        }
    }
    out.sort_unstable();
    Ok(out)
}

/// One face's reading against the other ([`read_wall`]): the grid points on the face and the
/// given edge points, each with its ball.
struct Read {
    side: SideReading,
    /// (point on the face, ball) at the points that met, interior first.
    met: Vec<(Point3, Ball)>,
    first: Option<Ball>,
}

fn read_side(
    k: &Kernel,
    b: &mut Brep,
    faces: [FaceId; 2],
    sides: [&Side<'_>; 2],
    edges: &[Point3],
    limits: &WallLimits,
) -> Result<Read> {
    let [fa, fb] = faces;
    let [a, other] = sides;
    let cos_draft = det::cos(limits.max_draft_degrees * core::f64::consts::PI / 180.0);
    let mut side = SideReading::default();
    let mut met = Vec::new();
    let mut first = None;
    let mut guess = {
        let m = other.face.uv_domain.mid();
        [m.x, m.y]
    };
    let draft_of =
        |ball: &Ball| det::acos((-ball.opposed).clamp(-1.0, 1.0)) * 180.0 / core::f64::consts::PI;
    let [[u0, u1], [v0, v1]] = fe::face_domain(a.face);
    let mut points: Vec<([f64; 2], bool)> = Vec::new();
    let cell = |i: usize| (i as f64 + 0.5) / GRID as f64;
    for i in 0..GRID {
        for j in 0..GRID {
            let uv = [u0 + cell(i) * (u1 - u0), v0 + cell(j) * (v1 - v0)];
            let p = fe::point(k, a.face, uv)?;
            if point_on_face(k, b, fa, p, limits.slack)?.is_some() {
                points.push((uv, false));
            }
        }
    }
    for &p in edges.iter().take(MAX_EDGE_POINTS) {
        let within = limits.slack.max(face::tolerance(b, fa)?);
        if let Some(uv) = face_parameters_at_point(k, b, fa, p, within)? {
            points.push(([uv.x, uv.y], true));
        }
    }
    for (uv, on_edge) in points {
        k.check_cancelled(OP)?;
        if on_edge {
            side.edges += 1;
        } else {
            side.interior += 1;
        }
        let ball = match medial_ball(k, a, uv, other, guess, limits.max_thickness, limits.slack) {
            Ok(b) => b,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => None,
        };
        let Some(ball) = ball else {
            if !on_edge {
                side.missed += 1;
            }
            continue;
        };
        if first.is_none() && !on_edge {
            first = Some(ball);
        }
        guess = ball.contact_uv;
        let thickness = 2.0 * ball.radius;
        if on_edge {
            if point_on_face(k, b, fb, ball.contact, thickness.max(limits.slack))?.is_some() {
                side.edges_met += 1;
            }
            continue;
        }
        let on_other =
            ball.square && point_on_face(k, b, fb, ball.contact, limits.slack)?.is_some();
        if !on_other {
            side.off += 1;
        } else if ball.opposed > -cos_draft {
            side.steep += 1;
            side.draft_degrees = side.draft_degrees.max(draft_of(&ball));
        } else if thickness < limits.min_thickness - limits.slack {
            side.too_thin += 1;
        } else if thickness > limits.max_thickness + limits.slack {
            side.too_thick += 1;
        } else {
            side.met += 1;
            side.draft_degrees = side.draft_degrees.max(draft_of(&ball));
            met.push((ball.on_first, ball));
        }
    }
    Ok(Read { side, met, first })
}

/// The evidence that faces `fa` and `fb` of `b` bound one wall (module docs): each face read
/// against the other at its grid and its edges ([`face_edge_points`]), the thickness the balls
/// give, whether something lies between them, and, for a pair whose every point met, whether the
/// wall is an offset wall within twice `limits.tolerance` ([`offset_relation`]). `Ok(None)` for a
/// face without a surface or an outer use.
///
/// # Errors
/// [`SolidError::InvalidInput`] for limits that are not finite or in range, or a face listed
/// twice; the kernel's cancellation, and its refusals of the faces.
pub fn read_wall(
    k: &Kernel,
    b: &mut Brep,
    fa: FaceId,
    fb: FaceId,
    limits: &WallLimits,
) -> Result<Option<WallReading>> {
    limits.check()?;
    if fa == fb {
        return Err(SolidError::invalid_input(OP, "two faces, not one twice"));
    }
    let (Some((face_a, out_a)), Some((face_b, out_b))) =
        (wall_face(k, b, fa)?, wall_face(k, b, fb)?)
    else {
        return Ok(None);
    };
    let (sa, sb) = (
        Side {
            face: &face_a,
            outward: out_a,
        },
        Side {
            face: &face_b,
            outward: out_b,
        },
    );
    let (edges_a, holes_a) = face_edge_points(k, b, fa)?;
    let (edges_b, holes_b) = face_edge_points(k, b, fb)?;
    let holes = [holes_a, holes_b];
    let ra = read_side(k, b, [fa, fb], [&sa, &sb], &edges_a, limits)?;
    // a pair that meets nowhere from the first face is not a wall: the second is not read
    if ra.side.met == 0 {
        return Ok(Some(WallReading {
            sides: [ra.side, SideReading::default()],
            field: Vec::new(),
            thickness: None,
            first: ra.first,
            blocked: None,
            unproved_balls: 0,
            inside: [None, None],
            holes,
            tolerance: limits.tolerance_of(limits.max_thickness),
            relation: Relation::Unproved,
        }));
    }
    let rb = read_side(k, b, [fb, fa], [&sb, &sa], &edges_b, limits)?;
    let balls: Vec<f64> = ra
        .met
        .iter()
        .chain(&rb.met)
        .map(|(_, m)| 2.0 * m.radius)
        .collect();
    let thickness = (!balls.is_empty()).then(|| {
        let mean = balls.iter().sum::<f64>() / balls.len() as f64;
        let least = balls.iter().copied().fold(f64::INFINITY, f64::min);
        let most = balls.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        [mean, least, most]
    });
    let tolerance = thickness.map_or(limits.tolerance_of(limits.max_thickness), |[mean, ..]| {
        limits.tolerance_of(mean)
    });
    // something between the faces: a face crossing a ball, read along the first face's normals;
    // and the ball's contact proved the nearest point of the other face's surface
    let mut blocked = None;
    let mut unproved_balls = 0;
    for (p, ball) in spread(&ra.met, BLOCK_RAYS) {
        k.check_cancelled(OP)?;
        if !ball_clear_of(k, ball, &sb, tolerance)? {
            unproved_balls += 1;
        }
        if blocked.is_some() {
            continue;
        }
        let Ok(ray) = Ray::new(*p, ball.centre - *p) else {
            continue;
        };
        let reach = 2.0 * ball.radius - limits.slack;
        let hit = face_hits(k, b, ray)?.into_iter().find(|h| {
            h.distance > limits.slack && h.distance < reach && h.face != fa && h.face != fb
        });
        if let Some(h) = hit {
            blocked = Some((h.face, h.point));
        }
    }
    let both: Vec<&(Point3, Ball)> = ra.met.iter().chain(&rb.met).collect();
    let field = spread(&both, MAX_FIELD)
        .map(|(_, m)| (m.centre, 2.0 * m.radius))
        .collect();
    let mut reading = WallReading {
        sides: [ra.side, rb.side],
        field,
        thickness,
        first: ra.first,
        blocked,
        unproved_balls,
        inside: [ra.met.first().map(|m| m.0), rb.met.first().map(|m| m.0)],
        holes,
        tolerance,
        relation: Relation::Unproved,
    };
    if let Some([mean, ..]) = thickness.filter(|_| reading.whole()) {
        reading.relation = offset_relation(k, &sa, &sb, mean, 2.0 * tolerance)?;
    }
    Ok(Some(reading))
}

/// Whether every one of `points` lies in the wall `thickness` thick between faces `fa` and `fb`
/// of `b`, within `slack`: its distances to the two faces' surfaces (their feet,
/// [`face_surface_feet`]) add up to no more than `thickness + slack`. Inside an offset wall they
/// add up to its thickness exactly; outside it, to more. True for no points.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `thickness` or `slack` not finite and positive; those of the
/// feet.
pub fn wall_holds(
    k: &Kernel,
    b: &Brep,
    faces: [FaceId; 2],
    thickness: f64,
    points: &[Point3],
    slack: f64,
) -> Result<bool> {
    if !(thickness.is_finite() && thickness > 0.0 && slack.is_finite() && slack > 0.0) {
        return Err(SolidError::invalid_input(
            "query::offset_wall::wall_holds",
            "a thickness and a slack that are finite and positive",
        ));
    }
    if points.is_empty() {
        return Ok(true);
    }
    let [fa, fb] = faces;
    let (da, db) = (
        face_surface_feet(k, b, fa, points)?,
        face_surface_feet(k, b, fb, points)?,
    );
    Ok(da.iter().zip(&db).all(|pair| match pair {
        (Some(x), Some(y)) => x.distance + y.distance <= thickness + slack,
        _ => false,
    }))
}
