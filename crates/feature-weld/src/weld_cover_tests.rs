//! A weld against made-up covers, and the sizes read off parts of known size.

use super::*;
use crate::weld::{WeldOtherSide, WeldPick};
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::{BoolOp, box_solid, cylinder, extrude_planar_regions};

/// A made-up cover: MAG fillets in PB on S355, 3 to 12 mm.
fn cover() -> Cover {
    Cover {
        processes: vec!["135".into()],
        weld_kinds: vec!["fillet".into()],
        positions: vec!["PB".into()],
        materials: vec!["S355".into()],
        thickness_mm: Some(Limits { min: Some(3.0), max: Some(12.0) }),
        ..Default::default()
    }
}

fn weld() -> WeldSettings {
    WeldSettings { weld_type: "fillet".into(), process: Some("135".into()), position: Some("PB".into()), ..Default::default() }
}

fn plate(name: &str, thickness: f64) -> Part {
    Part { name: name.into(), material: Some("S355".into()), thickness_mm: Some(thickness), outside_diameter_mm: None, plate: true }
}

/// The points of `on` that are not a plain fit, with how they stand.
fn told(points: &[Point]) -> Vec<(&'static str, Fit)> {
    points.iter().filter(|p| p.fit != Fit::Fits).map(|p| (p.on, p.fit)).collect()
}

#[test]
fn a_weld_fits_is_outside_or_is_not_checked_point_by_point() {
    // both ends of 3 to 12 are in it, and nothing is said of a pipe's range where there is none
    let parts = [plate("Web", 3.0), plate("Base", 12.0)];
    let points = cover().compare(&weld(), &parts);
    assert_eq!((points.len(), told(&points), worst(&points)), (5, vec![], Fit::Fits));
    assert_eq!(points[4].found, ["Web: 3 mm", "Base: 12 mm"]);
    let without: Vec<_> = points.iter().filter(|p| clause(p.on).is_none()).map(|p| p.on).collect();
    assert_eq!(without, ["weld_kinds"], "the standard asks for a sketch of the joint there");

    // one part outside is outside
    let points = cover().compare(&weld(), &[plate("Web", 3.0), plate("Base", 12.001)]);
    assert_eq!((told(&points), worst(&points)), (vec![("thickness_mm", Fit::Outside)], Fit::Outside));
    let other = WeldSettings { weld_type: "butt".into(), process: Some("111".into()), position: Some("PA".into()), ..Default::default() };
    let outside = ["processes", "weld_kinds", "positions"].map(|on| (on, Fit::Outside));
    assert_eq!(told(&cover().compare(&other, &parts)), outside);
    // the other side's own type counts where the weld is on both sides
    let own = Some(WeldOtherSide { weld_type: "butt".into(), ..Default::default() });
    let two = |both_sides| WeldSettings { both_sides, other_side: own.clone(), ..weld() };
    assert_eq!(told(&cover().compare(&two(true), &parts)), [("weld_kinds", Fit::Outside)]);
    assert!(told(&cover().compare(&two(false), &parts)).is_empty());

    // what the weld, a part or the document does not say is not checked
    let bare = WeldSettings { weld_type: "fillet".into(), ..Default::default() };
    let unknown = [Part { name: "Scan".into(), ..Default::default() }];
    let not = ["processes", "positions", "materials", "thickness_mm"].map(|on| (on, Fit::NotChecked));
    assert_eq!(told(&cover().compare(&bare, &unknown)), not);
    let points = Cover::default().compare(&weld(), &parts);
    assert!(points.len() == 5 && points.iter().all(|p| p.fit == Fit::NotChecked), "{points:?}");
    // a material by another name may be of the group; its own name in other letters is the same
    let of = |material: &str| Part { material: Some(material.into()), ..plate("Web", 5.0) };
    assert!(told(&cover().compare(&weld(), &[of("s355")])).is_empty());
    assert_eq!(told(&cover().compare(&weld(), &[of("S235")])), [("materials", Fit::NotChecked)]);
}

/// f038h: 8 / 25.4 = 0.31496 in, 12.7 mm half an inch, 8 mm 0.8 cm and 0.008 m; a size in a part's own name,
/// a part of no known size and the other points stay as they are.
#[test]
fn sizes_are_told_in_the_design_s_unit() {
    let parts = [plate("Bar: 12 mm", 8.0), plate("Base", 12.7), Part { name: "Scan: 5 mm".into(), ..Default::default() }];
    let points = cover().compare(&weld(), &parts);
    let sizes = |unit: &str, mm_per_unit: f64| points[4].clone().in_unit(unit, mm_per_unit).found;
    assert_eq!(sizes("mm", 1.0), ["Bar: 12 mm: 8 mm", "Base: 12.7 mm", "Scan: 5 mm"]);
    assert_eq!(sizes("in", 25.4), ["Bar: 12 mm: 0.315 in", "Base: 0.5 in", "Scan: 5 mm"]);
    assert_eq!(sizes("cm", 10.0), ["Bar: 12 mm: 0.8 cm", "Base: 1.27 cm", "Scan: 5 mm"]);
    assert_eq!(sizes("m", 1000.0), ["Bar: 12 mm: 0.008 m", "Base: 0.0127 m", "Scan: 5 mm"]);
    // a pipe's outside diameter: 25.4 mm is 1 in
    let pipe = Part { outside_diameter_mm: Some(25.4), ..plate("Pipe", 2.0) };
    assert_eq!(cover().compare(&weld(), &[pipe])[5].clone().in_unit("in", 25.4).found, ["Pipe: 1 in"]);
    assert_eq!(points[3].clone().in_unit("in", 25.4), points[3]);
}

