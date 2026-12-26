//! Measure on a body's faces: the area comes from the exact surface and edges, not from the
//! display mesh's triangles, which run inside a curve (#9086, #12372).
#![allow(clippy::unwrap_used)]

use cad_geom::det::DetMath;
use std::f64::consts::TAU;

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_kernel::api::record::Vec3;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn close(v: &Value, want: f64, tol: f64) -> bool {
    v.as_f64().is_some_and(|x| (x - want).abs() <= tol)
}

/// The first face whose analytic surface satisfies `want`, as a pick.
fn face_of(s: &Session, want: impl Fn(solidcraft_kernel::FaceSurface) -> bool) -> Value {
    let st = s.model.state();
    let b = st.bodies.first().unwrap();
    let m = b.mesh();
    let n = m.tri_face.iter().map(|f| *f as usize + 1).max().unwrap();
    let f = (0..n).find(|&f| solidcraft_kernel::face_surface(&b.body, f).is_some_and(&want)).expect("face");
    let p = m.triangles.iter().zip(&m.tri_face).find(|(_, tf)| **tf as usize == f).and_then(|(t, _)| m.tri(t)).unwrap()[0];
    json!({"type": "face", "body": b.name, "index": f, "point": p})
}

fn measure(s: &mut Session, items: Vec<Value>) -> Value {
    run(s, "inspect.measure", json!({ "items": items }))
}

/// A cylinder's side face is as big as its exact lateral area, 2πrh, in the same reply that
/// gives its exact radius and diameter: the area came from the display mesh's triangles, which
/// run inside the curve (#9086, the report's own cylinder).
#[test]
fn a_cylinders_side_face_is_as_big_as_its_exact_lateral_area() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [40, 10, 0], "operation": "new"}));
    let side = face_of(&s, |f| matches!(f, solidcraft_kernel::FaceSurface::Cylinder { radius, .. } if (radius - 5.0).abs() < 1e-6));
    let r = measure(&mut s, vec![side]);
    let item = &r["items"][0];
    assert!(close(&item["diameter"], 10.0, 1e-9), "the same reply gives the exact diameter: {r}");
    assert!(close(&item["area_mm2"], TAU * 5.0 * 20.0, 1e-6), "the side face's area is its exact 2πrh: {r}");
}

/// A hole's wall is as big as its exact lateral area, 2πrh: the area came from the display
/// mesh's triangles, which run inside the curve (#9086).
#[test]
fn a_holes_wall_is_as_big_as_its_exact_lateral_area() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 12, "base": [15, 20, -1], "operation": "cut"}));
    let wall = face_of(&s, |f| matches!(f, solidcraft_kernel::FaceSurface::Cylinder { radius, .. } if (radius - 3.0).abs() < 1e-6));
    let r = measure(&mut s, vec![wall]);
    let item = &r["items"][0];
    assert!(close(&item["diameter"], 6.0, 1e-9), "the same reply gives the exact diameter: {r}");
    assert!(close(&item["area_mm2"], TAU * 3.0 * 10.0, 1e-6), "the hole's wall is its exact 2πrh: {r}");
}

/// A sphere's area is its exact 4πr², not the area of the display mesh's triangles (#9086).
#[test]
fn a_sphere_is_as_big_as_its_exact_surface() {
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"radius": 10, "base": [0, 0, 0], "operation": "new"}));
    let ball = face_of(&s, |f| matches!(f, solidcraft_kernel::FaceSurface::Sphere { radius, .. } if (radius - 10.0).abs() < 1e-6));
    let r = measure(&mut s, vec![ball]);
    let item = &r["items"][0];
    assert!(close(&item["diameter"], 20.0, 1e-9), "the same reply gives the exact diameter: {r}");
    assert!(close(&item["area_mm2"], 4.0 * std::f64::consts::PI * 100.0, 1e-4), "the sphere's area is its exact 4πr²: {r}");
}

