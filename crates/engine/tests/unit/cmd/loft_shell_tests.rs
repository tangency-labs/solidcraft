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

/// Walls 0.69.0 refused: here the halves pointing different ways are the ones that build, so
/// what #36869 needs may not be asked of every shell.
#[test]
fn a_loft_from_an_octagon_to_a_circle_still_shells() {
    shells_to(&[(Polygon(8, 10.0), Circle(9.0), 25.0, 0.4, false, 677.2039), (Polygon(8, 10.0), Circle(8.6), 25.0, 0.36, false, 600.369)]);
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
