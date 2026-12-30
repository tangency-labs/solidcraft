use super::*;
use cad_geom::det::DetMath;
use solidcraft_derive::json;
use solidcraft_kernel::api::record::Vec3;
use solidcraft_viewport::{Camera, StandardView};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn camera(view: StandardView) -> Camera {
    let mut c = Camera { target: Vec3::new(0., 0., 40.), fov: 0., distance: 300., ..Default::default() };
    c.set_view(view);
    c
}

/// A cup 60 across and 80 high with a 3 mm wall and floor.
fn cup() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 30, "height": 80, "body_name": "Cup"}));
    run(&mut s, "solid.cylinder", json!({"radius": 27, "height": 80, "base": [0, 0, 3], "operation": "cut", "targets": ["Cup"]}));
    s
}

fn export(s: &mut Session, view: StandardView, more: Value) -> Value {
    let mut p = json!({"camera": camera(view)});
    for (key, value) in more.as_object().unwrap() {
        p[key] = value.clone();
    }
    run(s, CMD, p)
}

/// The path data in the group `id`, in order.
fn paths(reply: &Value, id: &str) -> Vec<String> {
    let svg = reply["svg"].as_str().unwrap();
    let Some((_, group)) = svg.split_once(&format!("<g id=\"{id}\"")) else { return Vec::new() };
    let group = group.split_once("</g>").unwrap().0;
    group.split("<path d=\"").skip(1).map(|d| d.split_once('"').unwrap().0.to_string()).collect()
}

/// Each number in the path data.
fn numbers(d: &str) -> Vec<f64> {
    d.split(|c: char| c.is_ascii_alphabetic() || c == ' ').filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect()
}

/// From above the cup is its two rims, circles of radius 30 and 27 about one centre: two closed
/// paths of a few cubics, on a page of 60 with 5 of margin and half the 0.25 line on each side.
#[test]
fn round_edges_are_smooth_curves_at_their_size() {
    let mut s = cup();
    let reply = export(&mut s, StandardView::Top, json!({}));
    let edges = paths(&reply, "edges");
    assert_eq!((edges.len(), reply["edges"].as_u64()), (2, Some(2)), "{reply}");
    assert_eq!(reply["hidden"], 0);
    let mut radii = Vec::new();
    for d in &edges {
        assert!(d.ends_with('Z') && !d.contains(['L', 'A']), "{d}");
        assert!((4..=8).contains(&d.matches('C').count()), "{d}");
        // The points the curves start and end at lie on the circle about the page's middle.
        let numbers = numbers(d);
        let mut at: Vec<[f64; 2]> = numbers.chunks_exact(2).map(|p| [p[0], p[1]]).collect();
        let start = at.remove(0);
        for p in std::iter::once(&start).chain(at.iter().skip(2).step_by(3)) {
            radii.push((p[0] - 35.125).det_hypot(p[1] - 35.125));
        }
    }
    assert!(radii.iter().all(|r| (r - 30.0).abs() < 0.02 || (r - 27.0).abs() < 0.02), "{radii:?}");
    for key in ["width", "height"] {
        assert!((reply[key].as_f64().unwrap() - 70.25).abs() < 0.03, "{reply}");
    }
    let svg = reply["svg"].as_str().unwrap();
    assert!(svg.contains("mm\" height=\"") && !svg.contains("<rect"), "{svg}");
}

/// From the front the cup's sides are outlines of its round wall, 80 long and 60 apart; its rim
/// and foot are edges. The inside shows only when hidden lines are asked for, dashed.
#[test]
fn outlines_edges_and_hidden_lines_have_groups_of_their_own() {
    let mut s = cup();
    let shown = export(&mut s, StandardView::Front, json!({"margin": 0, "stroke_width": 0.5}));
    let sides = paths(&shown, "outlines");
    assert_eq!(sides.len(), 2, "{shown}");
    let mut across = Vec::new();
    for d in &sides {
        assert_eq!((d.matches('L').count(), d.matches('C').count()), (1, 0), "{d}");
        let [x0, y0, x1, y1] = numbers(d)[..] else { panic!("{d}") };
        assert!((x0 - x1).abs() < 1e-3 && ((y0 - y1).abs() - 80.0).abs() < 0.01, "{d}");
        across.push(x0);
    }
    assert!(((across[0] - across[1]).abs() - 60.0).abs() < 0.03, "{across:?}");
    assert!(!paths(&shown, "edges").is_empty() && paths(&shown, "hidden").is_empty());
    assert!((shown["height"].as_f64().unwrap() - 80.5).abs() < 0.01, "{shown}");

    let dashed = export(&mut s, StandardView::Front, json!({"hidden": "dashed"}));
    assert!(!paths(&dashed, "hidden").is_empty(), "{dashed}");
    assert_eq!(paths(&dashed, "hidden").len() as u64, dashed["hidden"].as_u64().unwrap());
    let svg = dashed["svg"].as_str().unwrap();
    assert!(svg.contains("<g id=\"hidden\"") && svg.contains("stroke-dasharray=\"3 1.5\""), "{svg}");
    assert!(svg.find("id=\"hidden\"") < svg.find("id=\"edges\""), "hidden lines lie under the others");
}

/// A shown sketch is drawn too, in a group of its own, each curve one path.
#[test]
fn shown_sketches_are_drawn() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "xy"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    let reply = export(&mut s, StandardView::Top, json!({}));
    let sketch = paths(&reply, "sketches");
    assert_eq!(sketch.len(), 1, "{reply}");
    assert!(sketch[0].contains('C') && sketch[0].ends_with('Z'), "{}", sketch[0]);
    assert!((reply["width"].as_f64().unwrap() - 30.25).abs() < 0.03, "{reply}");
}

/// The file is written under a name in any script; a refused call writes none.
#[test]
fn the_file_is_written_whole_and_refusals_say_why() {
    let dir = std::env::temp_dir().join(format!("solidcraft-view-svg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("비커.svg");
    let mut s = cup();
    let doc = s.doc.clone();
    let top = json!(camera(StandardView::Top));
    for (p, says) in [
        (json!({}), "camera is required"),
        (json!({"camera": top, "stroke_width": 0}), "stroke_width must be 0.01..10 mm"),
        (json!({"camera": top, "margin": -1}), "margin must be 0..1000 mm"),
        (json!({"camera": top, "hidden": "solid"}), "hidden must be omit or dashed"),
    ] {
        let mut p = p;
        p["path"] = json!(path.to_string_lossy());
        let error = s.execute(CMD, &p).unwrap_err().to_string();
        assert!(error.contains(says) && error.contains(CMD), "{error}");
        assert!(!path.exists());
    }
    let reply = run(&mut s, CMD, json!({"camera": top, "path": path.to_string_lossy()}));
    assert!(reply.get("svg").is_none() && reply["path"] == json!(path.to_string_lossy()), "{reply}");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("<?xml") && text.trim_end().ends_with("</svg>"));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc), "the design is left as it was");
    let error = Session::default().execute(CMD, &json!({"camera": top})).unwrap_err().to_string();
    assert!(error.contains("no visible bodies or sketches to export"), "{error}");
}
