//! The offset of a face by a distance that runs along a direction or a curved edge from one value
//! to others (tangency-labs/solidcraft#40206), each a call into the kernel's
//! [`solidcore::offset::construction::distance_along`],
//! [`solidcore::offset::construction::distance_by_guide`] and
//! [`solidcore::offset::offset_executive::varying`]:
//!
//! - [`Stations`] and [`Course`]: the distances asked for, and where each holds;
//! - [`Body::reach_along`]: how far faces reach along a direction, to place the ends;
//! - [`Body::guide_spans`] and [`Body::distance_by`]: an edge's curve, and distances along it;
//! - [`offset_face_along`]: a one-face sheet moved, each of its points by the distance there. The
//!   caller cuts the faces at [`Body::cuts_along`] first, moves them one by one and sews them,
//!   as it does for one distance ([`crate::offset::offset_sheet`]);
//! - [`Body::marks_along`]: where a view shows the distances;
//! - [`Body::first_face_crossing_itself`]: a face of the result that passes through itself.

use solidcore::offset::construction::distance_along::{faces_reach_along, unit_direction};
use solidcore::offset::construction::distance_by_guide::{
    spans_of, DistanceByGuide, Guide, Square,
};
use solidcore::offset::offset_executive::varying;
use solidcore::query::self_intersection::find_face_self_crossing;
use solidcore::topology::edge::create_trimmed_nurbs_curve;
use solidcore::Vec3;

pub use solidcore::offset::construction::distance_along::{
    DistanceAlong, Stations, StationsRefusal, MOST_STATIONS,
};
pub use solidcore::offset::construction::distance_by_guide::{GuideRefusal, Unclear};

use crate::body::{Body, Contract, Expect};
use crate::check::FacesCrossing;
use crate::offset::{in_list, replace_closed, sheet_status, MAX_DISTANCE};
use crate::order::{self, Order};
use crate::session::{read_body, with_body_proof};
use crate::{Error, Result};

/// What a distance runs along, with the distances placed on it.
#[derive(Clone, Debug)]
pub enum Course {
    /// A direction: the position of a point is its height along it.
    Straight(DistanceAlong),
    /// A curved edge: the position of a point is that of the edge's point nearest it, as a share
    /// of the edge's length.
    Guided(DistanceByGuide),
}

impl Course {
    /// The distances and their positions.
    #[must_use]
    pub fn stations(&self) -> &Stations {
        match self {
            Self::Straight(along) => along.stations(),
            Self::Guided(by) => by.stations(),
        }
    }

    /// The distance at the point `x`.
    ///
    /// # Errors
    /// The kernel's, none for a point that is finite.
    pub fn at(&self, x: [f64; 3]) -> Result<f64> {
        let found = match self {
            Self::Straight(along) => along.at(x.into()),
            Self::Guided(by) => by.at(x.into()),
        };
        found.map_err(|_| Error::Argument)
    }

    /// The curve of the edge it runs along, as [`Body::distance_by`] took it; `None` for a
    /// direction.
    #[must_use]
    pub fn guide(&self) -> Option<Vec<&[[f64; 4]]>> {
        match self {
            Self::Straight(_) => None,
            Self::Guided(by) => Some(by.guide().nets().collect()),
        }
    }

    /// The points at the positions 0 and 1.
    #[must_use]
    pub fn ends(&self) -> [[f64; 3]; 2] {
        let points = match self {
            Self::Straight(along) => along.ends(),
            Self::Guided(by) => {
                [0.0, 1.0].map(|p| by.guide().at_position(p).map_or(Vec3::ZERO, |(x, _)| x))
            }
        };
        points.map(|p| [p.x, p.y, p.z])
    }

    /// The point nearest `x` in the plane square to the course at the position `t`, and how far
    /// `x` is from the plane, in positions.
    fn level(&self, x: Vec3, t: f64) -> Option<(Vec3, f64)> {
        match self {
            Self::Straight(along) => Some((along.level(x, t), along.off(x, t))),
            Self::Guided(by) => by.level(x, t),
        }
    }
}

/// `stations` with position 0 at `from` and position 1 at `to`.
///
/// # Errors
/// [`Error::Argument`] for a distance past 1e6, points that are not finite or two that are one.
pub fn distance_along(stations: Stations, from: [f64; 3], to: [f64; 3]) -> Result<Course> {
    if stations.largest() > MAX_DISTANCE {
        return Err(Error::Argument);
    }
    DistanceAlong::new(stations, from.into(), to.into())
        .map(Course::Straight)
        .map_err(|_| Error::Argument)
}

/// The one face of the sheet `body` moved along its normal, each point by the distance `along`
/// gives there; or `Some` and the sheet left as it is, with a point of the face the course's edge
/// has no one nearest point for ([`Unclear`]). Along a direction a plane whose distance changes evenly stays a plane, a cylinder or cone whose
/// distance changes evenly along its axis becomes a cone (or cylinder), each exactly; any other
/// surface is a B-spline certified within the body's tolerance. The face takes the course of one
/// stretch between two stations: the one its middle lies in, so a face that crosses a station is
/// cut there first ([`Body::cuts_along`]).
///
/// # Errors
/// [`Error::Argument`] for a body that is not one face; [`Error::WallFolds`] where the offset
/// folds, with the point and the radius of curvature there; [`Error::OffsetRefused`] where it is
/// not certified; the kernel's others.
pub fn offset_face_along(body: &Body, along: &Course) -> Result<Option<(Unclear, [f64; 3])>> {
    with_body_proof("offset_face_along", body, |k, b, proof, _| {
        let [face] = *b.face_list() else {
            return Ok(Err(Error::Argument));
        };
        let expect = Expect::under(k, b, proof, Contract::Closed)?;
        let made = match along {
            Course::Straight(along) => {
                let reach = faces_reach_along(k, b, &[face], along.direction())?;
                let law = along.law_over(reach)?;
                varying::offset_face_along(k, b, face, &law)
            }
            Course::Guided(by) => match varying::offset_face_by_guide(k, b, face, by) {
                Ok(varying::Guided::Moved(made)) => Ok(*made),
                Ok(varying::Guided::Unclear { why, at }) => return Ok(Ok(Some((why, at)))),
                Err(e) => Err(e),
            },
        };
        match made {
            Ok(made) => Ok(replace_closed(k, b, made, expect)?.map(|()| None)),
            Err(e) => Ok(Err(sheet_status(e, &in_list(b)))),
        }
    })?
}