/// The area of the first cone face of a body made by `params`, as Measure gives it.
fn cone_side_area(params: Value) -> (f64, Value) {
    let mut s = crate::session();
    run(&mut s, "solid.cone", params);
    let side = face_of(&s, |f| matches!(f, solidcraft_kernel::FaceSurface::Cone { .. }));
    let r = measure(&mut s, vec![side]);
    (r["items"][0]["area_mm2"].as_f64().unwrap(), r)
}

/// A cone's side is its exact area, π·r·slant: r 30 and height 40 make a slant of 50, so 1500π.
/// The display mesh's chords ran inside the curve and it read 4708.43 (#32385).
#[test]
fn a_cones_side_is_its_exact_area() {
    let (area, r) = cone_side_area(json!({"radius": 30, "height": 40, "base": [0, 0, 0], "operation": "new"}));
    assert!((area - 750.0 * TAU).abs() <= 1e-6, "the cone's side is 1500π: {r}");
}

/// A frustum's side is its exact area, π·(r₁ + r₂)·slant: radii 30 and 15, 20 high, make a slant
/// of 25 (15, 20, 25), so π·45·25 = 1125π. The mesh read 3533.16 (#32385).
#[test]
fn a_frustums_side_is_its_exact_area() {
    let (area, r) = cone_side_area(json!({"radius": 30, "top_radius": 15, "height": 20, "base": [0, 0, 0], "operation": "new"}));
    assert!((area - 562.5 * TAU).abs() <= 1e-6, "the frustum's side is 1125π: {r}");
}

/// A torus's surface is its exact area, 4π²·R·r: ring 20 and tube 5 give 400π². The mesh read
/// 3937.48, 10.36 short (#32385).
#[test]
fn a_torus_is_its_exact_area() {
    let mut s = crate::session();
    run(&mut s, "solid.torus", json!({"center": [0, 0, 0], "major": 20, "minor": 5, "operation": "new"}));
    let ring = face_of(&s, |f| matches!(f, solidcraft_kernel::FaceSurface::Torus { .. }));
    let r = measure(&mut s, vec![ring]);
    assert!(close(&r["items"][0]["area_mm2"], 100.0 * TAU * TAU, 1e-6), "the torus is 400π²: {r}");
}

/// A planar face with straight edges keeps its area.
///
/// The face picked is the box's side at x = 40 (30 × 10).
#[test]
fn a_flat_face_keeps_its_area() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    let st = s.model.state();
    let b = st.bodies.first().unwrap();
    let m = b.mesh();
    let side = m.triangles.iter().zip(&m.tri_face).find(|(_, tf)| **tf as usize == 2).and_then(|(t, _)| m.tri(t)).unwrap()[0];
    let pick = json!({"type": "face", "body": b.name, "index": 2, "point": side});
    let r = measure(&mut s, vec![pick]);
    assert!(close(&r["items"][0]["area_mm2"], 300.0, 1e-6), "{r}");
}

/// The flat face at height `z` whose plane is across Z, as a pick.
fn flat_face_at(s: &Session, z: f64) -> Value {
    face_of(
        s,
        |f| matches!(f, solidcraft_kernel::FaceSurface::Plane { normal, point } if normal.vec().z.abs() > 1.0 - 1e-9 && (point.z - z).abs() < 1e-6),
    )
}

/// A flat face with round holes is the plate less its exact holes: the display mesh's
/// polygon for each hole runs inside the circle, so the mesh's holes were too small and the
/// face read 2293.875 mm² (#12372, the report's own plate).
#[test]
fn a_flat_face_with_round_holes_is_the_plate_less_its_exact_holes() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 12, "base": [15, 20, -1], "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 12, "base": [40, 20, -1], "operation": "cut"}));
    for z in [0.0, 10.0] {
        let face = flat_face_at(&s, z);
        let r = measure(&mut s, vec![face]);
        let want = 60.0 * 40.0 - std::f64::consts::PI * (9.0 + 25.0);
        assert!(close(&r["items"][0]["area_mm2"], want, 1e-6), "the face at z = {z} is 60 × 40 − π(3² + 5²) = {want}: {r}");
    }
}

