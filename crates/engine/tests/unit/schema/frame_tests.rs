use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::FeatureKind;
use solidcraft_doc::frame::{self, MAX_MEMBERS};

use super::{
    CopeDxfParams, CopeDxfResult, CopeParams, FrameMemberParams, MultiTrimParams, ProfileInsertParams, ProfileInsertResult, ProfileListParams,
    ProfileListResult, ProfilePropertiesParams, ProfilePropertiesResult, RemoveMemberParams, TrimParams,
};
use crate::Session;
use crate::schema::features::FeatureResult;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms, sketch_rectangle};
use crate::schema::{ParamCheck, input_schema_for, issues, output_schema_for};

fn tube() -> Value {
    json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3})
}

/// The id of the first sketch of `s`.
fn first_sketch(s: &Session) -> u64 {
    s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Sketch { .. })).map(|f| f.id).unwrap_or_else(|| panic!("no sketch"))
}

/// A session with the 600 × 400 rectangle `Frame` (its four line ids returned) and the sketch
/// `Section`, two concentric circles: a tube's wall.
fn frame_session(level: ParamCheck) -> (Session, Vec<String>) {
    let mut s = crate::schema::tests::session_at(level);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("sketch.create", json!({"plane": "XY", "name": "Frame"}));
    let rectangle = run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]}));
    run("sketch.finish", json!({}));
    run("sketch.create", json!({"plane": "XY", "name": "Section"}));
    run("sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    run("sketch.circle.center", json!({"center": [0, 0], "radius": 17}));
    run("sketch.finish", json!({}));
    let lines =
        rectangle["created"]["curves"].as_array().map(|c| c.iter().filter_map(|c| c.as_str().map(str::to_string)).collect()).unwrap_or_default();
    (s, lines)
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<FrameMemberParams>(),
        &[
            "anchor",
            "angle",
            "body_name",
            "continuous",
            "coped",
            "corner",
            "corners",
            "exact_regions",
            "fit_ends",
            "flip",
            "gap",
            "groups",
            "lines",
            "locate",
            "mirror",
            "name",
            "names",
            "next_pair",
            "offset",
            "pairs",
            "participants",
            "profile",
            "profile_custom",
            "profile_file",
            "profile_sketch",
            "profiles",
            "sketch",
            "turns",
            "up",
        ],
    );
    assert_keys(input_schema_for::<ProfileListParams>(), &["family"]);
    assert_keys(input_schema_for::<ProfilePropertiesParams>(), &["density", "profile"]);
    assert_keys(input_schema_for::<ProfileInsertParams>(), &["anchor", "angle", "at", "fixed", "profile", "sketch"]);
    assert_keys(input_schema_for::<RemoveMemberParams>(), &["members"]);
}

