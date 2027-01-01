use super::*;
use crate::untessellator::reconstruct;
use cad_geom::det::DetMath;

type Soup = (Vec<[f64; 3]>, Vec<[u32; 3]>);

/// The sides of the bore and of a quarter of the corner.
const BORE: usize = 48;
const CORNER: usize = 12;
const TOL: f64 = 0.05;

/// #37829's plate: 40 × 24 mm, `height` thick, a ⌀6 bore through its middle and an R3 corner. The bore's
/// triangles come first (two a side), then the walls round it, then the top and the bottom.
fn plate(height: f64) -> Soup {
    let turn = std::f64::consts::TAU;
    let arc = |c: [f64; 2], from: f64, steps: usize, k: usize| {
        let a = turn * (from + k as f64 / steps as f64);
        [c[0] + 3.0 * a.det_cos(), c[1] + 3.0 * a.det_sin()]
    };
    let bore: Vec<[f64; 2]> = (0..BORE).map(|k| arc([0.0, 0.0], 0.0, BORE, k)).collect();
    let mut outline: Vec<[f64; 2]> = (0..=CORNER).map(|k| arc([17.0, 9.0], 0.0, 4 * CORNER, k)).collect();
    // Each straight side in four: seen across the bore from one far corner, the rest of it would hide.
    let ends = [[17.0, 12.0], [-20.0, 12.0], [-20.0, -12.0], [20.0, -12.0], [20.0, 9.0]];
    for (a, b) in ends.iter().zip(&ends[1..]) {
        outline.extend((1..=4).map(|k| [0, 1].map(|i| a[i] + (b[i] - a[i]) * f64::from(k) / 4.0)));
    }
    outline.pop();
    let mut points = Vec::new();
    for ring in [&bore, &outline] {
        for z in [0.0, height] {
            points.extend(ring.iter().map(|p| [p[0], p[1], z]));
        }
    }
    let (n, m) = (bore.len() as u32, outline.len() as u32);
    let (b, o) = (|k: u32, top: u32| k % n + top * n, |k: u32, top: u32| 2 * n + k % m + top * m);
    let mut tris = Vec::new();
    for k in 0..n {
        tris.extend([[b(k, 0), b(k, 1), b(k + 1, 1)], [b(k, 0), b(k + 1, 1), b(k + 1, 0)]]);
    }
    for k in 0..m {
        tris.extend([[o(k, 0), o(k + 1, 0), o(k + 1, 1)], [o(k, 0), o(k + 1, 1), o(k, 1)]]);
    }
    // The ring between the bore and the outline, both seen from the bore's axis: the one whose next
    // point comes first steps.
    let angle = |p: &[f64; 2], k: usize| p[1].det_atan2(p[0]).rem_euclid(turn) + if k == 0 { turn } else { 0.0 };
    let first = outline.iter().enumerate().min_by(|a, b| angle(a.1, 1).total_cmp(&angle(b.1, 1))).unwrap().0 as u32;
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        let next_b = turn * f64::from(i + 1) / f64::from(n);
        let at = (first + j + 1) % m;
        let next_o = angle(&outline[at as usize], usize::from(j + 1 < m));
        if j == m || (i < n && next_b <= next_o) {
            tris.extend([[b(i, 1), o(first + j, 1), b(i + 1, 1)], [b(i, 0), b(i + 1, 0), o(first + j, 0)]]);
            i += 1;
        } else {
            tris.extend([[b(i, 1), o(first + j, 1), o(first + j + 1, 1)], [b(i, 0), o(first + j + 1, 0), o(first + j, 0)]]);
            j += 1;
        }
    }
    (points, tris)
}

fn read((points, tris): &Soup, edits: &[Edit]) -> Result<Regrouped, String> {
    Regrouped::first(points, tris, TOL, edits, &Watch::none()).map_err(|e| e.to_string())
}

fn edit(triangles: Vec<u32>, wanted: Wanted) -> Edit {
    Edit { runs: triangles.into_iter().map(|t| [t, t]).collect(), wanted }
}

