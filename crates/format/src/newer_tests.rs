use super::*;

fn newer() -> Newer {
    Newer { format: 9, reads_up_to: 8, unknown_changes: Vec::new() }
}

/// What typed reading dropped is named and goes back on saving, where it was.
#[test]
fn dropped_fields_are_named_and_put_back() {
    let file = json!({"name": "A", "format": "app/9", "items": [{"id": 1, "size": 2, "colour": "red"}], "extra": {"x": 1}});
    let known = json!({"name": "A", "items": [{"id": 1, "size": 2}]});
    let mut said = NewerFile::new("App", &newer());
    said.compare(&file, &known, "placeholder", &[]);
    assert_eq!(said.not_understood, ["field `extra`", "field `items[1].colour`"]);
    let mut saved = json!({"name": "A", "items": [{"id": 1, "size": 3}]});
    assert!(said.restore_into(&mut saved).is_empty());
    assert_eq!(saved, json!({"name": "A", "items": [{"id": 1, "size": 3, "colour": "red"}], "extra": {"x": 1}}));
    assert_eq!(said.notice(), "Saved by a newer App (format 9, this version reads up to 8). If something's missing, update.");
}

/// #38887: a section this build leaves out while it is empty, holding only fields it doesn't know,
/// was kept whole. Written here since, it takes those fields in, at any depth.
#[test]
fn unknown_fields_go_into_a_section_written_since() {
    let saved_after = |file: Value, mut written: Value| {
        let mut said = NewerFile::new("App", &newer());
        said.compare(&file, &json!({"name": "A"}), "placeholder", &[]);
        let lost = said.restore_into(&mut written);
        (written, lost)
    };
    let hidden = json!({"name": "A", "visibility": {"hidden_bodies": ["B"]}});
    let routes = json!({"name": "A", "visibility": {"hidden_routes": [7]}});
    assert_eq!(
        saved_after(routes.clone(), hidden.clone()),
        (json!({"name": "A", "visibility": {"hidden_bodies": ["B"], "hidden_routes": [7]}}), vec![])
    );
    // Nothing written since: the file's section goes back whole.
    assert_eq!(saved_after(routes.clone(), json!({"name": "A"})), (routes, vec![]));
    // A default the file writes out doesn't stand against what was edited here.
    let spelled = json!({"name": "A", "visibility": {"hidden_bodies": [], "more": {"x": 1}}});
    assert_eq!(
        saved_after(spelled, json!({"name": "A", "visibility": {"hidden_bodies": ["B"], "more": {"y": 2}}})),
        (json!({"name": "A", "visibility": {"hidden_bodies": ["B"], "more": {"x": 1, "y": 2}}}), vec![])
    );
}

/// A record of another kind made here since is not mixed with the file's: what is written here
/// stays as it is, and the file's is named as not kept.
#[test]
fn a_section_that_clashes_with_the_one_written_since_is_named() {
    for (theirs, ours) in [(json!({"type": "new", "x": 1}), json!({"type": "old", "y": 2})), (json!({"x": 1}), json!(3))] {
        let mut said = NewerFile::new("App", &newer());
        said.compare(&json!({"name": "A", "part": theirs}), &json!({"name": "A"}), "placeholder", &[]);
        let mut written = json!({"name": "A", "part": ours});
        assert_eq!(said.restore_into(&mut written), ["field `part`"]);
        assert_eq!(written, json!({"name": "A", "part": ours}));
    }
}

/// Elements that repeat an id or a name are told apart by their place: a design nobody edited gets the
/// fields of each back in it, whether they go together or clash, one level down too.
#[test]
fn elements_that_repeat_an_id_each_keep_their_own_fields() {
    let fields = [[json!({"a": 1}), json!({"b": 2}), json!({"c": 3})], [json!({"a": 1}), json!({"a": 2}), json!({"a": 2})]];
    for (key, same) in [("id", json!(1)), ("name", json!("Bolt"))] {
        for x in &fields {
            for deep in [false, true] {
                let element = |x: Option<&Value>| {
                    let own = x.map_or_else(|| json!({}), |x| json!({ "x": x }));
                    let mut element = if deep { json!({ "part": own }) } else { own };
                    if deep {
                        element["part"]["y"] = json!(1);
                    }
                    element[key] = same.clone();
                    element
                };
                let file = json!({ "items": x.iter().map(|x| element(Some(x))).collect::<Vec<_>>() });
                let known = json!({"items": [element(None), element(None), element(None)]});
                assert_eq!(saved_after(&file, &known, known.clone()), (file.clone(), vec![]), "{key} {x:?} {deep}");
            }
        }
    }
    // A field only the second has never goes into the first: a scan's `quality` on its points, and
    // on its triangles.
    let file = json!({"columns": [{"name": "quality"}, {"name": "quality", "on": "triangle"}]});
    let known = json!({"columns": [{"name": "quality"}, {"name": "quality"}]});
    assert_eq!(saved_after(&file, &known, known.clone()), (file, vec![]));
}