#[test]
fn strict_keeps_todays_errors() {
    let sketch = {
        let mut s = crate::session();
        sketch_rectangle(&mut s);
        first_sketch(&s)
    };
    let member = |extra: Value| {
        let mut p = json!({"sketch": sketch, "profile": tube()});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        ("frame.member", p)
    };
    let bar = json!({"kind": "round_bar", "diameter": 10});
    let insert = |extra: Value| {
        let mut p = json!({"profile": bar});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        ("frame.profile.insert", p)
    };
    assert_strict_keeps_todays_errors(&[
        // frame.member
        ("frame.member", json!({})),
        ("frame.member", json!({"sketch": null, "profile": tube()})),
        ("frame.member", json!({"sketch": true, "profile": tube()})),
        ("frame.member", json!({"sketch": [1], "profile": tube()})),
        ("frame.member", json!({"sketch": sketch})),
        ("frame.member", json!({"sketch": sketch, "profile": tube(), "profile_sketch": sketch})),
        ("frame.member", json!({"sketch": sketch, "profile": tube(), "profile_sketch": null})),
        ("frame.member", json!({"sketch": sketch, "profile_sketch": true})),
        ("frame.member", json!({"sketch": sketch, "profile_sketch": null})),
        ("frame.member", json!({"sketch": sketch, "profile_sketch": sketch})),
        ("frame.member", json!({"sketch": sketch, "profile_sketch": "Nowhere"})),
        ("frame.member", json!({"sketch": sketch, "profile_sketch": 99999, "profiles": 3})),
        ("frame.member", json!({"sketch": "Nowhere", "profile": tube()})),
        member(json!({"profile": null})),
        member(json!({"profile": "tube"})),
        member(json!({"profile": {}})),
        member(json!({"profile": {"kind": "hexagon"}})),
        member(json!({"profile": {"kind": 5}})),
        member(json!({"profile": {"kind": "bar", "width": 10}})),
        member(json!({"profile": {"kind": "bar", "width": 10, "height": 5, "diameter": 3}})),
        member(json!({"profile": {"kind": "bar", "width": true, "height": 5}})),
        member(json!({"profile": {"kind": "bar", "width": " ", "height": 5}})),
        member(json!({"profile": {"kind": "rect_tube", "width": 10, "height": 10, "wall": 5}})),
        member(json!({"profile": {"kind": "bar", "width": "nonsense(", "height": 5}})),
        member(json!({"profile": {"size": "RSC 999x99"}})),
        member(json!({"profile": {"size": 5}})),
        member(json!({"profile": {"size": "RSC 203x89", "height": 200}})),
        member(json!({"profile": {"size": "RSC 203x89", "kind": "angle"}})),
        member(json!({"profile": {"kind": "channel", "height": 100, "width": 50, "web": 6, "flange": 8, "flange_slope": 45}})),
        member(json!({"lines": []})),
        member(json!({"lines": "l1"})),
        member(json!({"lines": [1]})),
        member(json!({"lines": ["l1", "l1"]})),
        member(json!({"lines": (0..=MAX_MEMBERS).map(|i| format!("l{i}")).collect::<Vec<_>>()})),
        member(json!({"lines": ["nope"]})),
        member(json!({"body_name": ""})),
        member(json!({"body_name": "   "})),
        member(json!({"body_name": 5})),
        member(json!({"body_name": "x".repeat(129)})),
        member(json!({"anchor": "middle"})),
        member(json!({"anchor": 5})),
        member(json!({"anchor": ["top"]})),
        member(json!({"angle": true})),
        member(json!({"angle": ""})),
        member(json!({"angle": "x".repeat(4097)})),
        member(json!({"angle": "a lot"})),
        member(json!({"mirror": 3})),
        member(json!({"mirror": "yes"})),
        member(json!({"names": ["Rail"]})),
        member(json!({"names": {"l1": " "}})),
        member(json!({"names": {"l1": 5}})),
        member(json!({"names": {"l1": "x".repeat(129)}})),
        member(json!({"participants": 5})),
        member(json!({"participants": [5]})),
        member(json!({"participants": ["Nobody"]})),
        member(json!({"groups": []})),
        member(json!({"groups": "all"})),
        member(json!({"groups": [1]})),
        member(json!({"groups": [{}]})),
        member(json!({"groups": [{"lines": null}]})),
        member(json!({"groups": [{"lines": []}]})),
        member(json!({"groups": [{"lines": ["l1", "l1"]}]})),
        member(json!({"groups": [{"lines": ["l1"]}, {"lines": ["l1"]}]})),
        member(json!({"groups": [{"lines": ["l1"], "anchor": "middle"}]})),
        member(json!({"groups": [{"lines": ["l1"], "angle": true}]})),
        member(json!({"groups": [{"lines": ["l1"], "mirror": "yes"}]})),
        member(json!({"groups": [{"lines": ["l1"], "body_name": ""}]})),
        member(json!({"groups": [{"lines": ["l1"]}], "mirror": false})),
        member(json!({"groups": [{"lines": ["l1"], "locate": [1]}]})),
        member(json!({"groups": [{"lines": ["l1"], "locate": [0, "up"]}]})),
        member(json!({"groups": [{"lines": ["l1"], "locate": false}]})),
        member(json!({"groups": [{"lines": ["l1"], "locate": [0, 0, 0]}]})),
        member(json!({"groups": [{"lines": ["l1"], "locate": ["right", 0]}]})),
        member(json!({"groups": [{"lines": ["l1"], "locate": [null, 0]}]})),
        member(json!({"groups": [{"lines": ["l1"], "locate": [0, null]}]})),
        member(json!({"groups": [{"lines": ["l1"], "locate": [frame::MAX_PROFILE_SIZE + 1.0, 0]}]})),
        member(json!({"groups": [{"lines": ["l1"], "locate": [-frame::MAX_PROFILE_SIZE - 1.0, 0]}]})),
        member(json!({"groups": [{"lines": ["l1"], "locate": [0, frame::MAX_PROFILE_SIZE + 1.0]}]})),
        member(json!({"groups": [{"lines": ["l1"], "locate": [0, -frame::MAX_PROFILE_SIZE - 1.0]}]})),
        member(json!({"groups": [{"lines": ["l1"]}, {"lines": ["l2"], "locate": [1]}]})),
        member(json!({"groups": [{"lines": ["l1"]}], "locate": [0, 0]})),
        // frame.profile.list
        ("frame.profile.list", json!({"family": "XYZ"})),
        ("frame.profile.list", json!({"family": 5})),
        ("frame.profile.list", json!({"family": "rsc"})),
        // frame.profile.properties
        ("frame.profile.properties", json!({})),
        ("frame.profile.properties", json!({"profile": null})),
        ("frame.profile.properties", json!({"profile": {"kind": "hexagon"}})),
        ("frame.profile.properties", json!({"profile": {"kind": "round_bar"}})),
        ("frame.profile.properties", json!({"profile": {"kind": "round_bar", "diameter": -1}})),
        ("frame.profile.properties", json!({"profile": bar, "density": -1})),
        ("frame.profile.properties", json!({"profile": bar, "density": 0})),
        ("frame.profile.properties", json!({"profile": bar, "density": "steel"})),
        ("frame.profile.properties", json!({"profile": bar, "density": 1e7})),
        ("frame.profile.properties", json!({"profile": bar, "density": true})),
        // frame.profile.insert
        ("frame.profile.insert", json!({})),
        ("frame.profile.insert", json!({"profile": {"kind": "bar", "width": 5}})),
        insert(json!({"at": "here"})),
        insert(json!({"at": [1]})),
        insert(json!({"at": [1e300, 0]})),
        insert(json!({"at": {"x": 1}})),
        insert(json!({"anchor": "middle"})),
        insert(json!({"anchor": 3})),
        insert(json!({"angle": "a lot"})),
        insert(json!({"angle": 1e7})),
        insert(json!({"fixed": 3})),
        insert(json!({"fixed": "false"})),
        insert(json!({"sketch": true})),
        insert(json!({"sketch": -1})),
        insert(json!({"sketch": 1.5})),
        insert(json!({"sketch": "Nowhere"})),
        // No sketch is being edited, and none is named.
        insert(json!({})),
        // frame.remove_member
        ("frame.remove_member", json!({})),
        ("frame.remove_member", json!({"members": null})),
        ("frame.remove_member", json!({"members": []})),
        ("frame.remove_member", json!({"members": "pair1"})),
        ("frame.remove_member", json!({"members": [{"feature": 1}]})),
        ("frame.remove_member", json!({"members": [{"feature": true, "line": "pair1"}]})),
        ("frame.remove_member", json!({"members": [{"feature": 1, "line": "pair1", "extra": 1}]})),
        ("frame.remove_member", json!({"members": (0..=MAX_MEMBERS).map(|_| json!({"feature": 1, "line": "l"})).collect::<Vec<_>>()})),
        ("frame.remove_member", json!({"members": [{"feature": "Nowhere", "line": "pair1"}]})),
        // frame.multi_trim (the design has no Frame Member: the feature is what is wrong)
        ("frame.multi_trim", json!({})),
        ("frame.multi_trim", json!({"feature": true, "members": ["a", "b"]})),
        ("frame.multi_trim", json!({"feature": "Nowhere", "members": ["a", "b"]})),
        ("frame.multi_trim", json!({"feature": sketch, "members": ["a", "b"], "kind": "butt"})),
    ]);
}

