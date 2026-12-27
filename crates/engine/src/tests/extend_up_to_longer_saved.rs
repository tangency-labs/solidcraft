use super::*;
use solidcraft_derive::json;

/// `extend-up-to-longer-length-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`):
/// a loft through three splines 60 long at z = 0, 10 and 20, trimmed to x from 41.58, its x = 60
/// edge extended in Curvature mode up to a plane 0.1 further on that leans 0.036 along z. Up to a
/// plane, the longer lengths are tried first. 0.70.0 refused one that runs past the trimmed side
/// and took a shorter one: the sheet got 2.092376 mm² more than its 388.152447. The longer one is
/// built now (#38551), and the sheet gets 2.092260, a hair less.
///
/// Either way the strip is about 20 long and 0.1 wide along x, and a little wider along the sheet,
/// which leans up to a third out of the xz plane there: 2.0 to 2.11.
///
/// Opened, the sheet is shown as saved. The rebuilt one lies within the sheet's own tolerance of
/// it, so it counts as the same shape: nothing is said, and it takes over.
#[test]
fn an_extension_up_to_a_plane_saved_by_0_70_0_takes_the_longer_length_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extend-up-to-longer-length-0.70.0.sc");
    let area = |s: &Session| solidcraft_kernel::measure(&s.world_state().unwrap().body("Sheet").unwrap().body).unwrap().area;
    let corners = |s: &Session| -> Vec<(solidcraft_values::Vec3, f64)> {
        let state = s.world_state().unwrap();
        let body = &state.body("Sheet").unwrap().body;
        (0..body.vertex_count()).map(|i| (body.vertex_point(i).unwrap(), body.vertex_tolerance(i).unwrap())).collect()
    };
    let (before, saved, rebuilt) = (388.152_446_992_211, 390.244_823_220_400, 390.244_706_840_081);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((area(&s) - saved).abs() < 1e-6, "shown as 0.70.0 saved it: {}", area(&s));
    let old = corners(&s);
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((area(&s) - rebuilt).abs() < 1e-6, "rebuilt: {}", area(&s));
    assert!((2.0..2.11).contains(&(area(&s) - before)), "the strip: {}", area(&s) - before);
    let now = corners(&s);
    let apart = |p: &solidcraft_values::Vec3, q: &solidcraft_values::Vec3| [p.x - q.x, p.y - q.y, p.z - q.z].map(|d| d * d).iter().sum::<f64>().sqrt();
    let held = |(p, tp): &(solidcraft_values::Vec3, f64)| now.iter().any(|(q, tq)| apart(p, q) <= tp.max(*tq) + 1e-6);
    assert!(old.len() == now.len() && old.iter().all(held), "each corner is within its tolerance: {old:?} {now:?}");
}