/// What `written` becomes when `file`, read as `known`, is saved as it, and what couldn't go back.
fn saved_after(file: &Value, known: &Value, mut written: Value) -> (Value, Vec<String>) {
    let mut said = NewerFile::new("App", &newer());
    said.compare(file, known, "placeholder", &[]);
    let lost = said.restore_into(&mut written);
    (written, lost)
}

/// A newer version gave the elements of a list ids, which this one drops: their other unknown fields
/// are named and go back with the ids, whether the elements have names or not.
#[test]
fn fields_beside_an_id_this_version_doesnt_know_are_kept() {
    for (first, second) in [(json!(5), json!(6)), (json!("a"), json!("b")), (json!(5), json!(5)), (json!(0), json!(1))] {
        let file = json!({
            "filters": [{"id": first, "range": [0, 5], "invert": true}, {"id": second, "range": [1, 2]}],
            "params": [{"id": first, "name": "w", "tint": "red"}, {"id": second, "name": "h", "tint": "blue"}],
        });
        let known = json!({"filters": [{"range": [0, 5]}, {"range": [1, 2]}], "params": [{"name": "w"}, {"name": "h"}]});
        let mut said = NewerFile::new("App", &newer());
        said.compare(&file, &known, "placeholder", &[]);
        assert!(said.not_understood.iter().any(|line| line.starts_with("field `filters[") && line.ends_with(".invert`")), "{said:?}");
        assert!(said.not_understood.contains(&"field `params[h].tint`".to_string()), "{said:?}");
        assert_eq!(saved_after(&file, &known, known.clone()), (file.clone(), vec![]));
        // Named elements are found by their names in another order, and with one more before them.
        let written = json!({"filters": known["filters"], "params": [{"name": "d"}, {"name": "h"}, {"name": "w"}]});
        let params = json!([{"name": "d"}, file["params"][1], file["params"][0]]);
        assert_eq!(saved_after(&file, &known, written), (json!({"filters": file["filters"], "params": params}), vec![]));
    }
}

/// Elements whose ids are text, as a sketch's curves have, are found by them: the fields of one stay
/// with it when another was deleted, and don't go to one made since in its place.
#[test]
fn elements_with_text_ids_keep_their_fields_through_edits() {
    let file = json!({"curves": [{"id": "c1", "r": 1, "ink": "red"}, {"id": "c2", "r": 2, "ink": "blue"}]});
    let known = json!({"curves": [{"id": "c1", "r": 1}, {"id": "c2", "r": 2}]});
    let written = json!({"curves": [{"id": "c2", "r": 7}, {"id": "c3", "r": 1}]});
    let saved = json!({"curves": [{"id": "c2", "r": 7, "ink": "blue"}, {"id": "c3", "r": 1}]});
    assert_eq!(saved_after(&file, &known, written), (saved, vec![]));
}

