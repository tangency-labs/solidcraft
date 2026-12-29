// Written for solidcorex. Apache-2.0.
//! Hostile records through the structure check and the builder: whatever an edit does to a valid
//! record's numbers and indices, [`Brep::validate`] and [`build`] return, never panic, and a record
//! `validate` accepts either builds or is refused with a typed cause.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

mod common;

use common::fixtures::*;
use proptest::prelude::*;
use scx_brep::Document;
use solidcraft_solidcore_compat::build::build;
use solidcraft_solidcore_compat::record::{Brep, Curve, Loop, Shell, Surface};
use scx_num::budget::{Budget, Stop};

const ISSUE_17016: &[u8] = include_bytes!("data/issue_17016_six_section_loft_boss.brep");

fn bodies() -> Vec<Brep> {
    let real = solidcraft_solidcore_compat::read(ISSUE_17016, &solidcraft_solidcore_compat::Limits::FORMAT)
        .unwrap()
        .solid;
    vec![
        tetra(),
        hollow(),
        sheet(),
        sheet_with_lower_forms(),
        cylinder(2.0, 3.0),
        real,
    ]
}

fn number(pick: u8) -> f64 {
    match pick % 8 {
        0 => f64::NAN,
        1 => f64::INFINITY,
        2 => 0.0,
        3 => -1.0,
        4 => 1e13,
        5 => 1e-300,
        6 => 0.5,
        _ => 1e12,
    }
}

/// One edit: a number, an index or a flag of the record changed.
fn edit(b: &mut Brep, kind: u8, at: usize, pick: u8) {
    let x = number(pick);
    let index = u32::from(pick) * 7;
    match kind % 12 {
        0 => b.tolerance = x,
        1 => {
            let n = b.vertices.len();
            b.vertices[at % n].point[at % 3] = x;
        }
        2 => {
            let n = b.edges.len();
            b.edges[at % n].interval[at % 2] = x;
        }
        3 => {
            let n = b.edges.len();
            b.edges[at % n].vertices[at % 2] = index % (b.vertices.len() as u32 + 2);
        }
        4 => {
            let n = b.edges.len();
            match &mut b.edges[at % n].curve {
                Curve::Line { start, .. } => start[at % 3] = x,
                Curve::Circle { radius, .. } => *radius = x,
                Curve::Ellipse { radii, .. } => radii[at % 2] = x,
                Curve::Polyline { points } | Curve::Spline { points, .. } => points[0][0] = x,
                Curve::RationalSpline { homogeneous, .. } => homogeneous[0][3] = x,
                Curve::SurfaceIntersection { tolerance, .. } => *tolerance = x,
            }
        }
        5 => {
            let n = b.faces.len();
            match &mut b.faces[at % n].surface {
                Surface::Plane { origin, .. } => origin[at % 3] = x,
                Surface::Cylinder { radius, .. } | Surface::Sphere { radius, .. } => *radius = x,
                Surface::Cone { half_angle, .. } => *half_angle = x,
                Surface::Torus { major_radius, .. } => *major_radius = x,
                Surface::Spline { u_knots, .. } | Surface::RationalSpline { u_knots, .. } => {
                    let k = at % u_knots.len();
                    u_knots[k] = x;
                }
                _ => {}
            }
        }
        6 => {
            let n = b.faces.len();
            let f = &mut b.faces[at % n];
            if let Some(Loop::Edges { edges }) = f.loops.first_mut() {
                let m = edges.len();
                edges[at % m].edge = index % (b.edges.len() as u32 + 2);
            }
        }
        7 => {
            let n = b.faces.len();
            if let Some(Loop::Edges { edges }) = b.faces[at % n].loops.first_mut() {
                let m = edges.len();
                edges[at % m].forward ^= true;
            }
        }
        8 => {
            let n = b.shells.len();
            if let Shell::Faces { faces, .. } = &mut b.shells[at % n] {
                let m = faces.len();
                faces[at % m].forward ^= true;
            }
        }
        9 => {
            let n = b.regions.len();
            b.regions[at % n].void ^= true;
        }
        10 => {
            let n = b.edges.len();
            if let Some(u) = b.edges[at % n].uses.first_mut() {
                u.upper ^= true;
            }
        }
        _ => {
            let n = b.edges.len();
            b.edges[at % n].tolerance = x;
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Edits never panic; what validates builds or is refused; what builds finishes or is
    /// refused by the kernel with a cause.
    #[test]
    fn edited_records_are_total(
        which in 0usize..6,
        edits in prop::collection::vec((any::<u8>(), any::<usize>(), any::<u8>()), 1..4),
    ) {
        let mut b = bodies().swap_remove(which);
        for (kind, at, pick) in edits {
            edit(&mut b, kind, at, pick);
        }
        if b.validate().is_ok() {
            let doc = Document::default();
            // A budget keeps a fit that a hostile spline could make long.
            let mut budget = Budget::new(300_000);
            if let Ok(built) = build(&b, &doc, &mut budget, &Stop::new()) {
                let _ = built.draft.finish(&doc);
            }
        }
    }
}
