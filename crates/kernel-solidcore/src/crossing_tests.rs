//! Bodies as scx writes them in the neutral model (`neutral/scx/`, made by scx from the dimensions
//! below), held by a kernel that gives no record: each comes back of the volume its dimensions give,
//! numbered as the kernel's topology is, which lists everything in another order than the model.

use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::Arc;

use solidcore_record::Vec3;
use solidcore_record::brep::Surface;
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::neutral as model;
use solidcraft_kernel_api::topology::canonical;
use solidcraft_kernel_api::{
    BackendError, BackendId, Exported, HeldBody, HeldEdge, HeldFace, HeldLoop, HeldRegion, HeldShell, HeldTopology, NeutralBody,
};

use crate::{Body, measure_mass};

/// A body a kernel holds and gives in the neutral model alone. Its ids are no indices, and its
/// lists run from the model's last entry to the first.
#[derive(Debug)]
struct Written(model::Model);

fn face_id(i: usize) -> u64 {
    1000 + 7 * i as u64
}

fn edge_id(i: usize) -> u64 {
    3 + 5 * i as u64
}

fn vertex_id(i: usize) -> u64 {
    1 + 11 * i as u64
}

impl HeldBody for Written {
    fn backend(&self) -> BackendId {
        BackendId("written")
    }

    fn export(&self) -> Result<Exported, BackendError> {
        Err(BackendError::Unsupported("this kernel gives no records".into()))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn to_neutral(&self) -> Option<Result<NeutralBody, BackendError>> {
        let m = &self.0;
        Some(Ok(NeutralBody {
            model: m.clone(),
            faces: m.faces.iter().enumerate().map(|(i, f)| (face_id(i), f.id.clone())).collect(),
            edges: m.edges.iter().enumerate().map(|(i, e)| (edge_id(i), e.id.clone())).collect(),
            not_kept: Vec::new(),
        }))
    }

    fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
        let m = &self.0;
        let vertices: HashMap<&str, u64> = m.vertices.iter().enumerate().map(|(i, v)| (v.id.as_str(), vertex_id(i))).collect();
        let edges: HashMap<&str, u64> = m.edges.iter().enumerate().map(|(i, e)| (e.id.as_str(), edge_id(i))).collect();
        let faces: HashMap<&str, u64> = m.faces.iter().enumerate().map(|(i, f)| (f.id.as_str(), face_id(i))).collect();
        let coedges: HashMap<&str, (u64, bool)> =
            m.coedges.iter().map(|c| (c.id.as_str(), (edges[c.edge.as_str()], c.sense == model::Sense::Forward))).collect();
        // Every loop as the model has it, about the face's side out of the material.
        let loops = |f: &model::Face| {
            let of = m.loops.iter().filter(|l| l.face == f.id);
            of.map(|l| match &l.boundary {
                model::Boundary::Vertex(v) => HeldLoop::Vertex(vertices[v.as_str()]),
                model::Boundary::Ring(ring) => HeldLoop::Edges(ring.iter().map(|c| coedges[c.as_str()]).collect()),
            })
            .collect()
        };
        let shell = |id: &String| {
            let of = m.shells.iter().find(|s| s.id == *id).unwrap();
            HeldShell::Faces { faces: of.faces.iter().rev().map(|f| (faces[f.as_str()], true)).collect(), wires: Vec::new() }
        };
        let outer = m.regions.iter().map(|r| shell(&r.shells[0])).collect();
        let mut regions = vec![HeldRegion { shells: outer, void: false }];
        for r in &m.regions {
            regions.push(HeldRegion { shells: r.shells.iter().map(shell).collect(), void: false });
            regions.extend(r.shells.iter().skip(1).map(|s| HeldRegion { shells: vec![shell(s)], void: true }));
        }
        let ends = |e: &model::Edge| [vertices[e.start.as_str()], vertices[e.end.as_str()]];
        Some(Ok(HeldTopology {
            regions,
            faces: m.faces.iter().enumerate().rev().map(|(i, f)| HeldFace { id: face_id(i), loops: loops(f) }).collect(),
            edges: m.edges.iter().enumerate().rev().map(|(i, e)| HeldEdge { id: edge_id(i), vertices: ends(e) }).collect(),
        }))
    }
}

#[test]
fn a_body_scx_wrote_comes_back_numbered_as_its_kernel_has_it() {
    let bodies = [
        ("a cylinder of radius 2, 5 high", include_str!("neutral/scx/cylinder.json"), 20.0 * PI, 28.0 * PI),
        ("a block 10 by 8 by 4 with a hole of radius 2", include_str!("neutral/scx/drilled.json"), 320.0 - 16.0 * PI, 304.0 + 8.0 * PI),
        ("a torus of radii 5 and 1", include_str!("neutral/scx/torus.json"), 10.0 * PI * PI, 20.0 * PI * PI),
        ("a sphere of radius 3", include_str!("neutral/scx/sphere.json"), 36.0 * PI, 36.0 * PI),
        ("a cone of radius 2, 3 high", include_str!("neutral/scx/cone.json"), 4.0 * PI, PI * (4.0 + 2.0 * 13.0_f64.sqrt())),
    ];
    for (what, text, volume, area) in bodies {
        let given = model::json::read(text).unwrap();
        let kernel = Arc::new(Written(given.clone()));
        let numbers = canonical(&kernel.topology().unwrap().unwrap()).unwrap().1;
        let body = Body::held(kernel);
        body.require_brep(what).unwrap();
        let got = measure_mass(&body).unwrap().volume;
        assert!((got - volume).abs() <= 1e-6 * area, "{what}: {got} against {volume}");
        assert!(crate::adopt::record_not_kept(&body).is_empty(), "{what}");

        let record = body.record();
        assert_eq!((record.faces.len(), record.edges.len()), (given.faces.len(), given.edges.len()), "{what}");
        assert_eq!(record.vertices.len(), given.vertices.len(), "{what}");
        for (i, face) in given.faces.iter().enumerate() {
            let carrier = &given.surfaces.iter().find(|s| s.id == face.surface).unwrap().carrier;
            let on = &record.faces[numbers.faces[&face_id(i)] as usize].surface;
            let same = matches!(
                (carrier, on),
                (model::SurfaceCarrier::Plane { .. }, Surface::Plane { .. })
                    | (model::SurfaceCarrier::Cylinder { .. }, Surface::Cylinder { .. })
                    | (model::SurfaceCarrier::Cone { .. }, Surface::Cone { .. })
                    | (model::SurfaceCarrier::Sphere { .. }, Surface::Sphere { .. })
                    | (model::SurfaceCarrier::Torus { .. }, Surface::Torus { .. })
            );
            assert!(same, "{what}: face {} is on {on:?}", face.id);
        }
        for (i, edge) in given.edges.iter().enumerate() {
            let on = &record.edges[numbers.edges[&edge_id(i)] as usize];
            for (id, vertex) in [&edge.start, &edge.end].into_iter().zip(on.vertices) {
                let want = Vec3::from(given.vertices.iter().find(|v| v.id == *id).unwrap().point);
                let is = Vec3::from(record.vertices[vertex as usize].point);
                assert!((is - want).len() <= 1e-6, "{what}: edge {} ends at {is:?}, not {want:?}", edge.id);
            }
        }
    }
}
