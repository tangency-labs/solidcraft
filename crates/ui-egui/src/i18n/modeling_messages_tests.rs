//! The engine's modeling messages in the interface language. The commands are run, so an English
//! wording that changes in the engine fails here instead of showing up untranslated.

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::Document;
use solidcraft_ui_text::{Locale, bidi, locales, scope};

use super::{BLEND_PLACES, FITS, LEAD_INS, MESSAGES, REASONS, TANGENT_CHAIN, TOO_LARGE};
use crate::i18n::mesh_messages::tests::{assert_german, refused};
use crate::i18n::{LocaleNames, install};

/// An empty design.
fn design() -> Session {
    install();
    solidcraft_engine_app::session_new(Document::default())
}

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|error| panic!("{command} {params}: {error}"))
}

/// The warning of a command that went through.
fn warned(s: &mut Session, command: &str, params: Value) -> String {
    let reply = run(s, command, params);
    reply["warning"].as_str().unwrap_or_else(|| panic!("{command} left no warning: {reply}")).to_string()
}

fn add_box(s: &mut Session, name: &str, corner: [f64; 3], size: [f64; 3]) {
    run(s, "solid.box", json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "body_name": name}));
}

/// A design with the box `Block`, 40 x 30 x 20 mm, one corner at the origin.
fn block() -> Session {
    let mut s = design();
    add_box(&mut s, "Block", [0.; 3], [40., 30., 20.]);
    s
}

/// A sketch on `plane` with a rectangle for each pair of corners.
fn rectangles(s: &mut Session, plane: Value, corners: &[[[f64; 2]; 2]]) {
    run(s, "sketch.create", json!({"plane": plane}));
    for [from, to] in corners {
        run(s, "sketch.rectangle.two_point", json!({"p0": from, "p1": to}));
    }
    run(s, "sketch.finish", json!({}));
}

/// A sketch on `plane` with a line for each list of points; the curves of the last one.
fn lines(s: &mut Session, plane: &str, lines: &[&[[f64; 2]]]) -> Value {
    run(s, "sketch.create", json!({"plane": plane}));
    let curves = lines.iter().map(|points| run(s, "sketch.line", json!({"points": points}))["curves"].take()).last().unwrap();
    run(s, "sketch.finish", json!({}));
    curves
}

/// The German text of the message `name`, with its values.
fn german(name: &str, values: &[(&str, &str)]) -> String {
    Locale::for_language("de").format(&format!("diagnostic.model_{name}"), values)
}

#[test]
fn an_extrude_says_what_it_needs_in_the_interface_language() {
    let mut s = design();
    assert_german(&refused(&mut s, "solid.fillet", json!({"edges": [[0, 0, 0]], "radius": 2})), &german("no_body", &[]));

    lines(&mut s, "XY", &[&[[0., 0.], [20., 0.], [20., 10.]]]);
    let sketch = Locale::for_language("de").given_name("Sketch1");
    let ends = [("sketch", sketch.as_str()), ("count", "2"), ("points", "(0, 0), (20, 10)")];
    assert_german(&refused(&mut s, "solid.extrude", json!({"distance": 5})), &german("open_ends", &ends));

    let mut s = design();
    lines(&mut s, "XY", &[&[[0., 0.], [10., 0.]], &[[0., 20.], [10., 20.]], &[[0., 40.], [10., 40.]]]);
    let ends = [("sketch", sketch.as_str()), ("count", "6"), ("points", "(0, 0), (10, 0), (0, 20), (10, 20), …")];
    assert_german(&refused(&mut s, "solid.extrude", json!({"distance": 5})), &german("open_ends", &ends));

    let mut s = design();
    rectangles(&mut s, json!("XY"), &[[[0., 0.], [20., 10.]]]);
    assert_german(&refused(&mut s, "solid.extrude", json!({"distance": 0})), &german("extrude_zero", &[]));
    assert_german(&refused(&mut s, "solid.extrude", json!({"distance": 5, "operation": "cut"})), &german("nothing_to_cut", &[]));
    assert_german(&refused(&mut s, "solid.extrude", json!({"extent": "to_next"})), &german("to_next_no_body", &[]));
    let closes = german("taper_closes", &[("reached", "8.66"), ("distance", "50")]);
    assert_german(&warned(&mut s, "solid.extrude", json!({"distance": 50, "taper": -30})), &closes);

    let mut s = block();
    rectangles(&mut s, json!("XY"), &[[[100., 100.], [110., 110.]]]);
    let beside = refused(&mut s, "solid.extrude", json!({"distance": 5, "operation": "intersect"}));
    assert_german(&beside, &german("intersect_empty_profile", &[("body", "Block")]));
    assert_german(&warned(&mut s, "solid.extrude", json!({"distance": 5, "operation": "cut"})), &german("cut_nothing_profile", &[]));
}