/// The groups on cylinders, as (their axis' x, their triangles).
fn walls(r: &Regrouped) -> Vec<(f64, Vec<u32>)> {
    let on = r.groups.groups.iter().filter_map(|g| match g.surface {
        Some(Surface::Cylinder { point, radius, .. }) => {
            assert!((radius - 3.0).abs() < 1e-6, "{radius}");
            Some((point[0], g.members.clone()))
        }
        _ => None,
    });
    on.collect()
}

/// Every triangle in one place, and none twice.
fn covers(r: &Regrouped, count: usize) {
    let mut all: Vec<u32> = r.groups.groups.iter().flat_map(|g| g.members.iter().copied()).collect();
    all.extend(r.groups.excluded.iter().chain(&r.groups.unassigned));
    all.sort_unstable();
    assert_eq!(all, (0..count as u32).collect::<Vec<_>>());
}

fn bore() -> Vec<u32> {
    (0..2 * BORE as u32).collect()
}

/// The plate of #37829: six planes and two cylinders of one radius, the bore's triangles apart from the
/// corner's, and the very solid the fitter makes without being asked for its groups.
#[test]
fn the_plate_lists_the_triangles_behind_each_face() {
    let soup = plate(10.0);
    let r = read(&soup, &[]).unwrap();
    covers(&r, soup.1.len());
    assert_eq!(r.groups.groups.len(), 8);
    assert!(r.groups.groups.iter().all(|g| g.state == State::Fitted && !g.edited));
    let corner = 2 * BORE as u32;
    let expected = [(0.0, bore()), (17.0, (corner..corner + 2 * CORNER as u32).collect())];
    for ((x, tris), (want_x, want)) in walls(&r).into_iter().zip(expected) {
        assert!((x - want_x).abs() < 1e-6, "{x}");
        assert_eq!(tris, want);
    }
    // The bore meets the top and the bottom, each round its rim at a right angle.
    let first = &r.groups.groups[0];
    assert_eq!(first.borders.len(), 2);
    let flat = 40.0 * 24.0 - 9.0 * (1.0 - std::f64::consts::FRAC_PI_4) - 9.0 * std::f64::consts::PI;
    let top = r.groups.groups[first.borders[0].group].area;
    assert!((top - flat).abs() < 0.001 * flat, "{top} of {flat}");
    assert!(first.borders.iter().all(|b| b.edges == BORE && (b.sharpest - 90.0).abs() < 1e-6), "{:?}", first.borders);
    let round = std::f64::consts::TAU * 3.0 * 10.0;
    assert!((first.area - round).abs() < 0.005 * round, "{}", first.area);

    let alone = reconstruct(&soup.0, &soup.1, TOL).unwrap();
    assert_eq!(r.brep.vertices, alone.brep.vertices);
    assert_eq!(r.brep.edges.len(), alone.brep.edges.len());
    let surfaces = |b: &Brep| b.faces.iter().map(|f| (f.fit, f.loops.clone())).collect::<Vec<_>>();
    assert_eq!(surfaces(&r.brep), surfaces(&alone.brep));
    assert_eq!((r.tolerance, r.also_round, r.also_bands), (alone.tolerance, alone.also_round, alone.also_bands));
}

/// The bore cut in two along its seam is two faces of one cylinder; joined again it is the bore, and never
/// the corner of the same radius.
#[test]
fn the_bore_splits_along_its_seam_and_joins_again() {
    let soup = plate(10.0);
    let half: Vec<u32> = (0..BORE as u32).collect();
    let split = read(&soup, &[edit(half.clone(), Wanted::Fit)]).unwrap();
    covers(&split, soup.1.len());
    assert_eq!((split.brep.surface_faces(), split.brep.facet_faces()), (9, 0));
    let parts = walls(&split);
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0].1, half);
    assert_eq!(split.groups.groups[0].surface, split.groups.groups[1].surface);
    assert!(split.groups.groups[0].edited && !split.groups.groups[1].edited);

    let joined = read(&soup, &[edit(half, Wanted::Fit), edit(bore(), Wanted::Fit)]).unwrap();
    assert_eq!((joined.brep.surface_faces(), joined.brep.facet_faces()), (8, 0));
    let whole = walls(&joined);
    assert_eq!(whole.iter().map(|w| w.1.len()).collect::<Vec<_>>(), [2 * BORE, 2 * CORNER]);
    assert_eq!(whole[0].1, bore());
}

