//! Shells of a part with a smooth round of varying radius, which is one face since #39682: past the
//! edge's ends that face cannot always be carried on as the round it is (#40953).
//!
//! The volumes are those of SolidCraft 0.72.0, which built each round in strips and hollowed the
//! part. The last two are of parts that need none of this, and their volumes are worked out.

use super::*;

/// The volume of the hollowed part that `commands`, a list of names and parameters, make, the shell
/// last.
#[track_caller]
fn hollowed(commands: &str, want: f64) {
    let mut s = Session::default();
    let commands: Vec<(String, Value)> = serde_json::from_str(commands).unwrap();
    let mut solid = 0.0;
    for (name, params) in &commands {
        if name == "solid.shell" {
            solid = volume(&mut s);
        }
        s.execute(name, params).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    }
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-6, "{got} against {want}, of a solid of {solid}");
    assert!(got < solid, "{got} of a solid of {solid}");
}

/// A long thin wedge whose round is cut across its section by the wedge's tip, so the round
/// has no whole section there to carry on.
#[test]
fn a_round_trimmed_across_its_section_is_hollowed() {
    hollowed(
        r#"[["sketch.create", {"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "A"}], ["sketch.line", {"points": [[74.218, 0.0], [0.0, -9.67294729279677], [0.0, 0.0]]}], ["sketch.spline.fit_point", {"points": [[74.218, 0.0], [55.6635, -0.645544465479187], [37.109, 0.6898407223504744], [18.5545, 2.2580659422076477], [0.0, 0.0]]}], ["sketch.finish", {}], ["solid.extrude", {"sketch": "A", "profiles": "all", "distance": 19.309, "operation": "new", "body_name": "P"}], ["solid.fillet", {"edges": [[55.6635, -0.645544465479187, 19.309]], "radius": 10.184, "type": "variable", "radius2": 13.272, "smooth": true, "start": [74.218, 0.0, 19.309], "mid": [[0.5, 12.112]]}], ["solid.shell", {"faces": [[27.83175, -1.3227722327395934, 0]], "thickness": 0.6}]]"#,
        1467.80626,
    );
}

/// A radius of 7.4, 2.9 and 3.3 mm along the edge, which runs on past the edge's end down to
/// nothing: a ball of no radius rolls on no wall.
#[test]
fn a_round_whose_radius_falls_to_nothing_past_the_edge_is_hollowed() {
    hollowed(
        r#"[["sketch.create", {"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "A"}], ["sketch.line", {"points": [[46.13029219477137, 0.0], [46.13029219477137, -51.85027517987063], [0.0, -51.85027517987063], [0.0, 0.0]]}], ["sketch.spline.fit_point", {"points": [[46.13029219477137, 0.0], [35.85353344054889, -0.47006373413080565], [25.74290713018806, 3.2054678083066], [18.400632738678627, 5.015864650193409], [8.602854512535046, -2.784856371901101], [0.0, 0.0]]}], ["sketch.finish", {}], ["solid.extrude", {"sketch": "A", "profiles": "all", "distance": 21.88274035556632, "operation": "new", "body_name": "P"}], ["solid.fillet", {"edges": [[35.85353344054889, -0.47006373413080565, 21.88274035556632]], "radius": 7.425374901644574, "type": "variable", "radius2": 3.280042054301978, "start": [46.13029219477137, 0.0, 21.88274035556632], "smooth": true, "mid": [[0.5, 2.928092965905761]]}], ["solid.shell", {"faces": [[23.065146097385686, -25.925137589935314, 0]], "thickness": 0.6}]]"#,
        3928.63469,
    );
}

/// A radius of 4.5, 1.05 and 2.6 mm that comes down to 1.0075 on the way, under a wall of 1 mm: the
/// round inside the wall is 0.0075 mm there, and a hair of it left past its edge was a point.
#[test]
fn a_round_hardly_wider_than_the_wall_is_hollowed() {
    hollowed(
        r#"[["sketch.create", {"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "A"}], ["sketch.line", {"points": [[60.982545138351895, 0.0], [60.982545138351895, -52.60810675486544], [0.0, -52.60810675486544], [0.0, 0.0]]}], ["sketch.spline.fit_point", {"points": [[60.982545138351895, 0.0], [40.97591999527688, -0.13482024235543022], [21.94765645875695, 0.08296393336712618], [0.0, 0.0]]}], ["sketch.finish", {}], ["solid.extrude", {"sketch": "A", "profiles": "all", "distance": 13.133506945387362, "operation": "new", "body_name": "P"}], ["solid.fillet", {"edges": [[40.97591999527688, -0.13482024235543022, 13.133506945387362]], "radius": 4.459144361363184, "type": "variable", "radius2": 2.604410132720519, "start": [60.982545138351895, 0.0, 13.133506945387362], "smooth": true, "mid": [[0.5, 1.0530824290467582]]}], ["solid.shell", {"faces": [[30.491272569175948, -26.30405337743272, 0]], "thickness": 1.0}]]"#,
        5870.87403,
    );
}

