//! Profile references and offset topology: the entry points that read one reference by itself, and
//! the checks of the typed design. The raw checks of a design's offsets and references live in
//! the one design validator (`format_stream.rs`).
use serde_json::Value;

use crate::{DocError, Document, FeatureKind, ProfileSel, Result};

fn invalid() -> DocError {
    DocError::Invalid("damaged design: invalid analytic offset topology or boundary reference".into())
}

/// A profile reference of the form `kind`, judged by the design validator's own check of profile
/// references ([`crate::format::validate_profile_selection`]), then decoded. It is a value given
/// to a command here, not a saved design, so a refusal names what is wrong with the value
/// ([`refused_selection`]) instead of calling the design damaged.
fn selection_from_value(value: &Value, kind: &str) -> Result<ProfileSel> {
    if value.get("type").and_then(Value::as_str) != Some(kind) || crate::format::validate_profile_selection(&value.to_string()).is_err() {
        return Err(refused_selection(value, kind));
    }
    serde_json::from_value(value.clone()).map_err(|_| refused_selection(value, kind))
}

/// Why `value` is no profile reference of the form `kind`: the field it lacks, the field it does
/// not take, or the first entry of its list that is not of the list's form.
fn refused_selection(value: &Value, kind: &str) -> DocError {
    let (field, form) = match kind {
        "whole_boundaries" => ("profiles", r#"`{"outer": [curve ids], "holes": [[curve ids]]}` (`"holes": []` for none)"#),
        "sided_curves" => ("loops", r#"lists of `{"curve": curve id, "side": side}` (inside, outside, left, right or both)"#),
        _ => ("links", "link ids"),
    };
    let form_of = format!(r#"a profile selection of type "{kind}""#);
    let why = if let Some(other) = value.as_object().and_then(|fields| fields.keys().find(|key| *key != "type" && *key != field)) {
        // (a key is the caller's text, of any length: its start is enough to find it)
        format!("{form_of} takes `{field}` alone, not `{}`", other.chars().take(40).collect::<String>().escape_debug())
    } else {
        match value.get(field) {
            None => format!("{form_of} needs `{field}`, a list of {form}; to take every profile, leave the selection out or give \"all\""),
            Some(Value::Array(entries)) if !entries.is_empty() => {
                let alone = |entry: &Value| serde_json::json!({"type": kind, field: [entry]}).to_string();
                match entries.iter().position(|entry| crate::format::validate_profile_selection(&alone(entry)).is_err()) {
                    Some(at) => {
                        format!("{form_of}: `{field}[{at}]` cannot be read: `{field}` is a list of {form}, each id once and 1 to 512 bytes long")
                    }
                    None => format!("{form_of}: `{field}` lists an entry twice or is too long"),
                }
            }
            Some(_) => format!("{form_of}: `{field}` must be a list of {form}, with at least one entry"),
        }
    };
    DocError::Invalid(why)
}

/// Validate a complete-source profile reference before copying or decoding it.
pub fn whole_profile_selection_from_value(value: &Value) -> Result<ProfileSel> {
    selection_from_value(value, "whole_boundaries")
}

/// Validate a text profile reference (`text_regions`: the letters of whole sketch texts) before
/// decoding it.
pub fn text_regions_selection_from_value(value: &Value) -> Result<ProfileSel> {
    selection_from_value(value, "text_regions")
}

/// Validate a face profile reference (`linked_faces`: the whole faces a sketch's face projections
/// outline) before decoding it.
pub fn linked_faces_selection_from_value(value: &Value) -> Result<ProfileSel> {
    selection_from_value(value, "linked_faces")
}

/// Validate a sided profile reference (`sided_curves`: each profile's curves with the side of each
/// it lies on) before decoding it.
pub fn sided_curves_selection_from_value(value: &Value) -> Result<ProfileSel> {
    selection_from_value(value, "sided_curves")
}

pub(crate) fn validate_typed(document: &Document) -> Result<()> {
    let mut sketches = std::collections::BTreeMap::new();
    for feature in &document.features {
        if let FeatureKind::Sketch { sketch, .. } = &feature.kind {
            sketch.validate_offset_topologies()?;
            sketches.insert(feature.id, sketch);
        }
        for (sketch, selection) in feature.kind.profile_sels() {
            if let ProfileSel::OffsetBoundaries { associations } = selection {
                // A deleted association or source sketch is a repairable model error,
                // just like an ordinary missing curve reference. Keep that design loadable.
                let Some(sketch) = sketches.get(&sketch) else { continue };
                for association in associations {
                    let count =
                        sketch.offsets.iter().filter_map(|offset| offset.topology.as_ref()).filter(|topology| &topology.id == association).count();
                    if count > 1 {
                        return Err(invalid());
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;
    use serde_json::json;

    /// A design's JSON as the one design validator judges it, old files and current alike.
    fn validate_raw(value: &Value) -> Result<()> {
        crate::format::validate_design_value(value)
    }

    fn fixture() -> Value {
        json!({"features":[{"type":"sketch","sketch":{"offsets":[{
            "sources":[["s0",true],["s1",true],["s2",true],["s3",true]],
            "outputs":["l0","l1","l2"],"closed":true,"distance":1.4,
            "topology":{"version":1,"id":"o1","roles":[
                {"output":"l0","kind":"line","start":"p0","end":"p1","retired":false},
                {"output":"a0","kind":"arc","start":"p1","end":"p2","retired":true},
                {"output":"l1","kind":"line","start":"p2","end":"p3","retired":false},
                {"output":"l2","kind":"line","start":"p3","end":"p0","retired":false}
            ]}
        }]}}]})
    }

    #[test]
    fn whole_boundaries_raw_identity_is_bounded_unique_and_complete() {
        let good = json!({"type":"whole_boundaries","profiles":[{"outer":["s2"],"holes":[["s1"]]}]});
        assert!(matches!(whole_profile_selection_from_value(&good).unwrap(), ProfileSel::WholeBoundaries { profiles } if profiles.len() == 1));
        // Two holes may share a curve: a curve splitting an island bounds both halves (#17613).
        let split = json!({"type":"whole_boundaries","profiles":[{"outer":["o"],"holes":[["a","m"],["b","m"]]}]});
        assert!(
            matches!(whole_profile_selection_from_value(&split).unwrap(), ProfileSel::WholeBoundaries { profiles } if profiles[0].holes.len() == 2)
        );
        assert!(validate_raw(&json!({"features":[{"type":"extrude","profiles":split}]})).is_ok());
        let malformed = [
            json!({"type":"whole_boundaries","profiles":[]}),
            json!({"type":"whole_boundaries","profiles":[{"outer":[],"holes":[]}]}),
            json!({"type":"whole_boundaries","profiles":[{"outer":["s1","s1"],"holes":[]}]}),
            json!({"type":"whole_boundaries","profiles":[{"outer":["s1"],"holes":[["s1"]]}]}),
            json!({"type":"whole_boundaries","profiles":[{"outer":["s2"],"holes":[["s1"],["s1"]]}]}),
            json!({"type":"whole_boundaries","profiles":[{"outer":["s2"],"holes":[["s3"],["s1"]]},{"outer":["s2"],"holes":[["s1"],["s3"]]}]}),
            json!({"type":"whole_boundaries","profiles":[{"outer":["s2"],"holes":[],"extra":true}]}),
            json!({"type":"whole_boundaries","profiles":[{"outer":["s2"],"holes":[]},{"outer":["s2"],"holes":[]}]}),
            json!({"type":"whole_boundaries","profiles":[{"outer":["s1","s2"],"holes":[]},{"outer":["s2","s1"],"holes":[]}]}),
            json!({"type":"whole_boundaries","profiles":[{"outer":["x".repeat(513)],"holes":[]}]}),
            json!({"type":"whole_boundaries","profiles":[{"outer":["a\nb"],"holes":[]}]}),
        ];
        for value in malformed {
            assert!(whole_profile_selection_from_value(&value).is_err(), "accepted malformed reference {value}");
            assert!(validate_raw(&json!({"features":[{"type":"extrude","profiles":value}]})).is_err());
        }
        let many = (0..129).map(|index| json!({"outer":[format!("c{index:03}")],"holes":[]})).collect::<Vec<_>>();
        assert!(whole_profile_selection_from_value(&json!({"type":"whole_boundaries","profiles":&many[..128]})).is_ok());
        assert!(whole_profile_selection_from_value(&json!({"type":"whole_boundaries","profiles":many})).is_err());
        // The outline of a line of script text has hundreds of curves: it loads (it used to stop
        // at 512). One loop past what a sketch may hold does not.
        use crate::profile_refs::{MAX_WHOLE_CURVES, MAX_WHOLE_LOOP_CURVES};
        let script = (0..600).map(|index| format!("c{index:03}")).collect::<Vec<_>>();
        assert!(whole_profile_selection_from_value(&json!({"type":"whole_boundaries","profiles":[{"outer":script,"holes":[]}]})).is_ok());
        let oversized = (0..=MAX_WHOLE_LOOP_CURVES).map(|index| format!("c{index}")).collect::<Vec<_>>();
        assert!(whole_profile_selection_from_value(&json!({"type":"whole_boundaries","profiles":[{"outer":oversized,"holes":[]}]})).is_err());
        // A profile is read with as many holes as a pick of it may name (#18759), in a pick given
        // by itself and in a design. One hole more is refused.
        use crate::profile_refs::MAX_MODEL_WHOLE_HOLES;
        let holey = |count: usize| {
            let holes = (0..count).map(|index| vec![format!("hole{index:04}")]).collect::<Vec<_>>();
            json!({"type":"whole_boundaries","profiles":[{"outer":["outer"],"holes":holes}]})
        };
        for count in [129, MAX_MODEL_WHOLE_HOLES] {
            assert!(whole_profile_selection_from_value(&holey(count)).is_ok(), "{count} holes");
            assert!(validate_raw(&json!({"features":[{"type":"extrude","profiles":holey(count)}]})).is_ok(), "{count} holes in a design");
        }
        assert!(whole_profile_selection_from_value(&holey(MAX_MODEL_WHOLE_HOLES + 1)).is_err());
        assert!(validate_raw(&json!({"features":[{"type":"extrude","profiles":holey(MAX_MODEL_WHOLE_HOLES + 1)}]})).is_err());
        let full = |profile: usize| {
            let outer = (0..MAX_WHOLE_LOOP_CURVES).map(|curve| format!("p{profile}c{curve}")).collect::<Vec<_>>();
            json!({"outer":outer,"holes":[]})
        };
        let mut aggregate = (0..MAX_WHOLE_CURVES / MAX_WHOLE_LOOP_CURVES).map(full).collect::<Vec<_>>();
        assert!(whole_profile_selection_from_value(&json!({"type":"whole_boundaries","profiles":aggregate})).is_ok());
        aggregate.push(json!({"outer":["one more"],"holes":[]}));
        assert!(whole_profile_selection_from_value(&json!({"type":"whole_boundaries","profiles":aggregate})).is_err());
    }

    /// A profile selection given to a command is a parameter, not a design: a refusal says what is
    /// wrong with the value, where `{"type": "whole_boundaries"}` read "damaged design: invalid
    /// analytic offset topology or boundary reference". A design that holds the same value is
    /// still damaged.
    #[test]
    fn a_refused_selection_value_says_what_is_wrong_with_it() {
        let whole = |profiles: Value| json!({"type":"whole_boundaries","profiles":profiles});
        let good = json!({"outer":["a"],"holes":[]});
        for (value, said) in [
            (json!({"type":"whole_boundaries"}), "needs `profiles`, a list of"),
            (whole(json!([])), "`profiles` must be a list of"),
            (whole(json!("all")), "`profiles` must be a list of"),
            (whole(json!([good.clone(), {"outer":["b"]}])), "`profiles[1]` cannot be read"),
            (whole(json!([good.clone(), good.clone()])), "`profiles` lists an entry twice"),
            (json!({"type":"whole_boundaries","profiles":[good],"links":["a"]}), "takes `profiles` alone, not `links`"),
        ] {
            let error = whole_profile_selection_from_value(&value).unwrap_err().to_string();
            assert!(error.contains(said) && error.contains("whole_boundaries"), "{value}: {error}");
            assert!(!error.contains("damaged design"), "{value}: {error}");
            let saved = validate_raw(&json!({"features":[{"type":"extrude","profiles":value}]})).unwrap_err().to_string();
            assert!(saved.contains("damaged design"), "{value} in a design: {saved}");
        }
        for (read, value, said) in [
            (text_regions_selection_from_value as fn(&Value) -> Result<ProfileSel>, json!({"type":"text_regions"}), "needs `links`"),
            (linked_faces_selection_from_value, json!({"type":"linked_faces","links":["f",""]}), "`links[1]` cannot be read"),
            (sided_curves_selection_from_value, json!({"type":"sided_curves","loops":[[{"curve":"c","side":"up"}]]}), "`loops[0]` cannot be read"),
        ] {
            let error = read(&value).unwrap_err().to_string();
            assert!(error.contains(said) && !error.contains("damaged design"), "{value}: {error}");
        }
    }

    #[test]
    fn curve_pick_sides_are_one_list_per_loop_and_a_loop_may_have_none() {
        let pick = |sides: Value| json!({"features":[{"type":"extrude","profiles":{"type":"curves","loops":[["c1"],["l1","l2"]],"sides":sides}}]});
        assert!(validate_raw(&pick(json!([[{"curve":"c1","side":"inside"}],[{"curve":"l1","side":"left"},{"curve":"l2","side":"right"}]]))).is_ok());
        // A loop of offset curves, or one whose sides can't be told, is read by its curves alone
        // (#23291).
        assert!(validate_raw(&pick(json!([[{"curve":"c1","side":"inside"}],[]]))).is_ok());
        // A line that cuts a ring open has the ring on both of its sides.
        assert!(validate_raw(&pick(json!([[{"curve":"c1","side":"inside"}],[{"curve":"l1","side":"both"},{"curve":"l2","side":"right"}]]))).is_ok());
        for bad in [
            json!([[{"curve":"c1","side":"inside"}]]),
            json!([[{"curve":"c1","side":"up"}],[]]),
            json!([[{"curve":"c1","side":"inside"},{"curve":"c1","side":"outside"}],[]]),
            json!([[], 3]),
            json!("inside"),
            // Sides that name curves the loop doesn't have, or miss one of its curves.
            json!([[{"curve":"other","side":"inside"}],[]]),
            json!([[{"curve":"c1","side":"inside"}],[{"curve":"l1","side":"left"}]]),
        ] {
            assert!(validate_raw(&pick(bad.clone())).is_err(), "accepted {bad}");
        }
    }

    #[test]
    fn curve_pick_holes_are_bounded_and_never_refused_for_not_fitting() {
        let read = |pick: &Value| {
            crate::format::validate_profile_selection(&pick.to_string()).is_ok() && serde_json::from_value::<ProfileSel>(pick.clone()).is_ok()
        };
        let pick = |holes: Value| json!({"type":"curves","loops":[["l1","l2"],["c1"]],"holes":holes});
        assert!(read(&pick(json!([[["c2"]], []]))));
        // A release before `holes` keeps the list as it was beside other loops, or another kind.
        assert!(read(&pick(json!([[["c2"]]]))));
        assert!(read(&pick(json!([[], [], []]))));
        for mut other in [
            json!({"type":"all"}),
            json!({"type":"drawn_material_filled"}),
            json!({"type":"indices","indices":[0]}),
            json!({"type":"offset_boundaries","associations":["o1"]}),
            json!({"type":"text_regions","links":["t1"]}),
            json!({"type":"linked_faces","links":["k1"]}),
            json!({"type":"sided_curves","loops":[[{"curve":"c1","side":"inside"}]]}),
            json!({"type":"whole_boundaries","profiles":[{"outer":["c1"],"holes":[]}]}),
            json!({"type":"mixed","picks":[{"type":"indices","indices":[0]}]}),
        ] {
            other["holes"] = json!([[["c2"]]]);
            assert!(read(&other), "refused {other}");
        }
        // The sizes are still bounded, and a hole has a curve.
        let holes = |count: usize| (0..count).map(|k| vec![format!("h{k}")]).collect::<Vec<_>>();
        assert!(read(&pick(json!([holes(1024), []]))));
        assert!(!read(&pick(json!([holes(1025), []]))));
        assert!(!read(&pick(json!([[(0..513).map(|k| format!("h{k}")).collect::<Vec<_>>()]]))));
        assert!(!read(&pick(json!(vec![json!([]); 1025]))));
        assert!(!read(&pick(json!([[[]], []]))));
    }

    #[test]
    fn curve_pick_outlines_beside_are_bounded_and_ignored_on_other_kinds() {
        let read = |pick: &Value| {
            crate::format::validate_profile_selection(&pick.to_string()).is_ok() && serde_json::from_value::<ProfileSel>(pick.clone()).is_ok()
        };
        let pick = |beside: Value| json!({"type":"curves","loops":[["l1","l2"],["c1"]],"beside":beside});
        assert!(read(&pick(json!([["c2"], ["l3", "l4"], ["c3"]]))));
        assert!(read(&json!({"type":"indices","indices":[0],"beside":[["c2"]]})));
        let outlines = |count: usize| (0..count).map(|k| vec![format!("o{k}")]).collect::<Vec<_>>();
        assert!(read(&pick(json!(outlines(1024)))));
        assert!(!read(&pick(json!(outlines(1025)))));
        assert!(!read(&pick(json!([(0..513).map(|k| format!("o{k}")).collect::<Vec<_>>()]))));
        assert!(!read(&pick(json!([[]]))));
        assert!(!read(&pick(json!([[1]]))));
        assert!(!read(&pick(json!("c2"))));
    }

    #[test]
    fn sided_profile_picks_bound_nonempty_lists_and_total_curve_entries() {
        let valid = |pick: Value| validate_raw(&json!({"features":[{"type":"extrude","profiles":pick}]})).is_ok();
        // An empty curves pick had no side data and remains readable.
        assert!(valid(json!({"type":"curves","loops":[],"sides":[]})));
        assert!(!valid(json!({"type":"sided_curves","loops":[[]]})));
        let mut sides = vec![json!([{"curve":"c1","side":"inside"}]); 133];
        let loops = vec![["c1"]; 133];
        assert!(valid(json!({"type":"curves","loops":loops,"sides":sides})));
        sides.pop();
        assert!(!valid(json!({"type":"curves","loops":loops,"sides":sides})));
        // A single extra entry past the previous 128 × 512 worst case must still fail.
        let full = (0..512).map(|i| json!({"curve":format!("c{i}"),"side":"left"})).collect::<Vec<_>>();
        let mut many = vec![serde_json::to_string(&full).unwrap(); 128];
        let check =
            |rows: &[String]| crate::format::validate_profile_selection(&format!(r#"{{"type":"sided_curves","loops":[{}]}}"#, rows.join(",")));
        assert!(check(&many).is_ok());
        many.push(r#"[{"curve":"extra","side":"left"}]"#.into());
        assert!(check(&many).is_err());
    }

    #[test]
    fn a_whole_boundary_loop_is_accepted_in_any_written_order() {
        // Any start and either direction of one closed loop name the same region (#6499).
        for curves in
            [json!(["s1", "s2", "s3", "s4"]), json!(["s2", "s3", "s4", "s1"]), json!(["s4", "s3", "s2", "s1"]), json!(["s3", "s4", "s1", "s2"])]
        {
            let value = json!({"type":"whole_boundaries","profiles":[{"outer":curves,"holes":[]}]});
            let Some(ProfileSel::WholeBoundaries { profiles }) = whole_profile_selection_from_value(&value).ok() else {
                panic!("reversed loop {value} refused");
            };
            assert_eq!(profiles.first().map(|profile| profile.outer.clone()), Some(["s1", "s2", "s3", "s4"].map(str::to_string).to_vec()));
            assert!(profiles.first().is_some_and(|profile| profile.holes.is_empty()));
            assert!(validate_raw(&json!({"features":[{"type":"extrude","profiles":value}]})).is_ok());
        }
        // Holes are a set of loops too, and the identity is canonical, so the same loop written
        // in another order is still the same profile.
        let holey = json!({"type":"whole_boundaries","profiles":[{"outer":["o2","o1"],"holes":[["h2","h3"],["h1"]]}]});
        let Some(ProfileSel::WholeBoundaries { profiles }) = whole_profile_selection_from_value(&holey).ok() else {
            panic!("hole loop order refused");
        };
        let profile = profiles.first().cloned().unwrap();
        assert_eq!(profile.outer, ["o1".to_string(), "o2".to_string()]);
        assert_eq!(profile.holes, vec![vec!["h1".to_string()], vec!["h2".to_string(), "h3".to_string()]]);
        let saved = serde_json::to_value(ProfileSel::WholeBoundaries { profiles }).unwrap_or_default();
        assert_eq!(saved, json!({"type":"whole_boundaries","profiles":[{"outer":["o1","o2"],"holes":[["h1"],["h2","h3"]]}]}));
    }

    #[test]
    fn raw_offset_roles_reject_aliases_order_damage_and_hostile_shapes() {
        let good = fixture();
        assert!(validate_raw(&good).is_ok());
        let path = "/features/0/sketch/offsets/0";
        let mut flags = good.clone();
        flags.pointer_mut(&format!("{path}/topology/roles/1")).unwrap()["flags"] =
            json!({"construction":true,"centerline":false,"reversed":true,"fixed":false});
        assert!(validate_raw(&flags).is_ok());
        *flags.pointer_mut(&format!("{path}/topology/roles/1/flags/construction")).unwrap() = json!(1);
        assert!(validate_raw(&flags).is_err());
        for (suffix, replacement) in [
            ("/topology/version", json!(2)),
            ("/topology/id", json!("x".repeat(513))),
            ("/closed", json!(false)),
            ("/distance", json!(1e9)),
            ("/outputs", json!(["l1", "l0", "l2"])),
            ("/outputs", json!(["l0", "a0", "l1", "l2"])),
            ("/topology/roles/1/kind", json!("line")),
            ("/topology/roles/1/output", json!("l0")),
            ("/topology/roles/1/start", json!("a0")),
            ("/topology/roles/0/kind", json!("guess")),
            ("/sources/0/1", json!(0)),
            ("/sources/0/0", json!("l0")),
            ("/topology/roles", json!(vec![json!({}); 513])),
        ] {
            let mut damaged = good.clone();
            *damaged.pointer_mut(&format!("{path}{suffix}")).unwrap() = replacement;
            assert!(validate_raw(&damaged).is_err(), "accepted {suffix}");
        }
        let mut extra = good.clone();
        extra.pointer_mut(&format!("{path}/topology")).unwrap()["fallback"] = json!([]);
        assert!(validate_raw(&extra).is_err());
        let mut excessive = good.clone();
        let chain = excessive.pointer(path).unwrap().clone();
        let groups = (0..129)
            .map(|index| {
                let mut chain = chain.clone();
                chain["topology"]["id"] = json!(format!("o{index}"));
                for source in chain["sources"].as_array_mut().unwrap() {
                    source[0] = json!(format!("g{index}-{}", source[0].as_str().unwrap()));
                }
                for output in chain["outputs"].as_array_mut().unwrap() {
                    *output = json!(format!("g{index}-{}", output.as_str().unwrap()));
                }
                for role in chain["topology"]["roles"].as_array_mut().unwrap() {
                    for key in ["output", "start", "end"] {
                        role[key] = json!(format!("g{index}-{}", role[key].as_str().unwrap()));
                    }
                }
                chain
            })
            .collect::<Vec<_>>();
        excessive["features"][0]["sketch"]["offsets"] = json!(&groups[..128]);
        assert!(validate_raw(&excessive).is_ok(), "the permitted group boundary must be accepted");
        excessive["features"][0]["sketch"]["offsets"] = json!(groups);
        assert!(validate_raw(&excessive).is_err());
    }

    #[test]
    fn raw_boundary_references_are_bounded_and_future_versions_refuse_first() {
        let mut good = fixture();
        good["features"].as_array_mut().unwrap().push(json!({"type":"extrude","profiles":{"type":"offset_boundaries","associations":["o1"]}}));
        assert!(validate_raw(&good).is_ok());
        for associations in [json!([]), json!(["o1", "o1"]), json!(["x".repeat(513)]), json!(vec!["o"; 129]), json!([0])] {
            let mut damaged = good.clone();
            damaged["features"][1]["profiles"]["associations"] = associations;
            assert!(validate_raw(&damaged).is_err());
            damaged["format"] = json!(crate::format::format_string(crate::format::FORMAT + 1));
            assert!(crate::format::read(&damaged.to_string()).unwrap().newer_file.is_some());
        }
        // Absent metadata preserves the historical one-to-one chain representation.
        let mut legacy = fixture();
        legacy["features"][0]["sketch"]["offsets"][0].as_object_mut().unwrap().remove("topology");
        legacy["features"][0]["sketch"]["offsets"][0]["closed"] = json!(false);
        assert!(validate_raw(&legacy).is_ok());
    }

    #[test]
    fn a_mixed_list_judges_each_pick_as_it_is_judged_alone() {
        let mut good = fixture();
        let offset = json!({"type":"offset_boundaries","associations":["o1"]});
        good["features"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"extrude","profiles":{"type":"mixed","picks":[offset, {"type":"indices","indices":[0]}]}}));
        assert!(validate_raw(&good).is_ok());
        let damaged_picks = [
            json!([]),
            json!(vec![json!({"type":"indices","indices":[0]}); 129]),
            json!([{"type":"offset_boundaries","associations":["o1", "o1"]}]),
            json!([{"type":"mixed","picks":[{"type":"indices","indices":[0]}]}]),
            json!([{"type":"sided_curves","loops":[]}]),
            json!({"type":"indices","indices":[0]}),
        ];
        for picks in damaged_picks {
            let mut damaged = good.clone();
            damaged["features"][1]["profiles"]["picks"] = picks.clone();
            assert!(validate_raw(&damaged).is_err(), "{picks}");
        }
        // `picks` beside another kind is a stray key, as before.
        let mut stray = good.clone();
        stray["features"][1]["profiles"] = json!({"type":"offset_boundaries","associations":["o1"],"picks":[]});
        assert!(validate_raw(&stray).is_err());
    }

    #[test]
    fn formats_one_through_eleven_keep_legacy_offset_geometry_and_ids() {
        let mut sketch = solidcraft_sketch::Sketch::new();
        let center = sketch.add_point(cad_values::Vec2::new(4., 7.), Some("center")).unwrap();
        sketch.add_circle(cad_values::Vec2::new(4., 7.), 10., Some(center), Some("source")).unwrap();
        sketch.add_circle(cad_values::Vec2::new(4., 7.), 9., Some(center), Some("offset")).unwrap();
        sketch.offsets.push(solidcraft_sketch::OffsetChain {
            sources: vec![("source".into(), true)],
            outputs: vec!["offset".into()],
            distance: 1.,
            closed: true,
            free_ends: false,
            topology: None,
            left_out: Vec::new(),
        });
        let mut document = Document::new("legacy offset circles");
        let sketch_id =
            document.add_feature(FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, Some("Circles")).unwrap();
        let original: Value = serde_json::from_str(&document.to_json()).unwrap();
        for version in 1..=11 {
            let mut old = original.clone();
            old["format"] = json!(crate::format::format_string(version));
            let upgraded = crate::format::read(&old.to_string()).unwrap();
            let saved: Value = serde_json::from_str(&upgraded.to_json()).unwrap();
            assert_eq!(saved["features"][0]["sketch"]["offsets"], original["features"][0]["sketch"]["offsets"]);
            assert_eq!(saved["features"][0]["sketch"]["curves"], original["features"][0]["sketch"]["curves"]);
            assert_eq!(saved["features"][0]["sketch"]["points"], original["features"][0]["sketch"]["points"]);
            let mut model = crate::Model::new();
            model.evaluate(&upgraded);
            assert!(model.results.iter().all(|result| result.error.is_none()));
            let state = model.state();
            let solved = state.sketch(sketch_id).unwrap();
            let radius = solved.sketch.curves.iter().find(|curve| curve.id == "offset").map(|curve| &curve.kind);
            assert!(matches!(radius,Some(solidcraft_sketch::CurveKind::Circle {r,..}) if *r ==9.));
        }
    }

    #[test]
    fn missing_boundary_or_defining_sketch_reopens_as_a_model_error_without_retarget() {
        for missing_sketch in [false, true] {
            let mut sketch = solidcraft_sketch::Sketch::new();
            sketch.add_circle(cad_values::Vec2::new(0., 0.), 10., None, Some("unrelated-circle")).unwrap();
            let mut document = Document::new("repairable lost boundary");
            let id = document.add_feature(FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
            document
                .add_feature(
                    FeatureKind::Extrude {
                        thin: None,
                        target_features: Vec::new(),
                        sketch: crate::SketchId(if missing_sketch { 999_999 } else { id }),
                        profiles: ProfileSel::OffsetBoundaries { associations: vec!["deleted-o1".into()] },
                        extent: crate::Extent {
                            convention: crate::ExtrudeConvention::LegacyPerSide,
                            distance: "2".into(),
                            direction: crate::Direction::Positive,
                            distance2: None,
                            start_offset: None,
                            symmetric_offset: false,
                            through_all: false,
                            second_follows_first: false,
                            through_all_to_corner: false,
                            through_all_by_direction: false,
                            taper: None,
                            taper2: None,
                            corner: Default::default(),
                            to: None,
                            to_offset: None,
                            from: None,
                            to_body_apart: false,
                            through_all2: false,
                            to2: None,
                            to_offset2: None,
                            from_level: false,
                            pick_clamped: false,
                            from_curved_level: false,
                            picked_placements: Vec::new(),
                            one_sided_direction: None,
                            to_ref: None,
                            from_ref: None,
                            to2_ref: None,
                            extend_to_face: false,
                            to_snapped_face: false,
                            to_guessed_end: false,
                            to_next: false,
                            profile_offset: None,
                        },
                        operation: crate::Operation::NewBody,
                        targets: vec![],
                    },
                    None,
                )
                .unwrap();
            let reopened = crate::format::read(&document.to_json()).unwrap();
            assert_eq!(reopened, document);
            let mut model = crate::Model::new();
            model.evaluate(&reopened);
            assert!(model.results.last().unwrap().error.is_some());
            assert!(model.state().bodies.is_empty(), "lost boundary must not select the remaining ordinary circle");
        }
    }

    /// The default pick (`drawn_material`, #33362) is read as its type alone: with other fields,
    /// or as a pick of a mixed list, which names one profile, the design is refused as damaged.
    #[test]
    fn drawn_material_is_read_as_its_type_alone() {
        let design = |profiles: Value| json!({"features":[{"type":"extrude","profiles":profiles}]});
        assert!(validate_raw(&design(json!({"type":"drawn_material"}))).is_ok());
        for bad in [
            json!({"type":"drawn_material","loops":[["l1"]]}),
            json!({"type":"drawn_material","links":["t1"]}),
            json!({"type":"drawn_material","extra":true}),
            json!({"type":"mixed","picks":[{"type":"drawn_material"}]}),
        ] {
            assert!(validate_raw(&design(bad.clone())).is_err(), "accepted {bad}");
        }
        for (tag, sel) in [("drawn_material", ProfileSel::DrawnMaterial), ("drawn_material_filled", ProfileSel::DrawnMaterialFilled)] {
            let read: ProfileSel = serde_json::from_value(json!({"type": tag})).unwrap();
            assert_eq!(read, sel);
            assert_eq!(serde_json::to_value(&read).unwrap(), json!({"type": tag}));
            assert!(validate_raw(&design(json!({"type": tag}))).is_ok());
            assert!(validate_raw(&design(json!({"type": tag, "extra": true}))).is_err());
        }
    }
}