/// A flat face whose outer edge is a circle is the exact disc, πr² (#12372).
#[test]
fn a_cylinders_end_is_its_exact_disc() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [40, 10, 0], "operation": "new"}));
    let face = flat_face_at(&s, 20.0);
    let r = measure(&mut s, vec![face]);
    assert!(close(&r["items"][0]["area_mm2"], std::f64::consts::PI * 25.0, 1e-9), "the end is the disc π·5²: {r}");
}

/// A flat face whose outer loop mixes straight edges and an arc: a quarter of a round bite
/// cut from a plate's corner leaves 60 × 40 − π·8²/4 (#12372).
#[test]
fn a_flat_face_with_an_arc_in_its_outline_is_exact() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 12, "base": [0, 0, -1], "operation": "cut"}));
    let face = flat_face_at(&s, 10.0);
    let r = measure(&mut s, vec![face]);
    let want = 60.0 * 40.0 - std::f64::consts::PI * 64.0 / 4.0;
    assert!(close(&r["items"][0]["area_mm2"], want, 1e-6), "the plate less a quarter of the bite is {want}: {r}");
}

/// A flat face with an elliptic hole is the plate less the ellipse, πab: an edge that is neither
/// a line nor a circle is summed along its curve (#12372). The kernel keeps the ellipse as a
/// cubic spline fitted to it, which encloses 2·10⁻³ mm² more than πab here; the display mesh's
/// polygon read 2024.696 mm², 1.7 mm² off. Both faces read the same, though their loops run
/// the hole's edges opposite ways round.
#[test]
fn a_flat_face_with_an_elliptic_hole_is_the_plate_less_the_exact_ellipse() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
    run(&mut s, "sketch.ellipse", json!({"center": [30, 20], "major": [45, 20], "minor_radius": 8}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "through_all": true, "operation": "cut", "direction": "symmetric"}));
    let want = 60.0 * 40.0 - std::f64::consts::PI * 15.0 * 8.0;
    let mut areas = Vec::new();
    for z in [0.0, 10.0] {
        let face = flat_face_at(&s, z);
        let r = measure(&mut s, vec![face]);
        assert!(close(&r["items"][0]["area_mm2"], want, 1e-2), "the face at z = {z} is 60 × 40 − π·15·8 = {want}: {r}");
        areas.push(r["items"][0]["area_mm2"].as_f64().unwrap());
    }
    assert!((areas[0] - areas[1]).abs() < 1e-9, "both faces read the same: {areas:?}");
}

/// The body's own volume is its exact πr²h, not the display mesh's (#9086).
#[test]
fn a_cylinders_volume_is_its_exact_value() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [40, 10, 0], "operation": "new"}));
    let name = s.model.state().bodies.first().unwrap().name.clone();
    let r = measure(&mut s, vec![json!({"type": "body", "name": name})]);
    assert!(close(&r["items"][0]["volume_mm3"], std::f64::consts::PI * 25.0 * 20.0, 1e-3), "{r}");
}

/// The body's bounding box is its exact one: the tessellation's runs inside a curve (#9086).
#[test]
fn a_cylinders_bounding_box_is_its_exact_one() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [40, 10, 0], "operation": "new"}));
    let r = run(&mut s, "inspect.measure", json!({}));
    let bb = &r["bodies"][0]["bbox"];
    assert!(close(&bb["min"][0], 35.0, 1e-6) && close(&bb["max"][0], 45.0, 1e-6), "the box's X runs from 35 to 45: {r}");
    assert!(close(&bb["min"][1], 5.0, 1e-6) && close(&bb["max"][1], 15.0, 1e-6), "the box's Y runs from 5 to 15: {r}");
}

