use super::*;

/// #37162: `hole-across-two-breaks-0.70.0.sc`, saved by SolidCraft 0.70.0, is an imported block whose
/// spline wall has two triple knots 3.4e-8 apart in the parameter and 6.1e-8 mm apart, with a hole of
/// radius 2.097 (Cylinder1) across them. 0.70.0 cut this one, and left the piece of the rim between the
/// two knots in. The rim now turns one corner there, so the piece is gone and the body is another by less
/// than 1e-9 of its area.
///
/// The design is rebuilt on open (the pending result versions `*-two-breaks-a-hair-apart.txt`), nothing
/// is said and nothing is left unsaved. The wall's integral less the hole's chord times the wall's height
/// is 7406.286138817 mm³.
#[test]
fn a_hole_0_70_0_cut_across_two_breaks_a_hair_apart_reopens_as_saved() {
    let near = |s: &mut Session, what: &str| {
        let got = volume(s);
        assert!((got - 7406.286138817301).abs() < 1e-4, "{what}: {got}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/hole-across-two-breaks-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(&mut opened, "shown as 0.70.0 saved it");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same block: {said:?}");
    near(&mut opened, "rebuilt");
}
