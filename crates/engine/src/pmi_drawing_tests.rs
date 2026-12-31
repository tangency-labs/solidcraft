use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::step::p21::{self, Exchange};
use solidcraft_kernel::api::step_export::CalloutEvidence;

use super::*;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

/// Exports `s` with `params`: the reply and the file's text.
fn export(s: &mut Session, mut params: Value) -> (Value, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Box.step");
    params["path"] = json!(path.to_string_lossy());
    let reply = run(s, "file.export_step", params);
    (reply, std::fs::read_to_string(&path).unwrap())
}

/// An 80 × 40 × 30 block with a ⌀12 and a ⌀8 bore along Y, and on a front plane datums A on the
/// bottom, B on an edge and C on the ⌀12, frames on a face, an edge and the ⌀12, the two sizes, a
/// distance and an angle: the session and the plane.
fn block() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    for (radius, x) in [(6, 40), (4, 65)] {
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": radius, "height": 42, "base": [x, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}),
        );
    }
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    for (edge, at, tolerance) in
        [([46, 0, 15], [60, 45], json!({"plus": 0.1, "minus": 0.05})), ([69, 0, 15], [80, 40], json!({"plus": 0.2, "minus": 0.2}))]
    {
        run(
            &mut s,
            "sketch.dimension",
            json!({"sketch": plane, "entities": [{"edge": edge, "body": "Box"}], "type": "diameter", "text_at": at, "tolerance": tolerance}),
        );
    }
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [0, 0, 15], "body": "Box"}, {"edge": [80, 0, 15], "body": "Box"}], "text_at": [40, -15]}),
    );
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [0, 0, 15], "body": "Box"}, {"edge": [40, 0, 0], "body": "Box"}], "type": "angle", "text_at": [10, 10], "tolerance": {"plus": 0.5, "minus": 0.25}}),
    );
    let bore = s.doc.annotations.planes[0].sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone();
    let datum =
        |s: &mut Session, controls: Value, at: [i32; 2]| run(s, "annotation.datum.add", json!({"plane": plane, "controls": controls, "at": at}));
    datum(&mut s, json!({"face": [40, 20, 0]}), [30, -20]);
    datum(&mut s, json!({"edge": {"edge": [20, 0, 30]}}), [20, 40]);
    datum(&mut s, json!({"dimension": bore}), [70, 55]);
    let frame = |s: &mut Session, controls: Value, at: [i32; 2], characteristic: &str, tolerance: f64, datums: Value| {
        let p =
            json!({"plane": plane, "controls": controls, "at": at, "characteristic": characteristic, "tolerance_mm": tolerance, "datums": datums});
        run(s, "annotation.frame.add", p)["id"].as_u64().unwrap()
    };
    frame(&mut s, json!({"face": [80, 20, 15]}), [95, 10], "perpendicularity", 0.1, json!([{"letters": "A"}]));
    frame(&mut s, json!({"edge": {"edge": [20, 0, 0]}}), [5, -30], "straightness", 0.01, json!([]));
    let position = frame(&mut s, json!({"dimension": bore}), [60, 52], "position", 0.3, json!([{"letters": "A"}, {"letters": "B"}]));
    run(&mut s, "annotation.frame.edit", json!({"frame": position, "set": {"diameter": true, "material": "maximum"}}));
    (s, plane)
}

fn follow(ex: &Exchange, id: u64) -> &p21::Entity {
    ex.get(id).unwrap_or_else(|| panic!("#{id} is not in the file"))
}

/// The number of a `…_MEASURE_WITH_UNIT` or a measure item.
fn measure(ex: &Exchange, id: u64) -> f64 {
    follow(ex, id).record("MEASURE_WITH_UNIT").map_or_else(|| follow(ex, id).params()[0].as_f64(), |r| r[0].as_f64()).unwrap()
}

