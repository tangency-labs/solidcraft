//! Shells of lofts between a circle and a square, rectangle or hexagon, with one or both ends
//! open.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::Vec3Geom;

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// A section of the loft, centred on the Z axis.
enum Section {
    Circle(f64),
    Rectangle(f64, f64),
    /// A regular polygon with this many corners, at this distance from the axis.
    Polygon(usize, f64),
}
use Section::{Circle, Polygon, Rectangle};

fn sketch(s: &mut Session, section: &Section, z: f64) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    let mut points = match *section {
        Circle(r) => {
            run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
            run(s, "sketch.finish", json!({}));
            return;
        }
        Rectangle(x, y) => vec![[-x, -y], [x, -y], [x, y], [-x, y]],
        Polygon(n, r) => (0..n)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / n as f64;
                [r * a.det_cos(), r * a.det_sin()]
            })
            .collect(),
    };
    points.push(points[0]);
    run(s, "sketch.line", json!({"points": points}));
    run(s, "sketch.finish", json!({}));
}

/// #36869: these walls build in 0.69.0, with these volumes. The insides of two neighbouring
/// sides touch at a point near the open end, where the curves along which they meet cross. A
/// curve that ran through that point came out as two halves pointing different ways there, so
/// they were not joined into the one edge the wall needs, and the shell was refused.
#[test]
fn lofts_between_a_circle_and_a_polygon_shell_to_the_volumes_of_0_69_0() {
    shells_to(&[
        (Circle(10.0), Rectangle(8.0, 8.0), 8.0, 2.0, true, 901.3672),
        (Rectangle(10.0, 10.0), Circle(5.0), 20.0, 2.0, true, 1978.8586),
        (Rectangle(10.0, 6.0), Circle(8.0), 8.0, 2.0, true, 803.6189),
        (Polygon(6, 10.0), Circle(5.0), 20.0, 2.0, true, 1578.6656),
        (Polygon(6, 10.0), Circle(5.0), 20.0, 0.5, false, 559.5364),
    ]);
}

/// #13701: a 40 mm square lofted over 40 mm to a circle of radius 10, shelled to 0.5 mm with the
/// circle open. It was refused once ("Bad CurveCusp").
///
/// The volume is a quadrature without the kernel. Each side of the loft is ruled from a side of
/// the square to a rational quarter circle, and the inside of the wall is that surface moved in by
/// 0.5 along its normals, up to the planes through the axis and the square's corners. The rulings run
/// on past the circle, by up to 0.5 % of their length, so that the inside reaches z = 40. The hollow is the
/// integral of its r^2 / 2 round the axis and over z from 0.5 to 40, 32076.164866 mm3 with 20, 40
/// and 80 Gauss points each way, and the loft 35080.725116. The kernel fits the inside by splines and
/// comes out 0.0005 mm3 above this. The bound, 0.002 mm3, is a mean of 5e-7 mm of wall over the
/// 4340 mm2 of the four inner sides.
///
/// Faces: four sides outside and four inside, two floors and the rim.
#[test]
fn a_square_lofted_to_a_circle_shells_thin_to_its_quadrature() {
    let mut s = crate::session();
    sketch(&mut s, &Rectangle(20.0, 20.0), 0.0);
    sketch(&mut s, &Circle(10.0), 40.0);
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}]}));
    run(&mut s, "solid.shell", json!({"faces": [[0, 0, 40]], "thickness": 0.5}));
    let said = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(said["bodies"].as_array().unwrap().len(), 1, "{said}");
    let body = &said["bodies"][0];
    let got = body["volume_mm3"].as_f64().unwrap();
    let want = 35080.725116 - 32076.164866;
    assert!((got - want).abs() < 0.002, "{got} mm³, not {want}");
    assert_eq!(body["closed"], Value::Bool(true), "{said}");
    assert_eq!([&body["faces"], &body["edges"], &body["vertices"]], [&json!(11), &json!(24), &json!(16)], "{said}");
    let valid = solidcraft_kernel::validity(&s.model.state().bodies[0].body);
    assert!(valid.ok(), "{valid:?}");
}

/// Walls 0.69.0 refused: here the halves pointing different ways are the ones that build, so
/// what #36869 needs may not be asked of every shell.
#[test]
fn a_loft_from_an_octagon_to_a_circle_still_shells() {
    shells_to(&[(Polygon(8, 10.0), Circle(9.0), 25.0, 0.4, false, 677.2039), (Polygon(8, 10.0), Circle(8.6), 25.0, 0.36, false, 600.369)]);
}

/// 0.69.0 and 0.71.0 build this wall, with this volume. The quick try leaves a gap open at a corner
/// between two sides, and the full try after it closes it (#38609, #39354).
#[test]
fn a_wall_whose_corner_only_the_full_try_closes_shells() {
    solidcraft_kernel::rigor::following_designs(|| {
        shells_to(&[(Polygon(6, 10.0), Circle(5.0), 8.0, 2.0, true, 678.6997)]);
    });
}

