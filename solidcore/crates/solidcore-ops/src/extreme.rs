//! Where a body reaches an extreme, for an extremum point: its top along a direction, or its
//! greatest or least distance from a point or a line, then narrowed along up to three further
//! directions; and every part of it that ties there. The kernel's
//! [`solidcore::query::extreme::extreme`] on a copy of the body, its parts named by their
//! record indices through the conversion's [`Order`].

use solidcore::error::EntityRef;
use solidcore::query::extreme as q;
use solidcore::topology::proto_topology::p1::CopyBrepMap;
use solidcore::topology::{EdgeId, FaceId, VertexId};
use solidcore::{Point3, Vec3};

use crate::body::Body;
use crate::order::{self, Order};
use crate::session::{measure_body_mapped, Answer};
use crate::{Error, Result};

/// What a distance is measured from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ExtremeCentre {
    /// A point: a spherical extremum.
    Point([f64; 3]),
    /// The line through `origin` along `direction`: a cylindrical extremum.
    Axis {
        /// A point of the line.
        origin: [f64; 3],
        /// Its direction, of any length but none.
        direction: [f64; 3],
    },
    /// The plane through `origin` square to `normal`: the distance is a height along the
    /// normal, on whichever side the body lies (a proximity point to a plane).
    Plane {
        /// A point of the plane.
        origin: [f64; 3],
        /// Its normal, of any length but none.
        normal: [f64; 3],
    },
}

/// What an extremum asks first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ExtremeMeasure {
    /// The top along a direction: a linear extremum.
    Along([f64; 3]),
    /// The greatest distance from a point, a line or a plane.
    Farthest(ExtremeCentre),
    /// The least distance from a point, a line or a plane.
    Nearest(ExtremeCentre),
}

/// A part of the body that reaches the extreme, by its record index, and where.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ExtremeTouch {
    /// A vertex.
    Vertex {
        /// Its record index.
        vertex: usize,
        /// Its point.
        point: [f64; 3],
    },
    /// A point inside an edge.
    EdgePoint {
        /// The edge's record index.
        edge: usize,
        /// The point.
        point: [f64; 3],
    },
    /// A whole edge.
    Edge {
        /// Its record index.
        edge: usize,
    },
    /// A point inside a face.
    FacePoint {
        /// The face's record index.
        face: usize,
        /// The point.
        point: [f64; 3],
    },
    /// A whole face.
    Face {
        /// Its record index.
        face: usize,
    },
    /// A circle round an axis, or the part of it in a face.
    Ring {
        /// The face's record index.
        face: usize,
        /// The circle's centre.
        centre: [f64; 3],
        /// Its unit axis.
        axis: [f64; 3],
        /// Its radius.
        radius: f64,
    },
}

impl ExtremeTouch {
    /// The point, for a touch at one point.
    #[must_use]
    pub const fn point(&self) -> Option<[f64; 3]> {
        match self {
            Self::Vertex { point, .. }
            | Self::EdgePoint { point, .. }
            | Self::FacePoint { point, .. } => Some(*point),
            Self::Edge { .. } | Self::Face { .. } | Self::Ring { .. } => None,
        }
    }
}

/// Where a body reaches an extreme ([`Body::extreme`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Extreme {
    /// The best value of each measure in turn: the first measure's (a top or a distance),
    /// then the top along each further direction among the parts that tied before it.
    pub levels: Vec<f64>,
    /// Every part that reaches the last, each point once.
    pub touches: Vec<ExtremeTouch>,
}

impl Extreme {
    /// The one point the extreme is reached at, or `None` where several points, an edge, a
    /// face or a circle tie.
    #[must_use]
    pub fn point(&self) -> Option<[f64; 3]> {
        if self.touches.iter().any(|t| t.point().is_none()) {
            return None;
        }
        match self.touches.as_slice() {
            [one] => one.point(),
            _ => None,
        }
    }
}

/// What the copy answered, with its parts' record indices.
struct Answered {
    extreme: q::Extreme,
    faces: Vec<(FaceId, usize)>,
    edges: Vec<(EdgeId, usize)>,
    vertices: Vec<(VertexId, usize)>,
}

impl Answer for Answered {}