/// The letter of the datum that record `id` is the feature of, in the words its drawing has.
fn datum_says(ex: &Exchange, id: u64) -> Option<Vec<String>> {
    if !["DATUM_FEATURE", "DIMENSIONAL_SIZE_WITH_DATUM_FEATURE"].contains(&follow(ex, id).name()) {
        return None;
    }
    let letter = ex.entities.values().filter(|e| e.name() == "SHAPE_ASPECT_RELATIONSHIP" && e.params()[2].as_ref_id() == Some(id)).find_map(|e| {
        let datum = follow(ex, e.params()[3].as_ref_id()?);
        datum.name().starts_with("DATUM").then(|| datum.params().last()?.as_str().map(str::to_owned))?
    });
    Some(vec![format!("DTM\\w{}", letter.unwrap())])
}

/// What the data of record `id` says, in the words its drawing has: read from the file's records
/// alone. None for a record that is not a tolerance or a dimension.
fn data_says(ex: &Exchange, id: u64) -> Option<Vec<String>> {
    let entity = follow(ex, id);
    if let Some(tolerance) = entity
        .record("GEOMETRIC_TOLERANCE")
        .or_else(|| (entity.name() != "PLUS_MINUS_TOLERANCE" && entity.name().ends_with("_TOLERANCE")).then(|| entity.params()))
    {
        return Some(vec![tolerance_text(measure(ex, tolerance[2].as_ref_id()?)).unwrap().0]);
    }
    if !["DIMENSIONAL_SIZE", "DIMENSIONAL_SIZE_WITH_DATUM_FEATURE", "DIMENSIONAL_LOCATION", "ANGULAR_LOCATION"].contains(&entity.name()) {
        return None;
    }
    let shown = |v: f64| tolerance_text(if entity.name() == "ANGULAR_LOCATION" { v.to_degrees() } else { v }.abs()).unwrap().0;
    let of = |kind: &str, at: usize| ex.entities.values().find(|e| e.name() == kind && e.params()[at].as_ref_id() == Some(id));
    let shape = follow(ex, of("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION", 0)?.params()[1].as_ref_id()?);
    let mut says = vec![shown(measure(ex, shape.params()[1].as_list()?[0].as_ref_id()?))];
    if let Some(limits) = of("PLUS_MINUS_TOLERANCE", 1) {
        let range = follow(ex, limits.params()[0].as_ref_id()?);
        says.extend(range.params().iter().map(|p| shown(measure(ex, p.as_ref_id().unwrap()))));
    }
    Some(says)
}

/// The numbers of `text`, as they are written.
fn numbers(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.')).filter(|n| !n.is_empty()).map(str::to_owned).collect()
}

/// Whether each datum, tolerance and dimension of `text` has one drawing of its own that says what
/// the record does: how many there are, or the first that has none or another's.
fn compared(text: &str) -> Result<usize, String> {
    let ex = p21::parse(text).unwrap();
    let readings: Vec<CalloutEvidence> = solidcraft_kernel::step_read_callout_text(text).unwrap();
    // A size that is a datum too is one record with two drawings: its letter's and its own.
    let mut records = BTreeMap::new();
    for id in ex.entities.keys() {
        records.extend(
            [(true, datum_says(&ex, *id)), (false, data_says(&ex, *id))].into_iter().filter_map(|(letter, says)| Some(((*id, letter), says?))),
        );
    }
    let count = records.len();
    for reading in &readings {
        let letter = reading.texts.first().is_some_and(|t| t.text.starts_with("DTM"));
        let says_it = |id: &u64| if letter { datum_says(&ex, *id) } else { data_says(&ex, *id) }.is_some();
        let shown: Vec<u64> = reading.semantic.iter().copied().filter(says_it).collect();
        let [record] = shown[..] else { return Err(format!("`{}` shows {} records", reading.name, shown.len())) };
        let says = records.remove(&(record, letter)).ok_or_else(|| format!("#{record} is drawn twice"))?;
        let [drawn] = &reading.texts[..] else { return Err(format!("`{}` has {} texts", reading.name, reading.texts.len())) };
        let same = if letter {
            drawn.text == says[0]
        } else {
            let mut drawn = numbers(&drawn.text);
            drawn.dedup();
            let mut says = says;
            // Equal limits are drawn once, as ±.
            says.dedup();
            let (mut a, mut b) = (drawn, says);
            a.sort();
            b.sort();
            a == b
        };
        if !same {
            return Err(format!("#{record} of `{}` is drawn as {}", reading.name, drawn.text));
        }
    }
    match records.keys().next() {
        Some((id, _)) => Err(format!("#{id} is not drawn")),
        None => Ok(count),
    }
}