/// Each key is read as its handler reads it: a call the handler takes has no issue, and a call
/// it refuses over a key has one. (A call with a key the handler ignores is told apart below.)
#[test]
fn the_types_read_each_key_as_the_handlers_do() {
    let (base, lines) = frame_session(ParamCheck::Off);
    let line = lines.first().cloned().unwrap_or_default();
    let member = |extra: Value| {
        let mut p = json!({"sketch": "Frame", "profile": tube()});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        p
    };
    let section = |extra: Value| {
        let mut p = json!({"sketch": "Frame", "profile_sketch": "Section"});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        p
    };
    // (call, whether the handler takes it)
    let cases = [
        (member(json!({})), true),
        (member(json!({"lines": [line]})), true),
        (member(json!({"lines": null})), true),
        (member(json!({"lines": []})), false),
        (member(json!({"lines": [line, line]})), false),
        (member(json!({"groups": [{"lines": [line]}]})), true),
        (member(json!({"groups": [{"lines": [line], "locate": null}]})), true),
        (member(json!({"groups": [{"lines": [line], "locate": [frame::MAX_PROFILE_SIZE, -frame::MAX_PROFILE_SIZE]}]})), true),
        (member(json!({"groups": [{"lines": [line], "locate": [-frame::MAX_PROFILE_SIZE, frame::MAX_PROFILE_SIZE]}]})), true),
        (member(json!({"groups": [{"lines": [line], "locate": [frame::MAX_PROFILE_SIZE + 1.0, 0]}]})), false),
        (member(json!({"groups": [{"lines": [line], "locate": [0, -frame::MAX_PROFILE_SIZE - 1.0]}]})), false),
        (member(json!({"body_name": "Rail"})), true),
        (member(json!({"body_name": "  Rail  "})), true),
        (member(json!({"body_name": null})), true),
        (member(json!({"body_name": "x".repeat(128)})), true),
        (member(json!({"body_name": "x".repeat(129)})), false),
        (member(json!({"body_name": " "})), false),
        (member(json!({"anchor": "bottom_left"})), true),
        (member(json!({"anchor": null})), true),
        (member(json!({"anchor": "Top"})), false),
        (member(json!({"angle": "90 deg"})), true),
        (member(json!({"angle": 45})), true),
        (member(json!({"angle": " 30 deg "})), true),
        (member(json!({"angle": null})), true),
        (member(json!({"angle": ""})), false),
        (member(json!({"angle": 1e9})), false),
        (member(json!({"mirror": true})), true),
        (member(json!({"mirror": null})), true),
        (member(json!({"mirror": 1})), false),
        (member(json!({"names": {line.clone(): " Mine "}})), true),
        (member(json!({"names": {}})), true),
        (member(json!({"names": null})), true),
        (member(json!({"names": {line.clone(): ""}})), false),
        (member(json!({"names": [line]})), false),
        (member(json!({"name": "Frame members"})), true),
        (member(json!({"participants": "*"})), true),
        (member(json!({"participants": ["*"]})), true),
        (member(json!({"participants": null})), true),
        (member(json!({"participants": [3]})), false),
        (member(json!({"participants": {"a": 1}})), false),
        (member(json!({"profile": {"kind": "bar", "width": "40 mm", "height": 10, "corner_radius": 0}})), true),
        (member(json!({"profile": {"kind": "bar", "width": 40}})), false),
        (member(json!({"profile": {"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7, "root_radius": null}})), false),
        (section(json!({})), true),
        (section(json!({"profiles": "all"})), true),
        (section(json!({"profiles": [{"point": [0, 0]}], "exact_regions": true})), true),
        (section(json!({"profiles": [0]})), true),
        (section(json!({"profiles": "none"})), false),
        (section(json!({"profiles": null})), false),
        (section(json!({"profiles": []})), false),
        // Keys the handler never reads in this form: no issue, and the call is as good as without.
        (member(json!({"profiles": "none", "exact_regions": "yes"})), true),
        (member(json!({"profiles": null})), true),
    ];
    let workers = std::thread::available_parallelism().map_or(2, usize::from).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers.min(cases.len()))
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some((p, takes)) = cases.get(idx) else { break };
                            let mut s = base.scratch();
                            s.param_check = ParamCheck::Off;
                            let outcome = s.execute("frame.member", p);
                            assert_eq!(outcome.is_ok(), *takes, "{p}: {outcome:?}");
                            assert_eq!(issues("frame.member", p).is_empty(), *takes, "{p}: {:?}", issues("frame.member", p));
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });

    // One of `profile` and `profile_sketch`: with both or neither the handler refuses before it
    // reads the section's keys, and the check, which can't see the design, leaves it that.
    for p in [
        json!({"sketch": "Frame", "profile": tube(), "profile_sketch": "Section"}),
        json!({"sketch": "Frame", "profile": tube(), "profile_sketch": "Section", "profiles": "none", "exact_regions": 1}),
        json!({"sketch": "Frame", "profile": null, "profile_sketch": null}),
        json!({"sketch": "Frame"}),
        json!({"sketch": "Frame", "profiles": "none"}),
    ] {
        let mut s = base.scratch();
        s.param_check = ParamCheck::Off;
        let error = s.execute("frame.member", &p).unwrap_err().to_string();
        assert!(error.contains("`profile`") && error.contains("one of them"), "{p}: {error}");
        assert!(issues("frame.member", &p).is_empty(), "{p}: {:?}", issues("frame.member", &p));
    }

    // The properties and insert commands.
    let mut s = base.scratch();
    s.param_check = ParamCheck::Off;
    let bar = json!({"kind": "round_bar", "diameter": 10});
    for (p, takes) in [
        (json!({"profile": bar}), true),
        (json!({"profile": bar, "density": 7850}), true),
        (json!({"profile": bar, "density": null}), true),
        (json!({"profile": bar, "density": 1e6}), true),
        (json!({"profile": bar, "density": 1e6 + 1.0}), false),
        (json!({"profile": bar, "density": 0}), false),
        (json!({"profile": bar, "density": "7850"}), false),
    ] {
        let outcome = s.execute("frame.profile.properties", &p);
        assert_eq!(outcome.is_ok(), takes, "{p}: {outcome:?}");
        assert_eq!(issues("frame.profile.properties", &p).is_empty(), takes, "{p}");
    }
    s.execute("sketch.create", &json!({"plane": "XY"})).unwrap_or_else(|e| panic!("{e}"));
    for (p, takes) in [
        (json!({"profile": bar}), true),
        (json!({"profile": bar, "at": [3, 4], "anchor": "centroid", "angle": 0.5, "fixed": false}), true),
        (json!({"profile": bar, "at": {"x": 3, "y": 4}}), true),
        (json!({"profile": bar, "at": null, "anchor": null, "angle": null, "fixed": null, "sketch": null}), true),
        (json!({"profile": bar, "angle": -1e6}), true),
        (json!({"profile": bar, "angle": 1e6 + 1.0}), false),
        (json!({"profile": bar, "at": [1, 2, 3]}), false),
        (json!({"profile": bar, "fixed": 0}), false),
        (json!({"profile": bar, "anchor": "CENTER"}), false),
        (json!({"profile": bar, "sketch": 1.5}), false),
    ] {
        let outcome = s.execute("frame.profile.insert", &p);
        assert_eq!(outcome.is_ok(), takes, "{p}: {outcome:?}");
        assert_eq!(issues("frame.profile.insert", &p).is_empty(), takes, "{p}");
    }
}

/// With a built-in profile, a `profiles` or `exact_regions` that couldn't be read is no warning;
/// with a profile sketch it is, and says what the handler says.
#[test]
fn a_section_sketchs_keys_count_only_with_a_section_sketch() {
    let messages = |p: Value| issues("frame.member", &p).into_iter().map(|i| i.message).collect::<Vec<_>>();
    assert_eq!(messages(json!({"sketch": 1, "profile": tube(), "profiles": 7, "exact_regions": []})), Vec::<String>::new());
    assert_eq!(messages(json!({"sketch": 1, "profile_sketch": 2, "profiles": "none"})), ["`profiles` must be \"all\" or a list"]);
    assert_eq!(messages(json!({"sketch": 1, "profile_sketch": 2, "exact_regions": "yes"})), ["`exact_regions` must be true or false"]);
}

/// The schemas say what the handlers need: `sketch` or `pairs` and a profile are required, `profile` and
/// `profile_sketch` are alternatives, and values have the shape the handlers read.
#[test]
fn the_schemas_take_what_the_handlers_read() {
    let takes = |schema: schemars::Schema, cases: &[(Value, bool)]| {
        let schema = schema.as_value();
        for (p, takes) in cases {
            assert_eq!(conforms(schema, schema, p), *takes, "{p}");
        }
    };
    let bar = json!({"kind": "round_bar", "diameter": 10});
    takes(
        input_schema_for::<FrameMemberParams>(),
        &[
            (json!({"sketch": "Frame", "profile": tube()}), true),
            (json!({"sketch": 3, "profile_sketch": "Section"}), true),
            (json!({"sketch": 3, "profile_sketch": 4, "profiles": [{"point": [0, 0]}], "exact_regions": true}), true),
            (
                json!({
                    "sketch": "Frame", "lines": ["l1", "l2"], "profile": {"kind": "bar", "width": "w", "height": 5, "corner_radius": 1},
                    "anchor": "top_left", "angle": "90 deg", "mirror": true, "name": "N", "body_name": "Rail",
                    "names": {"l1": "A"}, "participants": ["*"]
                }),
                true,
            ),
            (json!({"profile": tube(), "pairs": [{"a": {"vertex": [0, 0, 0]}, "b": {"sketch": 3, "point": "p2"}}]}), true),
            (
                json!({"sketch": 3, "profile": tube(), "pairs": [{"id": "pair2", "a": {"type": "origin"}, "b": {"construct_point": "P"}}], "next_pair": 3}),
                true,
            ),
            (json!({"profile": tube(), "pairs": []}), false),
            (json!({"profile": tube(), "pairs": [{"a": {"vertex": [0, 0, 0]}, "b": {"vertex": [1, 0, 0]}, "c": 1}]}), false),
            (json!({"profile": tube(), "pairs": [{"a": {"vertex": [0, 0, 0]}, "b": {"vertex": [1, 0, 0]}}], "next_pair": -1}), false),
            (json!({"profile": tube()}), false),
            (json!({"sketch": "Frame"}), false),
            (json!({"sketch": "Frame", "profile": tube(), "profile_sketch": "Section"}), false),
            (json!({"sketch": "Frame", "profile": {"kind": "hexagon"}}), false),
            (json!({"sketch": "Frame", "profile": {"kind": "bar", "width": 5}}), false),
            (json!({"sketch": "Frame", "profile": {"kind": "bar", "width": 5, "height": 5, "wall": 1}}), false),
            (json!({"sketch": true, "profile": tube()}), false),
            (json!({"sketch": "Frame", "profile": tube(), "lines": []}), false),
            (json!({"sketch": "Frame", "profile": tube(), "lines": ["a", "a"]}), false),
            (json!({"sketch": "Frame", "profile": tube(), "anchor": "middle"}), false),
            (json!({"sketch": "Frame", "profile": tube(), "angle": true}), false),
            (json!({"sketch": "Frame", "profile": tube(), "body_names": ["a"]}), false),
            (json!({"sketch": "Frame", "profile": {"size": "RSC 203x89"}}), true),
            (json!({"sketch": "Frame", "profile": {"size": "RSC 203x89", "kind": "channel"}}), true),
            (json!({"sketch": "Frame", "profile": {"size": "RSC 203x89", "height": 200}}), false),
            (json!({"sketch": "Frame", "profile": {"size": ""}}), false),
            // A corner override needs its type, as `kind` or an older `corner`, one of them.
            (json!({"sketch": "Frame", "profile": tube(), "corners": [{"members": ["l1", "l2"], "kind": "butt", "gap": "2 mm"}]}), true),
            (json!({"sketch": "Frame", "profile": tube(), "corners": [{"members": ["l1", {"line": "l2"}], "corner": "mitre", "flip": true}]}), true),
            (json!({"sketch": "Frame", "profile": tube(), "corners": [{"members": ["l1", "l2"]}]}), false),
            (json!({"sketch": "Frame", "profile": tube(), "corners": [{"members": ["l1", "l2"], "flip": false}]}), false),
            (json!({"sketch": "Frame", "profile": tube(), "corners": [{"members": ["l1", "l2"], "kind": "butt", "corner": "butt"}]}), false),
            (
                json!({"sketch": "Frame", "profile": {"kind": "channel", "height": 100, "width": 50, "web": 6, "flange": 8, "flange_slope": "5 deg"}}),
                true,
            ),
        ],
    );
    takes(
        input_schema_for::<ProfileListParams>(),
        &[(json!({}), true), (json!({"family": "RSC"}), true), (json!({"family": "rsc"}), false), (json!({"kind": "bar"}), false)],
    );
    takes(
        input_schema_for::<ProfilePropertiesParams>(),
        &[
            (json!({"profile": bar}), true),
            (json!({"profile": bar, "density": 7850}), true),
            (json!({"profile": bar, "density": null}), true),
            (json!({"profile": bar, "density": 0}), false),
            (json!({"profile": bar, "density": 1e6 + 1.0}), false),
            (json!({"density": 7850}), false),
            (json!({"profile": {"kind": "round_bar"}}), false),
        ],
    );
    takes(
        input_schema_for::<ProfileInsertParams>(),
        &[
            (json!({"profile": bar}), true),
            (json!({"profile": bar, "at": [1, 2], "anchor": "bottom", "angle": 2.5, "fixed": false, "sketch": "S"}), true),
            (json!({"profile": bar, "at": {"x": 1, "y": 2}, "sketch": 4}), true),
            (json!({}), false),
            (json!({"profile": bar, "at": [1, 2, 3]}), false),
            (json!({"profile": bar, "angle": 2e6}), false),
            (json!({"profile": bar, "fixed": "yes"}), false),
            (json!({"profile": bar, "sketch": 1.5}), false),
        ],
    );
}

// ---------------------------------------------------------------------------------------------
// Corner entries and frame.multi_trim (#17854)

#[test]
fn a_corner_entry_reads_both_shapes() {
    let lines = |c: &frame::CornerOverride| c.lines().map(str::to_string).collect::<Vec<_>>();
    // Members as ids or objects, `kind` or an older `corner`, the gap a number or an expression.
    for (entry, gap) in [
        (json!({"members": ["l1", "l2"], "kind": "butt"}), None),
        (json!({"members": [{"line": "l1"}, {"feature": "Frame Member1", "line": "l2"}], "kind": "butt"}), None),
        (json!({"members": ["l1", {"line": "l2"}], "corner": "butt", "gap": 2}), Some("2")),
        (json!({"members": ["l1", "l2"], "kind": "butt", "gap": "g + 1 mm"}), Some("g + 1 mm")),
        (json!({"members": ["l1", "l2"], "kind": "butt", "gap": null, "flip": null}), None),
    ] {
        let (c, flip) = super::corner_entry(&entry).unwrap_or_else(|| panic!("{entry}"));
        assert_eq!(lines(&c), ["l1", "l2"], "{entry}");
        assert_eq!((c.kind, c.gap.as_deref(), flip), (frame::CornerType::Butt, gap, None), "{entry}");
        assert!(serde_json::from_value::<super::CornersParam>(json!([entry])).is_ok(), "{entry}");
    }
    let (_, flip) = super::corner_entry(&json!({"members": ["l1", "l2"], "kind": "auto", "flip": true})).unwrap();
    assert_eq!(flip, Some(true));
    // A Flip that isn't true or false, `kind` and `corner` both, no type, a member that is no id: refused.
    for entry in [
        json!({"members": ["l1", "l2"], "kind": "butt", "flip": "yes"}),
        json!({"members": ["l1", "l2"], "kind": "butt", "flip": 1}),
        json!({"members": ["l1", "l2"], "kind": "butt", "corner": "butt"}),
        json!({"members": ["l1", "l2"]}),
        json!({"members": ["l1", 2], "kind": "butt"}),
        json!({"members": ["l1", "l2"], "kind": "butt", "gap": [1]}),
        json!("l1"),
    ] {
        assert!(super::corner_entry(&entry).is_none(), "{entry}");
        let e = serde_json::from_value::<super::CornersParam>(json!([entry])).unwrap_err().to_string();
        assert!(e.contains("`corners` entries must be"), "{entry}: {e}");
    }
}

#[test]
fn the_multi_trim_schema_takes_what_the_handler_reads() {
    assert_keys(input_schema_for::<MultiTrimParams>(), &["coped", "feature", "flip", "gap", "kind", "members", "remove"]);
    let schema = input_schema_for::<MultiTrimParams>();
    let schema = schema.as_value();
    for (p, takes) in [
        (json!({"feature": "Frame Member1", "members": ["l1", "l2"], "kind": "mitre", "gap": "2 mm"}), true),
        (json!({"feature": 3, "members": ["l2", {"line": "l1"}], "kind": "butt", "flip": true}), true),
        (json!({"feature": "F", "members": [{"feature": "F", "line": "l1"}, "l2"], "remove": true}), true),
        (json!({"feature": "F", "members": ["l1", "l2"], "gap": 2}), true),
        (json!({"feature": "F", "members": ["l1", "l2"], "kind": "butt", "coped": true}), true),
        (json!({"feature": "F", "members": ["l1", "l2"], "coped": "yes"}), false),
        (json!({"feature": "F", "members": ["l1"]}), false),
        (json!({"feature": "F", "members": ["l1", 2]}), false),
        (json!({"feature": "F", "members": ["l1", "l2"], "kind": "coped_butt"}), false),
        (json!({"feature": "F", "members": ["l1", "l2"], "flip": "yes"}), false),
        (json!({"feature": "F", "members": ["l1", "l2"], "corner": "butt"}), false),
        (json!({"members": ["l1", "l2"]}), false),
        (json!({"feature": "F"}), false),
        (json!(["F", "l1", "l2"]), false),
        (json!("F"), false),
    ] {
        assert_eq!(conforms(schema, schema, &p), takes, "{p}");
    }
}

#[test]
fn the_multi_trim_types_read_each_key_as_the_handler_does() {
    let (mut base, lines) = frame_session(ParamCheck::Off);
    base.execute("frame.member", &json!({"sketch": "Frame", "profile": tube(), "corner": "mitre", "name": "Rect"})).unwrap_or_else(|e| panic!("{e}"));
    let (a, b) = (lines.first().cloned().unwrap_or_default(), lines.get(1).cloned().unwrap_or_default());
    let trim = |extra: Value| {
        let mut p = json!({"feature": "Rect", "members": [a, b]});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        p
    };
    let cases = [
        (trim(json!({})), true),
        (trim(json!({"kind": "mitre", "gap": "2 mm"})), true),
        (trim(json!({"kind": null, "flip": null, "gap": null, "remove": null})), true),
        (trim(json!({"flip": true})), true),
        (trim(json!({"members": [{"line": b}, a]})), true),
        (trim(json!({"kind": "weld"})), false),
        (trim(json!({"kind": "coped_butt"})), false),
        (trim(json!({"flip": 1})), false),
        (trim(json!({"gap": [2]})), false),
        (trim(json!({"remove": "yes"})), false),
        (trim(json!({"members": [a]})), false),
        (trim(json!({"members": "l1"})), false),
    ];
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(cases.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some((p, takes)) = cases.get(idx) else { break };
                            let mut s = base.scratch();
                            s.param_check = ParamCheck::Off;
                            let outcome = s.execute("frame.multi_trim", p);
                            assert_eq!(outcome.is_ok(), *takes, "{p}: {outcome:?}");
                            assert_eq!(issues("frame.multi_trim", p).is_empty(), *takes, "{p}: {:?}", issues("frame.multi_trim", p));
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// The "not blank" patterns are the shared one, which `conforms` doesn't read: pin where they are.
#[test]
fn the_name_patterns_are_the_blank_pattern() {
    let blank = crate::schema::types::not_blank_pattern();
    let member = input_schema_for::<FrameMemberParams>();
    let member = member.as_value();
    assert_eq!(member["properties"]["body_name"]["anyOf"][0]["$ref"], json!("#/$defs/MemberName"));
    assert_eq!(member["$defs"]["MemberName"]["pattern"], json!(blank));
    assert_eq!(member["$defs"]["MemberNames"]["additionalProperties"]["pattern"], json!(blank));
    let properties = input_schema_for::<ProfilePropertiesParams>();
    let properties = properties.as_value();
    let kinds = properties["$defs"]["ProfileParam"]["anyOf"].as_array().cloned().unwrap_or_default();
    // One schema per kind, and one for a standard size by name.
    assert_eq!(kinds.len(), frame::profile_kinds().len() + 1);
    assert_eq!(kinds[0]["properties"]["width"]["anyOf"][1]["pattern"], json!(blank));
}

/// The warning for what a key gets wrong, and the check that every built-in kind is described.
#[test]
fn the_check_names_what_is_wrong_with_a_key() {
    let issues = |id: &str, p: Value| crate::schema::issues(id, &p).into_iter().map(|i| i.message).collect::<Vec<_>>();
    assert_eq!(issues("frame.profile.properties", json!({"profile": {"kind": "hexagon"}})).len(), 1);
    assert_eq!(
        issues("frame.profile.properties", json!({"profile": {"kind": "bar", "width": 1, "height": 1, "wall": 1}})),
        ["`profile`: a bar profile has no dimension `wall`"]
    );
    assert_eq!(issues("frame.profile.properties", json!({"profile": {"kind": "bar"}})), ["`profile`: a bar profile needs `width`"]);
    assert_eq!(
        issues("frame.profile.properties", json!({"profile": {"kind": "round_bar", "diameter": 1}, "density": -3})),
        ["`density` must be a positive number of kg/m³ (at most 1e6)"]
    );
    assert_eq!(
        issues("frame.profile.insert", json!({"profile": {"kind": "round_bar", "diameter": 1}, "at": 3})),
        ["`at` must be [x, y] in sketch millimetres"]
    );
    assert_eq!(
        issues("frame.profile.insert", json!({"profile": {"kind": "round_bar", "diameter": 1}, "fixed": "no"})),
        ["`fixed` must be true or false"]
    );
    assert_eq!(issues("frame.member", json!({"sketch": 1, "profile": tube(), "mirror": "no"})), ["`mirror` must be true or false"]);
    assert_eq!(issues("frame.member", json!({"sketch": 1, "profile": tube(), "lines": ["a", "a"]})), ["line `a` is listed twice"]);
    assert_eq!(
        issues("frame.member", json!({"sketch": 1, "profile": tube(), "body_names": ["a"]})),
        ["unknown key `body_names`; did you mean `body_name`?"]
    );
    // The schemas describe every built-in kind with its dimensions, and its example is one.
    let schema = input_schema_for::<ProfilePropertiesParams>();
    let schema = schema.as_value();
    for kind in frame::profile_kinds() {
        let example = serde_json::to_value(&kind.example).unwrap_or_default();
        let profile = json!({"profile": example});
        assert!(conforms(schema, schema, &profile), "{profile}");
        assert!(crate::schema::issues("frame.profile.properties", &profile).is_empty(), "{profile}");
    }
}

fn matches(schema: schemars::Schema, id: &str, reply: &Value) {
    let schema = schema.as_value();
    assert!(conforms(schema, schema, reply), "{id}: {reply} doesn't match {schema}");
    assert!(reply.get("param_warnings").is_none(), "{id}: {reply}");
}

/// The library's list and properties replies match the output schemas and are what the handlers
/// built before the typed replies: the same JSON.
#[test]
fn profile_library_replies_match_the_output_schema() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    let listed = run("frame.profile.list", json!({}));
    matches(output_schema_for::<ProfileListResult>(), "frame.profile.list", &listed);
    assert_eq!(listed["kinds"], json!(frame::profile_kinds()));
    let families: Vec<&str> = listed["sizes"].as_array().into_iter().flatten().filter_map(|f| f["family"].as_str()).collect();
    assert_eq!(families, ["RSC", "PFC", "RSA", "UA", "SHS", "RHS", "CHS", "IPE", "HEA", "HEB", "HEM", "UPE", "UPN"]);
    let only = run("frame.profile.list", json!({"family": "CHS"}));
    matches(output_schema_for::<ProfileListResult>(), "frame.profile.list", &only);
    assert_eq!(only["sizes"].as_array().map(Vec::len), Some(1), "{only}");
    let sized = run("frame.profile.properties", json!({"profile": {"size": "RSC 203x89"}}));
    matches(output_schema_for::<ProfilePropertiesResult>(), "frame.profile.properties", &sized);
    assert_eq!(sized["size"], json!("RSC 203x89"));
    let kinds = listed["kinds"].as_array().cloned().unwrap_or_default();
    assert_eq!(kinds.len(), 7);
    for kind in &kinds {
        let r = run("frame.profile.properties", json!({"profile": kind["example"]}));
        matches(output_schema_for::<ProfilePropertiesResult>(), "frame.profile.properties", &r);
        let profile: frame::Profile = serde_json::from_value(kind["example"].clone()).unwrap_or_else(|e| panic!("{e}"));
        let region = profile.region().unwrap_or_else(|e| panic!("{e}"));
        let sec = frame::section(&region);
        assert_eq!(
            r,
            json!({
                "profile": profile.filled(), "area": sec.area, "centroid": sec.centroid, "ixx": sec.ixx, "iyy": sec.iyy, "ixy": sec.ixy,
                "width": sec.width, "height": sec.height
            })
        );
    }
    let heavy = run("frame.profile.properties", json!({"profile": tube(), "density": 7850}));
    matches(output_schema_for::<ProfilePropertiesResult>(), "frame.profile.properties", &heavy);
    let area = heavy["area"].as_f64().unwrap_or_default();
    assert_eq!(heavy["mass_per_m"], json!(area * 1e-6 * 7850.0), "{heavy}");
    assert_eq!(heavy["profile"]["outer_radius"], json!(6.0), "{heavy}");
    // Dimensions as expressions, in a design with parameters.
    run("parameters.add", json!({"name": "wall", "expression": "3 mm"}));
    let by_parameter =
        run("frame.profile.properties", json!({"profile": {"kind": "rect_tube", "width": "40 mm", "height": 40, "wall": "wall"}, "density": null}));
    matches(output_schema_for::<ProfilePropertiesResult>(), "frame.profile.properties", &by_parameter);
    assert_eq!(by_parameter["area"], run("frame.profile.properties", json!({"profile": tube()}))["area"]);

    // A misspelt key still runs in Warn and says so, with a reply that matches.
    for (id, p) in [("frame.profile.list", json!({"kinds": true})), ("frame.profile.properties", json!({"profile": tube(), "densty": 7850}))] {
        let warned = run(id, p);
        assert!(warned["param_warnings"].as_array().is_some_and(|w| w.len() == 1), "{warned}");
        let schema =
            if id == "frame.profile.list" { output_schema_for::<ProfileListResult>() } else { output_schema_for::<ProfilePropertiesResult>() };
        assert!(conforms(schema.as_value(), schema.as_value(), &warned), "{warned}");
    }
}

/// Insert a profile in every form, in Warn: each reply matches its output schema, carries no
/// warning and is what the handler built before.
#[test]
fn insert_replies_match_the_output_schema() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    let made = run("sketch.create", json!({"plane": "XY", "name": "Drawing"}));
    let id = made["sketch"].clone();
    let plain = run("frame.profile.insert", json!({"profile": tube()}));
    matches(output_schema_for::<ProfileInsertResult>(), "frame.profile.insert", &plain);
    assert_eq!(plain["created"]["curves"].as_array().map(Vec::len), Some(16), "{plain}");
    assert!(plain["sketch"]["solved"].is_boolean() && plain["sketch"]["dof"].is_u64(), "{plain}");
    let mut keys: Vec<&String> = plain.as_object().map(|o| o.keys().collect()).unwrap_or_default();
    keys.sort();
    assert_eq!(keys, ["created", "section", "sketch"]);
    let mut created: Vec<&String> = plain["created"].as_object().map(|o| o.keys().collect()).unwrap_or_default();
    created.sort();
    assert_eq!(created, ["constraints", "curves", "dimensions", "points"]);
    let section = run("frame.profile.properties", json!({"profile": tube()}));
    // The section is what the library computes for the profile, not just what the other command says.
    let profile: frame::Profile = serde_json::from_value(tube()).unwrap_or_else(|e| panic!("{e}"));
    let sec = frame::section(&profile.region().unwrap_or_else(|e| panic!("{e}")));
    assert_eq!(plain["section"]["area"], json!(sec.area), "{plain}");
    assert_eq!(plain["section"]["centroid"], json!(sec.centroid), "{plain}");
    assert_eq!(plain["section"]["profile"], serde_json::to_value(profile.filled()).unwrap_or_default(), "{plain}");
    assert_eq!(plain["section"], section);
    let placed = run(
        "frame.profile.insert",
        json!({
            "profile": {"kind": "channel", "height": "60 mm", "width": 45, "web": 5, "flange": 6},
            "at": [100, 50], "anchor": "bottom_left", "angle": 0.5, "fixed": false, "sketch": "Drawing"
        }),
    );
    matches(output_schema_for::<ProfileInsertResult>(), "frame.profile.insert", &placed);
    let by_id = run(
        "frame.profile.insert",
        json!({"profile": {"kind": "round_bar", "diameter": 20}, "sketch": id, "at": {"x": -50, "y": 5}, "anchor": null}),
    );
    matches(output_schema_for::<ProfileInsertResult>(), "frame.profile.insert", &by_id);
    assert_eq!(by_id["created"]["curves"].as_array().map(Vec::len), Some(1), "{by_id}");
    // A misspelt key still runs in Warn, and says so, with a reply that matches.
    let warned = run("frame.profile.insert", json!({"profile": {"kind": "round_bar", "diameter": 5}, "sketch": "Drawing", "ancor": "center"}));
    assert_eq!(warned["param_warnings"], json!(["unknown key `ancor`; did you mean `anchor`?"]), "{warned}");
    let schema = output_schema_for::<ProfileInsertResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &warned), "{warned}");
}