/// Shells the loft from the first section to the second, `height` above it, to a wall inside it,
/// open at the top and, where asked, at the bottom, and compares the volume.
fn shells_to(cases: &[(Section, Section, f64, f64, bool, f64)]) {
    for (n, (low, high, height, wall, both, want)) in cases.iter().enumerate() {
        let mut s = crate::session();
        sketch(&mut s, low, 0.0);
        sketch(&mut s, high, *height);
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}]}));
        let mut faces = vec![[0.0, 0.0, *height]];
        if *both {
            faces.push([0.0; 3]);
        }
        run(&mut s, "solid.shell", json!({"faces": faces, "thickness": wall}));
        let said = run(&mut s, "inspect.measure", json!({}));
        let got = said["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 2e-4, "case {n}: {got} mm³, not {want}");
    }
}

/// #41868: a loft from a circle through a heptagon to a circle, open at the bottom. 0.73.0 builds these
/// walls, with these volumes; 0.74.0 refused them all. The insides of two neighbouring sides cross in two
/// curves that meet, and the march along one took that point for a jump onto the other (#38652): it came
/// to it in ever smaller steps, and the many points it left there bent the curve.
#[test]
fn a_loft_through_a_heptagon_shells_to_the_volumes_of_0_73_0() {
    for (wall, want) in [(0.5, 414.816_554), (0.8, 629.195_062), (0.96, 733.596_465), (1.0, 758.651_583)] {
        let mut s = crate::session();
        let at = |z: f64| json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}});
        run(&mut s, "sketch.create", at(0.0));
        run(&mut s, "sketch.circle.center", json!({"center": [0, -0.5], "radius": 8}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", at(14.5));
        let corners = [[4.5, 0.0], [2.6, 3.5], [-0.6, 4.2], [-2.9, 1.3], [-4.1, -1.9], [-0.6, -2.8], [2.4, -3.1]];
        run(&mut s, "sketch.line", json!({"points": corners, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", at(22.0));
        run(&mut s, "sketch.circle.center", json!({"center": [-2, 0.2], "radius": 6.8}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}, {"sketch": "Sketch3"}]}));
        run(&mut s, "solid.shell", json!({"faces": [[0.1, 0.1, 0]], "thickness": wall}));
        let said = run(&mut s, "inspect.measure", json!({}));
        let body = &said["bodies"][0];
        let got = body["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 2e-4, "{wall} mm: {got} mm³, not {want}");
        assert_eq!(body["faces"], 17, "{wall} mm");
    }
}

/// #41868: shells 0.74.0 builds, with these volumes, that are refused where the march goes on over the
/// points where two curves meet: it does so only in a second try, so they build as they did. At the last
/// one 0.73.0's volumes for walls of 0.98, 1.0008 and 1.02 mm (478.220_819, 486.561_945 and 494.199_285)
/// lie on one curve: 401.0 mm³ a millimetre between the first two and 397.8 between the others. The
/// volumes here are 0.74.0's with "Certify geometry" on, as a test runs: with it off, as in the
/// numbers above, 0.74.0's last volume is 0.000_025 more.
#[test]
fn lofts_that_shell_with_the_march_turned_aside_still_do() {
    let cases = [
        (
            (json!([9.7208, 3.3628]), 149.7983),
            (
                264.4461,
                json!([[78.6921, 0.9541], [42.052, 93.8702], [-38.0701, 64.8225], [-73.2376, -3.784], [-54.8056, -88.9277], [61.7562, -69.7222]]),
            ),
            (387.485, (json!([6.8824, -19.5486]), 126.7052)),
            14.2458,
            3_979_775.607_114,
            15,
        ),
        (
            (json!([19.5061, 8.4407]), 117.5552),
            (
                153.1984,
                json!([
                    [96.7346, 5.8247],
                    [64.2872, 48.4256],
                    [6.1178, 86.3771],
                    [-65.8205, 60.5088],
                    [-89.7727, -4.0286],
                    [-53.8897, -45.8768],
                    [-4.8876, -100.7329],
                    [54.403, -68.7184]
                ]),
            ),
            (239.259, (json!([-14.5533, 1.5096]), 85.5134)),
            9.9427,
            1_539_682.167_912,
            19,
        ),
        (
            (json!([0.118, -0.2086]), 7.343),
            (
                10.1043,
                json!([
                    [4.5244, -0.2372],
                    [3.0088, 2.6991],
                    [0.2175, 3.6704],
                    [-2.6032, 3.6369],
                    [-3.5881, -0.275],
                    [-3.3396, -2.8753],
                    [0.1976, -5.154],
                    [3.0772, -2.6793]
                ]),
            ),
            (14.689, (json!([-0.7553, -0.8775]), 5.1758)),
            1.0008,
            486.561_920,
            19,
        ),
    ];
    for ((low, low_radius), (middle_at, middle), (high_at, (high, high_radius)), wall, want, faces) in cases {
        let mut s = crate::session();
        let at = |z: f64| json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}});
        run(&mut s, "sketch.create", at(0.0));
        run(&mut s, "sketch.circle.center", json!({"center": low, "radius": low_radius}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", at(middle_at));
        run(&mut s, "sketch.line", json!({"points": middle, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", at(high_at));
        run(&mut s, "sketch.circle.center", json!({"center": high, "radius": high_radius}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}, {"sketch": "Sketch3"}]}));
        run(&mut s, "solid.shell", json!({"faces": [[0.1, 0.1, 0]], "thickness": wall}));
        let said = run(&mut s, "inspect.measure", json!({}));
        let body = &said["bodies"][0];
        let got = body["volume_mm3"].as_f64().unwrap();
        assert!((got / want - 1.0).abs() < 1e-8, "{wall} mm: {got} mm³, not {want}");
        assert_eq!(body["faces"], faces, "{wall} mm");
    }
}

