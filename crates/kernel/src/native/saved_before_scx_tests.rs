//! Bodies saved before scx whose shape opens with other edges than their record has: the shape
//! is kept, its history is not, and a record at odds with itself is still refused.
//!
//! The record is a flat sheet of 40 x 30 mm with one point marked at its middle (a vertex loop),
//! written out by hand. It has one face and four edges; scx holds the marked point as an edge of
//! no length, which has no index here. [`two_sheets`] is a record scx has to sew.

use serde_json::{Value, json};

use super::{SAVED_BEFORE_SCX, SavedBody, decode_saved_body};

/// `v` in the saved form: a tag byte and its payload, keys in ascending order.
fn write(v: &Value, out: &mut Vec<u8>) {
    let length = |n: usize, out: &mut Vec<u8>| out.extend(u32::try_from(n).unwrap().to_le_bytes());
    match v {
        Value::Null => out.push(0),
        Value::Bool(b) => out.push(if *b { 2 } else { 1 }),
        Value::Number(n) => match n.as_u64() {
            Some(n) => {
                out.push(4);
                out.extend(n.to_le_bytes());
            }
            None => {
                out.push(5);
                out.extend(n.as_f64().unwrap().to_le_bytes());
            }
        },
        Value::String(s) => {
            out.push(6);
            length(s.len(), out);
            out.extend(s.as_bytes());
        }
        Value::Array(items) => {
            out.push(7);
            length(items.len(), out);
            items.iter().for_each(|v| write(v, out));
        }
        Value::Object(entries) => {
            let mut entries: Vec<_> = entries.iter().collect();
            entries.sort_by_key(|(k, _)| k.as_str());
            out.push(8);
            length(entries.len(), out);
            for (k, v) in entries {
                length(k.len(), out);
                out.extend(k.as_bytes());
                write(v, out);
            }
        }
    }
}

/// The sheet's record; `marked`: with the point at its middle.
fn sheet(marked: bool) -> Value {
    let corners = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]];
    let at = |k: usize| corners[k % 4];
    let point = |p: [f64; 2]| json!([p[0], p[1], 0.0]);
    let edges: Vec<Value> = (0..4)
        .map(|k| {
            json!({"curve": {"kind": "line", "start": point(at(k)), "end": point(at(k + 1))}, "interval": [0.0, 1.0], "vertices": [k, (k + 1) % 4],
                   "tolerance": 1e-7, "uses": [{"face": 0, "loop": 0, "position": k, "upper": false}]})
        })
        .collect();
    let around: Vec<Value> = (0..4)
        .map(|k| json!({"edge": k, "forward": true, "pcurve": {"kind": "spline", "knots": [0.0, 0.0, 1.0, 1.0], "points": [at(k), at(k + 1)]}}))
        .collect();
    let mut loops = vec![json!({"kind": "edges", "edges": around})];
    let mut vertices: Vec<Value> = corners.iter().map(|p| json!({"point": point(*p), "tolerance": 1e-7})).collect();
    if marked {
        loops.push(json!({"kind": "vertex", "vertex": 4}));
        vertices.push(json!({"point": point([20.0, 15.0]), "tolerance": 1e-7}));
    }
    json!({"version": 4, "tolerance": 1e-7, "regions": [{"shells": [0], "void": false}],
           "shells": [{"kind": "faces", "faces": [{"face": 0, "forward": true}], "wires": []}],
           "faces": [{"surface": {"kind": "plane", "origin": [0.0, 0.0, 0.0], "u_axis": [1.0, 0.0, 0.0], "v_axis": [0.0, 1.0, 0.0]},
                      "domain": [[-50.0, 50.0], [-50.0, 50.0]], "loops": loops}],
           "edges": edges, "vertices": vertices})
}

/// Two flat sheets in one open shell, which the record lists in two regions, so scx sews them anew:
/// A, 40 x 30 at the origin, and B, 20 x 20, under the middle of A's bottom edge with an edge of its
/// own there, from x = 10 to 30. The record has 4 + 4 edges.
fn two_sheets() -> Value {
    let points = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0], [10.0, -20.0], [30.0, -20.0], [30.0, 0.0], [10.0, 0.0]];
    let point = |v: usize| json!([points[v][0], points[v][1], 0.0]);
    // Edges 0 to 3 run round A, 4 to 7 round B, each from the point of its own number.
    let next = |e: usize| if e % 4 == 3 { e - 3 } else { e + 1 };
    let faces: Vec<Value> = [0, 4]
        .into_iter()
        .map(|first| {
            let around: Vec<Value> = (first..first + 4)
                .map(|e| json!({"edge": e, "forward": true, "pcurve": {"kind": "spline", "knots": [0.0, 0.0, 1.0, 1.0], "points": [points[e], points[next(e)]]}}))
                .collect();
            json!({"surface": {"kind": "plane", "origin": [0.0, 0.0, 0.0], "u_axis": [1.0, 0.0, 0.0], "v_axis": [0.0, 1.0, 0.0]},
                   "domain": [[-100.0, 100.0], [-100.0, 100.0]], "loops": [{"kind": "edges", "edges": around}]})
        })
        .collect();
    let edges: Vec<Value> = (0..8)
        .map(|e| {
            json!({"curve": {"kind": "line", "start": point(e), "end": point(next(e))}, "interval": [0.0, 1.0], "vertices": [e, next(e)],
                   "tolerance": 1e-7, "uses": [{"face": e / 4, "loop": 0, "position": e % 4, "upper": false}]})
        })
        .collect();
    json!({"version": 4, "tolerance": 1e-7, "regions": [{"shells": [0], "void": false}, {"shells": [0], "void": true}],
           "shells": [{"kind": "faces", "faces": [{"face": 0, "forward": true}, {"face": 1, "forward": true}], "wires": []}],
           "faces": faces, "edges": edges, "vertices": (0..8).map(|v| json!({"point": point(v), "tolerance": 1e-7})).collect::<Vec<_>>()})
}