/// The report's own cylinder, measured as the report measured it (#9086).
#[test]
fn the_reports_cylinder_measures_exactly() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [40, 10, 0], "operation": "new"}));
    let side = face_of(&s, |f| matches!(f, solidcraft_kernel::FaceSurface::Cylinder { radius, .. } if (radius - 5.0).abs() < 1e-6));
    let r = measure(&mut s, vec![side]);
    let area = r["items"][0]["area_mm2"].as_f64().unwrap();
    let want = TAU * 5.0 * 20.0;
    assert!((area - want).abs() / want < 1e-6, "the side face's area {area} against its exact {want}: {r}");
    let _ = Vec3::new(40.0, 10.0, 20.0);
}

/// A bore through the cylinder's wall cuts a rim that is not a circle: the band is no longer
/// the uncut 2πrh, so the band shortcut gives way to the sum of the faces' exact areas.
#[test]
fn a_bore_through_the_wall_is_not_measured_as_the_uncut_band() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [0, 0, 0], "operation": "new"}));
    run(&mut s, "solid.cylinder", json!({"radius": 1, "height": 14, "base": [-7, 0, 10], "axis": [1, 0, 0], "operation": "cut"}));
    let side = face_of(&s, |f| matches!(f, solidcraft_kernel::FaceSurface::Cylinder { radius, .. } if (radius - 5.0).abs() < 1e-6));
    let r = measure(&mut s, vec![side]);
    let area = r["items"][0]["area_mm2"].as_f64().unwrap();
    assert!(area < TAU * 5.0 * 20.0 - 1.0, "the bored wall's area {area} is less than the uncut {}: {r}", TAU * 5.0 * 20.0);
}

/// A patch split out of a half cylinder's round face leaves the rest with a hole whose two arcs
/// are rims of their own: no band between two rims, so the rest is the sum of its faces' exact
/// areas, not the display mesh's, which ran 2.39 mm² short (#32385). By hand: the round face is
/// π·20·60 = 1200π; the 20 × 20 square covers 60° of the radius-20 cylinder, an arc of 20π/3,
/// by 20 high, so the patch is 400π/3 and the rest 3200π/3.
#[test]
fn a_cylinder_face_with_a_patch_split_out_is_its_exact_area() {
    let mut s = crate::session();
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 20.0, "height": 60.0, "base": [0.0, 0.0, 0.0], "axis": [0, 0, 1], "operation": "new", "name": "A", "body_name": "A"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"length": 40.0, "width": 20.0, "height": 60.0, "corner": [-20.0, 0.0, 0.0], "operation": "intersect", "name": "B", "targets": ["A"]}),
    );
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0.0, 50.0, 0.0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "sk"}));
    run(&mut s, "sketch.line", json!({"points": [[-10.0, 20.0], [10.0, 20.0], [10.0, 40.0], [-10.0, 40.0]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[16.0, 12.0, 30.0]], "body": "A", "sketch": "sk", "loops": true, "direction": [0, -1, 0]}));
    let rest = measure(&mut s, vec![json!({"type": "face", "body": "A", "point": [16.0, 12.0, 30.0]})]);
    assert!(close(&rest["items"][0]["area_mm2"], 1600.0 * TAU / 3.0, 1e-6), "the rest is 3200π/3: {rest}");
    let patch = measure(&mut s, vec![json!({"type": "face", "body": "A", "point": [0.0, 20.0, 30.0]})]);
    assert!(close(&patch["items"][0]["area_mm2"], 200.0 * TAU / 3.0, 1e-6), "the patch is 400π/3: {patch}");
}

/// A flat face with no hole: its perimeter is the length of its four edges, with no outer and
/// inner split (#12048).
#[test]
fn a_box_faces_perimeter_is_the_length_of_its_edges() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    let top = flat_face_at(&s, 20.0);
    let r = measure(&mut s, vec![top]);
    let item = &r["items"][0];
    assert!(close(&item["perimeter_mm"], 140.0, 1e-9), "2 x (40 + 30): {r}");
    assert!(item.get("outer_perimeter_mm").is_none() && item.get("inner_perimeter_mm").is_none(), "a face with no hole has one loop: {r}");
}