/// #36564: every datum, frame and dimension is written as data and as a drawing linked to it, with
/// the same values, read back from the file alone. A changed value leaves nothing of the old one,
/// and a drawing linked to another record is told apart.
#[test]
fn every_annotation_is_written_as_data_and_as_a_drawing_that_says_the_same() {
    let (mut s, _) = block();
    let (reply, text) = export(&mut s, json!({"pmi": true}));
    let pmi = &reply["pmi"];
    assert!(pmi.get("not_written").is_none(), "{reply}");
    let written = |key: &str| pmi[key].as_u64().unwrap() as usize;
    assert_eq!((written("datums"), written("tolerances"), written("dimensions")), (3, 3, 4), "{reply}");
    assert_eq!((written("drawings"), written("linked")), (10, 10), "{reply}");
    assert_eq!(pmi["text_height_mm"], 1.8, "2.5 % of the 80 mm side is 2 mm");
    // The datum on the ⌀12 is part of the size's own record.
    let ex = p21::parse(&text).unwrap();
    let kinds: Vec<&str> = ex.entities.values().filter(|e| e.name().starts_with("DIMENSIONAL_SIZE")).map(|e| e.name()).collect();
    assert_eq!(kinds, ["DIMENSIONAL_SIZE_WITH_DATUM_FEATURE", "DIMENSIONAL_SIZE"], "{text}");

    let texts: Vec<String> = solidcraft_kernel::step_read_callout_text(&text).unwrap().into_iter().flat_map(|c| c.texts).map(|t| t.text).collect();
    assert_eq!(
        texts,
        [
            "DTM\\wA",
            "DTM\\wB",
            "DTM\\wC",
            "FCF\\w⟂\\w0.1\\wA",
            "FCF\\w⏤\\w0.01",
            "FCF\\w⌖\\w⌀0.3Ⓜ\\wA\\wB",
            "DIM\\w⌀12 +0.1/−0.05",
            "DIM\\w⌀8 ±0.2",
            "DIM\\w80",
            "DIM\\w90° +0.5°/−0.25°",
        ]
    );
    assert_eq!(compared(&text), Ok(10), "{text}");

    // It reads back into a design as before: no body and no line for what is only looked at.
    let read = solidcraft_kernel::step_import(&text).unwrap();
    assert!(read.warnings.is_empty(), "{:?}", read.warnings);
    assert_eq!(read.bodies.len(), 1);
    let data = solidcraft_kernel::step_read_pmi(&text, &read.bodies).unwrap();
    assert!(data.not_read.is_empty(), "{:?}", data.not_read);
    assert_eq!((data.pmi.tolerances.len(), data.pmi.dimensions.len()), (3, 4));

    // A changed tolerance: 0.1 becomes 0.15 in both, and 0.1 is left in neither.
    let frame = s.doc.annotations.planes[0].frames[0].id;
    run(&mut s, "annotation.frame.edit", json!({"frame": frame, "set": {"tolerance_mm": 0.15}}));
    let (_, changed) = export(&mut s, json!({"pmi": true}));
    assert_eq!(compared(&changed), Ok(10), "{changed}");
    assert!(changed.contains("LENGTH_MEASURE(0.15)") && !changed.contains("\\X2\\27C2\\X0\\\\\\w0.1\\\\wA"), "{changed}");

    // The links of the two bores' drawings exchanged: both still say something of the file, but not
    // of the record they lead to.
    let link = |diameter: &str| {
        let line = text.lines().filter(|l| l.contains("'PMI representation to presentation link'"));
        let of = |l: &&str| {
            let id = l.split('#').nth(2).unwrap().split(',').next().unwrap().parse().unwrap();
            data_says(&ex, id).is_some_and(|says| says[0] == diameter)
        };
        line.filter(of).next_back().unwrap().to_owned()
    };
    let (a, b) = (link("12"), link("8"));
    let callout = |l: &str| l.rsplit('#').next().unwrap().to_owned();
    let swapped = text
        .replace(&a, &a.replace(&format!("#{}", callout(&a)), &format!("#{}", callout(&b))))
        .replace(&b, &b.replace(&format!("#{}", callout(&b)), &format!("#{}", callout(&a))));
    assert_ne!(swapped, text);
    assert!(compared(&swapped).is_err());
}