/// Members in every form, in Warn: each reply matches `FeatureResult` and carries no warning.
#[test]
fn member_replies_match_the_output_schema() {
    let (base, lines) = frame_session(ParamCheck::Warn);
    let first = lines.first().cloned().unwrap_or_default();
    let second = lines.get(1).cloned().unwrap_or_default();
    let calls = [
        json!({"sketch": "Frame", "profile": tube()}),
        json!({"sketch": "Frame", "profile": {"kind": "angle", "width": 60, "height": 40, "thickness": "5 mm"}, "lines": [first], "anchor": "bottom_left"}),
        json!({"sketch": "Frame", "profile": tube(), "lines": [first, second], "angle": "90 deg", "mirror": true, "name": "Rails", "body_name": "Rail"}),
        json!({"sketch": "Frame", "profile": tube(), "lines": [first], "angle": 45, "names": {first.clone(): "Chosen"}, "participants": "*"}),
        json!({"sketch": "Frame", "profile": tube(), "lines": null}),
        json!({"sketch": "Frame", "profile_sketch": "Section"}),
        json!({"sketch": "Frame", "profile_sketch": "Section", "profiles": [{"point": [0, 0]}], "exact_regions": true, "lines": [first], "anchor": "center"}),
        json!({"sketch": "Frame", "profile_sketch": "Section", "profiles": "all", "mirror": false, "angle": null, "names": null}),
    ];
    let schema = output_schema_for::<FeatureResult>();
    crate::run_parallel(calls.len() + 2, |idx| {
        let mut s = base.scratch();
        if idx < calls.len() {
            let p = &calls[idx];
            let reply = s.execute("frame.member", p).unwrap_or_else(|e| panic!("{p}: {e}"));
            matches(schema.clone(), "frame.member", &reply);
            assert!(reply["created_bodies"].as_array().is_some_and(|b| !b.is_empty()), "{p}: {reply}");
        } else if idx == calls.len() {
            // By the id of the sketch.
            let by_id = s_first_sketch_call(&mut s, &first);
            matches(schema.clone(), "frame.member", &by_id);
        } else {
            // A misspelt key still runs in Warn, and says so, with a reply that matches.
            let warned = s
                .execute("frame.member", &json!({"sketch": "Frame", "profile": tube(), "lines": [first], "profil": 1}))
                .unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(warned["param_warnings"], json!(["unknown key `profil`; did you mean `profile`?"]), "{warned}");
            assert!(conforms(schema.as_value(), schema.as_value(), &warned), "{warned}");
        }
    });
}