/// Where one of a course's distances is taken on the faces it moves ([`Body::marks_along`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    /// The distance.
    pub distance: f64,
    /// A point of the faces at the distance's position.
    pub at: [f64; 3],
    /// That point moved by the distance along the faces' normal.
    pub moved: [f64; 3],
}

/// A plane that parts faces where a course changes ([`Body::cuts_along`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    /// A point of the plane.
    pub at: [f64; 3],
    /// Its unit normal, along the course.
    pub normal: [f64; 3],
}

/// The most rounds [`Body::marks_along`] looks for a point at each position, and how near it, in
/// positions, a point is taken as it is and taken at all.
const MARK_ROUNDS: usize = 32;
const MARK_AT: f64 = 1e-6;
const MARK_NEAR: f64 = 0.02;

impl Body {
    /// For each distance of `along`, in order, a point of the record faces `faces` at its
    /// position, starting from `near`, and where the distance moves it: what a view shows the
    /// distances at. From `near`, or from an edge's own point at the position, the search goes to
    /// the plane square to the course at the position and back to the nearest point of the faces,
    /// until that is at the position. `None` where the faces have no such point near (a gap in
    /// them there), or no normal at it, and for a closed edge's end, which is its start.
    ///
    /// # Errors
    /// Those of [`Body::closest_to_points`] and [`Body::face_normals_at_points`].
    pub fn marks_along(
        &self,
        order: &Order,
        faces: &[usize],
        along: &Course,
        near: [f64; 3],
    ) -> Result<Vec<Option<Mark>>> {
        let list = along.stations().list();
        let starts: Vec<[f64; 3]> = match along {
            Course::Straight(_) => vec![near; list.len()],
            Course::Guided(by) => list
                .iter()
                .map(|[t, _]| {
                    by.guide()
                        .at_position(*t)
                        .map_or(near, |(x, _)| [x.x, x.y, x.z])
                })
                .collect(),
        };
        let mut places: Vec<Option<[f64; 3]>> = starts.iter().copied().map(Some).collect();
        for _ in 0..MARK_ROUNDS {
            // where each place still off its position goes next
            let next: Vec<(usize, [f64; 3])> = places
                .iter()
                .zip(&starts)
                .zip(&list)
                .enumerate()
                .filter_map(|(i, ((place, start), [t, _]))| {
                    let place = (*place)?;
                    let (to, off) = along.level(place.into(), *t)?;
                    (off > MARK_AT || place == *start).then_some((i, [to.x, to.y, to.z]))
                })
                .collect();
            if next.is_empty() {
                break;
            }
            let targets: Vec<[f64; 3]> = next.iter().map(|(_, to)| *to).collect();
            let found = self.closest_to_points(order, faces, &targets)?;
            for ((i, _), found) in next.iter().zip(found) {
                if let Some(place) = places.get_mut(*i) {
                    *place = found.map(|found| found.to);
                }
            }
        }
        // the normal at each place, of the first of the faces that has it
        let queries: Vec<(usize, [f64; 3])> = places
            .iter()
            .flatten()
            .flat_map(|x| faces.iter().map(|f| (*f, *x)))
            .collect();
        let normals = self.face_normals_at_points(order, &queries)?;
        let mut each = normals.chunks(faces.len().max(1));
        let closed = matches!(along, Course::Guided(by) if by.guide().is_closed());
        Ok(places
            .iter()
            .zip(&list)
            .map(|(place, [t, distance])| {
                let at = (*place)?;
                let normal = each.next()?.iter().flatten().next()?;
                if closed && *t == 1.0 {
                    return None;
                }
                let x = Vec3::from(at);
                let to = DistanceAlong::moved(x, normal.value.into(), *distance);
                let (_, off) = along.level(x, *t)?;
                (off <= MARK_NEAR).then_some(Mark {
                    distance: *distance,
                    at,
                    moved: [to.x, to.y, to.z],
                })
            })
            .collect())
    }

    /// The least and the largest `x . direction` over the record faces `faces` (`order`, the
    /// [`Order`] of this body's record), `direction` taken at unit length.
    ///
    /// # Errors
    /// [`Error::Argument`] for no faces, an index past the record's, or a direction that is not
    /// finite or has no length; the kernel's.
    pub fn reach_along(
        &self,
        order: &Order,
        faces: &[usize],
        direction: [f64; 3],
    ) -> Result<[f64; 2]> {
        let ids = faces
            .iter()
            .map(|&f| order::face(order, f))
            .collect::<Result<Vec<_>>>()?;
        let Some(direction) = unit_direction(direction.into()) else {
            return Err(Error::Argument);
        };
        if ids.is_empty() {
            return Err(Error::Argument);
        }
        read_body("reach along", self, |k, b| {
            faces_reach_along(k, b, &ids, direction)
        })
    }

    /// `stations` over the record faces `faces` along `direction`: position 0 where the faces
    /// begin along it, 1 where they end.
    ///
    /// # Errors
    /// Those of [`Body::reach_along`]; [`Error::Argument`] for faces of no length along it, and
    /// those of [`distance_along`].
    pub fn distance_over(
        &self,
        order: &Order,
        faces: &[usize],
        direction: [f64; 3],
        stations: Stations,
    ) -> Result<Course> {
        let [from, to] = self.reach_along(order, faces, direction)?;
        if stations.largest() > MAX_DISTANCE {
            return Err(Error::Argument);
        }
        DistanceAlong::between(stations, direction.into(), [from, to])
            .map(Course::Straight)
            .map_err(|_| Error::Argument)
    }

