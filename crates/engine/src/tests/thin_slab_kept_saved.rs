use super::*;
use solidcraft_derive::json;

/// `thin-slab-kept-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`): a
/// 60000 x 40000 x 25000 block trimmed by the planes z = 12500 and z = 24999.99998, which keeps
/// the piece between them. 0.70.0 didn't cut the 0.00002 thin slab off the top and saved the piece
/// up to z = 25000: 60000 x 40000 x 12500. Opened, it is shown as saved. The rebuild ends at the
/// plane, 60000 x 40000 x 12499.99998. Its corners move by no more than the saved ones' own
/// tolerance and the 0.000001 mm allowed on top, so it counts as the same shape:
/// nothing is said, and the piece without the slab takes over (#32093).
///
/// Test change (r45, behaviour decision 97): scx reads the saved body with corners exact to its resolution
/// of 0.00001 mm, and the slab is twice as thick. So the two bodies are not proved the same: the saved
/// one is kept, that is said, and Undo shows the rebuild without the slab.
#[test]
fn a_thin_slab_0_70_0_left_on_a_trimmed_block_is_cut_off_when_the_step_runs_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thin-slab-kept-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let (saved, cut) = (60000.0 * 40000.0 * 12500.0, 60000.0 * 40000.0 * 12499.99998);
    // The slab is 48000 mm³, 1.6e-9 of the block: a hundredth of it tells the two apart.
    let near = |got: f64, want: f64| (got - want).abs() < 480.0;
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(near(volume(&mut s), saved), "shown as 0.70.0 saved it: {}", volume(&mut s));
    let tolerances: Vec<f64> = {
        let state = s.world_state().unwrap();
        let body = &state.body("A").unwrap().body;
        (0..body.vertex_count()).filter(|&i| body.vertex_point(i).unwrap().z > 24000.0).filter_map(|i| body.vertex_tolerance(i)).collect()
    };
    assert!(tolerances.len() == 4 && tolerances.iter().all(|t| *t < 2e-5), "the slab is thicker than the saved corners' tolerance: {tolerances:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Kept A Saved Model") && said.contains("could not be verified") && said.contains("Undo shows the rebuild"), "{said}");
    assert!(near(volume(&mut s), saved), "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(near(volume(&mut s), cut), "the rebuild: {}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