fn s_first_sketch_call(s: &mut Session, line: &str) -> Value {
    let id = first_sketch(s);
    s.execute("frame.member", &json!({"sketch": id, "profile": tube(), "lines": [line]})).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn groups_are_in_the_contract_and_run_in_strict_mode() {
    let (mut s, lines) = frame_session(ParamCheck::Strict);
    let p = json!({"sketch": "Frame", "profile": tube(), "groups": [
        {"lines": [&lines[0]], "anchor": "bottom_left", "angle": "90 deg", "mirror": true, "body_name": "Rail"},
        {"lines": [&lines[1]], "anchor": null, "locate": [10, 5], "angle": null, "mirror": null, "body_name": null}
    ]});
    assert!(issues("frame.member", &p).is_empty(), "{:?}", issues("frame.member", &p));
    let schema = input_schema_for::<FrameMemberParams>();
    assert!(conforms(schema.as_value(), schema.as_value(), &p));
    let reply = s.execute("frame.member", &p).unwrap();
    matches(output_schema_for::<FeatureResult>(), "frame.member", &reply);
    assert_eq!(reply["created_bodies"].as_array().unwrap().len(), 2);
}

#[test]
fn the_group_contract_retains_flat_corner_and_pair_options_and_refuses_joined_groups() {
    let schema = input_schema_for::<FrameMemberParams>();
    let valid = |p: &Value| conforms(schema.as_value(), schema.as_value(), p);
    let groups = json!([{"lines": ["a"]}, {"lines": ["b"]}]);
    assert!(valid(&json!({"sketch": 1, "profile": tube(), "groups": groups, "corner": "none"})));
    for extra in [
        json!({"corner": "auto"}),
        json!({"corner": "butt"}),
        json!({"fit_ends": true}),
        json!({"coped": true}),
        json!({"flip": true}),
        json!({"gap": "0 mm"}),
        json!({"pairs": [{"a": {"type": "origin"}, "b": {"vertex": [0, 0, 10]}}]}),
    ] {
        let mut p = json!({"sketch": 1, "profile": tube(), "groups": groups});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        assert!(!valid(&p), "{p}");
    }
    // Main's normal sketch-or-pairs and profile alternatives remain in allOf.
    assert!(valid(
        &json!({"profile": tube(), "pairs": [{"a": {"type": "origin"}, "b": {"vertex": [0, 0, 10]}}], "corner": "auto", "fit_ends": true, "coped": true, "gap": "2 mm"})
    ));
    assert!(valid(&json!({"sketch": 1, "profile": tube(), "groups": [{"lines": ["a"]}], "corner": "auto"})));
    assert!(!valid(&json!({"profile": tube(), "groups": groups})));
    assert!(!valid(&json!({"sketch": 1, "groups": groups})));
    assert!(!valid(&json!({"sketch": 1, "profile": tube(), "profile_sketch": 2, "groups": groups})));
}

#[test]
fn the_group_schema_requires_lines_and_refuses_mixed_placement() {
    let schema = input_schema_for::<FrameMemberParams>();
    for (extra, takes) in [
        (json!({"groups": [{"lines": ["l1"]}]}), true),
        (json!({"groups": null}), true),
        (json!({"groups": []}), false),
        (json!({"groups": vec![json!({"lines": ["l1"]}); MAX_MEMBERS + 1]}), false),
        (json!({"groups": "all"}), false),
        (json!({"groups": [1]}), false),
        (json!({"groups": [{}]}), false),
        (json!({"groups": [{"lines": null}]}), false),
        (json!({"groups": [{"lines": []}]}), false),
        (json!({"groups": [{"lines": ["l1", "l1"]}]}), false),
        (json!({"groups": [{"lines": ["l1"], "anchor": "middle"}]}), false),
        (json!({"groups": [{"lines": ["l1"], "mirror": "yes"}]}), false),
        (json!({"groups": [{"lines": ["l1"]}], "angle": "90 deg"}), false),
        (json!({"groups": [{"lines": ["l1"]}], "lines": ["l2"]}), false),
        (json!({"groups": [{"lines": ["l1"]}], "mirror": false}), false),
        (json!({"groups": [{"lines": ["l1"]}], "continuous": true}), false),
        (json!({"groups": [{"lines": ["l1"]}], "continuous": false}), false),
        (json!({"groups": [{"lines": ["l1"]}], "continuous": null}), true),
        (json!({"groups": null, "lines": ["l1"], "continuous": true}), true),
        (json!({"groups": [{"lines": ["l1"], "continuous": true}]}), false),
        (json!({"groups": [{"lines": ["l1"], "continuous": false}]}), false),
        (json!({"groups": [{"lines": ["l1"]}], "anchor": "origin"}), false),
        (json!({"groups": [{"lines": ["l1"]}], "body_name": "Rail"}), false),
        (json!({"groups": [{"lines": ["l1"]}], "locate": [0, 0]}), false),
        (json!({"groups": [{"lines": ["l1"], "locate": [10, 5]}]}), true),
        (json!({"groups": [{"lines": ["l1"], "locate": null}]}), true),
        (json!({"groups": [{"lines": ["l1"], "locate": [frame::MAX_PROFILE_SIZE, -frame::MAX_PROFILE_SIZE]}]}), true),
        (json!({"groups": [{"lines": ["l1"], "locate": [-frame::MAX_PROFILE_SIZE, frame::MAX_PROFILE_SIZE]}]}), true),
        (json!({"groups": [{"lines": ["l1"], "locate": [frame::MAX_PROFILE_SIZE + 1.0, 0]}]}), false),
        (json!({"groups": [{"lines": ["l1"], "locate": [-frame::MAX_PROFILE_SIZE - 1.0, 0]}]}), false),
        (json!({"groups": [{"lines": ["l1"], "locate": [0, frame::MAX_PROFILE_SIZE + 1.0]}]}), false),
        (json!({"groups": [{"lines": ["l1"], "locate": [0, -frame::MAX_PROFILE_SIZE - 1.0]}]}), false),
        (json!({"groups": [{"lines": ["l1"], "locate": [10]}]}), false),
        (json!({"groups": [{"lines": ["l1"], "locate": [0, 0, 0]}]}), false),
        (json!({"groups": [{"lines": ["l1"]}], "angle": null, "mirror": null}), true),
    ] {
        let mut p = json!({"sketch": "Frame", "profile": tube()});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        assert_eq!(conforms(schema.as_value(), schema.as_value(), &p), takes, "{p}");
    }
}

#[test]
fn schemas_cover_trim_parameters_and_results() {
    let schema = input_schema_for::<TrimParams>();
    assert_keys(schema.clone(), &["body_name", "body_names", "end", "gap", "members", "name", "participants", "to"]);
    for to in [
        json!("Post"),
        json!({"member": {"feature": 3, "line": "l1"}, "side": "left"}),
        json!({"feature": "Members", "line": "l1"}),
        json!({"plane": "YZ"}),
        json!({"plane": {"face": [150, 0, 0], "body": "Block", "index": 2, "path": []}}),
        json!({"plane_ref": {"type": "origin", "name": "YZ"}}),
        json!({"point": {"construct_point": "Stop"}}),
        json!({"point": {"vertex": [150, 0, 0]}}),
        json!({"line": {"sketch": "Stops", "curve": "l1"}}),
        json!({"line": {"edge": [150, 0, 0]}}),
        json!({"surface": {"face": [150, 0, 0]}}),
        json!({"body": "Plate"}),
    ] {
        let p = json!({"members": ["Rail", {"feature": 3, "line": "l2"}], "to": to, "gap": "2 mm", "end": "start"});
        assert!(serde_json::from_value::<TrimParams>(p.clone()).is_ok(), "{p}");
        assert!(conforms(schema.as_value(), schema.as_value(), &p), "{p}");
    }
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "Line"})),
        ("sketch.line", json!({"points": [[0, 0], [100, 0]]})),
        ("sketch.finish", json!({})),
        ("frame.member", json!({"sketch": "Line", "profile": {"kind": "bar", "width": 10, "height": 10}, "body_name": "Bar"})),
    ] {
        s.execute(command, &params).unwrap();
    }
    let mut p = json!({"members": "Bar", "to": {"plane": {"origin": [150, 0, 0], "normal": [1, 0, 0]}}});
    assert!(conforms(schema.as_value(), schema.as_value(), &p));
    let before = s.doc.features.len();
    p["gaap"] = json!(2);
    assert!(s.execute("frame.trim", &p).unwrap_err().to_string().contains("gaap"));
    assert_eq!(s.doc.features.len(), before);
    p.as_object_mut().unwrap().remove("gaap");
    let result = s.execute("frame.trim", &p).unwrap();
    let output = output_schema_for::<FeatureResult>();
    assert!(conforms(output.as_value(), output.as_value(), &result), "{result}");
    assert_eq!(result["changed_bodies"], json!(["Bar"]));
}