    /// The curve of record edge `edge` as [`Body::distance_by`] takes it: Bezier spans end to
    /// end, each its control points `(x w, y w, z w, w)`, run the way that depends on the curve
    /// alone ([`spans_of`]).
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the edges; [`Error::Unsupported`] for an edge whose
    /// curve has no B-spline form; the kernel's.
    pub fn guide_spans(&self, order: &Order, edge: usize) -> Result<Vec<Vec<[f64; 4]>>> {
        let e = order::edge(order, edge)?;
        read_body("guide spans", self, |k, b| {
            let trimmed = create_trimmed_nurbs_curve(k, b, e)?;
            let form = match &trimmed {
                Some(curve) => curve.bspline_part(k)?,
                None => None,
            };
            Ok(match form.as_ref().and_then(|form| form.gw_nurb()) {
                Some(net) => Ok(spans_of(net)?),
                None => Err(Error::Unsupported(
                    "an edge whose curve has no B-spline form",
                )),
            })
        })?
    }

    /// `stations` along the curve `spans` ([`Body::guide_spans`], of an edge of this or another
    /// body) for the record faces `faces`, position 0 at the curve's start and 1 at its end.
    /// The inner refusal says why the curve carries no such distances.
    ///
    /// # Errors
    /// Those of [`Body::reach_along`]; [`Error::Argument`] for a distance past 1e6.
    pub fn distance_by(
        &self,
        order: &Order,
        faces: &[usize],
        spans: &[Vec<[f64; 4]>],
        stations: Stations,
    ) -> Result<core::result::Result<Course, GuideRefusal>> {
        if stations.largest() > MAX_DISTANCE {
            return Err(Error::Argument);
        }
        let tolerance = self.tolerance()?;
        let guide = match Guide::new(spans, tolerance) {
            Ok(guide) => guide,
            Err(why) => return Ok(Err(why)),
        };
        let far = guide.farthest_in([
            self.reach_along(order, faces, [1.0, 0.0, 0.0])?,
            self.reach_along(order, faces, [0.0, 1.0, 0.0])?,
            self.reach_along(order, faces, [0.0, 0.0, 1.0])?,
        ]);
        Ok(DistanceByGuide::new(stations, guide, far, tolerance).map(Course::Guided))
    }

    /// Each plane square to the course that parts the record faces `faces` where the course
    /// `along` changes from one stretch to the next, as a point of it and its unit normal, in
    /// order along it. A plane square to an edge can also cross the faces far from the edge's
    /// point.
    ///
    /// # Errors
    /// Those of [`Body::reach_along`].
    pub fn cuts_along(&self, order: &Order, faces: &[usize], along: &Course) -> Result<Vec<Cut>> {
        let array = |p: Vec3| [p.x, p.y, p.z];
        match along {
            Course::Straight(along) => {
                let normal = array(along.direction());
                let reach = self.reach_along(order, faces, normal)?;
                let points = along.cuts(reach, self.tolerance()?);
                let cut = |&p: &Vec3| Cut {
                    at: array(p),
                    normal,
                };
                Ok(points.iter().map(cut).collect())
            }
            Course::Guided(by) => {
                let planes = by.planes();
                let cut = |square: &Square| Cut {
                    at: array(square.at),
                    normal: array(square.normal),
                };
                Ok(planes.iter().map(cut).collect())
            }
        }
    }

    /// Those of the record faces `faces` with points on both sides of the plane `cut`, farther
    /// from it than the body's tolerance.
    ///
    /// # Errors
    /// Those of [`Body::reach_along`].
    pub fn faces_across(&self, order: &Order, faces: &[usize], cut: &Cut) -> Result<Vec<usize>> {
        let tolerance = self.tolerance()?;
        let square = Square {
            at: cut.at.into(),
            normal: cut.normal.into(),
        };
        let mut across = Vec::new();
        for &f in faces {
            if square.parts(self.reach_along(order, &[f], cut.normal)?, tolerance) {
                across.push(f);
            }
        }
        Ok(across)
    }