/// #36564: `pmi_form` writes one side alone. The data alone is the file as it was before drawings
/// were written, and is where the file with both starts; the drawings alone have no record, and
/// lead to the same faces.
#[test]
fn data_and_drawings_can_be_written_alone() {
    let (mut s, _) = block();
    let (_, none) = export(&mut s, json!({}));
    let (both_reply, both) = export(&mut s, json!({"pmi": true}));
    let (named, same) = export(&mut s, json!({"pmi": true, "pmi_form": "both"}));
    let (data_reply, data) = export(&mut s, json!({"pmi": true, "pmi_form": "data"}));
    let (reply, drawings) = export(&mut s, json!({"pmi": true, "pmi_form": "drawings"}));
    assert!(both == same && both_reply["pmi"] == named["pmi"], "both is what is written unless asked otherwise");
    let start = |text: &str| text[..text.rfind("ENDSEC;").unwrap()].to_owned();
    // The header has the file's name and time.
    let body = |text: &str| start(text)[text.find("DATA;").unwrap()..].to_owned();
    assert!(body(&data).starts_with(&body(&none)) && body(&both).starts_with(&body(&data)) && body(&drawings).starts_with(&body(&none)));
    for word in ["DRAUGHTING", "ANNOTATION", "TESSELLATED"] {
        assert!(!data.contains(word) && !none.contains(word) && both.contains(word) && drawings.contains(word), "{word}");
    }
    assert!(data_reply["pmi"].get("drawings").is_none() && data_reply["pmi"].get("text_height_mm").is_none(), "{data_reply}");
    assert_eq!(data_reply["pmi"]["dimensions"], 4);

    assert_eq!(
        (reply["pmi"]["drawings"].as_u64(), reply["pmi"]["datums"].as_u64(), reply["pmi"]["dimensions"].as_u64()),
        (Some(10), Some(0), Some(0))
    );
    assert!(reply["pmi"].get("linked").is_none() && reply["pmi"].get("not_written").is_none(), "{reply}");
    let ex = p21::parse(&drawings).unwrap();
    assert!(ex.entities.keys().all(|id| data_says(&ex, *id).is_none()), "{drawings}");
    let read = |text: &str| solidcraft_kernel::step_read_callout_text(text).unwrap();
    let (alone, with) = (read(&drawings), read(&both));
    for (a, b) in alone.iter().zip(&with) {
        assert_eq!((&a.name, &a.faces), (&b.name, &b.faces));
        assert_eq!(a.texts[0].text, b.texts[0].text);
    }
    assert_eq!((alone.len(), alone.iter().filter(|c| !c.faces.is_empty()).count()), (10, with.iter().filter(|c| !c.faces.is_empty()).count()));
    let import = solidcraft_kernel::step_import(&drawings).unwrap();
    assert!(import.warnings.is_empty() && import.bodies.len() == 1, "{:?}", import.warnings);

    for (params, why) in [
        (json!({"pmi": true, "pmi_form": "pictures"}), "`pmi_form` must be both, data or drawings"),
        (json!({"pmi_form": "data"}), "add it"),
        (json!({"pmi": true, "pmi_text_height_mm": 0}), "must be a number from 0.05 to 1000"),
        (json!({"pmi": true, "pmi_form": "data", "pmi_text_height_mm": 2}), "writes none"),
    ] {
        let mut p = params.clone();
        p["path"] = json!("never.step");
        let refused = s.execute("file.export_step", &p).unwrap_err().to_string();
        assert!(refused.contains(why), "{params}: {refused}");
    }
}