#[test]
fn processes_are_compared_by_number_and_variant() {
    let fit = |covered: &[&str], process: &str| {
        let covered: Vec<String> = covered.iter().map(|p| (*p).to_owned()).collect();
        process_fit(&covered, process)
    };
    assert_eq!(fit(&["141", "135-D"], "135-D"), Fit::Fits);
    assert_eq!(fit(&["135"], "135-D"), Fit::NotChecked);
    assert_eq!(fit(&["135-D"], "135"), Fit::NotChecked);
    assert_eq!(fit(&["13"], "135"), Fit::NotChecked);
    assert_eq!(fit(&["136"], "135"), Fit::Outside);
    // a weld in two: each covered, both together, one of them not
    assert_eq!(fit(&["141", "111"], "141+111"), Fit::Fits);
    assert_eq!(fit(&["141+111"], "141+111"), Fit::Fits);
    assert_eq!(fit(&["141"], "141+111"), Fit::Outside);
    assert_eq!(fit(&["141+111"], "111"), Fit::NotChecked);
}

#[test]
fn a_pipe_s_range_is_its_outside_diameter() {
    let pipe = |across: f64| Part { outside_diameter_mm: Some(across), ..plate("Pipe", 6.0) };
    let ranged = Cover { outside_diameter_mm: Some(Limits { min: Some(60.0), max: None }), ..cover() };
    // the plate it stands on has no outside diameter and is not asked for one
    assert!(told(&ranged.compare(&weld(), &[pipe(88.0), plate("Base", 8.0)])).is_empty());
    assert_eq!(told(&ranged.compare(&weld(), &[pipe(48.0)])), [("outside_diameter_mm", Fit::Outside)]);
    // a pipe without a range, and a range without a pipe
    assert_eq!(told(&cover().compare(&weld(), &[pipe(88.0)])), [("outside_diameter_mm", Fit::NotChecked)]);
    assert_eq!(told(&ranged.compare(&weld(), &[plate("Base", 8.0)])), [("outside_diameter_mm", Fit::NotChecked)]);
}

fn body_box(lo: [f64; 3], hi: [f64; 3]) -> Body {
    box_solid(Vec3::from(lo), Vec3::from(hi)).unwrap()
}

fn less(body: &Body, tool: &Body) -> Body {
    solidcraft_kernel::boolean(body, tool, BoolOp::Cut).unwrap().unwrap()
}

/// A pipe about z, 300 long, `bore` and `outside` its radii.
fn round_pipe(outside: f64, bore: f64) -> Body {
    let round = |radius: f64, from: f64, to: f64| cylinder(Vec3::new(0.0, 0.0, from), Vec3::new(0.0, 0.0, 1.0), radius, to - from).unwrap();
    less(&round(outside, 0.0, 300.0), &round(bore, -10.0, 310.0))
}

/// `part` with its thickness where a weld with one face pick at `p` on it joins it.
fn joined(body: &Body, p: [f64; 3]) -> Option<f64> {
    let pick =
        WeldPick { point: None, edge: None, face: Some(p), body: Some("Part".into()), index: None, name: None, from_edges: None, source: None };
    let weld = WeldSettings { picks: [("line".to_owned(), vec![pick])].into(), ..weld() };
    Part::of("Part", body, None).at_joint(body, &weld).thickness_mm.map(|t| (t * 1e6).round() / 1e6)
}

#[test]
fn a_part_of_one_thickness_and_a_pipe_s_diameter_are_read_off_it() {
    let bar = |height: f64, radius: f64| cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), radius, height).unwrap();
    let shell = less(&round_pipe(200.0, 190.0), &body_box([0.0, -300.0, -10.0], [300.0, 300.0, 310.0]));
    for (what, body, thickness, across) in [
        ("a plate 42 x 40 x 8", body_box([0.0, 0.0, 0.0], [42.0, 40.0, 8.0]), 8.0, None),
        // walls 44 - 38 and 200 - 190
        ("a pipe 88 x 6", round_pipe(44.0, 38.0), 6.0, Some(88.0)),
        ("a pipe 400 x 10", round_pipe(200.0, 190.0), 10.0, Some(400.0)),
        ("half that pipe, a bent plate", shell, 10.0, None),
        ("a round bar of 20", bar(300.0, 10.0), 20.0, None),
        ("a round plug 40 across, 12 thick", bar(12.0, 20.0), 12.0, None),
    ] {
        let part = Part::of("Part", &body, None);
        assert!(part.thickness_mm.is_some_and(|t| (t - thickness).abs() < 1e-6), "{what}: {part:?}");
        assert_eq!(part.outside_diameter_mm.map(|d| (d * 1e6).round() / 1e6), across, "{what}: {part:?}");
    }
}

