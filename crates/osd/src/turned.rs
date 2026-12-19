use crate::{Mesh, bores::Circle};
use serde_json::{Value, json};
type P = [f64; 2];
fn sketch(id: usize, name: &str, origin: [f64; 3], y: [f64; 3], p: Vec<P>, curves: Vec<Value>) -> Value {
    let mut points = vec![json!({"id":"origin","fixed":true,"pos":[0,0]})];
    points.extend(p.iter().enumerate().map(|(i, pos)| json!({"id":format!("p{}",i+1),"fixed":true,"pos":pos})));
    json!({"id":id,"name":name,"component":1,"type":"sketch","suppressed":false,"plane":{"type":"custom","plane":{"origin":origin,"x_dir":[1,0,0],"y_dir":y}},
        "sketch":{"points":points,"counters":{"p":p.len(),"l":curves.len(),"a":curves.len()},"curves":curves,"constraints":[]}})
}
fn line(i: usize, a: usize, b: usize) -> Value {
    json!({"id":format!("l{i}"),"type":"line","a":a,"b":b,"construction":false})
}

pub fn recognize(mesh: &Mesh, arcs: &[Circle], name: &str) -> Option<Vec<Value>> {
    let crate::facets::turned::SlottedProfile { center, profile, slots, lo, hi } = crate::facets::turned::recognize(mesh, arcs)?;
    let mut out = revolution_features(center, profile, name);
    let mut points = Vec::new();
    let mut curves = Vec::new();
    for (i, s) in slots.into_iter().enumerate() {
        let n = points.len() + 1;
        points.extend(s);
        curves.push(json!({"id":format!("a{}",i+1),"type":"arc","a":n,"b":n+1,"c":n+4,"construction":false}));
        curves.extend([line(3 * i + 1, n + 1, n + 2), line(3 * i + 2, n + 2, n + 3), line(3 * i + 3, n + 3, n)]);
    }
    out.push(sketch(5, "Radial slot profiles", [0., 0., lo], [0., 1., 0.], points, curves));
    out.push(json!({"id":6,"component":1,"name":"Radial slots","type":"extrude","suppressed":false,"operation":"cut","participants":[name],
        "sketch":5,"profiles":{"type":"all"},"extent":{"distance":(hi-lo).to_string(),"direction":"positive","convention":"total_distance"}}));
    Some(out)
}

pub fn revolution_features(center: P, profile: Vec<P>, name: &str) -> Vec<Value> {
    let mut curves = Vec::new();
    for i in 0..profile.len() {
        curves.push(line(i + 1, i + 1, (i + 1) % profile.len() + 1));
    }
    vec![
        sketch(3, "Turning profile", [center[0], center[1], 0.], [0., 0., 1.], profile, curves),
        json!({"id":4,"component":1,"name":"Turned body","type":"revolve","suppressed":false,"body_names":[name],"operation":"new_body",
            "sketch":3,"axis":{"type":"sketch_axis","axis":"y"},"profiles":{"type":"all"},"angle":"360 deg","convention":"sketch_normal","join_profile_arcs":true}),
    ]
}