/// #36564: an annotation whose record STEP can't have yet, but which says something of the part, is
/// written as a drawing on its faces, and `not_written` says so. A lost or wrong one is not drawn.
#[test]
fn what_only_a_drawing_can_say_is_drawn_and_listed() {
    let (mut s, plane) = block();
    let ids: Vec<String> = s.doc.annotations.planes[0].sketch.constraints.iter().filter(|c| c.kind.is_dimension()).map(|c| c.id.clone()).collect();
    let frame = s.doc.annotations.planes[0].frames[2].id;
    run(&mut s, "annotation.standard", json!({"standard": "asme"}));
    // Shown from the side, the corner at the back is 80 across and 40 further in.
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"vertex": [0, 0, 0], "body": "Box"}, {"vertex": [80, 40, 30], "body": "Box"}], "type": "horizontal", "text_at": [40, 70]}),
    );
    run(&mut s, "annotation.frame.edit", json!({"frame": frame, "set": {"projected_height_mm": 12}}));
    let (reply, text) = export(&mut s, json!({"pmi": true}));
    let pmi = &reply["pmi"];
    let lines: Vec<&str> = pmi["not_written"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(lines.len(), 2, "{reply}");
    assert!(lines.iter().all(|l| l.contains(": drawing only, ")), "{lines:?}");
    assert_eq!((pmi["drawings"].as_u64(), pmi["linked"].as_u64()), (Some(11), Some(9)), "{reply}");
    let ex = p21::parse(&text).unwrap();
    let readings = solidcraft_kernel::step_read_callout_text(&text).unwrap();
    let unlinked: Vec<&CalloutEvidence> =
        readings.iter().filter(|c| !c.semantic.iter().any(|id| data_says(&ex, *id).or_else(|| datum_says(&ex, *id)).is_some())).collect();
    assert_eq!(unlinked.len(), 2, "{unlinked:?}");
    assert!(unlinked.iter().any(|c| c.texts[0].text.starts_with("FCF\\w⌖\\w⌀0.3Ⓜ") && !c.faces.is_empty()), "{unlinked:?}");

    // With the bore gone, its size, its datum and the frame on it are lost: nothing of them is drawn.
    let bore = s.doc.features[1].id;
    run(&mut s, "timeline.delete", json!({"feature": bore.to_string()}));
    let (reply, text) = export(&mut s, json!({"pmi": true}));
    let lines: Vec<&str> = reply["pmi"]["not_written"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(lines.iter().any(|l| l.contains(&format!("dimension {}", ids[0])) && !l.contains("drawing only")), "{lines:?}");
    assert!(!text.contains("'datum C'") && !text.contains(&format!("'dimension {}'", ids[0])), "{lines:?}");
}

/// The point in the file's space of point `local` of the placement `id`.
fn world(ex: &Exchange, id: u64, local: [f64; 2]) -> Vec3 {
    let triple = |i: usize| {
        let of = follow(ex, follow(ex, id).params()[i].as_ref_id().unwrap()).params()[1].as_list().unwrap();
        Vec3::new(of[0].as_f64().unwrap(), of[1].as_f64().unwrap(), of[2].as_f64().unwrap())
    };
    let (origin, normal, x) = (triple(1), triple(2), triple(3));
    Plane::new(origin, x, normal.cross(x)).unwrap().to_world(Vec2::new(local[0], local[1]))
}

/// Every point of the drawing named `name`, in the file's space, for each plane it has marks on.
fn drawn_at(text: &str, name: &str) -> Vec<Vec<Vec3>> {
    let ex = p21::parse(text).unwrap();
    let sets = ex.entities.values().filter(|e| e.name() == "TESSELLATED_ANNOTATION_OCCURRENCE" && e.params()[0].as_str() == Some(name));
    sets.map(|occurrence| {
        let set = follow(&ex, occurrence.params()[2].as_ref_id().unwrap());
        let place = set.record("REPOSITIONED_TESSELLATED_ITEM").unwrap()[0].as_ref_id().unwrap();
        let parts = set.record("TESSELLATED_GEOMETRIC_SET").unwrap()[0].as_list().unwrap();
        let mut points = Vec::new();
        for part in parts {
            let list = follow(&ex, follow(&ex, part.as_ref_id().unwrap()).params()[1].as_ref_id().unwrap());
            for p in list.params()[2].as_list().unwrap() {
                let p = p.as_list().unwrap();
                points.push(world(&ex, place, [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()]));
            }
        }
        points
    })
    .collect()
}

/// #36564: a drawing lies on its annotation plane, its lettering as high as asked, and its leader
/// ends on what it is about, off the plane as well.
#[test]
fn a_drawing_lies_on_its_plane_and_its_leader_ends_on_the_face() {
    let (mut s, _) = block();
    let (reply, text) = export(&mut s, json!({"pmi": true, "pmi_text_height_mm": 5}));
    assert_eq!(reply["pmi"]["text_height_mm"].as_f64(), Some(5.0));
    let near = |points: &[Vec3], to: Vec3| points.iter().map(|p| p.dist(to)).fold(f64::INFINITY, f64::min);
    let frames = &s.doc.annotations.planes[0].frames;
    let marks = drawn_at(&text, &format!("perpendicularity {}", frames[0].id));
    assert_eq!(marks.len(), 2, "the frame, and its leader to the face 20 mm behind it");
    let y = marks[0][0].y;
    assert!(marks[0].iter().all(|p| (p.y - y).abs() < 1e-5), "the frame is flat on the front plane");
    let (low, high) = marks[0].iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| (l.min(p.z), h.max(p.z)));
    assert!((low - 10.0).abs() < 1e-5 && (high - low - 10.0).abs() < 1e-5, "a frame is twice its lettering high: {low} to {high}");
    let on_face = marks[1].iter().filter(|p| (p.x - 80.0).abs() < 1e-5).count();
    assert!(on_face > 0 && near(&marks[1], Vec3::new(80.0, 20.0, 15.0)) < 1.0, "{:?}", marks[1]);
    // A dimension's extension lines start at the edges it measures, on their plane.
    let width = s.doc.annotations.planes[0].sketch.constraints.iter().filter(|c| c.kind.is_dimension()).nth(2).unwrap().id.clone();
    let marks = drawn_at(&text, &format!("dimension {width}"));
    assert_eq!(marks.len(), 1);
    let (left, right) = marks[0].iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, r), p| (l.min(p.x), r.max(p.x)));
    assert!(left.abs() < 1e-5 && (right - 80.0).abs() < 1e-5, "{left} {right}");
}

