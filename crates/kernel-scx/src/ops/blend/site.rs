//! Where scx's refusal of a blend is: the point, edge and face it names, as the place the
//! application shows (decision 86, [`crate::failure::location`]), as scx gives them as data
//! (`scx_brep::Located`, scx PF5415).

use scx_blend::InsertError;
use scx_brep::{EdgeId, FaceId, VertexId};
use scx_num::vector3d::Point3;

use crate::body::Body;
use crate::failure::location::Site;

/// A place scx's refusal names: the shape of `scx_brep::Locus` (scx PF5415), a point in model
/// space or an entity of the body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Locus {
    Point(Point3),
    Vertex(VertexId),
    Edge(EdgeId),
    Face(FaceId),
}

/// The places refusal `e` names, its own before its cause's, as scx gives them as data
/// (`scx_brep::Located`, scx PF5415): a point in model space, a vertex, an edge or a face. A
/// shell or region names no place the view shows. Never read from the refusal's words.
pub(super) fn loci(e: &InsertError) -> Vec<Locus> {
    use scx_brep::{Entity, Located as _};
    let given = e.loci();
    // A break through a wall holds its point (`BreaksThrough::at`), which scx's `loci()` does not
    // list yet (gate 1051): taken from that field, never the words, until scx lists it.
    if given.is_empty()
        && let InsertError::BreaksThrough(b) = e
    {
        return vec![Locus::Point(b.at())];
    }
    given
        .into_iter()
        .filter_map(|l| match l {
            scx_brep::Locus::Point(p) => Some(Locus::Point(p)),
            scx_brep::Locus::Entity(Entity::Vertex(v)) => Some(Locus::Vertex(v)),
            scx_brep::Locus::Entity(Entity::Edge(x)) => Some(Locus::Edge(x)),
            scx_brep::Locus::Entity(Entity::Face(f)) => Some(Locus::Face(f)),
            _ => None,
        })
        .collect()
}

/// The site of scx's refusal `e` of a blend on `body`: the one place scx's places become a site
/// ([`loci`], [`site_of`]).
pub(super) fn of(e: &InsertError, body: &Body) -> Site {
    site_of(&loci(e), body)
}

/// The site `loci` make on `body`, the body the blend was asked on: the first point, else the
/// point of the first vertex `body` holds; the first edge and the first face `body` holds (a
/// refusal's cause can name an intermediate body's entity, which is left out).
pub(super) fn site_of(loci: &[Locus], body: &Body) -> Site {
    let brep = body.scx().ok();
    let vertex_point = || {
        loci.iter().find_map(|l| match l {
            Locus::Vertex(v) => brep.and_then(|b| b.vertex(*v)).map(|v| v.point()),
            _ => None,
        })
    };
    let point = loci.iter().find_map(|l| match l {
        Locus::Point(p) => Some(*p),
        _ => None,
    });
    let point = point.or_else(vertex_point).map(|p| solidcraft_values::Vec3::new(p.x, p.y, p.z)).filter(|p| p.is_finite());
    let edge = loci.iter().find_map(|l| match l {
        Locus::Edge(e) => body.edge_index(*e),
        _ => None,
    });
    let face = loci.iter().find_map(|l| match l {
        Locus::Face(f) => body.face_index(*f),
        _ => None,
    });
    Site { point, edge, face, parameter: None, body: (edge.is_some() || face.is_some()).then(|| body.clone()) }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use solidcraft_values::Vec3;

    /// The one mapping from scx's places to a site: a point named comes first, else the point of
    /// the first vertex the body holds; an edge and a face are kept where the body holds them,
    /// by their index in its order.
    #[test]
    fn places_become_one_site_on_the_blended_body() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let ids = body.ids().unwrap().clone();
        let (e, f, v) = (ids.edges[3], ids.faces[2], ids.vertices[5]);
        let at = Point3::new(1.0, 2.0, 3.0);
        let site = site_of(&[Locus::Vertex(v), Locus::Edge(e), Locus::Point(at), Locus::Face(f)], &body);
        assert_eq!((site.point, site.edge, site.face), (Some(Vec3::new(1.0, 2.0, 3.0)), Some(3), Some(2)));
        assert!(site.body.is_some());
        let corner = body.scx().unwrap().vertex(v).unwrap().point();
        let site = site_of(&[Locus::Vertex(v)], &body);
        assert_eq!((site.point, site.edge, site.face, site.body.is_some()), (Some(Vec3::new(corner.x, corner.y, corner.z)), None, None, false));
        assert!(site_of(&[], &body).is_empty());
    }
}
