use super::*;

/// Each body's name, volume and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-9));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// The warning the step `name` was left with; it must have built.
#[track_caller]
fn warning(s: &Session, name: &str) -> String {
    let r = s.model.results.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no {name}"));
    assert_eq!(r.error, None, "{name}");
    r.warning.clone().unwrap_or_default()
}

/// #34357: `letter-raised-off-the-body-0.69.0.sc`, saved by SolidCraft 0.69.0, is a 20 mm box with
/// the text ABCDE raised 1 on its top (Raised). The E lies wholly past the box's side, so it is a
/// piece of its own, which 0.69.0 made with a warning (#23375).
///
/// A new Emboss may refuse that, but this one is somebody's saved part. It opens as saved with
/// nothing to say, and a round of radius 2 on a bottom edge, the next edit, takes off
/// `20 (4 - pi)` and leaves every letter and the warning in place.
#[test]
fn raised_text_with_a_letter_off_the_body_saved_by_0_69_0_outlives_the_next_edit() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/letter-raised-off-the-body-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let apart = "the joined piece doesn't touch `A`, so `A` is now in 2 separate pieces";
    let saved = 8042.165645148806;
    holds(&mut s, "shown as saved", &[("A", saved, 101)]);
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "{said:?}");
    assert!(warning(&s, "Raised").contains(apart), "{:?}", s.model.results);
    run(&mut s, "solid.fillet", json!({"edges": [[10, 0, 0]], "radius": 2, "name": "Round"}));
    assert!(warning(&s, "Raised").contains(apart), "{:?}", s.model.results);
    assert_eq!(warning(&s, "Round"), "");
    holds(&mut s, "with the round", &[("A", saved - 20.0 * (4.0 - PI), 102)]);
}