/// The refusal of a blend is put together from the parts the engine gives.
#[test]
fn a_blend_too_large_says_where_why_and_what_fits() {
    let blend = |parts: &[(&str, &[(&str, &str)])]| parts.iter().map(|(name, values)| german(name, values)).collect::<Vec<_>>().join(" ");
    let edge = "(20.000, 0.000, 20.000)";
    let top = json!([[20, 0, 20], [20, 30, 20]]);
    let upright = json!([[0, 0, 10], [40, 0, 10], [0, 30, 10], [40, 30, 10]]);

    assert_german(&refused(&mut block(), "solid.fillet", json!({"edges": [[20, 0, 20]], "radius": 0})), &german("blend_size", &[]));
    assert_german(
        &refused(&mut block(), "solid.fillet", json!({"edges": top, "radius": 16})),
        &blend(&[("fillet_too_large", &[]), ("blend_edge", &[("at", edge)]), ("blend_overlap", &[]), ("builds_radius", &[("size", "15")])]),
    );
    assert_german(
        &refused(&mut block(), "solid.fillet", json!({"edges": [[20, 0, 20], [20, 30, 20], [0, 15, 20], [40, 15, 20]], "radius": 16})),
        &blend(&[("fillet_too_large", &[]), ("blend_edge", &[("at", edge)]), ("fillet_face", &[]), ("builds_radius", &[("size", "15")])]),
    );
    let limited = refused(&mut block(), "solid.chamfer", json!({"edges": upright, "distance": 16}));
    let face = limited.split_once("containing ").and_then(|(_, rest)| rest.split_once(':')).unwrap().0;
    assert_german(
        &limited,
        &blend(&[
            ("chamfer_too_large", &[]),
            ("blend_edge", &[("at", "(0.000, 0.000, 10.000)")]),
            ("blend_face", &[("at", face)]),
            ("blend_overlap", &[]),
            ("fits_distance", &[("size", "15")]),
        ]),
    );

    let mut s = block();
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 20]], "radius": 5}));
    let chain = refused(&mut s, "solid.chamfer", json!({"edges": [[0, 15, 20], [40, 15, 20]], "distance": 21}));
    let at = chain.split_once("edge at ").and_then(|(_, rest)| rest.split_once(':')).unwrap().0;
    assert_german(
        &chain,
        &blend(&[
            ("chamfer_too_large", &[]),
            ("blend_edge", &[("at", at)]),
            ("chamfer_offset", &[]),
            ("builds_distance", &[("size", "5")]),
            ("tangent_chain", &[]),
        ]),
    );

    let mut s = block();
    run(&mut s, "solid.shell", json!({"faces": [[20, 15, 0]], "thickness": 2}));
    let through = refused(&mut s, "solid.fillet", json!({"edges": [[20, 0, 20]], "radius": 12}));
    let size = through.split_once("radius of ").and_then(|(_, rest)| rest.strip_suffix(" mm")).unwrap();
    assert_german(
        &through,
        &blend(&[("fillet_too_large", &[]), ("blend_edge", &[("at", edge)]), ("blend_breaks_through", &[]), ("builds_radius", &[("size", size)])]),
    );
}