#[test]
fn continuous_member_matches_the_strict_contract_and_result_schema() {
    let schema = input_schema_for::<FrameMemberParams>();
    let p = json!({"sketch": "Chassis", "lines": ["l1", "a1", "l2"], "continuous": true,
        "profile": {"kind": "round_tube", "diameter": "20 mm", "wall": 2}, "names": {"$path": "Hoop"}});
    assert!(conforms(schema.as_value(), schema.as_value(), &p));
    assert!(serde_json::from_value::<FrameMemberParams>(p).is_ok());
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    s.execute("sketch.create", &json!({"plane": "XY", "name": "Line"})).unwrap();
    s.execute("sketch.line", &json!({"points": [[0, 0], [100, 0]]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    let p = json!({"sketch": "Line", "lines": ["l1"], "continuous": true, "profile": {"kind": "bar", "width": 10, "height": 5}});
    let result = s.execute("frame.member", &p).unwrap();
    let schema = output_schema_for::<FeatureResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &result), "{result}");
    let mut unknown = p;
    unknown["typo"] = json!(true);
    assert!(s.execute("frame.member", &unknown).unwrap_err().to_string().contains("typo"));
}

#[test]
fn cope_contracts_and_physical_dxf_reply_conform() {
    assert_keys(input_schema_for::<CopeParams>(), &["body_name", "body_names", "end", "member", "name", "participants", "tools"]);
    assert_keys(input_schema_for::<CopeDxfParams>(), &["end", "member", "path", "seam", "tolerance"]);
    let p = json!({"member":"Rail", "end":"end", "seam":"45 deg", "tolerance":0.01});
    let schema = input_schema_for::<CopeDxfParams>();
    assert!(conforms(schema.as_value(), schema.as_value(), &p));
    assert!(serde_json::from_value::<CopeDxfParams>(p).is_ok());
    let p = json!({"member":"Rail", "tools":["Post"], "end":"start"});
    let schema = input_schema_for::<CopeParams>();
    assert!(conforms(schema.as_value(), schema.as_value(), &p));
    let out = solidcraft_derive::json!({
        "member":"Rail", "end":"start", "units":"mm", "scale":1.0, "outer_diameter":40.0,
        "circumference":125.66370614359172, "seam":0.0, "origin":[0.0,0.0,0.0], "component":0,
        "axis":[1.0,0.0,0.0], "seam_direction":[0.0,1.0,0.0], "wrap_direction":"right_hand_about_inward_axis",
        "tolerance":0.01, "segments":1, "max_segments":65536, "profile":[[0.0,20.0],[125.66370614359172,20.0]], "dxf":"drawing"
    });
    let schema = output_schema_for::<CopeDxfResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &out));
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    let err = s.execute("frame.export_cope_dxf", &json!({"member":"Rail", "end":"start", "typo":true})).unwrap_err();
    assert!(err.to_string().contains("typo"));
}