/// #36564: a datum box close to its face leaves room for no more of its leader than the triangle,
/// which is a filled area without a line. Off the plane that is all its set holds, and it is drawn.
#[test]
fn a_datum_whose_leader_is_only_its_triangle_is_drawn() {
    let (mut s, plane) = block();
    // 1 mm behind the front plane, the box 0.4 mm below the face's edge: the triangle is 1.3 mm high.
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [60, 1, 0]}, "at": [60, -4], "letters": "D"}));
    for (form, linked) in [("both", Some(11)), ("drawings", None)] {
        let (reply, text) = export(&mut s, json!({"pmi": true, "pmi_form": form}));
        let pmi = &reply["pmi"];
        assert_eq!((pmi["drawings"].as_u64(), pmi["linked"].as_u64(), pmi["text_height_mm"].as_f64()), (Some(11), linked, Some(1.8)), "{reply}");
        assert!(pmi["not_written"].is_null(), "{reply}");
        let marks = drawn_at(&text, "datum D");
        assert_eq!(marks.len(), 2, "the box, and the triangle off its plane");
        let triangle = marks.iter().min_by_key(|set| set.len()).unwrap();
        assert!(triangle.iter().all(|p| p.dist(Vec3::new(60.0, 1.0, 0.0)) < 1.5), "{triangle:?}");
    }
}