/// A sketch's equation records, found by the curve each places, keep their fields when they are
/// edited, moved, deleted and added to. Another list's `curve` is a setting and tells nothing apart.
#[test]
fn equation_records_keep_their_fields_by_their_curves() {
    let record = |curve: &str, y: &str, later: Option<&str>| {
        let mut record = json!({"degrees": {"curve": curve, "y": y}});
        if let Some(later) = later {
            record["degrees"]["later"] = json!(later);
        }
        record
    };
    let file = json!({"equations": [record("w1", "t", Some("a")), record("w2", "t", Some("b")), record("w3", "t", None)]});
    let known = json!({"equations": [record("w1", "t", None), record("w2", "t", None), record("w3", "t", None)]});
    // `w1` edited and so moved to the end, `w3` deleted, `w4` made.
    let written = json!({"equations": [record("w2", "t", None), record("w4", "t", None), record("w1", "2 * t", None)]});
    let saved = json!({"equations": [record("w2", "t", Some("b")), record("w4", "t", None), record("w1", "2 * t", Some("a"))]});
    assert_eq!(saved_after(&file, &known, written), (saved, vec![]));
    // Two records of one curve can't be told apart by it, and `w1` was deleted, its field with it.
    let written = json!({"equations": [record("w2", "t", None), record("w2", "3 * t", None)]});
    assert_eq!(saved_after(&file, &known, written.clone()), (written, vec!["unread fields of element w2 of `equations`".into()]));

    let file = json!({"stops": [{"curve": "w1", "at": 1, "later": "a"}, {"curve": "w2", "at": 2}]});
    let known = json!({"stops": [{"curve": "w1", "at": 1}, {"curve": "w2", "at": 2}]});
    let written = json!({"stops": [{"curve": "w2", "at": 1}, {"curve": "w1", "at": 2}]});
    assert_eq!(saved_after(&file, &known, written.clone()), (written, vec!["unread fields of element 0 of `stops`".into()]));
}

/// The fields of an element known only by its place go back while it is as it was read there. One
/// edited, replaced, moved or shifted since can't be told for certain: its fields are named, and no
/// other element gets them.
#[test]
fn fields_of_an_element_that_cant_be_told_are_named() {
    let file = json!({"filters": [{"on": "x", "range": [0, 5], "invert": true}, {"on": "y", "range": [1, 2]}]});
    let known = json!({"filters": [{"on": "x", "range": [0, 5]}, {"on": "y", "range": [1, 2]}]});
    let (x, y) = (known["filters"][0].clone(), known["filters"][1].clone());
    let edited = json!({"on": "x", "range": [0, 6]});
    let filled = json!({"on": "x", "range": [0, 5], "min": 1});
    for list in [json!([edited, y]), json!([y, x]), json!([y]), json!([y, edited]), json!([{"on": "z"}, y]), json!([filled, y])] {
        let written = json!({ "filters": list });
        assert_eq!(saved_after(&file, &known, written.clone()), (written, vec!["unread fields of element 0 of `filters`".to_string()]));
    }
    // The other one edited costs nothing.
    let (saved, lost) = saved_after(&file, &known, json!({"filters": [x, {"on": "y", "range": [1, 3]}]}));
    assert_eq!((&saved["filters"][0], lost), (&file["filters"][0], vec![]));

    // Edited, or the last one deleted and one added: the file looks the same, so the fields are named.
    let file = json!({"holes": [{"d": 1}, {"d": 2, "fit": "H7"}]});
    let known = json!({"holes": [{"d": 1}, {"d": 2}]});
    let written = json!({"holes": [{"d": 1}, {"d": 3}]});
    assert_eq!(saved_after(&file, &known, written.clone()), (written, vec!["unread fields of element 1 of `holes`".to_string()]));

    // Two that differ only far down a long list, swapped.
    let (long, other): (Vec<usize>, Vec<usize>) = ((0..100).collect(), (0..99).chain([7]).collect());
    let file = json!({"paths": [{"at": long, "ink": "red"}, {"at": other}]});
    let known = json!({"paths": [{"at": long}, {"at": other}]});
    let written = json!({"paths": [{"at": other}, {"at": long}]});
    assert_eq!(saved_after(&file, &known, written.clone()), (written, vec!["unread fields of element 0 of `paths`".to_string()]));
}

/// Of elements that read alike, one can have moved to the place of another that was deleted. Their
/// fields go back only while each of those places holds one like it.
#[test]
fn fields_of_elements_that_read_alike_are_named_when_one_may_have_moved() {
    let file = json!({"holes": [{"d": 1, "fit": "H7"}, {"d": 1, "fit": "H8"}, {"d": 2}]});
    let known = json!({"holes": [{"d": 1}, {"d": 1}, {"d": 2}]});
    let written = json!({"holes": [{"d": 1}, {"d": 2}, {"d": 3}]});
    let lost = vec!["unread fields of element 0 of `holes`".to_string(), "unread fields of element 1 of `holes`".to_string()];
    assert_eq!(saved_after(&file, &known, written.clone()), (written, lost));
    // Another one edited leaves them where they are.
    let (saved, lost) = saved_after(&file, &known, json!({"holes": [{"d": 1}, {"d": 1}, {"d": 3}]}));
    assert_eq!((&saved["holes"][0], &saved["holes"][1], lost), (&file["holes"][0], &file["holes"][1], vec![]));
}

