use super::*;

/// The design of `surface-offset-onto-each-other-0.69.0.sc` (#34218): a 100 x 60 x 20 block
/// (Block) and a Surface Offset of its top and bottom by the parameter `d` (Offset, making Off).
/// 0.69.0 saved it with `d` changed from -9 mm to -10 mm (`solidcraft-cli run --save
/// --allow-errors`), where the two faces' offsets land exactly on each other at z = 10.
fn block_top_and_bottom_offset(s: &mut Session, d: &str) {
    run(s, "parameters.add", json!({"name": "d", "expression": d}));
    run(s, "solid.box", json!({"length": 100, "width": 60, "height": 20, "body_name": "Block"}));
    run(s, "surface.offset", json!({"faces": [[50, 30, 20], [50, 30, 0]], "body": "Block", "distance": "d", "body_name": "Off", "name": "Offset"}));
}

/// The feature `name`'s error, if it failed.
fn feature_error(s: &Session, name: &str) -> Option<String> {
    let id = s.doc.find_feature(name)?.id;
    s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone())
}

/// Off's faces and area, if it is there.
fn off(s: &mut Session) -> Option<(u64, f64)> {
    let m = run(s, "inspect.measure", json!({}));
    let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Off")?.clone();
    Some((body["faces"].as_u64().unwrap(), body["area_mm2"].as_f64().unwrap()))
}

/// #34218: SolidCraft 0.69.0 refused the Offset at -10 with "SMLib stitch: SMLib failed (status
/// 1001)": the top (z = 20, normal +z) and the bottom (z = 0, normal -z) moved in by 10 both lie
/// on z = 10 with the same 100 x 60 outline, and the stitch of both at once refuses them. This
/// build offsets faces whose sources share no edge apart where that stitch fails and puts them
/// side by side (the offset family's pending result version,
/// `offset-faces-landing-on-each-other-side-by-side.txt`), so built fresh the Offset gives Off,
/// two faces of 100 x 60: 2 * 6000 = 12000 mm^2. Opened, the design is shown as saved at once
/// (the Offset refused, no Off, nothing recomputed). A refused feature is saved without a result
/// tag, so the recheck evaluates it again; the saved bodies (Block alone) are what the rebuild
/// gives too, and Off is new, so nothing came out differently and the rebuild is taken as it is:
/// the Offset builds and Off is there, as built fresh.
#[test]
fn a_block_top_and_bottom_offset_onto_each_other_saved_by_0_69_0_builds_when_opened() {
    let built = (2, 12000.0);
    let mut fresh = Session::default();
    block_top_and_bottom_offset(&mut fresh, "-10 mm");
    assert_eq!(feature_error(&fresh, "Offset"), None);
    let got = off(&mut fresh).expect("Off is built");
    assert!(got.0 == built.0 && rel(got.1, built.1) < 1e-9, "built here: {got:?}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-offset-onto-each-other-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    assert!(s.rechecking());
    let refused = feature_error(&s, "Offset");
    assert!(refused.as_deref().is_some_and(|e| e.contains("status 1001")), "0.69.0 refused it: {refused:?}");
    assert_eq!(off(&mut s), None, "shown as 0.69.0 saved it");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert_eq!(feature_error(&s, "Offset"), None, "{said}");
    let got = off(&mut s).expect("Off is rebuilt");
    assert!(got.0 == built.0 && rel(got.1, built.1) < 1e-9, "rebuilt as built here: {got:?}");
}