#[test]
fn a_feature_key_of_the_wrong_kind_is_refused_by_its_name_not_as_a_bracketed_pair() {
    // Frame plates, caps, gussets and joint plates, a rotated member, a cable's body and a T-spline
    // surface take a feature's own keys with their other parameters. A `name`, `body_name`,
    // `body_names` or `participants` of the wrong kind came back as a control character and
    // `["body_name","invalid type: integer `42`, expected a string"]`: the parser's pair, not a sentence.
    let face = json!({"body": "A", "face": [10, 10, 10], "index": 1});
    let calls = [
        ("frame.plate", json!({"face": [10, 10, 10], "thickness": 10})),
        ("frame.end_cap", json!({"faces": [face.clone()], "thickness": 10})),
        ("frame.end_plate", json!({"faces": [face.clone()]})),
        ("frame.gusset", json!({"supports": [face.clone(), face.clone()], "leg1": 10, "leg2": 10, "thickness": 10})),
        ("frame.joint_plate", json!({"joints": [{"face": face.clone(), "members": [{"body": "A"}, {"body": "A"}]}], "reach": 10, "thickness": 10})),
        ("frame.rotate_member", json!({"face": face})),
        ("route.body", json!({"route": 10})),
        ("surface.tspline", json!({"size": [10, 10]})),
    ];
    let mut wrong = Vec::new();
    for (command, base) in calls {
        for (key, value) in [("name", json!(42)), ("body_name", json!(42)), ("body_names", json!(42)), ("participants", json!(true))] {
            let mut params = base.clone();
            params[key] = value;
            let message = Session::default().execute(command, &params).unwrap_err().to_string();
            if !message.starts_with(&format!("invalid parameters for `{command}`: `{key}`")) || message.contains('\u{2}') || message.contains("[\"") {
                wrong.push(format!("{command} {params}: {message:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "refusals that do not name the key in words:\n{}", wrong.join("\n"));
    // A route key that is not an id or a name already says so by its key: the key is not put in front twice.
    let message = Session::default().execute("route.body", &json!({"route": null})).unwrap_err().to_string();
    assert_eq!(message, "invalid parameters for `route.body`: `route` must be an id or a name");
}