/// A stroke that misses one triangle inside what it takes, or catches one apart from it, leaves no
/// piece of one triangle; one triangle by itself can still be taken.
#[test]
fn a_stroke_leaves_no_triangle_alone() {
    let soup = plate(10.0);
    let found = read(&soup, &[]).unwrap();
    let all: std::collections::BTreeSet<u32> = bore().into_iter().collect();
    let strip: Vec<u32> = (0..20).collect();
    let missed: Vec<u32> = strip.iter().copied().filter(|t| *t != 9).collect();
    let mut chosen = missed.iter().copied().collect();
    found.without_strays(&mut chosen, &missed, |_| true);
    assert_eq!(chosen.iter().copied().collect::<Vec<_>>(), strip, "the hole is filled");
    // One that does not show is left out, and so is its like in what is taken away.
    let mut chosen = missed.iter().copied().collect();
    found.without_strays(&mut chosen, &missed, |t| t != 9);
    assert_eq!(chosen.iter().copied().collect::<Vec<_>>(), missed, "a hidden triangle stays as it was");
    let mut chosen = &all - &missed.iter().copied().collect();
    found.without_strays(&mut chosen, &missed, |t| t != 9);
    assert!(chosen.contains(&9));
    // Taken away from the whole bore, the one left behind goes too.
    let mut chosen = &all - &missed.iter().copied().collect();
    found.without_strays(&mut chosen, &missed, |_| true);
    assert!(!chosen.contains(&9) && chosen.len() == all.len() - strip.len(), "{}", chosen.len());
    let caught: Vec<u32> = (0..10).chain([11]).collect();
    let mut chosen = caught.iter().copied().collect();
    found.without_strays(&mut chosen, &caught, |_| true);
    assert_eq!(chosen.into_iter().collect::<Vec<_>>(), (0..=10).collect::<Vec<_>>(), "one piece up to the border");
    let mut alone = [9].into();
    found.without_strays(&mut alone, &[9], |_| true);
    assert_eq!(alone, [9].into());
}

#[test]
fn a_join_no_surface_holds_is_refused_and_says_what_it_loses() {
    let soup = plate(10.0);
    let groups = read(&soup, &[]).unwrap().groups.groups;
    let refused = |a: &[u32], b: &[u32], wanted| read(&soup, &[edit([a, b].concat(), wanted)]).err().unwrap();
    // The bore and the corner have one radius and do not touch.
    let apart = refused(&groups[0].members, &groups[1].members, Wanted::Fit);
    assert!(apart.contains("2 pieces"), "{apart}");
    // Over the shoulder between the bore and the top.
    let top = &groups[groups[0].borders[0].group].members;
    for wanted in [Wanted::Fit, Wanted::On(Kind::Cylinder), Wanted::On(Kind::Plane)] {
        let shoulder = refused(&groups[0].members, top, wanted);
        assert!(shoulder.contains("90.0°") && shoulder.contains("mm"), "{shoulder}");
    }
    // As facets anything goes.
    let both = read(&soup, &[edit([groups[0].members.as_slice(), top].concat(), Wanted::Facets)]).unwrap();
    assert_eq!(both.brep.surface_faces(), 6);
}