#[test]
fn a_shell_a_draft_and_a_hole_say_what_is_wrong_in_the_interface_language() {
    let every_face = json!([[20, 15, 20], [20, 15, 0], [0, 15, 10], [40, 15, 10], [20, 0, 10], [20, 30, 10]]);
    let hole = |more: &[(&str, Value)]| {
        let mut params = json!({"position": [20, 15, 20], "diameter": 6, "depth": 10});
        params.as_object_mut().unwrap().extend(more.iter().map(|(name, value)| (name.to_string(), value.clone())));
        params
    };
    let bore = |width: f64, depth: f64| hole(&[("type", json!("counterbore")), ("cb_diameter", json!(width)), ("cb_depth", json!(depth))]);
    let sink = |width: f64, angle: f64| hole(&[("type", json!("countersink")), ("cs_diameter", json!(width)), ("cs_angle", json!(angle))]);
    let cases: [(&str, Value, &str, &[(&str, &str)]); 14] = [
        ("solid.shell", json!({"faces": [[20, 15, 20]], "thickness": 0}), "shell_thickness", &[]),
        (
            "solid.shell",
            json!({"faces": [[20, 15, 20]], "thickness": 30}),
            "shell_no_room",
            &[("wall", "30"), ("needs", "30.00005"), ("deepest", "15")],
        ),
        ("solid.shell", json!({"faces": every_face, "thickness": 2}), "shell_all_faces", &[]),
        ("solid.shell", json!({"faces": [[20, 15, 50]], "thickness": 2}), "shell_face_gone", &[("at", "[20, 15, 50]")]),
        ("solid.draft", json!({"faces": [[20, 0, 10]], "angle": 90, "neutral": "XY"}), "draft_angle", &[]),
        ("solid.draft", json!({"faces": [[20, 15, 20]], "angle": 5, "neutral": "XY"}), "draft_square", &[]),
        ("solid.offset_face", json!({"faces": [[20, 15, 20]], "distance": -25}), "offset_no_room", &[]),
        ("solid.press_pull", json!({"face": [20, 15, 20], "distance": 0}), "distance_zero", &[]),
        ("solid.hole", hole(&[("depth", json!(0))]), "hole_depth", &[]),
        ("solid.hole", bore(5., 3.), "counterbore_width", &[("counterbore", "5"), ("hole", "6")]),
        ("solid.hole", bore(10., 12.), "counterbore_depth", &[("counterbore", "12"), ("hole", "10")]),
        ("solid.hole", sink(5., 90.), "countersink_width", &[]),
        ("solid.hole", sink(10., 180.), "countersink_angle", &[("angle", "180")]),
        ("solid.combine", json!({"target": "Block", "tools": ["Block"], "operation": "join"}), "combine_itself", &[]),
    ];
    for (command, params, name, values) in cases {
        assert_german(&refused(&mut block(), command, params), &german(name, values));
    }
}

#[test]
fn a_combine_and_a_split_say_what_is_wrong_in_the_interface_language() {
    let apart = || {
        let mut s = block();
        add_box(&mut s, "Other", [100., 0., 0.], [10.; 3]);
        s
    };
    let combine = |target: &str, tool: &str, operation: &str| json!({"target": target, "tools": [tool], "operation": operation});
    let named = [("body", "Block")];
    assert_german(&warned(&mut apart(), "solid.combine", combine("Block", "Other", "cut")), &german("cut_nothing_tools", &named));
    assert_german(&refused(&mut apart(), "solid.combine", combine("Block", "Other", "intersect")), &german("intersect_empty_tools", &named));
    let pieces = [("count", "2"), ("body", "Block")];
    assert_german(&warned(&mut apart(), "solid.combine", combine("Block", "Other", "join")), &german("combine_pieces", &pieces));
    let mut s = block();
    add_box(&mut s, "Around", [-10.; 3], [100.; 3]);
    assert_german(&warned(&mut s, "solid.combine", combine("Block", "Around", "cut")), &german("cut_all", &named));
    let above = json!({"body": "Block", "plane": {"origin": [0, 0, 100], "normal": [0, 0, 1]}});
    assert_german(&refused(&mut block(), "solid.split_body", above), &german("split_misses", &named));

    let mut s = design();
    rectangles(&mut s, json!("XY"), &[[[0., 0.], [20., 10.]]]);
    let sheet = run(&mut s, "surface.extrude", json!({"sketch": "Sketch1", "distance": 10}))["bodies"][0].as_str().unwrap().to_string();
    add_box(&mut s, "Block", [5., 5., 0.], [40., 30., 20.]);
    let shown = Locale::for_language("de").given_name(&sheet);
    for (target, tool, operation, name) in [
        ("Block", sheet.as_str(), "join", "join_surface"),
        ("Block", sheet.as_str(), "cut", "cut_open"),
        ("Block", sheet.as_str(), "intersect", "intersect_open"),
        (sheet.as_str(), "Block", "cut", "cut_surface"),
        (sheet.as_str(), "Block", "intersect", "intersect_surface"),
    ] {
        assert_german(&refused(&mut s, "solid.combine", combine(target, tool, operation)), &german(name, &[("body", &shown)]));
    }
}