/// A container keeps a mesh's lists in a part, so they are empty in the file's record and full in the
/// design's, or the other way round. That is no edit.
#[test]
fn lists_a_container_keeps_in_a_part_are_no_edit() {
    let in_part = json!({"size": 2, "at": [], "mesh_part": "blobs/1"});
    let plain = json!({"size": 2, "at": [1, 2, 3]});
    for (from, read, to) in [(&in_part, json!({"size": 2, "at": []}), &plain), (&plain, plain.clone(), &in_part)] {
        let mut file = from.clone();
        file["glow"] = json!(1);
        let mut said = NewerFile::new("App", &newer());
        said.compare(&json!({"meshes": [file]}), &json!({"meshes": [read]}), "placeholder", &["mesh_part"]);
        assert_eq!(said.not_understood, ["field `meshes[0].glow`"]);
        let mut kept = to.clone();
        kept["glow"] = json!(1);
        let mut saved = json!({ "meshes": [to] });
        assert!(said.restore_into(&mut saved).is_empty());
        assert_eq!(saved, json!({ "meshes": [kept] }));
        let mut edited = json!({ "meshes": [to] });
        edited["meshes"][0]["size"] = json!(3);
        assert_eq!(said.restore_into(&mut edited), ["unread fields of element 0 of `meshes`"]);
    }
}

/// What couldn't go back says which record it was in.
#[test]
fn fields_that_cant_go_back_are_named_with_the_records_around_them() {
    let file = json!({"features": [{"id": 7, "name": "Pad", "holes": [{"d": 1, "fit": "H7"}]}, {"id": 8, "holes": [{"d": 1, "fit": "H7"}]}]});
    let known = json!({"features": [{"id": 7, "name": "Pad", "holes": [{"d": 1}]}, {"id": 8, "holes": [{"d": 1}]}]});
    let written = json!({"features": [{"id": 7, "name": "Pad", "holes": [{"d": 2}]}, {"id": 8, "holes": [{"d": 2}]}]});
    let lost =
        vec!["unread fields of element 0 of `features[Pad].holes`".to_string(), "unread fields of element 0 of `features[8].holes`".to_string()];
    assert_eq!(saved_after(&file, &known, written.clone()), (written, lost));
}

/// The fields of an element known by its name are named when no element has the name any more and
/// one has a new name, which may be the same element renamed. With no new name it was deleted.
#[test]
fn fields_of_a_renamed_element_are_named() {
    let file = json!({"params": [{"name": "w", "tint": "red"}, {"name": "h"}]});
    let known = json!({"params": [{"name": "w"}, {"name": "h"}]});
    let named = vec!["unread fields of element w of `params`".to_string()];
    for (list, lost) in [
        (json!([{"name": "width"}, {"name": "h"}]), named.clone()),
        (json!([{"name": "h"}]), vec![]),
        (json!([{"name": "width"}]), named.clone()),
        (json!([{"name": "w"}, {"name": "h"}, {"name": "w"}]), named),
    ] {
        let written = json!({ "params": list });
        assert_eq!(saved_after(&file, &known, written.clone()), (written, lost));
    }
}

/// A section that can't be read is left out, kept, and goes back while it is unchanged here.
#[test]
fn unreadable_sections_are_left_out_and_kept() {
    let mut top = match json!({"name": "A", "good": 1, "bad": 2}) {
        Value::Object(m) => m,
        _ => unreachable!(),
    };
    let mut said = NewerFile::new("App", &newer());
    leave_out_unreadable(&mut top, &mut said, "design", |key: &str, _: &Value| if key == "bad" { Err("design file: no") } else { Ok(()) });
    assert!(!top.contains_key("bad"));
    assert_eq!(said.not_understood, ["section `bad` (no)"]);
    let read =
        read_around(
            &mut top,
            &mut said,
            &["name"],
            "design",
            |top: &Map<String, Value>| {
                if top.contains_key("good") { Err("design file: clash") } else { Ok(top.len()) }
            },
        );
    assert_eq!(read, Ok(1));
    assert_eq!(said.not_understood, ["section `bad` (no)", "section `good` (clash)"]);
    let mut saved = json!({"name": "A"});
    said.compare(&saved.clone(), &saved.clone(), "placeholder", &[]);
    assert!(said.restore_into(&mut saved).is_empty());
    assert_eq!(saved, json!({"name": "A", "good": 1, "bad": 2}));
}