/// A flat face with two holes: the perimeter adds the outer loop and both circles, each circle at
/// its exact 2πr and not at the length of the polyline drawn for it (#12048).
#[test]
fn a_faces_perimeter_splits_into_its_outer_loop_and_its_holes() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 12, "base": [15, 20, -1], "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 12, "base": [40, 20, -1], "operation": "cut"}));
    let top = flat_face_at(&s, 10.0);
    let r = measure(&mut s, vec![top]);
    let item = &r["items"][0];
    let holes = TAU * 3.0 + TAU * 5.0;
    assert!(close(&item["outer_perimeter_mm"], 200.0, 1e-9), "2 x (60 + 40): {r}");
    assert!(close(&item["inner_perimeter_mm"], holes, 1e-9), "2π x (3 + 5): {r}");
    assert!(close(&item["perimeter_mm"], 200.0 + holes, 1e-9), "{r}");
}

/// The outer loop is the one around the holes, even when the holes together are the longer: three
/// long narrow slots in a small plate add up to more than the plate's outline (#12048).
#[test]
fn the_outer_loop_is_the_one_around_the_holes_not_the_longest() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 5}));
    for x in [5, 14, 23] {
        run(&mut s, "solid.box", json!({"corner": [x, 2, -1], "length": 2, "width": 26, "height": 7, "operation": "cut"}));
    }
    let top = flat_face_at(&s, 5.0);
    let r = measure(&mut s, vec![top]);
    let item = &r["items"][0];
    assert!(close(&item["outer_perimeter_mm"], 120.0, 1e-9), "the plate's outline: {r}");
    assert!(close(&item["inner_perimeter_mm"], 3.0 * 56.0, 1e-9), "three slots of 2 x (2 + 26): {r}");
}

/// A cylinder's side: both rims at their exact 2πr and not the seam that closes the surface, and
/// no outer or inner rim. A cap: its one rim. A whole sphere has no edge around it (#12048).
#[test]
fn a_curved_faces_perimeter_counts_its_rims_and_not_its_seam() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [40, 10, 0], "operation": "new"}));
    let side = face_of(&s, |f| matches!(f, solidcraft_kernel::FaceSurface::Cylinder { .. }));
    let r = measure(&mut s, vec![side]);
    let item = &r["items"][0];
    assert!(close(&item["perimeter_mm"], 2.0 * TAU * 5.0, 1e-9), "two rims and no seam: {r}");
    assert!(item.get("outer_perimeter_mm").is_none(), "a cylinder's rims are not outer and inner: {r}");
    let cap = flat_face_at(&s, 20.0);
    let r = measure(&mut s, vec![cap]);
    assert!(close(&r["items"][0]["perimeter_mm"], TAU * 5.0, 1e-9), "the cap's rim: {r}");

    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"radius": 5, "operation": "new"}));
    let ball = face_of(&s, |f| matches!(f, solidcraft_kernel::FaceSurface::Sphere { .. }));
    let r = measure(&mut s, vec![ball]);
    assert!(r["items"][0].get("perimeter_mm").is_none(), "{r}");
}

/// The curved face of the piece of a sphere of radius 50 at the origin kept by `cuts`, each a
/// box cut away, as measured.
fn sphere_piece_area(cuts: &[Value]) -> f64 {
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"radius": 50, "base": [0, 0, 0], "operation": "new"}));
    for cut in cuts {
        run(&mut s, "solid.box", cut.clone());
    }
    let ball = face_of(&s, |f| matches!(f, solidcraft_kernel::FaceSurface::Sphere { radius, .. } if (radius - 50.0).abs() < 1e-6));
    let r = measure(&mut s, vec![ball]);
    r["items"][0]["area_mm2"].as_f64().unwrap_or_else(|| panic!("no area: {r}"))
}