/// #39719: a pipe that winds 320 degrees round the Z axis through nine circles, radius 8 to 18,
/// with both ends open. The inside of the wall is cut by the plane of an end in a curve that runs
/// once round and meets itself at a corner of the pipe, with a scrap 3e-4 long beside it there. The
/// whole curve was given up for that scrap and the shell refused. 0.69.0 builds this wall, with this
/// volume.
#[test]
fn a_spiral_pipe_shells_where_its_end_cut_meets_a_corner() {
    let mut s = crate::session();
    let mut ends = Vec::new();
    let mut sections = Vec::new();
    for k in 0..9 {
        let angle = f64::from(20 + 40 * k).to_radians();
        let (x, y) = (angle.det_cos(), angle.det_sin());
        let r = 8.0 + 10.0 * f64::from(k) / 8.0;
        let centre = [(46.0 + r) * x, (46.0 + r) * y, 0.0];
        if k == 0 || k == 8 {
            ends.push(centre);
        }
        run(&mut s, "sketch.create", json!({"plane": {"origin": centre, "x_dir": [x, y, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
        run(&mut s, "sketch.finish", json!({}));
        sections.push(json!({"sketch": format!("Sketch{}", k + 1)}));
    }
    run(&mut s, "solid.loft", json!({"sections": sections}));
    run(&mut s, "solid.shell", json!({"faces": ends, "thickness": 1.9}));
    let said = run(&mut s, "inspect.measure", json!({}));
    let got = said["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!((got - 48019.1).abs() < 0.1, "{got} mm³");
}

/// #38812: a 60 degree slice of a low cone, radius 100 at the bottom and 20 at the top, 5 high,
/// shelled inside with no opening. The inside of the cone wall is extended to its tip to meet the
/// slice's flat sides, and that tip came out a few 1e-12 mm wide or not by the wall's last digits:
/// of these walls, 1.1, 1.24 and 1.98 mm built and the others were refused.
///
/// The hollow is, at each height, the part of a disc in the wedge that the two flat sides make,
/// each moved in by the wall: two sectors, less the triangles to the wedge's own tip.
#[test]
fn a_slice_of_a_low_cone_shells_at_every_wall() {
    let (low, high, height, half) = (100.0, 20.0, 5.0, std::f64::consts::PI / 6.0);
    let slope: f64 = height / (low - high);
    for t in [1.06, 1.1, 1.24, 1.25, 1.26, 1.44, 1.48, 1.64, 1.86, 1.98] {
        let area = |z: f64| {
            let r: f64 = low - (z + t * (1.0 + slope * slope).sqrt()) / slope;
            let angle = half - (t / r).det_asin();
            r * r * angle - t / half.det_sin() * r * angle.det_sin()
        };
        let steps = 2000;
        let step = (height - 2.0 * t) / f64::from(steps);
        let hollow: f64 =
            (0..=steps).map(|i| area(t + f64::from(i) * step) * if i == 0 || i == steps { 1.0 } else { f64::from(2 + 2 * (i % 2)) }).sum::<f64>()
                * step
                / 3.0;
        let want = half / 3.0 * height * (low * low + low * high + high * high) - hollow;
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [low, 0], [high, height], [0, height]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Sketch1", "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "angle": "60 deg"}));
        run(&mut s, "solid.shell", json!({"faces": [], "thickness": t, "direction": "inside"}));
        let said = run(&mut s, "inspect.measure", json!({}));
        let got = said["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 1e-6 * want, "{t} mm: {got} mm³, not {want}");
    }
}

/// `loft-shell-wall-refused-0.70.0.sc` was saved by the SolidCraft 0.70.0 release CLI: the first
/// loft above, its wall the parameter `wall`, built at 0.5 mm and then changed to 2 mm, which
/// 0.70.0 refused. Opened, the part is shown as saved, unshelled; the rebuild says it came out
/// differently, and Undo shows the wall.
#[test]
fn a_wall_refused_by_0_70_0_builds_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-shell-wall-refused-0.70.0.sc");
    let mut s = crate::session();
    let said = run(&mut s, "doc.open", json!({"path": path})).to_string();
    let volume = |s: &mut crate::Session| run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let unshelled = volume(&mut s);
    assert!((unshelled - 2285.1128).abs() < 2e-4, "{unshelled}");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let walled = volume(&mut s);
    assert!((walled - 901.3672).abs() < 2e-4, "{walled}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #38173: a 31.016 x 47.809 block, 10 long, lofted over 46.051 to a circle as wide as the block's
/// short side (radius 15.508), with a cylinder of that radius, 10 long, on its end, shelled 0.125
/// with no opening. The cylinder's seam ends 1.6e-14 mm beside the loft's end arc, and moving the
/// arc's vertex by that much was enough to have the wall refused.
///
/// The wall `t` inside a solid of area `A` holds `A t - t^2 (M + E) + t^3 c`, where `M` is the mean
/// curvature integrated over the faces and `E` sums `tan(a / 2)` along the edges that turn by `a`,
/// less along the hollow ones (the two strips beside an edge overlap in a kite of that area).
/// - `A` is the solid's own area, measured before the shell.
/// - `M` is pi 10 for the cylinder (1 / 2R over 2 pi R 10) and 64.162 for the loft's ruled walls.
/// - `E` is 2 (31.016 + 47.809) + 4 * 10 for the block's square edges, 2 pi R for the end's rim, and
///   99.611 for the edges of the loft: against the block, along its four corners, and, hollow,
///   against the cylinder.
/// - `c` is 1 for each corner of the block's end, pi for the rim's roundness and -0.207 for the
///   loft's Gaussian curvature. The corners at the loft's two ends are left out: `t^3` is 0.002.
///
/// The loft's three figures are quadratures over its rulings. The wall comes to 1319.363 mm3, and
/// a wall 1e-6 mm thicker would be 0.01 mm3 more.
#[test]
fn a_block_lofted_to_a_cylinder_as_wide_as_itself_shells_thin() {
    let (width, height, radius, t) = (31.016, 47.809, 15.508, 0.125);
    let pi = std::f64::consts::PI;
    let mut s = crate::session();
    let on = |s: &mut Session, x: f64, name: &str| {
        run(s, "sketch.create", json!({"plane": {"origin": [x, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": name}));
    };
    let measured = |s: &mut Session, what: &str| {
        let said = run(s, "inspect.measure", json!({}));
        assert_eq!(said["bodies"][0]["closed"], Value::Bool(true), "{said}");
        said["bodies"][0][what].as_f64().unwrap()
    };
    run(&mut s, "solid.box", json!({"corner": [-10, 0, 0], "length": 10, "width": width, "height": height, "operation": "new", "body_name": "A"}));
    on(&mut s, 0.0, "R");
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [width, height]}));
    run(&mut s, "sketch.finish", json!({}));
    on(&mut s, 46.051, "O");
    run(&mut s, "sketch.circle.center", json!({"center": [radius, 23.904], "radius": radius}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "R"}, {"sketch": "O"}], "operation": "join", "targets": ["A"]}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [46.051, radius, 23.904], "axis": [1, 0, 0], "radius": radius, "height": 10, "operation": "join", "targets": ["A"]}),
    );
    let area = measured(&mut s, "area_mm2");
    run(&mut s, "solid.shell", json!({"thickness": t, "faces": [], "body": "A"}));
    let got = measured(&mut s, "volume_mm3");
    let curved = 10.0 * pi + 64.162;
    let edges = 2.0 * (width + height) + 40.0 + 2.0 * pi * radius + 99.611;
    let want = area * t - t * t * (curved + edges) + t * t * t * (4.0 + pi - 0.207);
    assert!((got - want).abs() < 0.01, "{got} mm³, not {want}");
}

/// #40041: a closed shell of a block lofted to a rod builds at 0.434 and 0.7 mm as at the walls
/// beside them, as in 0.70.0 to 0.72.0. An end of a crossing curve turned in a way no release has
/// left a gap in one face's outline, and both walls were refused.
///
/// The volumes are those of the cubics through the shells at 0.42, 0.432, 0.436 and 0.44 mm
/// (2745.0559263, 2821.0562599, 2846.3599086, 2871.6486631) and at 0.65, 0.68, 0.72 and 0.75 mm
/// (4178.4630665, 4361.8238276, 4605.0166645, 4786.4466557); 0.72.0 gives 2833.7099465 and
/// 4483.6041336.
#[test]
fn a_block_lofted_to_a_rod_shells_at_the_walls_the_releases_build() {
    for (wall, want) in [(0.434, 2833.709946), (0.7, 4483.604129)] {
        let got = closed_shell_of_a_block_lofted_to_a_rod([12.58, 59.79, 16.153], 7.194, [19.001, 27.944], wall);
        assert!((got - want).abs() < 1e-4, "wall {wall}: {got} mm³, not {want}");
    }
}

/// #40041: a shell that builds only with the newer way to turn such ends and the rules for a
/// touching wall, which are tried for what the newer way is refused for and not for what the older
/// one is. 0.72.0 refuses it at this wall and at 2.3 and 2.45 mm.
///
/// The volume is that of the parabola through nothing at no wall and the shells at 2.3 and 2.45 mm
/// (17118.1767816 and 18079.460214), 18734.80 mm³. The part left out, the walls' third order, is
/// under 1 mm³ here; a wall 0.001 mm too thick all over would be 6 mm³.
#[test]
fn a_block_lofted_to_a_rod_shells_where_only_the_newer_turns_close_it() {
    let got = closed_shell_of_a_block_lofted_to_a_rod([5.26, 46.892, 28.387], 16.443, [24.65, 15.773], 2.554);
    assert!((got - 18734.8).abs() < 1.0, "{got} mm³");
}

/// The volume of the closed shell, its wall `wall`, of a block (length along X, width, height)
/// lofted from its face at X = 0 to a circle about the block's corner, `lengths[0]` away, and
/// carried on from there as a rod `lengths[1]` long.
fn closed_shell_of_a_block_lofted_to_a_rod(block: [f64; 3], radius: f64, lengths: [f64; 2], wall: f64) -> f64 {
    let ([length, width, height], [loft, rod]) = (block, lengths);
    let mut s = crate::session();
    run(
        &mut s,
        "solid.box",
        json!({"corner": [-length, 0, 0], "length": length, "width": width, "height": height, "operation": "new", "body_name": "S"}),
    );
    for (x, name) in [(0.0, "R"), (loft, "Q")] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [x, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": name}));
        if name == "R" {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [width, height]}));
        } else {
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}));
        }
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "R"}, {"sketch": "Q"}], "operation": "join", "targets": ["S"]}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [loft, 0, 0], "axis": [1, 0, 0], "radius": radius, "height": rod, "operation": "join", "targets": ["S"]}),
    );
    run(&mut s, "solid.shell", json!({"thickness": wall, "faces": [], "body": "S"}));
    let said = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(said["bodies"][0]["closed"], Value::Bool(true), "{said}");
    said["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// Two insides that nearly touch cross along two curves with the same ends, one of which is the
/// wall's edge. Along the other, this 0.3 mm wall is up to 0.363 mm thick and the solid 0.408 mm³
/// too large, with nothing else to show it: such a wall is refused or right, never that. The
/// right volume is that of the walls a little thinner and thicker, and 0.69.0's (670.3375) to
/// 2e-6 of it. The points are as they were found: rounded, they no longer show it.
#[test]
fn a_wall_never_follows_the_wrong_one_of_two_crossings() {
    let octagon = [
        [15.117591313417599, 0.0],
        [10.68975133292443, 10.689751332924429],
        [9.256854906397347e-16, 15.117591313417599],
        [-10.689751332924429, 10.68975133292443],
        [-15.117591313417599, 1.8513709812794694e-15],
        [-10.689751332924432, -10.689751332924429],
        [-2.777056471919204e-15, -15.117591313417599],
        [10.689751332924427, -10.689751332924432],
    ];
    let five = [
        [10.662933580779681, 0.0],
        [2.544280312305975, 7.830489631143211],
        [-7.087905085587127, 5.149664479144526],
        [-7.092999655529209, -5.1533659008693435],
        [2.5889537392478643, -7.967980301791472],
        [10.662933580779681, 0.0],
    ];
    let six = [
        [11.96234963616174, 0.0],
        [6.3174123342834, 10.942079135341146],
        [-5.850828820074923, 10.133932782758038],
        [-9.286527854064735, 1.1372716611673117e-15],
        [-5.678105617593595, -9.834767420414353],
        [5.442706098573508, -9.427043493394295],
        [11.96234963616174, 0.0],
    ];
    let mut s = crate::session();
    let on =
        |s: &mut Session, x: f64, z: f64| run(s, "sketch.create", json!({"plane": {"origin": [x, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    on(&mut s, 0.0, 0.0);
    run(&mut s, "sketch.line", json!({"points": octagon, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    on(&mut s, 0.0, 11.777118879906025);
    run(&mut s, "sketch.spline.fit_point", json!({"points": five}));
    run(&mut s, "sketch.finish", json!({}));
    on(&mut s, 2.817892100313278, 23.55423775981205);
    run(&mut s, "sketch.spline.fit_point", json!({"points": six}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}, {"sketch": "Sketch3"}]}));
    let made = s.execute("solid.shell", &json!({"faces": [[0.3, 0.1, 23.55423775981205]], "thickness": 0.3}));
    if made.is_ok() {
        let got = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((got - 670.3364).abs() < 0.01, "{got} mm³");
    }
}

/// #39719: a loft through three ellipses along three rails, its first end open. The inside of
/// the closed end cuts the wall in a ring; the wall's fitted seam curve is up to 2e-4 mm further
/// along the seam than the wall itself, so that ring started beside the end, never closed, and the
/// shell was refused at some walls (1.12, 1.14 and 1.28 mm) and built between them. The volumes are 0.69.0's.
#[test]
fn a_loft_along_rails_shells_where_its_seam_curve_runs_ahead() {
    let mut s = crate::session();
    let mut z = 0.0;
    for (major, minor, rise) in [(17.232, 15.9224, 36.453), (18.051, 12.7982, 49.231), (20.643, 11.8904, 0.0)] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [1077, -650, 2500.0 + z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [major, 0], "minor_radius": minor}));
        run(&mut s, "sketch.finish", json!({}));
        z += rise;
    }
    let mut rails = Vec::new();
    for (k, (x_dir, at)) in
        [([1, 0, 0], [17.232, 18.051, 20.643]), ([0, 1, 0], [15.922_368, 12.798_159, 11.890_368]), ([1, 0, 0], [-17.232, -18.051, -20.643])]
            .into_iter()
            .enumerate()
    {
        run(
            &mut s,
            "sketch.create",
            json!({"plane": {"origin": [1077, -650, 2500], "x_dir": x_dir, "y_dir": [0, 0, 1]}, "name": format!("Rail{k}")}),
        );
        let through = [[at[0], 0.0], [at[1], 36.453], [at[2], 85.684]];
        run(&mut s, "sketch.spline.fit_point", json!({"points": through}));
        run(&mut s, "sketch.finish", json!({}));
        rails.push(json!({"sketch": format!("Rail{k}"), "curves": ["s1"]}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}, {"sketch": "Sketch3"}], "rails": rails}));
    run(&mut s, "solid.shell", json!({"faces": [[1077, -650, 2500]], "thickness": 1.1, "name": "Shell"}));
    for (wall, want) in [(1.12, 10_002.65), (1.14, 10_172.89), (1.28, 11_356.42)] {
        run(&mut s, "timeline.edit", json!({"feature": "Shell", "set": {"thickness": wall}}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{wall}: {:?}", s.model.results);
        let said = run(&mut s, "inspect.measure", json!({}));
        let got = said["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 0.02, "{wall}: {got} mm³, not {want}");
    }
}

/// #39719: the spiral pipe again, radius 5 to 12, with a 1.75 mm wall. The ring its larger end's
/// plane cuts in the wall started 5e-4 mm beside that plane and never closed, so the wall was
/// refused while 1.74 and 1.76 mm built. The volume is 0.69.0's.
#[test]
fn a_narrow_spiral_pipe_shells_where_its_end_ring_started_beside_the_plane() {
    let mut s = crate::session();
    let mut ends = Vec::new();
    for k in 0..9 {
        let angle = f64::from(20 + 40 * k).to_radians();
        let (x, y) = (angle.det_cos(), angle.det_sin());
        let r = 5.0 + 7.0 * f64::from(k) / 8.0;
        let centre = [(46.0 + r) * x, (46.0 + r) * y, 0.0];
        run(&mut s, "sketch.create", json!({"plane": {"origin": centre, "x_dir": [x, y, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
        run(&mut s, "sketch.finish", json!({}));
        ends.push(centre);
    }
    let sections: Vec<_> = (1..=9).map(|k| json!({"sketch": format!("Sketch{k}")})).collect();
    run(&mut s, "solid.loft", json!({"sections": sections}));
    run(&mut s, "solid.shell", json!({"faces": [ends[0], ends[8]], "thickness": 1.75}));
    let said = run(&mut s, "inspect.measure", json!({}));
    let got = said["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!((got - 25_797.6).abs() < 0.05, "{got} mm³");
}

/// Regression for #40033: shelling a box whose variable-radius fillet is tangent to a cylindrical
/// hole at its lowest point used to stall inside procedural-blend spine extension because the
/// fillet's offset is an `OffsetSurface` wrapping a `ProceduralBlend`, which bypassed the
/// blend-as-net margin extension. With the net unwrap applied through enclosing offset surfaces,
/// the exact 1.68 mm shell refuses cleanly at the separated corner instead of hanging, and
/// thinner shells on the same part build valid closed solids.
#[test]
fn shell_on_hole_through_variable_fillet_lowest_point_finishes_cleanly() {
    let build_part = |smooth: bool| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 25, "operation": "new", "body_name": "A"}));
        run(
            &mut s,
            "solid.fillet",
            json!({"edges": [[0, 20.0, 25]], "radius": 2.5, "type": "variable", "radius2": 3.45, "start": [0, 0, 25], "mid": [[0.61331, 2.48]], "smooth": smooth, "body": "A"}),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [6.170019642283769, 24.532400000000003, 16.03137168167801], "radius": 3.6900196422837697, "height": 13.968628318321988, "axis": [0, 0, 1], "operation": "cut", "targets": ["A"]}),
        );
        s
    };

    // Exact #40033 replay: finishes with a clear refusal instead of stalling.
    let mut s = build_part(false);
    let err = s.execute("solid.shell", &json!({"body": "A", "faces": [], "thickness": 1.68})).unwrap_err().to_string();
    assert!(err.contains("no longer meet"), "unexpected refusal: {err}");

    // Thinner shells on the exact same body (both piecewise-linear and smooth variable fillets)
    // build valid closed hollow solids with physically consistent wall volumes.
    for (smooth, thickness, want_vol) in [(false, 0.4, 3910.04), (true, 0.84, 8044.88)] {
        let mut s = build_part(smooth);
        run(&mut s, "solid.shell", json!({"body": "A", "faces": [], "thickness": thickness}));
        let m = run(&mut s, "inspect.measure", json!({}));
        let vol = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((vol - want_vol).abs() < 0.05, "smooth={smooth} t={thickness}: vol={vol} vs {want_vol}");
    }
}

/// Regression cases from PR #40352 review: shells on boxes with one or two variable/smooth
/// fillets and a cylindrical hole that built on main/0.72.0 must continue to build with the
/// same volume.
#[test]
fn variable_fillet_shells_keep_their_volumes() {
    let cases: &[(&str, f64, Value)] = &[
        (
            "two smooth rounds, hole at low point, 1.148 mm",
            7248.92,
            json!([
                ["solid.box", {"corner": [0, 0, 0], "length": 32.483, "width": 45.59, "height": 28.883, "operation": "new", "body_name": "P"}],
                ["solid.fillet", {"edges": [[0, 22.795, 28.883]], "radius": 2.369, "body": "P", "type": "variable", "radius2": 1.941, "start": [0, 0, 28.883], "mid": [[0.45, 1.724]], "smooth": true}],
                ["solid.fillet", {"edges": [[32.483, 22.795, 28.883]], "radius": 2.369, "body": "P", "type": "variable", "radius2": 1.941, "start": [32.483, 0, 28.883], "mid": [[0.45, 1.724]], "smooth": true}],
                ["solid.cylinder", {"base": [3.513, 20.371, 15.124], "radius": 1.572, "height": 18.759, "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]}],
                ["solid.shell", {"faces": [[16.2415, 0, 8.6649]], "thickness": 1.148, "body": "P"}],
            ]),
        ),
        (
            "one round, hole through it, 0.5 mm",
            2846.37,
            json!([
                ["solid.box", {"corner": [0, 0, 0], "length": 44.376, "width": 36.513, "height": 20.907, "operation": "new", "body_name": "P"}],
                ["solid.fillet", {"edges": [[0, 18.2565, 20.907]], "radius": 4.33, "body": "P", "type": "variable", "radius2": 1.24, "start": [0, 0, 20.907], "mid": [[0.45, 2.228]], "smooth": false}],
                ["solid.cylinder", {"base": [4.0018, 17.457, 11.495], "radius": 4.603, "height": 14.412, "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]}],
                ["solid.shell", {"faces": [[22.188, 0, 6.2721]], "thickness": 0.5, "body": "P"}],
            ]),
        ),
        (
            "two rounds, hole in top, open at foot, 0.5 mm",
            2006.92,
            json!([
                ["solid.box", {"corner": [0, 0, 0], "length": 66.272, "width": 20.63, "height": 14.721, "operation": "new", "body_name": "P"}],
                ["solid.fillet", {"edges": [[0, 10.315, 14.721]], "radius": 1.26, "body": "P", "type": "variable", "radius2": 1.788, "start": [0, 0, 14.721], "mid": [[0.45, 1.219]], "smooth": false}],
                ["solid.fillet", {"edges": [[66.272, 10.315, 14.721]], "radius": 1.26, "body": "P", "type": "variable", "radius2": 1.788, "start": [66.272, 0, 14.721], "mid": [[0.45, 1.219]], "smooth": false}],
                ["solid.cylinder", {"base": [33.136, 7.619, 4.312], "radius": 3.182, "height": 15.409, "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]}],
                ["solid.shell", {"faces": [[33.136, 10.315, 0]], "thickness": 0.5, "body": "P"}],
            ]),
        ),
        (
            "two rounds, hole in top, open at foot, 0.8 mm",
            4129.67,
            json!([
                ["solid.box", {"corner": [0, 0, 0], "length": 64.218, "width": 27.985, "height": 18.881, "operation": "new", "body_name": "P"}],
                ["solid.fillet", {"edges": [[0, 13.9925, 18.881]], "radius": 2.396, "body": "P", "type": "variable", "radius2": 3.783, "start": [0, 0, 18.881], "mid": [[0.45, 2.472]], "smooth": false}],
                ["solid.fillet", {"edges": [[64.218, 13.9925, 18.881]], "radius": 2.396, "body": "P", "type": "variable", "radius2": 3.783, "start": [64.218, 0, 18.881], "mid": [[0.45, 2.472]], "smooth": false}],
                ["solid.cylinder", {"base": [32.109, 15.237, 10.622], "radius": 2.516, "height": 13.259, "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]}],
                ["solid.shell", {"faces": [[32.109, 13.9925, 0]], "thickness": 0.8, "body": "P"}],
            ]),
        ),
        (
            "two rounds, hole at low point, 0.232 mm",
            1958.34,
            json!([
                ["solid.box", {"corner": [0, 0, 0], "length": 68.385, "width": 35.607, "height": 23.383, "operation": "new", "body_name": "P"}],
                ["solid.fillet", {"edges": [[0, 17.8035, 23.383]], "radius": 2.624, "body": "P", "type": "variable", "radius2": 3.489, "start": [0, 0, 23.383], "mid": [[0.45, 2.445]], "smooth": false}],
                ["solid.fillet", {"edges": [[68.385, 17.8035, 23.383]], "radius": 2.624, "body": "P", "type": "variable", "radius2": 3.489, "start": [68.385, 0, 23.383], "mid": [[0.45, 2.445]], "smooth": false}],
                ["solid.cylinder", {"base": [6.427, 13.479, 4.377], "radius": 3.803, "height": 24.006, "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]}],
                ["solid.shell", {"faces": [[34.1925, 0, 7.0149]], "thickness": 0.232, "body": "P"}],
            ]),
        ),
    ];

    for (label, want_vol, steps) in cases {
        let mut s = crate::session();
        for step in steps.as_array().unwrap() {
            let cmd = step[0].as_str().unwrap();
            let params = &step[1];
            s.execute(cmd, params).unwrap_or_else(|e| panic!("{label}: {cmd}: {e}"));
        }
        let m = run(&mut s, "inspect.measure", json!({}));
        let vol = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((vol - want_vol).abs() < 0.05, "{label}: vol={vol} vs {want_vol}");
    }
}

/// Every edge of the mesh lies between two triangles that run along it opposite ways, so the
/// mesh is closed (corners at one point are one, whatever face they belong to), and its volume.
fn closed_volume(mesh: &solidcraft_geom::Mesh) -> f64 {
    use std::collections::HashMap;
    let mut at: HashMap<[u64; 3], u32> = HashMap::new();
    let ids: Vec<u32> = mesh
        .positions
        .iter()
        .map(|p| {
            let next = at.len() as u32;
            // (adding 0.0 makes -0.0 and 0.0 one)
            *at.entry([p.x, p.y, p.z].map(|x| (x + 0.0).to_bits())).or_insert(next)
        })
        .collect();
    let mut sides: HashMap<(u32, u32), [u32; 2]> = HashMap::new();
    let mut volume = 0.0;
    for t in &mesh.triangles {
        let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
        volume += a.dot(b.cross(c)) / 6.0;
        let corners = t.map(|i| ids[i as usize]);
        for i in 0..3 {
            let (p, q) = (corners[i], corners[(i + 1) % 3]);
            if p == q {
                continue;
            }
            sides.entry((p.min(q), p.max(q))).or_default()[usize::from(p < q)] += 1;
        }
    }
    let open = sides.values().filter(|&&n| n != [1, 1]).count();
    assert_eq!(open, 0, "open sides of {}", sides.len());
    volume
}

/// #38068 (a loft) and #37992 (a shelled loft): straight edges of their flat ends run evenly in
/// their own parameter for most of their length only, and the trims there were even all along, up
/// to 0.057 mm off them. A mesh with a point on that part was refused. At a chord of 0.003 mm
/// both mesh, closed, and the mesh's volume is the body's to within the chord times the part's
/// area: no point of the mesh is farther than that from the part.
#[test]
fn lofts_with_straight_edges_of_uneven_pace_mesh_finely() {
    let loft = json!([
        ["sketch.create", {"plane": {"origin": [0, 0, 0.0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S0"}],
        ["sketch.line", {"points": [[6.43185697118575, 4.673017623614198], [-2.4567507522150027, 7.561101345035037], [-7.950212437941493, 9.736202214666526e-16], [-2.4567507522150045, -7.561101345035036], [6.431856971185749, -4.6730176236142]], "closed": true}],
        ["sketch.finish", {}],
        ["sketch.create", {"plane": {"origin": [0.8734609201372373, 0, 3.999114304750842], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S1"}],
        ["sketch.spline.fit_point", {"points": [[10.937751876388333, 0.0], [7.734158522730075, 5.998510917069334], [6.697441412643464e-16, 8.483175492962525], [-7.734158522730074, 5.998510917069335], [-10.937751876388333, 1.0388893714061827e-15], [-7.734158522730076, -5.998510917069334], [-2.0092324237930393e-15, -8.483175492962525], [7.734158522730072, -5.9985109170693365], [10.937751876388333, 0.0]]}],
        ["sketch.finish", {}],
        ["sketch.create", {"plane": {"origin": [2.0022827179581433, 0, 7.998228609501684], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S2"}],
        ["sketch.line", {"points": [[-4.130958430585417, -5.769451850102203], [4.130958430585417, -5.769451850102203]]}],
        ["sketch.arc.three_point", {"start": [4.130958430585417, -5.769451850102203], "through": [9.90041028068762, 0], "end": [4.130958430585417, 5.769451850102203]}],
        ["sketch.line", {"points": [[4.130958430585417, 5.769451850102203], [-4.130958430585417, 5.769451850102203]]}],
        ["sketch.arc.three_point", {"start": [-4.130958430585417, 5.769451850102203], "through": [-9.90041028068762, 0], "end": [-4.130958430585417, -5.769451850102203]}],
        ["sketch.finish", {}],
        ["solid.loft", {"sections": [{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}], "operation": "new", "body_name": "B"}],
    ]);
    let shelled = json!([
        ["sketch.create", {"plane": {"origin": [0, 0, 0.0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S0"}],
        ["sketch.line", {"points": [[15.883199579581529, 0.0], [-8.182233675512002, 14.172044445387833], [-8.610252162913465, -14.172044445387828]], "closed": true}],
        ["sketch.finish", {}],
        ["sketch.create", {"plane": {"origin": [0, 0, 5.697970891384353], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S1"}],
        ["sketch.spline.fit_point", {"points": [[7.976483711717655, 0.0], [5.640225722579596, 4.580379664673031], [4.884187623003012e-16, 6.47763504259853], [-5.640225722579595, 4.580379664673032], [-7.976483711717655, 7.932815020963019e-16], [-5.640225722579597, -4.580379664673031], [-1.4652562869009037e-15, -6.47763504259853], [5.640225722579594, -4.580379664673033], [7.976483711717655, 0.0]]}],
        ["sketch.finish", {}],
        ["sketch.create", {"plane": {"origin": [0, 0, 11.395941782768706], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S2"}],
        ["sketch.line", {"points": [[8.465194273290052e-16, 13.824711384839858], [-13.148081848451744, 4.272070760244331], [-8.125961469208724, -11.184426452664258], [8.125961469208718, -11.184426452664262], [13.148081848451746, 4.272070760244326]], "closed": true}],
        ["sketch.finish", {}],
        ["solid.loft", {"sections": [{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}], "operation": "new", "body_name": "B"}],
        ["solid.shell", {"faces": [[0.156, 0.12, 11.395941782768706], [0.156, 0.12, 0]], "thickness": 1.2133594873881626}],
    ]);
    for (name, steps) in [("#38068", loft), ("#37992", shelled)] {
        let mut s = crate::session();
        for step in steps.as_array().unwrap() {
            run(&mut s, step[0].as_str().unwrap(), step[1].clone());
        }
        let st = s.model.state();
        let body = &st.bodies.first().unwrap().body;
        let exact = solidcraft_kernel::measure(body).unwrap();
        let chord = 0.003;
        let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(chord)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let volume = closed_volume(&mesh);
        assert!((volume - exact.volume).abs() < chord * exact.area, "{name}: mesh {volume}, body {}", exact.volume);
    }
}