impl Body {
    /// Where this body reaches `measure`'s best, then the best along each of `then` in turn
    /// among the parts that tied (the kernel's [`q::extreme`], on a copy): over its faces
    /// `faces` and edges `edges` (record indices) with the edges and vertices that bound
    /// them, or the whole body where both are empty. Within `tol` parts tie.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces or edges, or a part the copy names that
    /// `order` does not hold; the kernel's refusals: a direction of no length or not finite,
    /// directions that do not each add one the earlier ones do not span (at most two after a
    /// direction, three after a distance), a centre not finite, a tolerance that is not
    /// finite and positive, an extreme it cannot settle.
    pub fn extreme(
        &self,
        order: &Order,
        faces: &[usize],
        edges: &[usize],
        measure: ExtremeMeasure,
        then: &[[f64; 3]],
        tol: f64,
    ) -> Result<Extreme> {
        let faces = faces
            .iter()
            .map(|&f| order::face(order, f))
            .collect::<Result<Vec<_>>>()?;
        let edges = edges
            .iter()
            .map(|&e| order::edge(order, e))
            .collect::<Result<Vec<_>>>()?;
        let measure = kernel_measure(measure);
        let then: Vec<Vec3> = then.iter().map(|&d| vector(d)).collect();
        let answered = measure_body_mapped("extreme", self, |k, b, map| {
            let missing =
                || solidcore::SolidError::invalid_input("extreme", "a selected part has no copy");
            let scope = q::Scope {
                faces: copies(map, &faces, EntityRef::Face, face_of).ok_or_else(missing)?,
                edges: copies(map, &edges, EntityRef::Edge, edge_of).ok_or_else(missing)?,
            };
            let extreme = q::extreme(k, b, &scope, measure, &then, tol)?;
            Ok(Answered {
                extreme,
                faces: indexed(map, &order.faces, EntityRef::Face, face_of),
                edges: indexed(map, &order.edges, EntityRef::Edge, edge_of),
                vertices: indexed(map, &order.vertices, EntityRef::Vertex, vertex_of),
            })
        })?;
        let touches = answered
            .extreme
            .touches
            .iter()
            .map(|t| record_touch(&answered, t))
            .collect::<Result<Vec<_>>>()?;
        Ok(Extreme {
            levels: answered.extreme.levels,
            touches,
        })
    }
}