/// A box that cuts away everything above height `z` (`above`) or below it.
fn cut_at(z: f64, above: bool) -> Value {
    let corner = if above { z } else { z - 200.0 };
    json!({"corner": [-100, -100, corner], "length": 200, "width": 200, "height": 200, "operation": "cut"})
}

/// A sphere cut by parallel planes 12.5 apart into 8 slices: the curved face of every slice is
/// the exact zone 2πR·Δh, and the 8 add up to 4πR². The display mesh's triangles read
/// 3902–3933 (#22556, the report's own sphere).
#[test]
fn every_slice_of_a_sphere_is_its_exact_zone() {
    let want = TAU * 50.0 * 12.5;
    let mut sum = 0.0;
    for k in 0..8 {
        let (low, high) = (-50.0 + 12.5 * f64::from(k), -37.5 + 12.5 * f64::from(k));
        let mut cuts = Vec::new();
        if k > 0 {
            cuts.push(cut_at(low, false));
        }
        if k < 7 {
            cuts.push(cut_at(high, true));
        }
        let area = sphere_piece_area(&cuts);
        assert!((area - want).abs() <= want * 1e-6, "slice {k} from {low} to {high} is 2πR·Δh = {want}: {area}");
        sum += area;
    }
    let whole = 2.0 * TAU * 2500.0;
    assert!((sum - whole).abs() <= whole * 1e-6, "the slices add up to 4πR² = {whole}: {sum}");
}

/// A cap of a sphere is its exact 2πR·h, and the sphere with the cap cut away the rest of 4πR².
#[test]
fn a_cap_of_a_sphere_is_its_exact_area() {
    let cap = sphere_piece_area(&[cut_at(20.0, false)]);
    let want = TAU * 50.0 * 30.0;
    assert!((cap - want).abs() <= want * 1e-6, "the cap above z = 20 is 2πR·h = {want}: {cap}");
    let rest = sphere_piece_area(&[cut_at(20.0, true)]);
    let want = TAU * 50.0 * 70.0;
    assert!((rest - want).abs() <= want * 1e-6, "the rest below z = 20 is 2πR·h = {want}: {rest}");
}

/// A sphere cut by planes that are not parallel keeps a face with corners: the quarter of the
/// zone between z = 0 and z = 25 in x > 0, y > 0 is a quarter of 2πR·25, and the quarter of the
/// sphere below z = 25 a quarter of 2πR·75.
#[test]
fn a_piece_of_a_sphere_with_corners_is_its_exact_area() {
    let quarter = [
        json!({"corner": [-100, -100, -100], "length": 100, "width": 200, "height": 200, "operation": "cut"}),
        json!({"corner": [0, -100, -100], "length": 100, "width": 100, "height": 200, "operation": "cut"}),
        cut_at(25.0, true),
    ];
    let below = sphere_piece_area(&quarter);
    let want = TAU * 50.0 * 75.0 / 4.0;
    assert!((below - want).abs() <= want * 1e-6, "the quarter below z = 25 is ¼·2πR·75 = {want}: {below}");
    let mut zone = quarter.to_vec();
    zone.push(cut_at(0.0, false));
    let band = sphere_piece_area(&zone);
    let want = TAU * 50.0 * 25.0 / 4.0;
    assert!((band - want).abs() <= want * 1e-6, "the quarter zone from z = 0 to 25 is ¼·2πR·25 = {want}: {band}");
}

