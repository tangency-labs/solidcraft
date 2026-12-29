//! The offset of a face by a distance that runs along a direction from one value to others
//! (tangency-labs/solidcraft#40206), each a call into the kernel's
//! [`solidcore::offset::construction::distance_along`] and
//! [`solidcore::offset::offset_executive::varying`]:
//!
//! - [`Stations`] and [`DistanceAlong`]: the distances asked for, and where each holds;
//! - [`Body::reach_along`]: how far faces reach along the direction, to place the ends;
//! - [`offset_face_along`]: a one-face sheet moved, each of its points by the distance there. The
//!   caller cuts the faces at [`DistanceAlong::cuts`] first, moves them one by one and sews them,
//!   as it does for one distance ([`crate::offset::offset_sheet`]);
//! - [`Body::marks_along`]: where a view shows the distances;
//! - [`Body::first_face_crossing_itself`]: a face of the result that passes through itself.

use solidcore::offset::construction::distance_along::{faces_reach_along, unit_direction};
use solidcore::offset::offset_executive::varying;
use solidcore::query::self_intersection::find_face_self_crossing;
use solidcore::Vec3;

pub use solidcore::offset::construction::distance_along::{
    DistanceAlong, Stations, StationsRefusal, MOST_STATIONS,
};

use crate::body::{Body, Contract, Expect};
use crate::check::FacesCrossing;
use crate::offset::{in_list, replace_closed, sheet_status, MAX_DISTANCE};
use crate::order::{self, Order};
use crate::session::{read_body, with_body_proof};
use crate::{Error, Result};

/// `stations` with position 0 at `from` and position 1 at `to`.
///
/// # Errors
/// [`Error::Argument`] for a distance past 1e6, points that are not finite or two that are one.
pub fn distance_along(stations: Stations, from: [f64; 3], to: [f64; 3]) -> Result<DistanceAlong> {
    if stations.largest() > MAX_DISTANCE {
        return Err(Error::Argument);
    }
    DistanceAlong::new(stations, from.into(), to.into()).map_err(|_| Error::Argument)
}

/// The one face of the sheet `body` moved along its normal, each point by the distance `along`
/// gives there: a plane whose distance changes evenly stays a plane, a cylinder or cone whose
/// distance changes evenly along its axis becomes a cone (or cylinder), each exactly; any other
/// surface is a B-spline certified within the body's tolerance. The face takes the course of one
/// stretch between two stations: the one its middle lies in, so a face that crosses a station is
/// cut there first ([`DistanceAlong::cuts`]).
///
/// # Errors
/// [`Error::Argument`] for a body that is not one face; [`Error::WallFolds`] where the offset
/// folds, with the point and the radius of curvature there; [`Error::OffsetRefused`] where it is
/// not certified; the kernel's others.
pub fn offset_face_along(body: &Body, along: &DistanceAlong) -> Result<()> {
    with_body_proof("offset_face_along", body, |k, b, proof, _| {
        let [face] = *b.face_list() else {
            return Ok(Err(Error::Argument));
        };
        let expect = Expect::under(k, b, proof, Contract::Closed)?;
        let reach = faces_reach_along(k, b, &[face], along.direction())?;
        let law = along.law_over(reach)?;
        match varying::offset_face_along(k, b, face, &law) {
            Ok(made) => replace_closed(k, b, made, expect),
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

/// The most rounds [`Body::marks_along`] looks for a point at each position, and how near it, in
/// positions, a point is taken as it is and taken at all.
const MARK_ROUNDS: usize = 32;
const MARK_AT: f64 = 1e-6;
const MARK_NEAR: f64 = 0.02;

impl Body {
    /// For each distance of `along`, in order, a point of the record faces `faces` at its
    /// position, starting from `near`, and where the distance moves it: what a view shows the
    /// distances at. From `near` the search goes along the direction to the position and back to
    /// the nearest point of the faces, until that is at the position. `None` where the faces have
    /// no such point near (a gap in them there), or no normal at it.
    ///
    /// # Errors
    /// Those of [`Body::closest_to_points`] and [`Body::face_normals_at_points`].
    pub fn marks_along(
        &self,
        order: &Order,
        faces: &[usize],
        along: &DistanceAlong,
        near: [f64; 3],
    ) -> Result<Vec<Option<Mark>>> {
        let list = along.stations().list();
        let mut places = vec![Some(near); list.len()];
        for _ in 0..MARK_ROUNDS {
            // where each place still off its position goes next
            let next: Vec<(usize, [f64; 3])> = places
                .iter()
                .zip(&list)
                .enumerate()
                .filter_map(|(i, (place, [t, _]))| {
                    let x = Vec3::from((*place)?);
                    let to = along.level(x, *t);
                    (along.off(x, *t) > MARK_AT || *place == Some(near))
                        .then_some((i, [to.x, to.y, to.z]))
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
        Ok(places
            .iter()
            .zip(&list)
            .map(|(place, [t, distance])| {
                let at = (*place)?;
                let normal = each.next()?.iter().flatten().next()?;
                let x = Vec3::from(at);
                let to = DistanceAlong::moved(x, normal.value.into(), *distance);
                (along.off(x, *t) <= MARK_NEAR).then_some(Mark {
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
    ) -> Result<DistanceAlong> {
        let [from, to] = self.reach_along(order, faces, direction)?;
        if stations.largest() > MAX_DISTANCE {
            return Err(Error::Argument);
        }
        DistanceAlong::between(stations, direction.into(), [from, to]).map_err(|_| Error::Argument)
    }

    /// A point of each plane, square to the course's direction, that parts the record faces
    /// `faces` where the course `along` changes from one stretch to the next
    /// ([`DistanceAlong::cuts`], within the body's tolerance), in order along it.
    ///
    /// # Errors
    /// Those of [`Body::reach_along`].
    pub fn cuts_along(
        &self,
        order: &Order,
        faces: &[usize],
        along: &DistanceAlong,
    ) -> Result<Vec<[f64; 3]>> {
        let direction = along.direction();
        let reach = self.reach_along(order, faces, [direction.x, direction.y, direction.z])?;
        let points = along.cuts(reach, self.tolerance()?);
        Ok(points.iter().map(|p| [p.x, p.y, p.z]).collect())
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

    use super::{distance_along, offset_face_along, DistanceAlong, Stations};
    use crate::face_surface::FaceSurface;
    use crate::net_sheet::sheet_from_surface;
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
    fn course(at: &[[f64; 2]], from: [f64; 3], to: [f64; 3]) -> DistanceAlong {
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