fn vector(v: [f64; 3]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

fn array(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn kernel_centre(c: ExtremeCentre) -> q::Centre {
    match c {
        ExtremeCentre::Point(p) => q::Centre::Point(vector(p)),
        ExtremeCentre::Axis { origin, direction } => q::Centre::Axis {
            origin: vector(origin),
            direction: vector(direction),
        },
        ExtremeCentre::Plane { origin, normal } => q::Centre::Plane {
            origin: vector(origin),
            normal: vector(normal),
        },
    }
}

fn kernel_measure(m: ExtremeMeasure) -> q::Measure {
    match m {
        ExtremeMeasure::Along(d) => q::Measure::Along(vector(d)),
        ExtremeMeasure::Farthest(c) => q::Measure::Farthest(kernel_centre(c)),
        ExtremeMeasure::Nearest(c) => q::Measure::Nearest(kernel_centre(c)),
    }
}

const fn face_of(e: EntityRef) -> Option<FaceId> {
    match e {
        EntityRef::Face(f) => Some(f),
        _ => None,
    }
}

const fn edge_of(e: EntityRef) -> Option<EdgeId> {
    match e {
        EntityRef::Edge(x) => Some(x),
        _ => None,
    }
}

const fn vertex_of(e: EntityRef) -> Option<VertexId> {
    match e {
        EntityRef::Vertex(v) => Some(v),
        _ => None,
    }
}

/// The copies of `ids`, or `None` where one has none.
fn copies<T: Copy>(
    map: &CopyBrepMap<EntityRef>,
    ids: &[T],
    wrap: fn(T) -> EntityRef,
    unwrap: fn(EntityRef) -> Option<T>,
) -> Option<Vec<T>> {
    ids.iter()
        .map(|&x| map.get_at(Some(wrap(x))).ok().flatten().and_then(unwrap))
        .collect()
}

/// Each copy of the record's `list`, with its record index.
fn indexed<T: Copy>(
    map: &CopyBrepMap<EntityRef>,
    list: &[T],
    wrap: fn(T) -> EntityRef,
    unwrap: fn(EntityRef) -> Option<T>,
) -> Vec<(T, usize)> {
    list.iter()
        .enumerate()
        .filter_map(|(i, &x)| {
            let copy = map.get_at(Some(wrap(x))).ok().flatten().and_then(unwrap)?;
            Some((copy, i))
        })
        .collect()
}

/// The record index of copy `id` in `table`.
fn index_of<T: PartialEq>(table: &[(T, usize)], id: &T) -> Result<usize> {
    table
        .iter()
        .find(|(x, _)| x == id)
        .map(|&(_, i)| i)
        .ok_or(Error::Argument)
}

/// A touch of the copy named by its record indices.
fn record_touch(a: &Answered, t: &q::Touch) -> Result<ExtremeTouch> {
    Ok(match *t {
        q::Touch::Vertex { vertex, point } => ExtremeTouch::Vertex {
            vertex: index_of(&a.vertices, &vertex)?,
            point: array(point),
        },
        q::Touch::EdgePoint { edge, point } => ExtremeTouch::EdgePoint {
            edge: index_of(&a.edges, &edge)?,
            point: array(point),
        },
        q::Touch::Edge { edge } => ExtremeTouch::Edge {
            edge: index_of(&a.edges, &edge)?,
        },
        q::Touch::FacePoint { face, point } => ExtremeTouch::FacePoint {
            face: index_of(&a.faces, &face)?,
            point: array(point),
        },
        q::Touch::Face { face } => ExtremeTouch::Face {
            face: index_of(&a.faces, &face)?,
        },
        q::Touch::Ring {
            face,
            centre,
            axis,
            radius,
        } => ExtremeTouch::Ring {
            face: index_of(&a.faces, &face)?,
            centre: array(centre),
            axis: array(axis),
            radius,
        },
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::{make_box, session};

    fn all_fixes() {
        session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
    }

    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-6)
    }

    /// The 10 x 20 x 30 box from the origin. Along z its top face is reached, named by its
    /// record index, with its four corners; then along x and y one corner is left,
    /// (10, 20, 30). Farthest from its middle all eight corners tie, at a distance whose square
    /// is 25 + 100 + 225 = 350.
    #[test]
    fn a_box_names_its_top_by_record_index_and_narrows_to_a_corner() {
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [10.0, 20.0, 30.0]).unwrap();
        let order = b.own_order();
        let up = ExtremeMeasure::Along([0.0, 0.0, 1.0]);
        let e = b.extreme(&order, &[], &[], up, &[], 1e-6).unwrap();
        assert!((e.levels[0] - 30.0).abs() <= 1e-9, "{e:?}");
        assert_eq!(e.point(), None);
        let top = e
            .touches
            .iter()
            .find_map(|t| match t {
                ExtremeTouch::Face { face } => Some(*face),
                _ => None,
            })
            .expect("the top face");
        let only_top = b.extreme(&order, &[top], &[], up, &[], 1e-6).unwrap();
        assert_eq!(only_top.levels, e.levels);

        let then = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let e = b.extreme(&order, &[], &[], up, &then, 1e-6).unwrap();
        assert!(
            near(e.point().expect("one corner"), [10.0, 20.0, 30.0]),
            "{e:?}"
        );

        let middle = ExtremeMeasure::Farthest(ExtremeCentre::Point([5.0, 10.0, 15.0]));
        let e = b.extreme(&order, &[], &[], middle, &[], 1e-6).unwrap();
        assert!((e.levels[0] * e.levels[0] - 350.0).abs() <= 1e-7, "{e:?}");
        assert_eq!(e.touches.len(), 8, "{e:?}");
    }

    /// A face index past the record's faces is refused.
    #[test]
    fn a_face_past_the_record_is_refused() {
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let order = b.own_order();
        let up = ExtremeMeasure::Along([0.0, 0.0, 1.0]);
        assert_eq!(
            b.extreme(&order, &[99], &[], up, &[], 1e-6),
            Err(Error::Argument)
        );
    }
}