/// A loft's round whose wall is cut along a trace that ends a hair short of its corner: the
/// last step's rounding alone turned the wall's outline more sharply than the check allows.
#[test]
fn a_wall_whose_trace_ends_in_a_step_shorter_than_the_tolerance_is_hollowed() {
    hollowed(
        r#"[["sketch.create", {"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "A"}], ["sketch.line", {"points": [[96.13179273688542, 0.0], [96.13179273688542, -58.65290858163087], [0.0, -58.65290858163087], [0.0, 0.0]]}], ["sketch.spline.fit_point", {"points": [[96.13179273688542, 0.0], [75.05269274391296, 6.646551240040187], [49.43053077186877, -2.2402800813937147], [22.51500328395576, -9.192261749082517], [0.0, 0.0]]}], ["sketch.finish", {}], ["sketch.create", {"plane": {"origin": [0, 0, 25.70926762442963], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "B"}], ["sketch.line", {"points": [[96.13179273688542, 0.0], [96.13179273688542, -51.4152021903506], [0.0, -51.4152021903506], [0.0, 0.0]]}], ["sketch.spline.fit_point", {"points": [[96.13179273688542, 0.0], [68.75877716273583, 9.345883153113432], [50.37335591336786, 11.340891498460563], [24.514557853869995, 11.407536105966289], [0.0, 0.0]]}], ["sketch.finish", {}], ["solid.loft", {"sections": [{"sketch": "A"}, {"sketch": "B"}], "body_name": "P"}], ["solid.fillet", {"edges": [[68.75877716273583, 9.345883153113432, 25.70926762442963]], "radius": 5.817462604330064, "type": "variable", "radius2": 1.101293159159216, "start": [96.13179273688542, 0.0, 25.70926762442963], "smooth": true, "mid": [[0.5, 6.609959180214414]]}], ["solid.shell", {"faces": [[48.06589636844271, -29.326454290815434, 0]], "thickness": 0.6}]]"#,
        7916.1413,
    );
}

/// A box with a round of 3.102, 3.113 and 3.119 mm and a closed wall. The hair of the round's offset
/// left past its edge is as thin all along, not a point: carried on, it left no hollow.
///
/// Of a box L x W x H the round takes (1 - pi / 4) times the integral of r(y)^2 over W, and of the
/// hollow, 0.729 smaller on each side, that of (r(y) - 0.729)^2 over W - 1.458: 24114.0124 less
/// 20224.1456 is 3889.8668.
#[test]
fn a_round_with_a_hair_thin_all_along_past_its_edge_is_hollowed() {
    hollowed(
        r#"[["solid.box", {"corner": [0, 0, 0], "length": 57.685, "width": 24.948, "height": 16.792, "operation": "new", "body_name": "P"}], ["solid.fillet", {"edges": [[0, 12.474, 16.792]], "radius": 3.102, "type": "variable", "radius2": 3.119, "start": [0, 0, 16.792], "mid": [[0.7145, 3.113]], "smooth": false, "body": "P"}], ["solid.shell", {"body": "P", "faces": [], "thickness": 0.729}]]"#,
        3889.8668,
    );
}

/// A post of radius 10 with a boss of 5 on its side, rounded by 4 where they meet and by 1.5 at the
/// post's ends, in a wall of 1 open at the boss. The hollow is the same part made 1 smaller: 9 and 4,
/// rounded by 5 and 0.5, out to the boss's end.
#[test]
fn a_rounded_post_with_a_boss_is_hollowed() {
    let post = |wall: f64| {
        format!(
            r#"["solid.cylinder", {{"base": [0, 0, {wall}], "axis": [0, 0, 1], "radius": {}, "height": {}, "body_name": "A"}}],
            ["solid.cylinder", {{"base": [0, 0, 10], "axis": [0, -1, 0], "radius": {}, "height": 20, "operation": "join", "targets": ["A"]}}],
            ["solid.fillet", {{"edges": [[0, {}, {}]], "radius": {}}}],
            ["solid.fillet", {{"edges": [[{x}, {y}, {}], [{x}, {y}, {wall}]], "radius": {}}}]"#,
            10.0 - wall,
            20.0 - 2.0 * wall,
            5.0 - wall,
            wall - 10.0,
            15.0 - wall,
            4.0 + wall,
            20.0 - wall,
            1.5 - wall,
            x = -0.8 * (10.0 - wall),
            y = 0.6 * (10.0 - wall),
        )
    };
    let made = |commands: &str| {
        let mut s = Session::default();
        for (name, params) in serde_json::from_str::<Vec<(String, Value)>>(&format!("[{commands}]")).unwrap() {
            s.execute(&name, &params).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        }
        volume(&mut s)
    };
    let want = made(&post(0.0)) - made(&post(1.0));
    assert!((want - 1877.2266).abs() < 0.01, "{want}");
    let shell = r#"["solid.shell", {"faces": [[0, -20, 10]], "thickness": 1}]"#;
    hollowed(&format!("[{}, {shell}]", post(0.0)), want);
}