#[test]
fn a_revolve_a_pattern_a_loft_and_a_pipe_say_what_is_wrong_in_the_interface_language() {
    let mut s = design();
    rectangles(&mut s, json!("XY"), &[[[-5., 0.], [15., 10.]]]);
    assert_german(&refused(&mut s, "solid.revolve", json!({"axis": "Y", "angle": 0})), &german("revolve_angle", &[]));
    let crosses = refused(&mut s, "solid.revolve", json!({"axis": "Y", "angle": 360}));
    assert_german(&crosses, &german("revolve_crosses", &[("length", "5 mm"), ("at", "(-5, 0)")]));
    let sketch = Locale::for_language("de").given_name("Sketch1");
    let copied = refused(&mut s, "solid.mirror", json!({"features": ["Sketch1"], "plane": "YZ"}));
    assert_german(&copied, &german("pattern_sketch", &[("sketch", &sketch)]));

    let mut s = block();
    let rows = json!({"features": ["Box1"], "dir1": [1, 0, 0], "count1": 0, "spacing1": 50});
    assert_german(&refused(&mut s, "solid.pattern.rectangular", rows), &german("pattern_direction_count", &[("direction", "1")]));
    let ring = json!({"features": ["Box1"], "count": 0, "axis": "Z"});
    assert_german(&refused(&mut s, "solid.pattern.circular", ring), &german("pattern_count", &[]));

    let mut s = design();
    rectangles(&mut s, json!("XY"), &[[[0., 0.], [20., 10.]]]);
    let above = json!({"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    rectangles(&mut s, above, &[[[0., 0.], [5., 5.]], [[10., 0.], [15., 5.]]]);
    let loft = json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}]});
    assert_german(&refused(&mut s, "solid.loft", loft), &german("loft_profile", &[]));

    let mut s = design();
    let path = lines(&mut s, "XY", &[&[[0., 0.], [30., 0.]]]);
    let pipe = json!({"path_sketch": "Sketch1", "path": path, "diameter": 2, "wall": 1});
    assert_german(&refused(&mut s, "solid.pipe", pipe), &german("pipe_wall", &[]));
}

/// A part no catalog has, or another text around a message, leaves all of the engine's words.
#[test]
fn a_text_with_an_unknown_part_stays_as_it_is() {
    install();
    for text in [
        "the fillet is larger than the faces beside its edges allow: the blend would cut the part in pieces",
        "the fillet is larger than the faces beside its edges allow; the geometry limits the radius to 3 mm; a smaller size may still fail at corners",
        "the fillet is larger than the faces beside its edges allow, at the edge at (1, 2)x: the rolling ball does not fit a face it rolls on",
        "Extrude2: Sketch1 has no closed profiles",
        "Sketch1 has no closed profiles in it",
        "Sketch1 has no closed profiles: some ends of its curves touch no other curve, at (0, 0) and (1, 1) in the sketch (after sketch.edit, \
         sketch.loose_ends lists them and sketch.constraint.coincident joins two ends)",
        "the profile crosses the revolve axis: it reaches under 0.000001 mm past it, near (0, 0)",
        "the cut removes all of `Block`; the hole removes no material",
        "the countersink angle must be more than 0.115° and less than 180°, not inf°",
    ] {
        assert_german(text, text);
    }
}