/// #36564: an annotation that only a drawing can say is not drawn either when it is on a body that
/// is not written, or names a datum that is not: the lines say which.
#[test]
fn a_drawing_needs_its_body_and_its_datums_in_the_file() {
    let mut s = Session::default();
    for (name, x) in [("Near", 0), ("Far", 100)] {
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [x, 0, 0], "body_name": name, "operation": "new"}));
    }
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let mut angle = |x: i32, body: &str| {
        let on = json!([{"edge": [x, 0, 10], "body": body}]);
        run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": on, "type": "angle", "text_at": [x + 10, 30]}));
    };
    angle(0, "Near");
    angle(100, "Far");
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [120, 15, 0]}, "at": [120, -20], "letters": "A"}));
    run(&mut s, "annotation.standard", json!({"standard": "asme"}));
    for (x, body, datums) in [(100, "Far", json!([])), (0, "Near", json!([{"letters": "A"}]))] {
        let ends = json!([{"edge": [x, 0, 10], "body": body}, {"edge": [x + 40, 0, 10], "body": body}]);
        run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": ends, "text_at": [x + 20, 40]}));
        let width = s.doc.annotations.planes[0].sketch.constraints.iter().rfind(|c| c.kind.is_dimension()).unwrap().id.clone();
        let frame = json!({"plane": plane, "controls": {"dimension": width}, "at": [x + 10, 50], "characteristic": "position", "tolerance_mm": 0.2, "datums": datums});
        let frame = run(&mut s, "annotation.frame.add", frame)["id"].clone();
        if body == "Near" {
            run(&mut s, "annotation.frame.edit", json!({"frame": frame, "set": {"projected_height_mm": 12}}));
        }
    }
    let lines = |reply: &Value| -> Vec<String> {
        reply["pmi"]["not_written"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
    };
    let (reply, _) = export(&mut s, json!({"pmi": true}));
    assert_eq!((reply["pmi"]["drawings"].as_u64(), reply["pmi"]["linked"].as_u64()), (Some(7), Some(3)), "{reply}");
    assert!(lines(&reply).len() == 4 && lines(&reply).iter().all(|l| l.contains(": drawing only, ")), "{reply}");
    for form in ["both", "drawings"] {
        let (reply, text) = export(&mut s, json!({"pmi": true, "pmi_form": form, "bodies": ["Near"]}));
        assert_eq!(reply["pmi"]["drawings"].as_u64(), Some(2), "{form}: {reply}");
        let left: Vec<String> = lines(&reply).into_iter().filter(|l| !l.contains("drawing only")).collect();
        assert_eq!(left.iter().filter(|l| l.ends_with("body `Far` is not in the export")).count(), 4, "{form}: {left:?}");
        assert!(left.iter().any(|l| l.ends_with("it names datum A, which is not written")), "{form}: {left:?}");
        assert!(left.len() == 5 && !text.contains("'datum A'") && !text.contains("'position "), "{form}: {left:?}");
    }
}

/// #36564: a mesh body is not written to STEP, so it does not set the size of the lettering.
#[test]
fn a_mesh_left_out_does_not_set_the_lettering_height() {
    let dir = tempfile::tempdir().unwrap();
    let stl = dir.path().join("Long.stl");
    let mut long = Session::default();
    run(&mut long, "solid.box", json!({"length": 4000, "width": 10, "height": 10, "body_name": "Long"}));
    run(&mut long, "file.export", json!({"path": stl.to_string_lossy()}));
    let (mut s, _) = block();
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let bodies: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(bodies.len(), 2, "{bodies:?}");
    let (reply, _) = export(&mut s, json!({"pmi": true, "bodies": bodies}));
    assert_eq!(reply["pmi"]["text_height_mm"].as_f64(), Some(1.8), "{reply}");
}