/// `model.faces` lists each face of a sliced sphere at its exact area, as a pick's measure
/// does: the flat disc at z = 12.5 is π(50² − 12.5²), not the sum of the mesh's triangles
/// (#22556, where the disc at z = 37.5 read 3413.946 for 3436.117).
#[test]
fn model_faces_lists_a_sliced_spheres_faces_at_their_exact_areas() {
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"radius": 50, "base": [0, 0, 0], "operation": "new"}));
    run(&mut s, "solid.box", cut_at(0.0, false));
    run(&mut s, "solid.box", cut_at(12.5, true));
    let name = s.model.state().bodies.first().unwrap().name.clone();
    let r = run(&mut s, "model.faces", json!({"body": name}));
    let areas: Vec<f64> = r["faces"].as_array().unwrap().iter().filter_map(|f| f["area"].as_f64()).collect();
    for want in [std::f64::consts::PI * (2500.0 - 156.25), std::f64::consts::PI * 2500.0] {
        assert!(areas.iter().any(|a| (a - want).abs() <= want * 1e-6), "a flat face of area {want}: {r}");
    }
    let curved: f64 = TAU * 50.0 * 12.5;
    let total: f64 = areas.iter().sum();
    let want = curved + std::f64::consts::PI * (2500.0 - 156.25) + std::f64::consts::PI * 2500.0;
    assert!((total - want).abs() <= want * 1e-6, "the faces add up to {want}: {r}");
}

/// #2666: extend a cylindrical strip around its circumference, rather than along its
/// axis or into a tangent run-off. The extra 5 mm of arc subtends 0.5 rad at radius 10.
#[test]
fn natural_extension_around_a_cylinder_preserves_its_radius_and_height() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
    let a = 10.0 / 2.0_f64.sqrt();
    run(&mut s, "sketch.arc.three_point", json!({"start": [10, 0], "end": [0, 10], "through": [a, a]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Arc", "curves": ["a1"], "distance": 20, "body_name": "Strip"}));
    run(&mut s, "surface.extend", json!({"body": "Strip", "edges": [[0, 10, 10]], "distance": 5, "mode": "natural"}));
    let r = run(&mut s, "inspect.measure", json!({}));
    let b = &r["bodies"][0];
    assert_eq!(r["body_count"], 1, "{r}");
    assert_eq!(b["closed"], false, "{r}");
    assert_eq!(b["face_types"]["cylinder"], 1, "{r}");
    assert!(close(&b["area_mm2"], (10.0 * TAU / 4.0 + 5.0) * 20.0, 1e-5), "{r}");
    assert!(close(&b["bbox"]["min"][0], -10.0 * 0.5_f64.det_sin(), 1e-6), "{r}");
    assert!(close(&b["bbox"]["min"][2], 0.0, 1e-6), "{r}");
    assert!(close(&b["bbox"]["max"][2], 20.0, 1e-6), "{r}");
    let face = face_of(&s, |f| matches!(f, solidcraft_kernel::FaceSurface::Cylinder { radius, .. } if (radius - 10.0).abs() < 1e-6));
    let r = measure(&mut s, vec![face]);
    assert!(close(&r["items"][0]["radius"], 10.0, 1e-6), "{r}");
}

/// The area and centre of the curved faces of the only body, as measured and over their trims.
fn curved_faces(s: &Session) -> Vec<[(f64, [f64; 3]); 2]> {
    let state = s.model.state();
    let body = &state.bodies.first().unwrap().body;
    (0..body.face_count())
        .filter(|&f| body.planar_face(f).is_none())
        .map(|f| {
            [body.face_centroid(f), body.face_centroid_over_trims(f)].map(|found| found.unwrap().map(|(area, c)| (area, [c.x, c.y, c.z])).unwrap())
        })
        .collect()
}

/// The integral of `f` from `a` to `b`, by Simpson's rule over 20,000 steps.
fn integral(f: impl Fn(f64) -> f64, a: f64, b: f64) -> f64 {
    let h = (b - a) / 20_000.0;
    let at = |i: i32| f(a + h * f64::from(i));
    let inner: f64 = (1..20_000).map(|i| at(i) * if i % 2 == 1 { 4.0 } else { 2.0 }).sum();
    h / 3.0 * (at(0) + inner + at(20_000))
}

/// #40552: a ball of radius 6 cut by a plane that leans every way, 2 from its middle: the zone is
/// 2 pi R x 8 and the disk pi (36 - 4). SolidCraft 0.72.0 measured 1.25e-5 mm² more, over the trim
/// fitted to the cut's circle. The body's area and the face's are both right now.
#[test]
fn a_ball_cut_by_a_leaning_plane_has_its_zones_area() {
    let mut s = crate::session();
    let (x, y) = (0.3_f64, 0.5_f64);
    let z = (1.0 - x * x - y * y).sqrt();
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 6, "body_name": "Ball"}));
    let plane = json!({"origin": [2.0 * x, 2.0 * y, 2.0 * z], "normal": [x, y, z]});
    run(&mut s, "solid.split_body", json!({"body": "Ball", "trim_planes": [plane], "trim_piece": {"sides": [false]}}));
    let (zone, disk) = (TAU * 6.0 * 8.0, TAU * 16.0);
    let faces = curved_faces(&s);
    let [[(area, centre), _]] = faces[..] else { panic!("{faces:?}") };
    assert!((area - zone).abs() < 1e-7, "{area} for {zone}");
    // even along its axis from -6 to 2
    let off = [centre[0] + 2.0 * x, centre[1] + 2.0 * y, centre[2] + 2.0 * z];
    assert!(off.iter().all(|d| d.abs() < 1e-6), "{centre:?}");
    let r = run(&mut s, "inspect.measure", json!({}));
    assert!(close(&r["bodies"][0]["area_mm2"], zone + disk, 1e-7), "{r}");
}

