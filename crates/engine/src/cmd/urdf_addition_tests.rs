//! Robot exports honour mode `add` of `component.physical_override` (#24248): the addition's mass
//! comes on top of the bodies', combined by the parallel-axis rule. URDF, SDF and MJCF take their
//! link inertials from the same place.

use serde_json::json;
use solidcraft_geom::Vec3Geom;
use solidcraft_io::urdf::{Inertial, UrdfOptions};

use super::urdf_tests::{run, two_cubes};
use crate::Session;

fn inertial_of(s: &Session, link: &str) -> Inertial {
    let p = solidcraft_io::urdf(&s.doc, &s.doc.painted(&s.model.state()), "t", &UrdfOptions::default()).unwrap_or_else(|e| panic!("urdf: {e}"));
    let l = p.model.links.iter().find(|l| l.name == link).unwrap_or_else(|| panic!("{}", p.xml));
    l.inertial.unwrap_or_else(|| panic!("{} has no inertial", l.name))
}

fn trace(i: &[[f64; 3]; 3]) -> f64 {
    i[0][0] + i[1][1] + i[2][2]
}

#[test]
fn an_addition_weighs_the_bodies_plus_the_addition() {
    let mut s = two_cubes();
    let before = inertial_of(&s, "B");
    // At the bodies' centre, with no inertia of its own: only the mass changes.
    run(&mut s, "component.physical_override", json!({"component": "B", "mass": 0.5, "mode": "add"}));
    let after = inertial_of(&s, "B");
    assert!((after.mass - (before.mass + 0.5)).abs() < 1e-12, "{} {}", after.mass, before.mass);
    let moved = after.com - before.com;
    assert!(moved.dot(moved) < 1e-18);
    for (a, b) in after.inertia.iter().flatten().zip(before.inertia.iter().flatten()) {
        assert!((a - b).abs() < 1e-15, "{a} {b}");
    }
    // With a tensor of its own at the same centre: it adds (the trace does not depend on the turn).
    run(&mut s, "component.physical_override", json!({"component": "B", "mass": 0.5, "mode": "add", "inertia": [0.001, 0.001, 0.001, 0, 0, 0]}));
    let with_tensor = inertial_of(&s, "B");
    assert!((trace(&with_tensor.inertia) - trace(&before.inertia) - 0.003).abs() < 1e-12);
    // A replacement is still a replacement.
    run(&mut s, "component.physical_override", json!({"component": "B", "mass": 4.0}));
    assert!((inertial_of(&s, "B").mass - 4.0).abs() < 1e-12);

    // If a hand-edited file keeps both a replacement and an addition, URDF uses the addition
    // (matching Component::mass_values) and emits a warning instead of combining both.
    let mut mixed = two_cubes();
    let base_mass = inertial_of(&mixed, "B").mass;
    {
        let comp = mixed.doc_mut().components.iter_mut().find(|c| c.name == "B").unwrap();
        comp.physical_override = Some(solidcraft_doc::PhysicalOverride { mass: 4.0, com: None, inertia: None });
        comp.physical_note = Some(solidcraft_doc::PhysicalNote {
            addition: Some(solidcraft_doc::PhysicalOverride { mass: 0.5, com: None, inertia: None }),
            ..solidcraft_doc::PhysicalNote::default()
        });
    }
    let pkg = solidcraft_io::urdf(&mixed.doc, &mixed.doc.painted(&mixed.model.state()), "t", &UrdfOptions::default()).unwrap();
    let b_link = pkg.model.links.iter().find(|l| l.name == "B").unwrap();
    assert!((b_link.inertial.unwrap().mass - (base_mass + 0.5)).abs() < 1e-12);
    assert!(pkg.warnings.iter().any(|w| w.contains("replacement and an addition")), "{:?}", pkg.warnings);
}

/// An added inertia no body can have, saved in a design, hides in the sum with the bodies': it is
/// told on its own, and the added mass counts.
#[test]
fn an_added_impossible_inertia_keeps_the_mass_and_warns() {
    let mut s = two_cubes();
    let before = inertial_of(&s, "B").mass;
    let odd = solidcraft_doc::PhysicalOverride { mass: 0.5, com: None, inertia: Some([1e-9, 1e-9, 1e-9, 2e-9, 0.0, 0.0]) };
    let b = s.doc_mut().components.iter_mut().find(|c| c.name == "B").unwrap();
    b.physical_note = Some(solidcraft_doc::PhysicalNote { addition: Some(odd), ..Default::default() });
    assert!((inertial_of(&s, "B").mass - (before + 0.5)).abs() < 1e-12);
    let pkg = solidcraft_io::urdf(&s.doc, &s.doc.painted(&s.model.state()), "t", &UrdfOptions::default()).unwrap();
    assert!(pkg.warnings.iter().any(|w| w.contains("inertia added to `B` is not physically possible")), "{:?}", pkg.warnings);
}