/// `len` elements from `seed` that repeat ids and names, lack them, have both, or have an id or a
/// name that anchors nothing (a negative or text id, a number for a name), with ids and names
/// below `spread`. Each has a field `x` that the read lists below leave out.
fn mixed_list(seed: &mut u64, len: usize, spread: u64) -> Vec<Value> {
    (0..len)
        .map(|at| {
            *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let small = (*seed >> 40) % spread;
            match (*seed >> 33) % 10 {
                0 | 1 => json!({"id": small, "x": at}),
                2 | 3 => json!({"name": format!("n{small}"), "x": at}),
                4 | 5 => json!({"id": small, "name": format!("n{}", (small + 1) % spread), "x": at}),
                6 => json!({"id": -1, "name": format!("n{small}"), "x": at}),
                7 => json!({"id": "7", "name": 3, "x": at}),
                8 => json!(at),
                _ => json!({"x": at}),
            }
        })
        .collect()
}

/// The next number from `seed`.
fn next(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    *seed >> 33
}

/// `len` elements as [`mixed_list`] makes them, where an object may also hold a list `s` of such
/// elements, `depth` levels down. Some of those lists are empty.
fn nested_list(seed: &mut u64, len: usize, spread: u64, depth: u32) -> Vec<Value> {
    let mut list = mixed_list(seed, len, spread);
    for element in &mut list {
        let roll = next(seed);
        if depth > 0
            && !roll.is_multiple_of(3)
            && let Value::Object(fields) = element
        {
            let inner = nested_list(seed, (roll % 5) as usize, spread, depth - 1);
            fields.insert("s".into(), Value::Array(inner));
        }
    }
    list
}

/// What reading `raw` keeps of it, in every list. No `x`, and every third element with an id
/// without its name, so saving puts the name back.
fn read_of(raw: &[Value]) -> Vec<Value> {
    raw.iter()
        .enumerate()
        .map(|(at, element)| match element {
            Value::Object(fields) => {
                let mut read = fields.clone();
                read.remove("x");
                if at.is_multiple_of(3) && read.get("id").and_then(Value::as_u64).is_some() {
                    read.remove("name");
                }
                if let Some(Value::Array(inner)) = fields.get("s") {
                    read.insert("s".into(), Value::Array(read_of(inner)));
                }
                Value::Object(read)
            }
            other => other.clone(),
        })
        .collect()
}

/// A file nobody edited saves back as it was, every field in its place, whatever its lists hold: ids and
/// names that repeat, are missing or tell nothing, names that reading dropped, and lists in them.
#[test]
fn an_unedited_file_saves_back_whole() {
    let mut seed = 11;
    let mut kept = 0;
    for len in [1, 2, 7, 30, 120] {
        for _ in 0..30 {
            let raw = nested_list(&mut seed, len, 6, 2);
            let (file, known) = (json!({ "items": raw }), json!({ "items": read_of(&raw) }));
            kept += usize::from(file != known);
            assert_eq!(saved_after(&file, &known, known.clone()), (file, vec![]));
        }
    }
    assert!(kept > 0);
}

/// After elements were deleted, moved, edited and copied, no element gets another's fields, and each
/// that is still there without its own is named. `k` tells which element of the file one is, and `x`,
/// which reading drops, says the same.
#[test]
fn no_edit_puts_a_field_into_another_element() {
    let mut seed = 23;
    let (mut back, mut missing) = (0, 0);
    for len in [2, 5, 12, 40] {
        for _ in 0..60 {
            let mut raw = mixed_list(&mut seed, len, 9);
            for (at, element) in raw.iter_mut().enumerate().filter(|(_, element)| element.is_object()) {
                element["k"] = json!(at);
                element["e"] = json!(1);
            }
            let known = read_of(&raw);
            let mut written = known.clone();
            let mut any = |of: usize| next(&mut seed) as usize % of;
            for _ in 0..any(3) {
                written.remove(any(written.len()));
                if written.is_empty() {
                    break;
                }
            }
            if !written.is_empty() {
                let (a, b, edited, copied) = (any(written.len()), any(written.len()), any(written.len()), any(written.len()));
                if any(2) == 0 {
                    written.swap(a, b);
                }
                if written[edited].is_object() {
                    written[edited]["e"] = json!(2);
                }
                let mut copy = written[copied].clone();
                if any(2) == 0 && copy.is_object() {
                    copy["k"] = json!(1000);
                    written.push(copy);
                }
            }
            let (saved, lost) = saved_after(&json!({ "items": raw }), &json!({ "items": known }), json!({ "items": written }));
            let mut without = 0;
            for element in saved["items"].as_array().unwrap().iter().filter(|element| element.is_object()) {
                match element.get("x") {
                    Some(x) => {
                        assert_eq!(*x, element["k"], "{raw:?} {written:?}");
                        back += 1;
                    }
                    None => without += usize::from(element["k"] != 1000),
                }
            }
            assert!(lost.len() >= without, "{lost:?} {raw:?} {written:?}");
            missing += without;
        }
    }
    assert!(back > 0 && missing > 0, "{back} {missing}");
}

