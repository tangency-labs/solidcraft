use super::*;

/// The volumes of the two halves the bar leaves: the block's 12 x 8 x 6 and the box's 8 x 12 x 4
/// less the 8 x 8 x 1 they share, before y = 3.5 and past y = 5.
const HALVES: [f64; 2] = [3.5 * 72.0 + 5.5 * 32.0 - 3.5 * 8.0, 3.0 * 72.0 + 5.0 * 32.0 - 3.0 * 8.0];

fn volumes(s: &mut Session) -> Vec<f64> {
    let m = run(s, "inspect.measure", json!({}));
    let mut all: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
    all.sort_by(|a, b| b.total_cmp(a));
    all
}

/// #39636: `thin-ledge-cut-0.71.0.sc`, saved by SolidCraft 0.71.0, is a block with a box joined on
/// top, the box's near side from 1e-4 before the block's to 1e-4 past it, and a bar cut right
/// across. 0.71.0 kept one half, with no error. The design opens as saved, the note says that the
/// block came out differently, and Undo shows both halves.
#[test]
fn a_cut_0_71_0_lost_half_of_across_a_thin_ledge_is_put_right() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thin-ledge-cut-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let near = |got: &[f64], want: &[f64]| got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-2);
    let shown = volumes(&mut s);
    assert!(near(&shown, &HALVES[1..]), "shown as saved: {shown:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    let kept = volumes(&mut s);
    assert!(near(&kept, &HALVES[1..]), "kept as saved: {kept:?}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = volumes(&mut s);
    assert!(near(&rebuilt, &HALVES), "rebuilt: {rebuilt:?}");
}