    /// The first face of the body whose surface passes through itself inside the face
    /// ([`solidcore::query::self_intersection::find_face_self_crossing`]), named twice, with a
    /// point of the crossing.
    ///
    /// # Errors
    /// The kernel's, a stop among them.
    pub fn first_face_crossing_itself(&self, order: &Order) -> Result<Option<FacesCrossing>> {
        read_body("faces crossing themselves", self, |k, b| {
            let mut copy = b.clone_for_trial_keeping_definitions()?;
            for (i, &f) in order.faces.iter().enumerate() {
                let found =
                    k.with_diagnostic_query(|query| find_face_self_crossing(query, &mut copy, f))?;
                if let Some(at) = found {
                    return Ok(Some(FacesCrossing {
                        faces: [Some(i), Some(i)],
                        at: [at.x, at.y, at.z],
                    }));
                }
            }
            Ok(None)
        })
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // the tests' closed forms, not ops computing geometry
mod tests {
    use core::f64::consts::PI;

    use super::{distance_along, offset_face_along, Course, GuideRefusal, Stations, Unclear};
    use crate::face_surface::FaceSurface;
    use crate::net_sheet::sheet_from_surface;
    use crate::split::{split_faces, Tool};
    use crate::{make_box, make_cylinder, Body, CheckLevel, Error};
    use solidcore_record::brep::Surface;

    /// The sheet of the one face of `b` with the area `area`.
    fn face_of_area(b: &Body, area: f64) -> Body {
        let order = b.to_record().unwrap().1;
        let count = order.faces.len();
        (0..count)
            .map(|keep| {
                let drop: Vec<usize> = (0..count).filter(|f| *f != keep).collect();
                crate::trim::remove_faces(b, &order, &drop).unwrap()
            })
            .find(|s| (s.area(1e-9).unwrap() - area).abs() < 1e-6)
            .unwrap()
    }

    /// The course through `at` from `from` to `to`.
    fn course(at: &[[f64; 2]], from: [f64; 3], to: [f64; 3]) -> Course {
        distance_along(Stations::new(at, false).unwrap(), from, to).unwrap()
    }

    #[track_caller]
    fn sound(b: &Body) {
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{}", report.text);
        let order = b.to_record().unwrap().1;
        assert_eq!(b.first_face_crossing_itself(&order).unwrap(), None);
    }

    /// The table of tangency-labs/solidcraft#40206: a flat 40 x 20 moved from 2 to 4 along its
    /// length is a tilted flat of 40 * 20 * sqrt(1 + 0.05^2), a cylinder of diameter 20 and
    /// height 30 moved from 2 to 5 a cone of pi (12 + 15) sqrt(30^2 + 3^2), and by 2 at both
    /// ends the cylinder of diameter 24, 2 pi 12 * 30, the offset by one distance.
    #[test]
    fn a_flat_tilts_and_a_cylinder_becomes_a_cone() {
        let flat = face_of_area(&make_box([0.0; 3], [40.0, 20.0, 7.0]).unwrap(), 800.0);
        let tilt = course(&[[0.0, 2.0], [1.0, 4.0]], [0.0; 3], [40.0, 0.0, 0.0]);
        offset_face_along(&flat, &tilt).unwrap();
        sound(&flat);
        let area = flat.area(1e-9).unwrap();
        assert!((area - 800.0 * 1.0025f64.sqrt()).abs() < 1e-3, "{area}");
        assert!(matches!(
            flat.to_record().unwrap().0.faces[0].surface,
            Surface::Plane { .. }
        ));

        let side = || face_of_area(&make_cylinder([0.0; 3], 10.0, 30.0).unwrap(), 600.0 * PI);
        let (bottom, top) = ([0.0; 3], [0.0, 0.0, 30.0]);
        let cone = side();
        offset_face_along(&cone, &course(&[[0.0, 2.0], [1.0, 5.0]], bottom, top)).unwrap();
        sound(&cone);
        let area = cone.area(1e-9).unwrap();
        assert!((area - PI * 27.0 * 909.0f64.sqrt()).abs() < 1e-3, "{area}");
        assert!(matches!(
            cone.to_record().unwrap().0.faces[0].surface,
            Surface::Cone { .. }
        ));

        let even = side();
        offset_face_along(&even, &course(&[[0.0, 2.0], [1.0, 2.0]], bottom, top)).unwrap();
        sound(&even);
        let area = even.area(1e-9).unwrap();
        assert!((area - 720.0 * PI).abs() < 1e-3, "{area}");
        let one = side();
        crate::offset::offset_sheet(&one, 2.0).unwrap();
        assert!((area - one.area(1e-9).unwrap()).abs() < 1e-6);
    }

    /// `z = x^2 / 60 - x y / 50 + y^2 / 80` over `[0, 30] x [0, 20]`, as one biquadratic patch.
    fn saddle() -> Body {
        let points = (0..3)
            .map(|i| {
                (0..3)
                    .map(|j| {
                        let (x, y) = (15.0 * f64::from(i), 10.0 * f64::from(j));
                        // the blossoms of x^2 and y^2 at the control points
                        let xx = if i == 2 { 900.0 } else { 0.0 };
                        let yy = if j == 2 { 400.0 } else { 0.0 };
                        [x, y, xx / 60.0 - x * y / 50.0 + yy / 80.0]
                    })
                    .collect()
            })
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let surface = Surface::Spline {
            u_knots: knots.clone(),
            v_knots: knots,
            points,
        };
        let (record, _) = sheet_from_surface(&surface).unwrap();
        Body::from_record(&record, true).unwrap().0
    }

    /// On a spline face the distance along the normal follows the course at 121 points, of the
    /// graph's closed form: a point `p` with the unit normal `n` lies on the result at `p + d n`,
    /// `d = 1 + 3 x / 30`, and with `d` from -1 to 2 the same past zero.
    #[test]
    fn a_spline_face_is_moved_by_the_distance_of_each_point() {
        for (from, to) in [(1.0, 4.0), (-1.0, 2.0)] {
            let b = saddle();
            let tolerance = b.to_record().unwrap().0.tolerance;
            let along = course(&[[0.0, from], [1.0, to]], [0.0; 3], [30.0, 0.0, 0.0]);
            offset_face_along(&b, &along).unwrap();
            sound(&b);
            let made = FaceSurface::of(&b.to_record().unwrap().0, 0).unwrap();
            for i in 0..=10 {
                for j in 0..=10 {
                    let (x, y) = (3.0 * f64::from(i), 2.0 * f64::from(j));
                    let p = [x, y, x * x / 60.0 - x * y / 50.0 + y * y / 80.0];
                    let n = [y / 50.0 - x / 30.0, x / 50.0 - y / 40.0, 1.0];
                    let size = (n[0] * n[0] + n[1] * n[1] + 1.0).sqrt();
                    let d = from + (to - from) * x / 30.0;
                    let q = [0, 1, 2].map(|c| p[c] + d * n[c] / size);
                    let uv = [f64::from(i) / 10.0, f64::from(j) / 10.0];
                    let off = made.closest_point(q, uv).unwrap().distance;
                    assert!(off <= tolerance, "{x} {y}: {off} over {tolerance}");
                }
            }
        }
    }

    /// The distances `at` along the record edge of `b` nearest `near`, for the sheet `b`.
    fn by_edge(b: &Body, near: [f64; 3], at: &[[f64; 2]]) -> Course {
        let order = b.to_record().unwrap().1;
        let edge = (0..order.edges.len())
            .min_by(|&i, &j| {
                let off = |e: usize| {
                    let found = b.closest_to_point(&order, &[], &[e], near).unwrap();
                    found.unwrap().distance
                };
                off(i).total_cmp(&off(j))
            })
            .unwrap();
        let spans = b.guide_spans(&order, edge).unwrap();
        let stations = Stations::new(at, false).unwrap();
        b.distance_by(&order, &[0], &spans, stations)
            .unwrap()
            .unwrap()
    }

    /// A quarter of a wall of radius 10 and height 20 about z, from x to y, its normal outward.
    fn round_wall() -> Body {
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let row = |x: f64, y: f64, w: f64| vec![[x, y, 0.0, w], [x, y, 20.0 * w, w]];
        let ends = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let surface = Surface::RationalSpline {
            u_knots: ends,
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous: vec![
                row(10.0, 0.0, 1.0),
                row(10.0 * w, 10.0 * w, w),
                row(0.0, 10.0, 1.0),
            ],
        };
        let (record, _) = sheet_from_surface(&surface).unwrap();
        Body::from_record(&record, true).unwrap().0
    }

    /// Round a wall along its own round edge the distance is the angle's share: at the angle `a`
    /// from the edge's start the result is at the radius `10 + 1 + 3 a / (pi / 2)`, at 21 by 6
    /// points.
    #[test]
    fn a_distance_runs_round_a_wall_along_its_edge() {
        let b = round_wall();
        let tolerance = b.to_record().unwrap().0.tolerance;
        let course = by_edge(&b, [7.07, 7.07, 0.0], &[[0.0, 1.0], [1.0, 4.0]]);
        let [[x0, y0, _], [x1, y1, _]] = course.ends();
        let from = y0.atan2(x0);
        let turn = (y1.atan2(x1) - from).signum();
        assert!((from.min(y1.atan2(x1))).abs() < 1e-9, "{from}");
        assert_eq!(offset_face_along(&b, &course).unwrap(), None);
        sound(&b);
        let made = FaceSurface::of(&b.to_record().unwrap().0, 0).unwrap();
        for i in 0..=20 {
            for j in 0..=5 {
                let (share, z) = (f64::from(i) / 20.0, 4.0 * f64::from(j));
                let a = from + turn * share * PI / 2.0;
                let r = 11.0 + 3.0 * share;
                let uv = [2.0 * a / PI, z / 20.0];
                let near = made.closest_point([r * a.cos(), r * a.sin(), z], uv);
                let off = near.unwrap().distance;
                assert!(off <= tolerance, "{share} {z}: {off} over {tolerance}");
            }
        }
    }

    /// Half the side of a cylinder of radius 10, its surface the whole turn, along the rim it
    /// was cut from: on the other half the distance jumps, which leaves this one as it is. Out by 1
    /// where the rim starts to 4 half way round it is `30` times the length of the line of radius
    /// `11 + k a` over the half turn, `k = 3 / pi`: `(r sqrt(r^2 + k^2) + k^2 asinh(r / k)) / 2 k`
    /// from 11 to 14.
    #[test]
    fn half_a_cylinder_follows_its_whole_rim() {
        let side = face_of_area(&make_cylinder([0.0; 3], 10.0, 30.0).unwrap(), 600.0 * PI);
        let at = [[0.0, 1.0], [0.5, 4.0], [1.0, 1.0]];
        let course = by_edge(&side, [0.0, 10.0, 30.0], &at);
        let order = side.to_record().unwrap().1;
        let cuts = side.cuts_along(&order, &[0], &course).unwrap();
        let [first, ..] = cuts.as_slice() else {
            panic!("{cuts:?}")
        };
        assert_eq!(side.faces_across(&order, &[0], first).unwrap(), [0]);
        let [x, y, _] = first.at;
        let tool = Tool {
            surface: Surface::Plane {
                origin: [0.0; 3],
                u_axis: [0.0, 0.0, 1.0],
                v_axis: [x / 10.0, y / 10.0, 0.0],
            },
            domain: [[-50.0, 50.0], [-50.0, 50.0]],
        };
        let (halves, _) = split_faces(&side, &order, &[0], &[tool]).unwrap().unwrap();
        let k = 3.0 / PI;
        let upto = |r: f64| (r * (r * r + k * k).sqrt() + k * k * (r / k).asinh()) / (2.0 * k);
        let order = halves.to_record().unwrap().1;
        for (keep, drop) in [(0, 1), (1, 0)] {
            let across = halves.faces_across(&order, &[keep], first).unwrap();
            assert!(across.is_empty(), "{across:?}");
            let half = crate::trim::remove_faces(&halves, &order, &[drop]).unwrap();
            assert_eq!(offset_face_along(&half, &course).unwrap(), None);
            sound(&half);
            let (area, want) = (half.area(1e-9).unwrap(), 30.0 * (upto(14.0) - upto(11.0)));
            assert!((area - want).abs() < 1e-3, "{area} for {want}");
        }
    }

    /// Each half of a cylinder of radius 10 along the half of the rim that is its own edge, out by 1
    /// to 4: `30` times the length [`half_a_cylinder_follows_its_whole_rim`] works out. Of the two
    /// planes the one through the seam of the cylinder's surface makes the halves; the other
    /// one's cut leaves a face each side of the seam.
    #[test]
    fn half_a_cylinder_follows_its_own_rim() {
        let side = face_of_area(&make_cylinder([0.0; 3], 10.0, 30.0).unwrap(), 600.0 * PI);
        let order = side.to_record().unwrap().1;
        let k = 3.0 / PI;
        let upto = |r: f64| (r * (r * r + k * k).sqrt() + k * k * (r / k).asinh()) / (2.0 * k);
        let want = 30.0 * (upto(14.0) - upto(11.0));
        let mut done = 0;
        for (across, rim) in [
            ([1.0, 0.0, 0.0], [0.0, 10.0]),
            ([0.0, 1.0, 0.0], [10.0, 0.0]),
        ] {
            let tool = Tool {
                surface: Surface::Plane {
                    origin: [0.0; 3],
                    u_axis: [0.0, 0.0, 1.0],
                    v_axis: across,
                },
                domain: [[-50.0, 50.0], [-50.0, 50.0]],
            };
            let (halves, _) = split_faces(&side, &order, &[0], &[tool]).unwrap().unwrap();
            let order = halves.to_record().unwrap().1;
            if order.faces.len() != 2 {
                continue;
            }
            for drop in [0, 1] {
                let half = crate::trim::remove_faces(&halves, &order, &[drop]).unwrap();
                let [x, y] = rim;
                let near = [[x, y, 30.0], [-x, -y, 30.0]]
                    .into_iter()
                    .find(|&x| {
                        let order = half.to_record().unwrap().1;
                        let on = half.closest_to_point(&order, &[0], &[], x).unwrap();
                        on.unwrap().distance < 1e-6
                    })
                    .unwrap();
                let course = by_edge(&half, near, &[[0.0, 1.0], [1.0, 4.0]]);
                assert_eq!(offset_face_along(&half, &course).unwrap(), None);
                sound(&half);
                let area = half.area(1e-9).unwrap();
                assert!((area - want).abs() < 1e-3, "{near:?}: {area} for {want}");
                done += 1;
            }
        }
        assert_eq!(done, 2);
    }

    /// Pieces of a cylinder of radius 10 and height 30 along the rims of one another, cut at a
    /// plane through its axis `turn` round from the seam, out by 1 to 4. The piece `turn` wide by its
    /// own rim winds from the radius 11 to 14, `k = 3 / turn` a radian; the piece on the seam's other
    /// side, `pi - turn` wide and wholly past that edge's end, keeps the distance 1 or 4 it has there.
    #[test]
    fn a_piece_past_the_edges_end_keeps_the_distance_there() {
        let side = face_of_area(&make_cylinder([0.0; 3], 10.0, 30.0).unwrap(), 600.0 * PI);
        let order = side.to_record().unwrap().1;
        for turn in [0.4788_f64, 1.3] {
            let (s, c) = turn.sin_cos();
            let tool = Tool {
                surface: Surface::Plane {
                    origin: [0.0; 3],
                    u_axis: [0.0, 0.0, 1.0],
                    v_axis: [c, s, 0.0],
                },
                domain: [[-50.0, 50.0], [-50.0, 50.0]],
            };
            let (cut, _) = split_faces(&side, &order, &[0], &[tool]).unwrap().unwrap();
            let order = cut.to_record().unwrap().1;
            let piece = |angle: f64| {
                let at = [10.0 * angle.cos(), 10.0 * angle.sin(), 30.0];
                let on = |f: &usize| {
                    let near = cut.closest_to_point(&order, &[*f], &[], at).unwrap();
                    near.unwrap().distance < 1e-6
                };
                let keep = (0..order.faces.len()).find(on).unwrap();
                let rest: Vec<usize> = (0..order.faces.len()).filter(|f| *f != keep).collect();
                crate::trim::remove_faces(&cut, &order, &rest).unwrap()
            };
            let middle = [10.0 * (0.5 * turn).cos(), 10.0 * (0.5 * turn).sin(), 30.0];
            let at = [[0.0, 1.0], [1.0, 4.0]];
            let (own, past) = (piece(0.5 * turn), piece(-0.5 * (PI - turn)));
            let spans = {
                let order = own.to_record().unwrap().1;
                let on = |e: &usize| {
                    let near = own.closest_to_point(&order, &[], &[*e], middle).unwrap();
                    near.unwrap().distance < 1e-6
                };
                let edge = (0..order.edges.len()).find(on).unwrap();
                own.guide_spans(&order, edge).unwrap()
            };
            let moved = |b: &Body| {
                let order = b.to_record().unwrap().1;
                let stations = Stations::new(&at, false).unwrap();
                let course = b.distance_by(&order, &[0], &spans, stations);
                assert_eq!(
                    offset_face_along(b, &course.unwrap().unwrap()).unwrap(),
                    None
                );
                sound(b);
                b.area(1e-9).unwrap()
            };
            let k = 3.0 / turn;
            let upto = |r: f64| (r * (r * r + k * k).sqrt() + k * k * (r / k).asinh()) / (2.0 * k);
            let (area, want) = (moved(&own), 30.0 * (upto(14.0) - upto(11.0)));
            assert!((area - want).abs() < 1e-3, "{turn}: {area} for {want}");
            let area = moved(&past);
            let by = |d: f64| 30.0 * (10.0 + d) * (PI - turn);
            let off = (area - by(1.0)).abs().min((area - by(4.0)).abs());
            assert!(off < 1e-6, "{turn}: {area} for {} or {}", by(1.0), by(4.0));
        }
    }

    /// A flat beside the start of a round of radius 10, cut from a larger flat that reached under
    /// the round (as a fillet leaves it): it is wholly past the start of the round's edge, so it moves
    /// by the one distance there and keeps its `15 x 20`, whatever its surface has beyond.
    #[test]
    fn a_flat_cut_back_to_a_round_keeps_the_distance_at_its_end() {
        let round = round_wall();
        let spans = {
            let order = round.to_record().unwrap().1;
            let w = 10.0 * core::f64::consts::FRAC_1_SQRT_2;
            let on = |e: &usize| {
                let near = round.closest_to_point(&order, &[], &[*e], [w, w, 20.0]);
                near.unwrap().unwrap().distance < 1e-6
            };
            let edge = (0..order.edges.len()).find(on).unwrap();
            round.guide_spans(&order, edge).unwrap()
        };
        // the flat's part at `t` of the way it runs: 15 up to the round and 10 on, under it
        let flat = |axis: usize| {
            let at = |t: f64, z: f64| {
                if axis == 0 {
                    [10.0, t, z]
                } else {
                    [t, 10.0, z]
                }
            };
            let ends = vec![0.0, 0.0, 1.0, 1.0];
            let surface = Surface::Spline {
                u_knots: ends.clone(),
                v_knots: ends,
                points: vec![
                    vec![at(-15.0, 0.0), at(-15.0, 20.0)],
                    vec![at(10.0, 0.0), at(10.0, 20.0)],
                ],
            };
            let (record, _) = sheet_from_surface(&surface).unwrap();
            let (whole, order) = Body::from_record(&record, true).unwrap();
            let tool = Tool {
                surface: Surface::Plane {
                    origin: [0.0; 3],
                    u_axis: [0.0, 0.0, 1.0],
                    v_axis: if axis == 0 {
                        [1.0, 0.0, 0.0]
                    } else {
                        [0.0, 1.0, 0.0]
                    },
                },
                domain: [[-50.0, 50.0], [-50.0, 50.0]],
            };
            let (cut, _) = split_faces(&whole, &order, &[0], &[tool]).unwrap().unwrap();
            let order = cut.to_record().unwrap().1;
            let on = |f: &usize| {
                let near = cut.closest_to_point(&order, &[*f], &[], at(5.0, 10.0));
                near.unwrap().unwrap().distance < 1e-6
            };
            let drop = (0..order.faces.len()).find(on).unwrap();
            crate::trim::remove_faces(&cut, &order, &[drop]).unwrap()
        };
        for axis in [0, 1] {
            let b = flat(axis);
            let order = b.to_record().unwrap().1;
            let stations = Stations::new(&[[0.0, 1.0], [1.0, 4.0]], false).unwrap();
            let course = b
                .distance_by(&order, &[0], &spans, stations)
                .unwrap()
                .unwrap();
            assert_eq!(offset_face_along(&b, &course).unwrap(), None);
            sound(&b);
            let area = b.area(1e-9).unwrap();
            assert!((area - 300.0).abs() < 1e-6, "{axis}: {area}");
        }
    }

    /// Along a spline face's own spline edge, `z = x^2 / 60` at `y = 0`: at 121 points the
    /// distance is `1 + 3 s`, `s` the share of the arc length `15 (t sqrt(1 + t^2) + asinh t)`,
    /// `t = X / 30`, up to the edge's point `X` nearest the point, the root of
    /// `(x - X) + (z - X^2 / 60) X / 30`.
    #[test]
    fn a_spline_face_follows_its_spline_edge() {
        let b = saddle();
        let tolerance = b.to_record().unwrap().0.tolerance;
        let course = by_edge(&b, [15.0, 0.0, 3.75], &[[0.0, 1.0], [1.0, 4.0]]);
        let [[x0, ..], [x1, ..]] = course.ends();
        assert!(x0.abs() < 1e-9 && (x1 - 30.0).abs() < 1e-9, "{x0} {x1}");
        assert_eq!(offset_face_along(&b, &course).unwrap(), None);
        sound(&b);
        let made = FaceSurface::of(&b.to_record().unwrap().0, 0).unwrap();
        let length = |x: f64| {
            let t = x / 30.0;
            15.0 * (t * (1.0 + t * t).sqrt() + t.asinh())
        };
        for i in 0..=10 {
            for j in 0..=10 {
                let (x, y) = (3.0 * f64::from(i), 2.0 * f64::from(j));
                let p = [x, y, x * x / 60.0 - x * y / 50.0 + y * y / 80.0];
                let n = [y / 50.0 - x / 30.0, x / 50.0 - y / 40.0, 1.0];
                let size = (n[0] * n[0] + n[1] * n[1] + 1.0).sqrt();
                let (mut lo, mut hi) = (0.0, 30.0);
                for _ in 0..60 {
                    let at = 0.5 * (lo + hi);
                    if (p[0] - at) + (p[2] - at * at / 60.0) * at / 30.0 > 0.0 {
                        lo = at;
                    } else {
                        hi = at;
                    }
                }
                let d = 1.0 + 3.0 * length(lo) / length(30.0);
                assert!((course.at(p).unwrap() - d).abs() < 1e-9, "{x} {y}");
                let q = [0, 1, 2].map(|c| p[c] + d * n[c] / size);
                let uv = [f64::from(i) / 10.0, f64::from(j) / 10.0];
                let off = made.closest_point(q, uv).unwrap().distance;
                assert!(off <= tolerance, "{x} {y}: {off} over {tolerance}");
            }
        }
    }

    /// A round flat along its own rim: every point of the rim is nearest its centre, so the
    /// distance there is no one distance, and the face is refused with a place by the centre,
    /// left as it was. A rim's start is its end, so the two must have one distance.
    #[test]
    fn a_disc_along_its_rim_is_refused_at_its_centre() {
        let disc = face_of_area(&make_cylinder([0.0; 3], 10.0, 30.0).unwrap(), 100.0 * PI);
        let at = [[0.0, 1.0], [0.5, 4.0], [1.0, 1.0]];
        let course = by_edge(&disc, [10.0, 0.0, 30.0], &at);
        let (why, [x, y, _]) = offset_face_along(&disc, &course).unwrap().unwrap();
        assert!(matches!(why, Unclear::Jumps | Unclear::Bends));
        assert!((x * x + y * y).sqrt() < 1.0, "{x} {y}");
        assert!((disc.area(1e-9).unwrap() - 100.0 * PI).abs() < 1e-6);
        let order = disc.to_record().unwrap().1;
        let spans = disc.guide_spans(&order, 0).unwrap();
        let uneven = Stations::new(&[[0.0, 1.0], [1.0, 2.0]], false).unwrap();
        assert!(matches!(
            disc.distance_by(&order, &[0], &spans, uneven).unwrap(),
            Err(GuideRefusal::ClosedEnds)
        ));
    }

    /// Moved in from 6 at the bottom to 14 at the top, a cylinder of radius 10 would turn inside
    /// out from half its height up: refused, with a point where the distance has passed 10.
    #[test]
    fn a_distance_past_the_radius_is_refused_at_its_place() {
        let side = face_of_area(&make_cylinder([0.0; 3], 10.0, 30.0).unwrap(), 600.0 * PI);
        let along = course(&[[0.0, -6.0], [1.0, -14.0]], [0.0; 3], [0.0, 0.0, 30.0]);
        match offset_face_along(&side, &along) {
            Err(Error::WallFolds {
                largest: Some(r),
                at: Some([x, y, z]),
            }) => {
                assert!((r - 10.0).abs() < 1e-6, "{r}");
                assert!(
                    (solidcore::math::det::hypot(x, y) - 10.0).abs() < 1e-6 && z > 15.0,
                    "{x} {y} {z}"
                );
            }
            other => panic!("{other:?}"),
        }
        // the sheet is as it was
        assert!((side.area(1e-9).unwrap() - 600.0 * PI).abs() < 1e-6);
    }

    /// A wall 20 high along z over the outline of an ohm sign: a bulb some 20 wide over a neck
    /// that is narrowest, 2.380 either side of x = 0, at y = 2.674 (the cubic B-spline of the
    /// outline's control points evaluated on its own, not by the kernel). Its normal looks into
    /// the bulb.
    fn ohm() -> Body {
        let half = [
            [-16.0, 0.0],
            [-9.0, 0.0],
            [-2.0, 0.0],
            [-2.0, 5.0],
            [-10.0, 7.0],
            [-12.0, 16.0],
            [-7.0, 24.0],
        ];
        let mirrored = half.iter().rev().map(|[x, y]| [-x, *y]);
        let outline = half.iter().copied().chain([[0.0, 26.0]]).chain(mirrored);
        let points = outline
            .map(|[x, y]| vec![[x, y, 0.0], [x, y, 20.0]])
            .collect();
        let ends = |end: f64| [end; 4];
        let inner = (1..12).map(|i| f64::from(i) / 12.0);
        let surface = Surface::Spline {
            u_knots: ends(0.0)
                .into_iter()
                .chain(inner)
                .chain(ends(1.0))
                .collect(),
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points,
        };
        let (record, _) = sheet_from_surface(&surface).unwrap();
        Body::from_record(&record, true).unwrap().0
    }

    /// Moved into its bulb by up to 2, less than half its neck, the wall stays clear of itself.
    /// From 0.5 to 3.5 it is nowhere folded (the bulb is far wider), but its neck passes through
    /// itself where the distance is over 2.380: above z = 20 (2.380 - 0.5) / 3 = 12.53, at x = 0.
    #[test]
    fn a_neck_narrower_than_twice_the_distance_passes_through_itself() {
        let moved = |to: f64| {
            let b = ohm();
            let along = course(&[[0.0, 0.5], [1.0, to]], [0.0; 3], [0.0, 0.0, 20.0]);
            offset_face_along(&b, &along).unwrap();
            let order = b.to_record().unwrap().1;
            (b.first_face_crossing_itself(&order).unwrap(), b)
        };
        let (clear, b) = moved(2.0);
        assert_eq!(clear, None);
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        let (crossing, _) = moved(3.5);
        let crossing = crossing.unwrap();
        assert_eq!(crossing.faces, [Some(0), Some(0)]);
        let [x, y, z] = crossing.at;
        assert!(x.abs() < 1e-3 && z > 12.5 && z < 20.001, "{x} {y} {z}");
    }

    /// Where the distances are shown: on the side of a cylinder of radius 10 and 30 high, from its
    /// point at (10, 0, 12), at the heights 0, 7.5 and 30 straight above and below it, moved out
    /// by 2, 3 and 5.
    #[test]
    fn distances_are_shown_on_the_faces_at_their_positions() {
        let near = |a: [f64; 3], b: [f64; 3], tol: f64| {
            assert!(
                a.iter().zip(b).all(|(a, b)| (a - b).abs() < tol),
                "{a:?} {b:?}"
            );
        };
        let side = face_of_area(&make_cylinder([0.0; 3], 10.0, 30.0).unwrap(), 600.0 * PI);
        let order = side.to_record().unwrap().1;
        let at = [[0.0, 2.0], [0.25, 3.0], [1.0, 5.0]];
        let along = course(&at, [0.0; 3], [0.0, 0.0, 30.0]);
        let marks = side
            .marks_along(&order, &[0], &along, [10.0, 0.0, 12.0])
            .unwrap();
        assert_eq!(marks.len(), 3);
        for (mark, [t, d]) in marks.iter().zip(at) {
            let mark = mark.unwrap();
            assert_eq!(mark.distance, d);
            near(mark.at, [10.0, 0.0, 30.0 * t], 1e-4);
            near(mark.moved, [10.0 + d, 0.0, 30.0 * t], 1e-4);
        }
    }

    /// How far a face reaches along a slanted direction: the block's flat top from its corner
    /// `(0, 0, 7)` to `(40, 20, 7)`, along `(3, 0, 4) / 5` and against x.
    #[test]
    fn a_face_reaches_along_a_direction() {
        let top = make_box([0.0; 3], [40.0, 20.0, 7.0]).unwrap();
        let order = top.to_record().unwrap().1;
        let all: Vec<usize> = (0..order.faces.len()).collect();
        let [lo, hi] = top.reach_along(&order, &all, [3.0, 0.0, 4.0]).unwrap();
        assert!(lo.abs() < 1e-9 && (hi - 29.6).abs() < 1e-9, "{lo} {hi}");
        let [lo, hi] = top.reach_along(&order, &all, [-2.0, 0.0, 0.0]).unwrap();
        assert!((lo + 40.0).abs() < 1e-9 && hi.abs() < 1e-9, "{lo} {hi}");
        assert_eq!(
            top.reach_along(&order, &[], [0.0, 0.0, 1.0]),
            Err(Error::Argument)
        );
        assert_eq!(
            top.reach_along(&order, &all, [0.0; 3]),
            Err(Error::Argument)
        );
    }
}