/// Putting the elements left out of a top-level list back as it was before their names were
/// gathered, copied from it. Each element looked through the list for its name.
fn elements_before(elements: &[(String, Value)], value: &mut Value) -> Vec<String> {
    let mut lost = Vec::new();
    let Some(top) = value.as_object_mut() else { return lost };
    for (key, element) in elements {
        let name = element.get("name");
        match top.entry(key.clone()).or_insert_with(|| json!([])) {
            Value::Array(list) if name.is_none() || !list.iter().any(|x| x.get("name") == name) => list.push(element.clone()),
            _ => lost.push(format!("`{key}` element {}, replaced by what was made here", name.and_then(Value::as_str).unwrap_or("unnamed"))),
        }
    }
    lost
}

/// The elements left out of a top-level list (parameters this build can't read) go back on saving
/// as they did when each looked through the list for its name. One whose name the list has, from
/// this build or from an element put back before it, stays out and is named. The names are text,
/// numbers (0.0 and -0.0 are one name, 3 and 3.0 two), other values or missing, and one key holds
/// no list.
#[test]
fn left_out_elements_go_back_as_a_search_of_the_list_did() {
    let names = [
        json!("p0"),
        json!("p1"),
        json!("p2"),
        json!(3),
        json!(3.0),
        json!(0.0),
        json!(-0.0),
        json!(0),
        json!(null),
        json!({"a": 1}),
        json!([1, "p1"]),
    ];
    let mut seed = 5;
    let (mut back, mut clashed) = (0, 0);
    for _ in 0..60 {
        let mut said = NewerFile::new("App", &newer());
        for _ in 0..next(&mut seed) % 40 {
            let key = ["params", "other", "scalar", "fresh"][(next(&mut seed) % 4) as usize];
            let roll = next(&mut seed);
            let element = match (roll % 13) as usize {
                11 => json!({"x": roll}),
                12 => json!(roll),
                n => {
                    let mut element = json!({"x": roll});
                    element["name"] = names[n].clone();
                    element
                }
            };
            said.keep_element(key, element, format!("element of `{key}`"));
        }
        let written = json!({"name": "A", "params": [{"name": "p1"}, {"name": 3}, {"x": 1}, 7, {"name": 0.0}], "other": [], "scalar": 2});
        let (mut saved, mut expected) = (written.clone(), written);
        let not_back = elements_before(&said.elements, &mut expected);
        assert_eq!(said.restore_into(&mut saved), not_back);
        assert_eq!(saved, expected);
        back += said.elements.len() - not_back.len();
        clashed += not_back.iter().filter(|line| !line.starts_with("`scalar`")).count();
    }
    assert!(back > 0 && clashed > 0, "{back} {clashed}");
}

/// Records of a list told apart by id go back beside others of their name, and stay out, named,
/// when their id is taken. Their places in the file say which records were read.
#[test]
fn left_out_records_go_back_by_their_id() {
    let mut said = NewerFile::new("App", &newer());
    said.keep_record("scans", 0, json!({"id": 1, "name": "Scan", "x": 1}), "scan 1".into());
    said.keep_record("scans", 2, json!({"id": 3, "name": "Scan", "x": 3}), "scan 3".into());
    assert_eq!(said.not_understood, ["scan 1", "scan 3"]);
    assert_eq!(said.left_out("scans"), BTreeSet::from([0, 2]));
    assert!(said.left_out("params").is_empty());
    let mut saved = json!({"scans": [{"id": 2, "name": "Scan"}, {"id": 3, "name": "New"}]});
    assert_eq!(said.restore_into(&mut saved), ["`scans` element Scan, replaced by what was made here"]);
    assert_eq!(saved, json!({"scans": [{"id": 2, "name": "Scan"}, {"id": 3, "name": "New"}, {"id": 1, "name": "Scan", "x": 1}]}));
}