/// The bore left as facets: its triangles are faces of their own, and the other seven stay on their surfaces.
#[test]
fn a_group_left_as_facets_leaves_the_others_as_they_were() {
    let soup = plate(10.0);
    let r = read(&soup, &[edit(bore(), Wanted::Facets)]).unwrap();
    assert_eq!((r.brep.surface_faces(), r.brep.facet_faces()), (7, 2 * BORE));
    let g = &r.groups.groups[0];
    assert_eq!((g.state, g.surface, g.edited, g.deviation), (State::Faceted, None, true, None));
    assert!(r.groups.groups[1..].iter().all(|g| g.state == State::Fitted));
}

/// The same groups of a plate 0.4 mm thick (a thin back wall), turned and moved, and with its triangles in
/// another order.
#[test]
fn thin_moved_and_reordered_plates_group_alike() {
    let thick = plate(10.0);
    let sizes = |r: &Regrouped| {
        let mut s: Vec<usize> = r.groups.groups.iter().map(|g| g.members.len()).collect();
        s.sort_unstable();
        s
    };
    let want = sizes(&read(&thick, &[]).unwrap());
    let thin = plate(0.4);
    assert_eq!(sizes(&read(&thin, &[]).unwrap()), want);
    let split = read(&thin, &[edit((0..BORE as u32).collect(), Wanted::Fit)]).unwrap();
    assert_eq!((split.brep.surface_faces(), split.brep.facet_faces()), (9, 0));

    // A quarter turn about x, then an eighth about z, then a move.
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let moved = thick.0.iter().map(|&[x, y, z]| [h * (x + z) + 100.0, h * (x - z) - 50.0, y + 7.0]).collect::<Vec<_>>();
    let r = read(&(moved, thick.1.clone()), &[edit((0..BORE as u32).collect(), Wanted::Fit)]).unwrap();
    assert_eq!((r.brep.surface_faces(), r.brep.facet_faces()), (9, 0));

    let n = thick.1.len();
    let order: Vec<usize> = (0..n).map(|k| (k * 7 + 3) % n).collect();
    assert_ne!(n % 7, 0);
    let mixed = (thick.0.clone(), order.iter().map(|&k| thick.1[k]).collect::<Vec<_>>());
    let r = read(&mixed, &[]).unwrap();
    // The fitter may read the corner in two parts in another order; its bore and it stay apart, and the
    // parts join into the corner.
    let as_given = |t: &[u32]| {
        let mut t: Vec<u32> = t.iter().map(|&t| order[t as usize] as u32).collect();
        t.sort_unstable();
        t
    };
    let round = |r: &Regrouped| walls(r).into_iter().map(|(x, t)| (x.round(), as_given(&t))).collect::<Vec<_>>();
    assert!(round(&r).contains(&(0.0, bore())));
    let corner: Vec<u32> = (2 * BORE as u32..2 * (BORE + CORNER) as u32).collect();
    let mixed_corner = corner.iter().map(|&t| order.iter().position(|&o| o as u32 == t).unwrap() as u32).collect();
    let r = read(&mixed, &[edit(mixed_corner, Wanted::Fit)]).unwrap();
    assert_eq!(sizes(&r), want);
    let mut found = round(&r);
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(found, [(0.0, bore()), (17.0, corner)]);
}

/// Two walls that meet at `angle` degrees along y, closed below: a roof 20 mm long.
fn roof(angle: f64) -> Soup {
    let drop = 10.0 * (0.5 * angle.to_radians()).det_tan();
    let mut points = Vec::new();
    for y in [0.0, 20.0] {
        points.extend([[-10.0, y, -5.0], [10.0, y, -5.0], [10.0, y, 0.0], [0.0, y, drop], [-10.0, y, 0.0]]);
    }
    let mut tris = vec![[0, 1, 2], [0, 2, 3], [0, 3, 4], [5, 7, 6], [5, 8, 7], [5, 9, 8]];
    for k in 0..5 {
        let l = (k + 1) % 5;
        tris.extend([[k, k + 5, l + 5], [k, l + 5, l]]);
    }
    (points, tris)
}

