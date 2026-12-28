//! The check on a hand-built record, for the tests: the record's faces and edges read into the
//! [`Shape`] that [`Shape::of`] reads from a body.

use super::*;
use solidcraft_kernel::api::record::brep::{Brep, Face};
use solidcraft_kernel::api::topology::BodyTopology;
use solidcraft_kernel::query::face_form_turns;

fn loops_of(face: &Face) -> Vec<TopoLoop> {
    use solidcraft_kernel::api::record::brep::Loop;
    let read = |l: &Loop| match l {
        Loop::Edges { edges } => TopoLoop::Edges(edges.iter().map(|u| (u.edge, u.forward)).collect()),
        Loop::Vertex { vertex } => TopoLoop::Vertex(*vertex),
    };
    face.loops.iter().map(read).collect()
}

fn points_of(record: &Brep, loops: &[TopoLoop]) -> Vec<Option<Vec3>> {
    let point = |l: &TopoLoop| match l {
        TopoLoop::Vertex(v) => Some(record.vertices.get(*v as usize).map(|v| Vec3::from(v.point))),
        TopoLoop::Edges(_) => None,
    };
    loops.iter().filter_map(point).collect()
}

/// Each face's side as its label reads it: its last use by a shell, turned where the face's NURBS
/// form runs against its label.
fn label_forward(record: &Brep) -> Vec<Option<bool>> {
    let mut forward = vec![None; record.faces.len()];
    for shell in BodyTopology::Record(record).shells() {
        if let TopoShell::Faces { faces, .. } = shell {
            for (face, along) in faces {
                if let (Some(slot), Some(turns)) = (forward.get_mut(face as usize), face_form_turns(record, face as usize)) {
                    *slot = Some(along != turns);
                }
            }
        }
    }
    forward
}

fn shape(record: &Brep, forward: &[Option<bool>]) -> Shape {
    let faces = record.faces.iter().zip(forward).map(|(f, forward)| {
        let loops = loops_of(f);
        Side { surface: f.surface.clone(), points: points_of(record, &loops), loops, forward: *forward }
    });
    let straight = record.edges.iter().enumerate().filter_map(|(edge, e)| match e.uses.as_slice() {
        [a, b] if a.face != b.face && matches!(e.parameters(), Curve::Line { .. }) => {
            Some(Straight { edge, faces: [a.face as usize, b.face as usize], curve: e.parameters().clone(), interval: e.interval })
        }
        _ => None,
    });
    Shape { faces: faces.collect(), edges: record.edges.len(), straight: straight.collect() }
}

fn analyse(query: &Query, setups: &[Vec3], min_wall: f64, max_gap: f64) -> Result<Report> {
    let record = query.record();
    super::analyse(query, || Ok(shape(record, &label_forward(record))), setups, min_wall, max_gap)
}

fn boundary(record: &Brep, face: &Face, samples: &[Vec<Vec3>]) -> Vec<Vec3> {
    let loops = loops_of(face);
    super::boundary(&loops, &points_of(record, &loops), samples)
}

fn farthest(record: &Brep, samples: &[Vec<Vec3>], bounds: &[Vec<Vec3>]) -> f64 {
    super::farthest(record.faces.iter().map(|f| &f.surface), samples, bounds)
}

fn collect_slabs(record: &Brep, forward: &[Option<bool>], bounds: &[Vec<Vec3>]) -> Vec<Slab> {
    super::collect_slabs(&shape(record, forward), bounds)
}

#[path = "machinability_tests.rs"]
mod tests;