/// #36564: a drawing of a component is where the component is. Moved and turned with it, its box is
/// moved and turned the same way, and its leader ends on the face or edge where that is now, not
/// where it was picked.
#[test]
fn a_drawing_goes_with_its_component() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 8, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"component": part["component"], "on": {"view": "front"}}))["plane"].clone();
    let mut frame = |controls: Value, at: [i32; 2], characteristic: &str| {
        let p = json!({"plane": plane, "controls": controls, "at": at, "characteristic": characteristic, "tolerance_mm": 0.1});
        format!("{characteristic} {}", run(&mut s, "annotation.frame.add", p)["id"])
    };
    let on_face = frame(json!({"face": [30, 20, 8]}), [10, 30], "flatness");
    let on_edge = frame(json!({"edge": {"edge": [30, 40, 8]}}), [10, 50], "straightness");
    let params = json!({"pmi": true, "visible_only": true});
    let (reply, before) = export(&mut s, params.clone());
    assert_eq!((reply["pmi"]["drawings"].as_u64(), reply["pmi"]["linked"].as_u64()), (Some(2), Some(2)), "{reply}");
    let turn = json!({"occurrence": part["occurrence"], "space": "world", "axis": [1, 0, 0], "angle": "90 deg", "origin": [0, 0, 0]});
    run(&mut s, "occurrence.move", turn);
    let (_, after) = export(&mut s, params);
    assert_eq!(compared(&after), Ok(2));
    let turned = |p: Vec3| Vec3::new(p.x, -p.z, p.y);
    for (name, picked, now) in
        [(&on_face, Vec3::new(30.0, 20.0, 8.0), Vec3::new(30.0, -8.0, 8.0)), (&on_edge, Vec3::new(30.0, 40.0, 8.0), Vec3::new(30.0, -8.0, 40.0))]
    {
        let (from, to) = (drawn_at(&before, name), drawn_at(&after, name));
        // The box is the set on the plane, which holds none of the leader's end behind it.
        let near = |points: &[Vec3], at: Vec3| points.iter().map(|p| p.dist(at)).fold(f64::INFINITY, f64::min);
        let boxed = |sets: &[Vec<Vec3>], at: Vec3| sets.iter().find(|set| near(set, at) > 1.0).unwrap().clone();
        let (was, is) = (boxed(&from, picked), boxed(&to, now));
        assert!(was.len() > 20 && was.len() == is.len(), "{name}");
        assert!(was.iter().zip(&is).all(|(was, is)| turned(*was).dist(*is) < 1e-5), "{name}");
        for (sets, end) in [(&from, picked), (&to, now)] {
            assert!(sets.iter().any(|set| near(set, end) < 0.5), "{name}: no leader ends on {end:?}: {sets:?}");
        }
    }
}

/// #36564: a sketch's toleranced dimension is written with the part, so it is drawn too, on the
/// sketch's own plane.
#[test]
fn a_sketchs_toleranced_dimension_is_drawn_on_its_sketch() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    let outline = json!({"points": [[0, 0], [60, 0], [60, 25], [0, 25]], "closed": true, "infer": false, "ids": ["bottom", "right", "top", "left"]});
    run(&mut s, "sketch.line", outline);
    run(&mut s, "sketch.dimension", json!({"entities": ["bottom"], "value": 60, "tolerance": {"plus": 0.1, "minus": 0.2}}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 8}));
    let (reply, text) = export(&mut s, json!({"pmi": true}));
    assert_eq!(["dimensions", "drawings", "linked"].map(|key| reply["pmi"][key].as_u64()), [Some(1); 3], "{reply}");
    assert_eq!(compared(&text), Ok(1));
    let readings = solidcraft_kernel::step_read_callout_text(&text).unwrap();
    assert_eq!(readings[0].texts[0].text, "DIM\\w60 +0.1/−0.2");
    let points = drawn_at(&text, &readings[0].name).concat();
    assert!(!points.is_empty() && points.iter().all(|p| p.z.abs() < 1e-9), "{points:?}");
}

/// The lettering follows the part's size in the usual steps, and stays in what a file may ask for.
#[test]
fn the_lettering_height_follows_the_part() {
    for (side, height) in [(80.0, 1.8), (140.0, 3.5), (143.9, 3.5), (40.0, 1.0), (4000.0, 100.0), (8.0, 0.18), (1.0, 0.05)] {
        let given = text_height(side);
        assert!((given - height).abs() < 1e-9, "{side}: {given}");
    }
    for side in [0.0, 1e-6, 0.4, 1.9, 1e12, f64::NAN, f64::INFINITY] {
        assert!(TEXT_HEIGHTS.contains(&text_height(side)), "{side}: {}", text_height(side));
    }
}