/// Touching planes: two that turn by 30° are two faces that do not join, and one plane splits along an edge of
/// the mesh into two faces that do.
#[test]
fn touching_planes_join_only_when_they_are_one() {
    let soup = roof(30.0);
    let r = read(&soup, &[]).unwrap();
    assert_eq!(r.brep.surface_faces(), 7);
    let refused = read(&soup, &[edit(vec![10, 11, 12, 13], Wanted::Fit)]).err().unwrap();
    assert!(refused.contains("30.0°") && refused.contains("a cylinder runs through their corners"), "{refused}");
    // Asked for by name, the round that cuts the ridge off is made, and says by how much.
    let round = read(&soup, &[edit(vec![10, 11, 12, 13], Wanted::On(Kind::Cylinder))]).unwrap();
    let ridge = round.groups.groups.iter().find(|g| g.edited).unwrap().deviation.unwrap();
    assert!(ridge.max < 1e-6 && ridge.middles > 0.5, "{ridge:?}");
    let split = read(&soup, &[edit(vec![10], Wanted::Fit)]).unwrap();
    assert_eq!((split.brep.surface_faces(), split.brep.facet_faces()), (8, 0));
    let back = read(&soup, &[edit(vec![10], Wanted::Fit), edit(vec![10, 11], Wanted::Fit)]).unwrap();
    assert_eq!(back.brep.surface_faces(), 7);
}

#[test]
fn an_edit_of_triangles_the_mesh_does_not_have_is_refused() {
    let soup = plate(10.0);
    let n = soup.1.len() as u32;
    let why = |t: Vec<u32>, w| read(&soup, &[edit(t, w)]).err().unwrap();
    assert!(why(vec![], Wanted::Facets).contains("at least one"));
    assert!(why(vec![n], Wanted::Fit).contains(&format!("triangles {n} to {n}, and the mesh has {n}")));
    assert!(why(vec![u32::MAX], Wanted::Facets).contains("the mesh has"));
    let backwards = Edit { runs: vec![[5, 4]], wanted: Wanted::Facets };
    assert!(read(&soup, &[backwards]).err().unwrap().contains("5 to 4"));
    let overlapping = Edit { runs: vec![[2, 5], [0, 3]], wanted: Wanted::Facets };
    assert!(read(&soup, &[overlapping]).err().unwrap().contains("triangle 2 twice"));
    assert!(why(vec![3, 3], Wanted::Fit).contains("twice"));
    assert!(why(vec![0, 1], Wanted::On(Kind::Torus)).contains("torus"));
}

#[test]
fn a_selection_grows_over_edges_by_angle_and_by_distance() {
    let soup = plate(10.0);
    let r = read(&soup, &[]).unwrap();
    assert_eq!(r.grown(5, Grow::Group), bore());
    assert_eq!(r.grown(5, Grow::Connected).len(), soup.1.len());
    // The bore's sides turn by 7.5°, its rims by 90°.
    assert_eq!(r.grown(5, Grow::Angle(8.0)), bore());
    assert_eq!(r.grown(5, Grow::Angle(7.0)).len(), 2);
    assert_eq!(r.grown(5, Grow::Tolerance(TOL)), bore());
    assert_eq!(r.grown(5, Grow::Tolerance(-1.0)), [5]);
    assert_eq!(r.grown(5, Grow::Angle(f64::NAN)), [5]);
    assert!(r.grown(u32::MAX, Grow::Connected).is_empty());
}

/// A corner 0.02 mm off its bore is the place farthest from any surface.
#[test]
fn the_farthest_corner_is_named_with_its_group() {
    let mut soup = plate(10.0);
    soup.0[7][0] *= 1.0 + 0.02 / 3.0;
    soup.0[7][1] *= 1.0 + 0.02 / 3.0;
    let r = read(&soup, &[]).unwrap();
    let worst = r.groups.worst().unwrap();
    let d = r.groups.groups[worst].deviation.unwrap();
    assert_eq!((worst, d.at), (0, soup.0[7]));
    assert!(d.max > 0.01 && d.max < 0.03 && d.rms < d.max, "{d:?}");
    assert!(soup.1[d.triangle as usize].contains(&7));
}