/// A name may begin with the words the engine puts before other messages. They stay part of the
/// name, so no other sketch or body is blamed.
#[test]
fn a_name_that_begins_like_an_error_is_not_cut_short() {
    let mut s = design();
    lines(&mut s, "XY", &[&[[0., 0.], [20., 0.], [20., 10.]]]);
    run(&mut s, "timeline.rename", json!({"feature": "Sketch1", "name": "fillet: Outline"}));
    let said = refused(&mut s, "solid.extrude", json!({"distance": 5}));
    assert!(said.contains("fillet: Outline has no closed profiles"), "{said}");
    let _scope = scope("de");
    let shown = crate::i18n::tr_engine_error(&said);
    assert!(shown.contains("fillet: Outline"), "{shown}");

    for lead_in in LEAD_INS {
        for message in ["Outline has no closed profiles", "Outline is a surface body: Stitch it into a solid first."] {
            let text = format!("{lead_in}{message}");
            assert!(super::translate(Locale::for_language("de"), &text).is_none(), "{text}");
        }
        let text = format!("{lead_in}the distance must not be zero");
        assert_eq!(super::translate(Locale::for_language("de"), &text), Some(german("distance_zero", &[])), "{text}");
    }
}

/// Every language of the app shows each message, the right-to-left ones too, with the values in it.
#[test]
fn every_message_is_found_and_shown_in_every_language() {
    install();
    let english = Locale::for_language("en");
    let values = [("body", "Halter"), ("sketch", "Umriss"), ("points", "(0, 0), (4, 2.5)"), ("length", "3.5 mm")]
        .into_iter()
        .chain([("at", "(1.5, 0, -2)"), ("count", "37"), ("direction", "2")])
        .chain(["size", "wall", "needs", "deepest", "counterbore", "hole", "angle", "reached", "distance"].map(|name| (name, "12.5")));
    let values: Vec<_> = values.collect();
    // The engine writes a list of points with a word before the last one.
    let engine: Vec<_> =
        values.iter().map(|(name, value)| if *name == "points" { (*name, "(0, 0) and (4, 2.5)") } else { (*name, *value) }).collect();
    for catalog in locales().iter().filter(|catalog| !catalog.id.starts_with("en")) {
        let (language, locale) = (catalog.id, Locale::new(catalog));
        for id in MESSAGES {
            let said = english.format(id, &engine);
            let expected = locale.format(id, &values);
            assert_ne!(said, expected, "{language} has no {id}");
            assert_eq!(locale.diagnostic(&said), expected, "{language} {id}");
        }
        let part = |id: &str| (english.format(id, &values), locale.format(id, &values));
        for (what, reason, fits) in
            TOO_LARGE.iter().flat_map(|what| REASONS.iter().zip(FITS.iter().cycle()).map(move |(reason, fits)| (what, reason, fits)))
        {
            let [what, edge, face, reason, fits, chain] = [what, BLEND_PLACES[0], BLEND_PLACES[1], reason, fits, TANGENT_CHAIN].map(part);
            let said = format!("the operation failed: {}, {}, {}: {}; {} ({})", what.0, edge.0, face.0, reason.0, fits.0, chain.0);
            let mut sentences = [what.1, edge.1, face.1, reason.1, fits.1, chain.1];
            if bidi::has_rtl(&sentences[0]) {
                sentences.reverse();
            }
            let joint = if sentences[0].ends_with('。') { "" } else { " " };
            assert_eq!(locale.diagnostic(&said), sentences.join(joint), "{language}");
        }
    }
}

/// The status line of a refused command and the timeline's note of a step, as the app shows them.
#[test]
fn the_app_shows_a_modeling_refusal_in_its_language() {
    let mut h = crate::scenario::Harness::new();
    h.app.session = block();
    h.app.preferences.language = "de".into();
    let said = h.app.run("solid.fillet", json!({"edges": [[20, 0, 20], [20, 30, 20]], "radius": 16})).unwrap_err();
    assert!(said.contains("the fillet is larger than the faces beside its edges allow"), "a caller still reads the engine's words: {said}");
    let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    assert_eq!(
        status,
        "Verrunden: Die Verrundung ist zu groß für die Flächen an ihren Kanten. Betroffen ist die Kante bei (20.000, 0.000, 20.000). \
         Zwei Verrundungen oder Fasen überschneiden sich auf einer gemeinsamen Fläche. Ein Radius von 15 mm wäre möglich."
    );

    let _scope = scope("de");
    let tip = crate::timeline::status_tip("Extrude2", "Extrude", None, Some("the cut removes all of `Block`")).plain();
    assert!(tip.contains(&german("cut_all", &[("body", "Block")])), "{tip}");
}