/// #40552: a pin of radius 5 with a hole of radius 3 across it. The edges where the two cylinders meet
/// are fitted curves, up to 4e-6 off both, so they are no truer than the trims: the two faces keep the
/// numbers of 0.72.0, to the bit, which are within 3e-5 of the integrals.
#[test]
fn a_hole_across_a_pin_keeps_its_faces_areas() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 5, "height": 20, "body_name": "Pin"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [-20, 0, 10], "axis": [1, 0, 0], "radius": 3, "height": 40, "operation": "cut", "targets": ["Pin"]}),
    );
    let half = |t: f64| (25.0 - 9.0 * t.det_sin() * t.det_sin()).sqrt();
    let mouth = integral(|t| 2.0 * 3.0 * t.det_cos() * 5.0 / half(t) * 3.0 * t.det_cos(), -TAU / 4.0, TAU / 4.0);
    let mut want = [TAU * 5.0 * 20.0 - 2.0 * mouth, integral(|t| 2.0 * half(t) * 3.0, 0.0, TAU)];
    want.sort_by(f64::total_cmp);
    let mut faces = curved_faces(&s);
    faces.sort_by(|a, b| a[0].0.total_cmp(&b[0].0));
    assert_eq!(faces.len(), 2);
    for ([(area, centre), over_trims], want) in faces.into_iter().zip(want) {
        assert!((area - want).abs() < 3e-5, "{area} for {want}");
        assert_eq!((area.to_bits(), centre), (over_trims.0.to_bits(), over_trims.1));
    }
}

/// #40552: a round of 3 along a bar's top edge cut off by a plane that leans both ways across it:
/// at the angle t of the round the cut is at x = 10 - 0.7 (3 - 3 cos t) - 0.4 (7 + 3 sin t), so the round is
/// 3 (5.1 pi / 2 + 2.1 - 1.2). Right in 0.72.0, and still.
#[test]
fn a_round_cut_off_at_a_slant_has_its_area() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 10, "height": 10, "body_name": "Bar"}));
    run(&mut s, "solid.fillet", json!({"body": "Bar", "edges": [[10, 0, 10]], "radius": 3}));
    let plane = json!({"origin": [10, 0, 0], "normal": [1, 0.7, 0.4]});
    run(&mut s, "solid.split_body", json!({"body": "Bar", "trim_planes": [plane], "trim_piece": {"sides": [false]}}));
    let faces = curved_faces(&s);
    let [[(area, _), _]] = faces[..] else { panic!("{faces:?}") };
    let want = 3.0 * (5.1 * TAU / 4.0 + 2.1 - 1.2);
    assert!((area - want).abs() < 1e-8, "{area} for {want}");
}
