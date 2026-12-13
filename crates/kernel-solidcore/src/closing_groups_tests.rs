//! A blend of many edges that meet nowhere where a crease closes (a plate's hole rims, a long
//! outline) is one group, found without asking every pick against every other
//! ([`crate::blend::closing_groups`]).

use std::time::Instant;

use solidcore_record::{Loop2, Plane, Region2, Vec2};

use crate::Body;

/// A 5 mm prism over a comb of `teeth` teeth 1 mm apart, 10 and 11 mm high in turn, and its
/// upright edges: none of them meets another.
fn comb(teeth: usize) -> (Body, Vec<usize>) {
    let w = teeth as f64;
    let mut outline = vec![Vec2::new(0.0, 0.0), Vec2::new(w, 0.0)];
    outline.extend((0..=teeth).map(|i| Vec2::new(w - i as f64, if i % 2 == 0 { 10.0 } else { 11.0 })));
    let body = crate::build::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], 0.0, 5.0).unwrap().remove(0);
    let rec = body.kernel_record();
    let z = |v: u32| rec.vertices.get(v as usize).map(|x| x.point[2]);
    let upright = (0..rec.edges.len()).filter(|&e| rec.edges.get(e).is_some_and(|x| z(x.vertices[0]) != z(x.vertices[1]))).collect();
    (body, upright)
}

/// The upright edges of a 2000-tooth comb picked at once: one group (`None`).
#[test]
fn two_thousand_picks_that_meet_nowhere_are_one_group_at_once() {
    let (body, upright) = comb(2000);
    assert_eq!(upright.len(), 2003);
    assert_eq!(crate::blend::closing_groups(&body, &upright).unwrap(), None);
}

/// Cost of grouping the upright edges of combs of 500 and 1000 teeth, printed in ms; also of
/// 2000 teeth with `CLOSING_GROUPS_COST_2000` set (the pass over every pair takes long there).
#[test]
#[ignore = "benchmark: run by hand"]
fn closing_groups_cost() {
    let sizes: &[usize] = if std::env::var_os("CLOSING_GROUPS_COST_2000").is_some() { &[500, 1000, 2000] } else { &[500, 1000] };
    for &teeth in sizes {
        let (body, upright) = comb(teeth);
        let start = Instant::now();
        let groups = crate::blend::closing_groups(&body, &upright).unwrap();
        let ms = start.elapsed().as_secs_f64() * 1e3;
        assert_eq!(groups, None);
        println!("closing_groups: {} picks that meet nowhere: {ms:.1} ms", upright.len());
    }
}