/// The sheet saved red all over and blue on its face, with a history of `edges` edges.
fn saved(marked: bool, edges: usize) -> Vec<u8> {
    saved_as(&sheet(marked), 1, edges)
}

/// `solid`, of `faces` faces, saved red all over and blue on its first face, with a history of
/// `edges` edges.
fn saved_as(solid: &Value, faces: usize, edges: usize) -> Vec<u8> {
    let kept = |k: usize| json!({"faces": [0], "origins": [{"kind": "edge", "operand": 0, "edge": k}]});
    let face = |f: usize| json!({"origins": [{"kind": "face", "operand": 0, "face": f}], "change": "kept"});
    let metadata = json!({"version": 1, "color": [1.0, 0.0, 0.0],
        "paint": {"opacity": 1.0, "faces": [{"face": 0, "color": [0.0, 0.0, 1.0], "opacity": 1.0}]},
        "boundaries": null, "face_sources": vec![Value::Null; faces],
        "history": {"operands": 1, "faces": (0..faces).map(face).collect::<Vec<_>>(), "edges": (0..edges).map(kept).collect::<Vec<_>>()},
        "preserve_boundaries": false});
    let mut out = SAVED_BEFORE_SCX.to_vec();
    write(&json!({"metadata": metadata, "runtime": {"size": 50.0, "coarse_missing": null}, "solid": solid}), &mut out);
    out
}

/// Opened with the edges its record has, a body keeps its history.
#[test]
fn a_body_that_opens_as_its_record_has_it_keeps_its_history() {
    let SavedBody { body, same_faces, whole, .. } = decode_saved_body(&saved(false, 4)).unwrap();
    assert!(same_faces && whole);
    assert_eq!((body.face_count(), body.edge_count()), (1, 4));
    assert_eq!(body.history().unwrap().edges.len(), 4);
}

/// A point marked on the sheet is an edge of no length to scx, which has no index and is not
/// counted: the four edges are the record's, and the history stays.
#[test]
fn a_marked_point_is_no_edge_and_the_history_stays() {
    let SavedBody { body, same_faces, whole, .. } = decode_saved_body(&saved(true, 4)).unwrap();
    assert!(same_faces && whole);
    assert_eq!((body.face_count(), body.edge_count()), (1, 4));
    assert_eq!(body.history().unwrap().edges.len(), 4);
}

/// Opened with one edge more, it keeps its shape and what is of its faces, not its history. Sewn, A's
/// bottom edge is cut where B begins and ends: three edges, the middle one shared with B's top, so
/// the record's 8 become 9.
///
/// Test change: the edge more was that of [`a_marked_point_is_no_edge_and_the_history_stays`], which
/// is no longer counted; this one is a real one.
#[test]
fn a_body_that_opens_with_another_edge_keeps_its_shape_without_its_history() {
    let SavedBody { body, same_faces, whole, .. } = decode_saved_body(&saved_as(&two_sheets(), 2, 8)).unwrap();
    assert!(same_faces && !whole, "{same_faces} {whole}, {} edges", body.edge_count());
    assert_eq!((body.face_count(), body.edge_count()), (2, 9));
    for (face, area) in [40.0 * 30.0, 20.0 * 20.0].into_iter().enumerate() {
        assert!((body.face_area(face).unwrap().unwrap() - area).abs() < 1e-9, "face {face}");
    }
    assert!(body.history().is_none());
    assert_eq!(body.color(), Some([1.0, 0.0, 0.0]));
    assert_eq!(body.paint().unwrap().faces.iter().map(|f| (f.face, f.color)).collect::<Vec<_>>(), [(0, [0.0, 0.0, 1.0])]);
}

/// A history that does not count its own record's edges is damage, whatever scx makes of the
/// shape: the marked point is an edge of its own to scx, and none of the record's four.
#[test]
fn a_history_that_does_not_fit_its_own_record_is_refused() {
    for (marked, edges) in [(true, 5), (true, 3), (false, 5)] {
        assert!(decode_saved_body(&saved(marked, edges)).is_err(), "marked: {marked}, {edges} edges");
    }
}