/// A face the builder left as facets, as its neighbours did not meet it, is found among those it kept.
#[test]
fn a_face_the_builder_left_as_facets_is_unresolved() {
    let soup = plate(10.0);
    let mesh = source(&soup.0, &soup.1, TOL).unwrap();
    let painted = paint::auto_paint_watched(&mesh, &Watch::none()).unwrap();
    let whole = brep::build(&mesh, &painted).unwrap();
    assert_eq!(kept_surfaces(&mesh, &painted, &whole), (vec![true; 8], 0));
    assert_eq!(whole.faces.len(), 8);
    for (gone, face) in whole.faces.iter().enumerate() {
        let mut brep = brep::build(&mesh, &painted).unwrap();
        brep.faces.remove(gone);
        let groups = report(&mesh, &painted, &brep);
        let left: Vec<&FaceGroup> = groups.groups.iter().filter(|g| g.state == State::Unresolved).collect();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].surface, face.fit);
    }
}

/// Of the two halves of the bore, on one cylinder and next to each other among the faces, the one the builder left as
/// facets is the one named.
#[test]
fn the_piece_left_as_facets_is_told_from_another_on_its_surface() {
    let soup = plate(10.0);
    let mesh = source(&soup.0, &soup.1, TOL).unwrap();
    let halves = [(0..BORE as u32).collect::<Vec<_>>(), (BORE as u32..2 * BORE as u32).collect()];
    let split = || {
        let mut painted = paint::auto_paint_watched(&mesh, &Watch::none()).unwrap();
        // Each in turn, so that the one follows the other among the groups and their faces.
        for half in &halves {
            apply(&mesh, &mut painted, &edit(half.clone(), Wanted::Fit)).unwrap();
        }
        painted
    };
    for gone in &halves {
        // What the builder makes when it drops this half: the same groups, this one without its surface.
        let mut dropped = split();
        let half = dropped.groups.iter_mut().find(|g| numbers(g.tris.iter().copied()) == *gone).unwrap();
        (half.fit, half.kind) = (None, None);
        let brep = brep::build(&mesh, &dropped).unwrap();
        let groups = report(&mesh, &split(), &brep);
        let left: Vec<&FaceGroup> = groups.groups.iter().filter(|g| g.state == State::Unresolved).collect();
        assert_eq!(left.iter().map(|g| &g.members).collect::<Vec<_>>(), [gone]);
        assert_eq!(groups.facets_unasked, BORE);
    }
}

/// A thousand edits of a whole mesh take the memory of their runs, and a run that is stopped while they
/// are made ends at the next one.
#[test]
fn edits_of_a_whole_mesh_are_made_one_at_a_time_and_can_be_stopped() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let soup = plate(10.0);
    let whole = Edit { runs: vec![[0, soup.1.len() as u32 - 1]], wanted: Wanted::Facets };
    let mesh = Arc::new(source(&soup.0, &soup.1, TOL).unwrap());
    let painted = paint::auto_paint_watched(&mesh, &Watch::none()).unwrap();
    let asked = AtomicUsize::new(0);
    let stop = || asked.fetch_add(1, Ordering::Relaxed) >= 20;
    let quiet = |_: Stage, _: usize, _: usize| {};
    let made = joined(mesh, painted, vec![whole; 1000], &Watch::new(&stop, &quiet));
    assert!(matches!(made, Err(Error::Cancelled)));
    assert!(asked.load(Ordering::Relaxed) <= 21);
}

#[test]
fn a_cancelled_run_makes_nothing() {
    let soup = plate(10.0);
    let stop = || true;
    let quiet = |_: Stage, _: usize, _: usize| {};
    let made = Regrouped::first(&soup.0, &soup.1, TOL, &[], &Watch::new(&stop, &quiet));
    assert!(matches!(made, Err(Error::Cancelled)));
}
