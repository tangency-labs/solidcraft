//! A chain of cuts on one body: each step's body holds the geometry the step left alone once with
//! the body before it, not in a copy of its own (#28872), and the value it holds is unchanged.
// A body another kernel holds makes its record when it is read, so it has nothing to share yet.
#![cfg(not(feature = "backend-loopback"))]

// The adapter's own tests and examples, written against the router's name for it.
extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Curve2, Loop, OrientedEdge, Shared};
use solidcraft_kernel::{Body, BoolOp, boolean, box_solid, cylinder};

fn pcurves(record: &Brep) -> Vec<&Shared<Curve2>> {
    fn edges(l: &Loop) -> Option<&Vec<OrientedEdge>> {
        match l {
            Loop::Edges { edges } => Some(edges),
            Loop::Vertex { .. } => None,
        }
    }
    record.faces.iter().flat_map(|f| &f.loops).filter_map(edges).flatten().map(|u| &u.pcurve).collect()
}

/// How many of `of`'s pcurves and spline forms are the very ones `with` holds, and how many it has.
fn held_with(of: &Brep, with: &Brep) -> (usize, usize) {
    let (own, others) = (pcurves(of), pcurves(with));
    let traces = own.iter().filter(|p| others.iter().any(|q| Shared::same(p, q))).count();
    let forms: Vec<_> = of.edges.iter().filter_map(|e| e.nurbs.as_ref()).collect();
    let curves = forms.iter().filter(|p| with.edges.iter().filter_map(|e| e.nurbs.as_ref()).any(|q| Shared::same(p, q))).count();
    (traces + curves, own.len() + forms.len())
}

#[test]
fn a_cut_shares_the_geometry_it_leaves_alone() {
    let mut body = box_solid(Vec3::ZERO, Vec3::new(120.0, 20.0, 5.0)).unwrap();
    let mut last = (0, 0);
    for i in 0..12 {
        let hole = cylinder(Vec3::new(5.0 + 10.0 * f64::from(i), 10.0, -1.0), Vec3::Z, 2.0, 7.0).unwrap();
        let cut: Body = boolean(&body, &hole, BoolOp::Cut).unwrap().unwrap();
        // Told apart from a record that shares nothing by neither its value nor its saved form.
        let saved = serde_json::to_string(cut.record()).unwrap();
        let alone: Brep = serde_json::from_str(&saved).unwrap();
        assert_eq!(&alone, cut.record());
        assert_eq!(held_with(&alone, cut.record()).0, 0);
        last = held_with(cut.record(), body.record());
        body = cut;
    }
    let (shared, all) = last;
    assert!(shared * 10 > all * 8, "the last of 12 cuts shares {shared} of its {all} pcurves and curve forms with the body it cut");
}