/// A plate, a bent plate (half a pipe) and an angle are known to be no hollow section; a pipe, a box section 100 x 100 x 6
/// and one of 200 x 50, whose largest sides lie 38 apart, long or cut off short, are not taken for plates. An HEB 200 without
/// its root radii has its flanges as its largest sides, 170 apart and open at one side of the web, and is no hollow section;
/// nor is a channel with flanges of 100 on a web of 60.
#[test]
fn a_hollow_section_is_not_taken_for_a_plate_w72() {
    let block = |lo, hi| body_box(lo, hi);
    let tube = |x: f64, z: f64| less(&block([0.0, 0.0, 0.0], [x, 300.0, z]), &block([6.0, -10.0, 6.0], [x - 6.0, 310.0, z - 6.0]));
    let half = less(&round_pipe(200.0, 190.0), &block([0.0, -300.0, -10.0], [300.0, 300.0, 310.0]));
    let whole = block([-100.0, 0.0, 0.0], [100.0, 1000.0, 200.0]);
    let right = less(&whole, &block([4.5, -10.0, 15.0], [110.0, 1010.0, 185.0]));
    let beam = less(&right, &block([-110.0, -10.0, 15.0], [-4.5, 1010.0, 185.0]));
    let angle = less(&block([0.0, 0.0, 0.0], [80.0, 300.0, 80.0]), &block([8.0, -10.0, 8.0], [90.0, 310.0, 90.0]));
    for (what, body, plate) in [
        ("a plate 100 x 300 x 8", block([0.0, 0.0, 0.0], [100.0, 300.0, 8.0]), true),
        ("half a pipe", half, true),
        ("an angle", angle, true),
        ("a pipe", round_pipe(44.0, 38.0), false),
        ("a box section", tube(100.0, 100.0), false),
        ("a flat one", tube(200.0, 50.0), false),
        ("a short piece of it", less(&block([0.0, 0.0, 0.0], [200.0, 60.0, 50.0]), &block([6.0, -10.0, 6.0], [194.0, 70.0, 44.0])), false),
        ("an HEB 200", beam, true),
        ("a channel", less(&block([0.0, 0.0, 0.0], [100.0, 300.0, 60.0]), &block([6.0, -10.0, 6.0], [110.0, 310.0, 54.0])), true),
    ] {
        let read = outside_diameter(&body).is_none() && crate::weld_build::part_size::has_no_wall_behind(&body);
        assert_eq!(read, plate, "{what}");
    }
}

/// An HEB 200 without its root radii, 1000 long along y: flanges 200 x 15, web 9.
#[test]
fn a_rolled_section_is_as_thick_as_what_is_welded() {
    let block = body_box([-100.0, 0.0, 0.0], [100.0, 1000.0, 200.0]);
    let side = |lo: f64, hi: f64| body_box([lo, -10.0, 15.0], [hi, 1010.0, 185.0]);
    let beam = less(&less(&block, &side(4.5, 110.0)), &side(-110.0, -4.5));
    assert_eq!(Part::of("Part", &beam, None).thickness_mm, None, "it has two");
    assert_eq!(joined(&beam, [60.0, 500.0, 200.0]), Some(15.0), "on the flange");
    assert_eq!(joined(&beam, [4.5, 500.0, 100.0]), Some(9.0), "on the web");
    assert_eq!(joined(&beam, [100.0, 500.0, 192.5]), Some(15.0), "on the flange's edge");
    // over the web the way through is 200 down the web, and at its sawn end web and flanges meet
    assert_eq!(joined(&beam, [0.0, 500.0, 200.0]), None);
    assert_eq!(joined(&beam, [0.0, 0.0, 100.0]), None);
    // told so, and never as a fit
    let part = Part::of("Part", &beam, Some("S355"));
    let points = cover().compare(&weld(), &[part]);
    assert_eq!(told(&points), [("thickness_mm", Fit::NotChecked)]);
}

/// A plate 20 thick whose end is bevelled at 45 degrees to nothing: picked on the bevel, on top, below it
/// near the root, and on its side it is 20 thick.
#[test]
fn a_bevelled_plate_is_as_thick_as_the_plate() {
    // (x, z): 100 along the bottom, 80 along the top, 60 wide
    let corners = [(0.0, 0.0), (100.0, 0.0), (80.0, 20.0), (0.0, 20.0)].map(|(x, y)| Vec2::new(x, y));
    let region = Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() };
    let plate = extrude_planar_regions(&Plane::XY, &[region], 0.0, 60.0).unwrap();
    for at in [[90.0, 10.0, 30.0], [40.0, 20.0, 30.0], [98.0, 0.0, 30.0], [40.0, 10.0, 0.0]] {
        assert_eq!(joined(&plate, at), Some(20.0), "{at:?}");
    }
}
