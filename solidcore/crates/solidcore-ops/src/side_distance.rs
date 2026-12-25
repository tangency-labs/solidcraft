//! How far many points stand from a body's faces, and on which side of them: for a closed body
//! outside or inside, for an open sheet the side its faces' normals point to or the other. Each
//! distance is the kernel's closest-point solve on the exact faces as they are trimmed
//! ([`Body::closest_to_points`]), never a tessellation; the side is read from the faces' exact
//! normals at the foot ([`cad_geom::foot::stand_over`]).

use cad_geom::foot::stand_over;
use solidcore::geom::extent3d::Extent3d;
use solidcore::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use solidcore::query::api_queries as q;
use solidcore::topology::edgeuse::p1::edge_is_lamina;
use solidcore::topology::{Brep, EdgeId};
use solidcore::{Kernel, Point3};
use solidcore_record::Vec3;

use crate::body::Body;
use crate::error::status;
use crate::measure::{face_normal_in_body, PointClass};
use crate::order::Order;
use crate::session::with_body;
use crate::{Error, Result};

/// A point's distance to a body's faces, with its side ([`Body::side_distances`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideDistance {
    /// The distance (mm): positive on the side the faces' normals point to (outside a closed
    /// body's material), negative on the other. Over a free edge the distance square to the
    /// face, so the least step past the edge counts for nothing.
    pub signed: f64,
    /// The point of the faces nearest to it.
    pub foot: [f64; 3],
    /// The record face the foot is on, the first of those that meet there.
    pub face: usize,
    /// The faces end beside the point: its foot is on a free edge, and the point lies further to
    /// the side of the face there than asked for. Nothing of the body lies opposite it.
    pub beside: bool,
}

/// The sign of a distance into the material, and of one out of it.
const INSIDE: f64 = -1.0;
const OUTSIDE: f64 = 1.0;

/// The free edges of a body with their boxes, to ask whether a point of the faces is on one.
struct FreeEdges(Vec<(EdgeId, Extent3d)>);

impl FreeEdges {
    fn of(k: &Kernel, b: &Brep, order: &Order) -> solidcore::Result<Self> {
        let mut free = Vec::new();
        for &e in &order.edges {
            if edge_is_lamina(b, e)? {
                free.push((e, q::edge_bounding_box(k, b, e, false)?));
            }
        }
        Ok(FreeEdges(free))
    }

    /// Whether `foot`, a point of the faces, is on a free edge within `tol`. An edge the kernel
    /// finds no closest point of is not one it is on.
    fn hold(&self, k: &Kernel, b: &Brep, foot: Point3, tol: f64) -> bool {
        self.0
            .iter()
            .filter(|(_, reach)| reach.contains_point(foot, tol))
            .any(|(e, _)| {
                q::edge_closest_point(k, b, *e, foot).is_ok_and(|c| c.closest.distance <= tol)
            })
    }
}

/// One point measured: its distance, and whether its side is still to be told by classifying the
/// point against the material.
struct Read {
    distance: SideDistance,
    unsure: bool,
}

impl Body {
    /// The distance from each of `points` to the body's nearest face with its side
    /// ([`SideDistance`]), in order, in one kernel call. A point past the end of an open body
    /// lies [`SideDistance::beside`] it where it is more than `aside` (mm) to the side of the
    /// face at the free edge nearest to it. `None` for a point the closest-point solve finds
    /// nothing for, or whose foot has no normal on an open body (an apex): it is not measured.
    ///
    /// At an edge of two faces the side is that of the pair. Where three or more meet and do not
    /// agree on it, a closed body's side is the material's ([`Body::classify_points`]).
    ///
    /// # Errors
    /// [`Error::Argument`] for a coordinate that is not finite, or an `aside` that is not finite
    /// or below zero; the kernel's error making its search structures; [`Error::Cancelled`] when
    /// the token over the call stops it.
    pub fn side_distances(
        &self,
        order: &Order,
        points: &[[f64; 3]],
        aside: f64,
    ) -> Result<Vec<Option<SideDistance>>> {
        if !(aside.is_finite() && aside >= 0.0) {
            return Err(Error::Argument);
        }
        let faces: Vec<usize> = (0..order.faces.len()).collect();
        let feet: Vec<Option<[f64; 3]>> = self
            .closest_to_points(order, &faces, points)?
            .into_iter()
            .map(|c| c.map(|c| c.to))
            .collect();
        let read = with_body("side_distances", self, |k, b| {
            Ok(read_sides(k, b, order, points, &feet, aside))
        })??;
        self.settle_sides(points, read)
    }

    /// The sides [`read_sides`] left open, by where their points lie against the material.
    fn settle_sides(
        &self,
        points: &[[f64; 3]],
        mut read: Vec<Option<Read>>,
    ) -> Result<Vec<Option<SideDistance>>> {
        let open: Vec<[f64; 3]> = read
            .iter()
            .zip(points)
            .filter(|(r, _)| r.as_ref().is_some_and(|r| r.unsure))
            .map(|(_, p)| *p)
            .collect();
        if !open.is_empty() {
            let mut classes = self.classify_points(&open)?.into_iter();
            for r in read.iter_mut().flatten().filter(|r| r.unsure) {
                let side = match classes.next() {
                    Some(Ok(PointClass::Inside)) => INSIDE,
                    Some(Ok(PointClass::Outside)) => OUTSIDE,
                    // on the boundary, or a point of its own trouble: the faces' reading stands
                    _ => continue,
                };
                r.distance.signed = r.distance.signed.copysign(side);
            }
        }
        Ok(read.into_iter().map(|r| r.map(|r| r.distance)).collect())
    }
}

/// Each of `points` over its foot of `feet`.
fn read_sides(
    k: &Kernel,
    b: &mut Brep,
    order: &Order,
    points: &[[f64; 3]],
    feet: &[Option<[f64; 3]>],
    aside: f64,
) -> Result<Vec<Option<Read>>> {
    let tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let faces = q::FacePointCandidates::new(k, b, &order.faces, None).map_err(status)?;
    let free = FreeEdges::of(k, b, order).map_err(status)?;
    let mut out = Vec::new();
    for (&p, foot) in points.iter().zip(feet) {
        k.check_cancelled("side_distances").map_err(status)?;
        let Some(foot) = *foot else {
            out.push(None);
            continue;
        };
        let at = Point3::new(foot[0], foot[1], foot[2]);
        let mut first = None;
        let mut normals = Vec::new();
        for (index, f) in faces.at_point(at, tol, None).map_err(status)? {
            match face_normal_in_body(k, b, f, at, tol) {
                Ok(Some(n)) => {
                    first.get_or_insert(index);
                    normals.push(Vec3::from(n.value));
                }
                Ok(None) => {}
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
                // no normal there (an apex), or no side that faces out: the other faces tell
                Err(_) => {}
            }
        }
        let stand = stand_over(Vec3::from(p), Vec3::from(foot), &normals);
        let (Some(face), Some(stand)) = (first, stand) else {
            out.push(None);
            continue;
        };
        // Further to the side than the foot is known by: past an edge. Past a free one the face
        // has ended; past one of two faces the point is as far as its foot, whatever the angle.
        let past_free = stand.aside > tol && free.hold(k, b, at, tol);
        let signed = if past_free {
            stand.height
        } else {
            stand.signed()
        };
        out.push(Some(Read {
            distance: SideDistance {
                signed,
                foot,
                face,
                beside: past_free && stand.aside > aside,
            },
            unsure: !stand.agreed && normals.len() > 2 && free.0.is_empty(),
        }));
    }
    Ok(out)
}