/// Each path is named whole, however long the names and keys in it, while the lines that name
/// fields fit in [`NAMED_BYTES`] together. The rest are counted in one more line, when comparing
/// and when saving, and so are elements that can't go back.
#[test]
fn paths_are_named_whole_until_the_lines_fill_16_mib_then_counted() {
    // 1 MiB, as long as the longest face name a design reads back.
    let (name, key) = ("A".repeat(1 << 20), "K".repeat(1 << 20));
    let mut component = Map::new();
    component.insert("id".into(), json!(1));
    component.insert("name".into(), json!(name));
    for i in 0..20 {
        component.insert(format!("f{i:02}"), json!(1));
    }
    let file = json!({"a": {"b": 1}, "components": [component], "parts": [{"name": "p", "c": 1}]});
    let known = json!({"a": {}, "components": [{"id": 1, "name": name}], "parts": [{"name": "p"}]});
    let mut said = NewerFile::new("App", &newer());
    said.compare(&file, &known, "placeholder", &[]);
    let mut expected = vec!["field `a.b`".to_string()];
    expected.extend((0..15).map(|i| format!("field `components[{name}].f{i:02}`")));
    assert!(expected.iter().map(String::len).sum::<usize>() <= NAMED_BYTES);
    assert!(expected.iter().map(String::len).sum::<usize>() + expected[1].len() > NAMED_BYTES);
    // Five fields of the component and the part's.
    expected.push("6 more fields".into());
    assert_eq!(said.not_understood, expected);
    let mut saved = known.clone();
    assert!(said.restore_into(&mut saved).is_empty());
    assert_eq!(saved, file);

    // Elements told by their place, below a long key, can't go back into a list one shorter.
    let (mut top, mut read) = (Map::new(), Map::new());
    top.insert(key.clone(), Value::Array(vec![json!({"x": 1}); 20]));
    read.insert(key.clone(), Value::Array(vec![json!({}); 20]));
    let (file, known) = (Value::Object(top), Value::Object(read));
    let mut said = NewerFile::new("App", &newer());
    said.compare(&file, &known, "placeholder", &[]);
    let mut expected: Vec<String> = (0..15).map(|i| format!("field `{key}[{i}].x`")).collect();
    expected.push("5 more fields".into());
    assert_eq!(said.not_understood, expected);
    let mut saved = known.clone();
    if let Some(Value::Array(list)) = saved.get_mut(&key) {
        list.pop();
    }
    let mut expected: Vec<String> = (0..15).map(|i| format!("unread fields of element {i} of `{key}`")).collect();
    expected.push("5 more fields or elements".into());
    assert_eq!(said.restore_into(&mut saved), expected);

    // Left-out elements whose long names the list already has stay out, named and then counted.
    let mut said = NewerFile::new("App", &newer());
    for i in 0..20 {
        said.keep_element("params", json!({"name": format!("{i:02}{name}")}), "element of `params`".into());
    }
    let mut saved = json!({"params": (0..20).map(|i| json!({"name": format!("{i:02}{name}")})).collect::<Vec<_>>()});
    let mut expected: Vec<String> = (0..15).map(|i| format!("`params` element {i:02}{name}, replaced by what was made here")).collect();
    assert!(expected.iter().map(String::len).sum::<usize>() <= NAMED_BYTES);
    assert!(expected.iter().map(String::len).sum::<usize>() + expected[1].len() > NAMED_BYTES);
    expected.push("5 more fields or elements".into());
    assert_eq!(said.restore_into(&mut saved), expected);
}

#[test]
fn an_equation_records_own_curve_comes_before_a_degrees_field() {
    let flat = serde_json::json!({"curve": "w1", "degrees": {"curve": "w2"}});
    assert_eq!(curve_of(&flat), Some("w1"));
    assert_eq!(curve_of(&serde_json::json!({"degrees": {"curve": "w2"}})), Some("w2"));
}
