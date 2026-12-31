//! Parity of the boxed cavity assignment with the original full scan, kept here as the reference.

use super::*;

/// The original cavity assignment: every outer shell's winding is evaluated, in outer order.
fn reference_assign(
    k: &Kernel,
    mesh: &TriMesh,
    outer: &[usize],
    volumes: &[f64],
    triangles: &[Vec<usize>],
) -> Result<Vec<Vec<usize>>> {
    let mut cavities = vec![Vec::new(); volumes.len()];
    for (i, &v) in volumes.iter().enumerate() {
        if v >= 0. {
            continue;
        }
        let q = triangles
            .get(i)
            .and_then(|ts| ts.first())
            .and_then(|t| mesh.triangles.get(*t))
            .and_then(|t| t.first())
            .copied()
            .ok_or_else(|| invalid("empty cavity"))?;
        let q = point(mesh, q)?;
        let mut best: Option<(f64, usize)> = None;
        for &o in outer {
            k.check_cancelled("reconstruct mesh")?;
            let contains = if outer.len() == 1 {
                true
            } else {
                winding(mesh, triangles.get(o).map_or(&[], Vec::as_slice), q)?.abs() > 0.5
            };
            let size = volumes.get(o).copied().unwrap_or(f64::INFINITY);
            if contains && best.is_none_or(|(v, _)| size < v) {
                best = Some((size, o));
            }
        }
        let (_, o) = best.ok_or_else(|| invalid("a cavity lies in no solid"))?;
        cavities
            .get_mut(o)
            .ok_or_else(|| invalid("missing cavity shell"))?
            .push(i);
    }
    Ok(cavities)
}

fn add_box(mesh: &mut TriMesh, lo: [f64; 3], hi: [f64; 3], outward: bool) {
    let base = mesh.positions.len() as u32;
    for z in [lo[2], hi[2]] {
        for (x, y) in [
            (lo[0], lo[1]),
            (hi[0], lo[1]),
            (hi[0], hi[1]),
            (lo[0], hi[1]),
        ] {
            mesh.positions.push(Vec3::new(x, y, z));
        }
    }
    let faces = [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
        [1, 2, 6],
        [1, 6, 5],
    ];
    for [a, b, c] in faces {
        mesh.triangles.push(if outward {
            [base + a, base + b, base + c]
        } else {
            [base + a, base + c, base + b]
        });
    }
}

struct Run {
    new: std::result::Result<Vec<Vec<usize>>, String>,
    old: std::result::Result<Vec<Vec<usize>>, String>,
    new_counts: (usize, usize),
    old_counts: (usize, usize),
    outer: Vec<usize>,
}

fn run(mesh: &TriMesh) -> Run {
    let mut touching = BTreeMap::<(u32, u32), Vec<usize>>::new();
    for (i, &t) in mesh.triangles.iter().enumerate() {
        for (a, b) in sides(t) {
            touching.entry((a.min(b), a.max(b))).or_default().push(i);
        }
    }
    let groups = vec![Some(0); mesh.triangles.len()];
    let (_, volumes, triangles) = shells(mesh, &touching, &groups).unwrap();
    let outer: Vec<_> = volumes
        .iter()
        .enumerate()
        .filter_map(|(i, &v)| (v > 0.).then_some(i))
        .collect();
    let k = Kernel::default();
    WINDING_COUNTS.with(|c| c.set((0, 0)));
    let new = assign_cavities(&k, mesh, &outer, &volumes, &triangles, &BTreeMap::new())
        .map_err(|e| format!("{e:?}"));
    let new_counts = WINDING_COUNTS.with(std::cell::Cell::get);
    WINDING_COUNTS.with(|c| c.set((0, 0)));
    let old =
        reference_assign(&k, mesh, &outer, &volumes, &triangles).map_err(|e| format!("{e:?}"));
    let old_counts = WINDING_COUNTS.with(std::cell::Cell::get);
    Run {
        new,
        old,
        new_counts,
        old_counts,
        outer,
    }
}

fn parity(mesh: &TriMesh) -> Run {
    let r = run(mesh);
    assert_eq!(r.new, r.old);
    r
}

struct Rng(u64);
impl Rng {
    fn step(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> f64 {
        (self.step() % n) as f64
    }
}

#[test]
fn random_nested_boxes_match_the_full_scan() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let (mut found, mut failed) = (0, 0);
    for _ in 0..400 {
        let mut mesh = TriMesh::default();
        for _ in 0..(1 + rng.below(6) as usize + rng.below(4) as usize) {
            let lo = [rng.below(16), rng.below(16), rng.below(16)];
            let size = [1. + rng.below(12), 1. + rng.below(12), 1. + rng.below(12)];
            let outward = rng.below(3) != 0.;
            add_box(
                &mut mesh,
                lo,
                [lo[0] + size[0], lo[1] + size[1], lo[2] + size[2]],
                outward,
            );
        }
        let r = parity(&mesh);
        if r.new.is_ok() {
            found += 1;
        } else {
            failed += 1;
        }
    }
    assert!(found > 0 && failed > 0, "found {found}, failed {failed}");
}

#[test]
fn a_point_at_the_margin_or_on_the_shell_is_not_filtered_wrongly() {
    // The box edge is 10, so the filter margin is 0.01: probe just either side of it and on the shell.
    for x in [
        10.,
        9.999,
        10.005,
        10.01 - 1e-9,
        10.01,
        10.01 + 1e-9,
        10.02,
        11.,
    ] {
        let mut mesh = TriMesh::default();
        add_box(&mut mesh, [0.; 3], [10.; 3], true);
        add_box(&mut mesh, [-50.; 3], [50.; 3], true);
        add_box(&mut mesh, [x, 2., 2.], [x + 1., 4., 4.], false);
        let r = parity(&mesh);
        // On the shell the winding is a rounding-sensitive one half: only the far cases are asserted.
        if x == 9.999 || x == 11. {
            assert_eq!(
                r.new.unwrap().iter().position(|c| !c.is_empty()),
                Some(usize::from(x >= 10.)),
                "x {x}"
            );
        }
    }
}

#[test]
fn equal_volumes_keep_the_first_outer_shell() {
    let mut mesh = TriMesh::default();
    add_box(&mut mesh, [0.; 3], [10.; 3], true);
    add_box(&mut mesh, [0.; 3], [10.; 3], true);
    add_box(&mut mesh, [-1.; 3], [11.; 3], true);
    add_box(&mut mesh, [2.; 3], [4.; 3], false);
    let r = parity(&mesh);
    assert_eq!(
        r.new.unwrap().first().map(Vec::as_slice),
        Some([3].as_slice())
    );
}

#[test]
fn degenerate_triangles_and_open_shells_match() {
    let mut mesh = TriMesh::default();
    add_box(&mut mesh, [0.; 3], [10.; 3], true);
    // A balanced zero-area sliver: edges (0,1), (1,0) and the collapsed (0,0).
    mesh.triangles.push([0, 1, 0]);
    add_box(&mut mesh, [-50.; 3], [50.; 3], true);
    add_box(&mut mesh, [20., 2., 2.], [22., 4., 4.], false);
    parity(&mesh);
    // Open outer shell: the full winding must still decide, so it is never filtered.
    let mut open = TriMesh::default();
    add_box(&mut open, [0.; 3], [10.; 3], true);
    open.triangles.pop();
    assert!(ShellBox::of(&open, &(0..open.triangles.len()).collect::<Vec<_>>()).is_none());
    add_box(&mut open, [-50.; 3], [50.; 3], true);
    add_box(&mut open, [20., 2., 2.], [22., 4., 4.], false);
    parity(&open);
}

#[test]
fn unusable_coordinates_fall_back_to_the_full_scan() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300] {
        let mut mesh = TriMesh::default();
        add_box(&mut mesh, [0.; 3], [10.; 3], true);
        let all: Vec<_> = (0..mesh.triangles.len()).collect();
        assert!(ShellBox::of(&mesh, &all).is_some());
        mesh.positions[3].y = bad;
        assert!(ShellBox::of(&mesh, &all).is_none(), "{bad}");
    }
    // Missing vertex or triangle index: no box either.
    let mut mesh = TriMesh::default();
    add_box(&mut mesh, [0.; 3], [10.; 3], true);
    mesh.triangles.push([0, 1, 99]);
    assert!(ShellBox::of(&mesh, &[12]).is_none());
    assert!(ShellBox::of(&mesh, &[99]).is_none());
    // A NaN cavity point is never excluded: both paths evaluate the winding and agree.
    let mut mesh = TriMesh::default();
    add_box(&mut mesh, [0.; 3], [10.; 3], true);
    add_box(&mut mesh, [-5.; 3], [15.; 3], true);
    add_box(&mut mesh, [2.; 3], [4.; 3], false);
    let nan = [f64::NAN, 1., 1.];
    let volumes = [1000., 8000., -8.];
    let triangles: Vec<Vec<usize>> =
        vec![(0..12).collect(), (12..24).collect(), (24..36).collect()];
    mesh.positions[16] = Vec3::new(nan[0], nan[1], nan[2]);
    let k = Kernel::default();
    let new = assign_cavities(&k, &mesh, &[0, 1], &volumes, &triangles, &BTreeMap::new())
        .map_err(|e| format!("{e:?}"));
    let old =
        reference_assign(&k, &mesh, &[0, 1], &volumes, &triangles).map_err(|e| format!("{e:?}"));
    assert_eq!(new, old);
}

/// `outers` disjoint boxes of three sizes, each holding `holes` cavities.
fn grid(outers: usize, holes: usize) -> TriMesh {
    let side = (outers as f64).sqrt().ceil() as usize;
    let mut mesh = TriMesh::default();
    for n in 0..outers {
        let (x, y) = ((n % side) as f64 * 20., (n / side) as f64 * 20.);
        let size = 8. + (n % 3) as f64;
        add_box(&mut mesh, [x, y, 0.], [x + size, y + size, size], true);
        for h in 0..holes {
            let z = 1. + 2. * h as f64;
            add_box(
                &mut mesh,
                [x + 1., y + 1., z],
                [x + 2.5, y + 2.5, z + 1.],
                false,
            );
        }
    }
    mesh
}

#[test]
fn the_box_filter_cuts_winding_work_by_a_large_factor() {
    let mesh = grid(36, 2);
    let r = parity(&mesh);
    assert_eq!(r.outer.len(), 36);
    assert!(
        r.old_counts.0 >= 36 * 72 && r.new_counts.0 * 20 <= r.old_counts.0,
        "{:?} vs {:?}",
        r.new_counts,
        r.old_counts
    );
    assert!(
        r.new_counts.1 * 20 <= r.old_counts.1,
        "{:?} vs {:?}",
        r.new_counts,
        r.old_counts
    );
}

#[test]
#[ignore = "prints winding counts before and after on a many-shell mesh"]
fn bench_cavity_assignment_counts() {
    let mesh = grid(256, 3);
    let r = parity(&mesh);
    println!(
        "outer shells {}, cavities {}, triangles {}",
        r.outer.len(),
        256 * 3,
        mesh.triangles.len()
    );
    println!(
        "before: winding calls {}, triangles walked {}",
        r.old_counts.0, r.old_counts.1
    );
    println!(
        "after:  winding calls {}, triangles walked {}",
        r.new_counts.0, r.new_counts.1
    );
}

/// A 10 x 10 x 10 prism with a 6 x 6 notch: 640 mm3.
fn notched_prism() -> TriMesh {
    let ring = [
        (0., 0.),
        (10., 0.),
        (10., 4.),
        (4., 4.),
        (4., 10.),
        (0., 10.),
    ];
    let mut mesh = TriMesh::default();
    for z in [0., 10.] {
        mesh.positions
            .extend(ring.iter().map(|&(x, y)| Vec3::new(x, y, z)));
    }
    for i in 1..5 {
        mesh.triangles.extend([[0, i + 1, i], [6, 6 + i, 7 + i]]);
    }
    for i in 0..6 {
        let j = (i + 1) % 6;
        mesh.triangles.extend([[i, j, 6 + j], [i, 6 + j, 6 + i]]);
    }
    mesh
}

/// The mesh with the last `count` triangles starting at each of them in turn.
fn facet_orders(mesh: &TriMesh, count: usize) -> Vec<TriMesh> {
    (0..count)
        .map(|start| {
            let mut turned = mesh.clone();
            let first = turned.triangles.len() - count;
            turned.triangles[first..].rotate_left(start);
            turned
        })
        .collect()
}

fn converted(mesh: &TriMesh) -> std::result::Result<f64, String> {
    let mut k = Kernel::default();
    let made =
        super::super::reconstruct_with_diagnostics(&mut k, &mesh.positions, &mesh.triangles, 0.05);
    match made {
        Ok(mut made) => Ok(native::volume(&mut k, &mut made.body).unwrap().unwrap()),
        Err(ReconstructionError::FacetedValidity { check, detail }) => {
            Err(format!("{check}: {}", detail.unwrap_or_default()))
        }
        Err(ReconstructionError::Kernel(error)) => Err(error.to_string()),
    }
}

/// A cuboid cavity with one part in the prism and one in its notch is no cavity of it: one point
/// of it is inside and another is not, so the facet that came first chose the answer (#27351).
#[test]
fn a_cavity_that_crosses_its_solid_is_refused_in_every_facet_order() {
    let mut notch = notched_prism();
    add_box(&mut notch, [1., 1., 4.], [7., 7., 6.], false);
    // With a second solid, the one point also chose which of the two the cavity is in.
    let mut beside = TriMesh::default();
    add_box(&mut beside, [20.; 3], [30.; 3], true);
    beside.triangles.extend(
        notch
            .triangles
            .iter()
            .map(|t| t.map(|i| i + beside.positions.len() as u32)),
    );
    beside.positions.extend(notch.positions.iter().copied());
    // A solid 100 km away does not make the crossing, 3 mm deep, a touch: the rounding of a pair
    // of facets is that of their own coordinates.
    let mut far = TriMesh::default();
    add_box(&mut far, [1e8, 20., 20.], [1e8 + 10., 30., 30.], true);
    far.triangles.extend(
        notch
            .triangles
            .iter()
            .map(|t| t.map(|i| i + far.positions.len() as u32)),
    );
    far.positions.extend(notch.positions.iter().copied());
    for (name, mesh) in [("notch", notch), ("two solids", beside), ("far", far)] {
        for (start, mesh) in facet_orders(&mesh, 12).iter().enumerate() {
            let refusal = converted(mesh).expect_err(&format!("{name}, start {start}"));
            let (what, place) = refusal.split_once(": shell ").unwrap_or((&refusal, ""));
            assert_eq!(
                what,
                "faceted solid failed geometry validation: Bad Inner shells: NonInfiniteRegion \
                 Inner shell is not geometrically inside its containing outerShell: the two \
                 shells cross",
                "{name}, start {start}"
            );
            // The cavity is named by where it is, whichever facet comes first.
            assert!(
                place.ends_with("around (4.0, 4.0, 5.0) mm"),
                "{name}, start {start}: {refusal}"
            );
        }
    }
}

/// Cavities inside the prism, clear of it and touching it, are cavities: 640 mm3 less theirs.
/// The facet that comes first is one off the contact: what the body check says of a ray that
/// starts on both shells is its own matter.
#[test]
fn a_cavity_that_touches_its_solid_keeps_its_material() {
    for (name, lo, hi) in [
        ("clear of it", [1., 1., 4.], [3., 3., 6.]),
        ("on a face", [1., 1., 4.], [3., 3., 10.]),
        ("along an edge of the notch", [1., 1., 4.], [4., 4., 6.]),
        ("against a wall of the notch", [1., 5., 4.], [4., 7., 6.]),
    ] {
        let mut mesh = notched_prism();
        add_box(&mut mesh, lo, hi, false);
        let expected = 640. - (hi[0] - lo[0]) * (hi[1] - lo[1]) * (hi[2] - lo[2]);
        let volume = converted(&mesh).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!((volume - expected).abs() < 1e-6, "{name}: {volume}");
    }
}

/// A bar through the wall of a hollow block, as two parts in one file overlap. The cavity lies
/// whole in the block, so the bar that crosses it is no reason to refuse it. The two are one
/// solid: the block's 8000 - 1000, the bar's 40 outside and its 20 in the cavity. As facets each
/// keeps its shell, and the 20 in the wall count twice.
#[test]
fn a_bar_through_the_wall_of_a_hollow_block_is_not_a_cavity_that_crosses_its_solid() {
    let mut mesh = TriMesh::default();
    add_box(&mut mesh, [0.; 3], [20.; 3], true);
    add_box(&mut mesh, [10., 9., 9.], [30., 11., 11.], true);
    add_box(&mut mesh, [5.; 3], [15.; 3], false);
    let volume = converted(&mesh).unwrap();
    assert!((volume - 7060.).abs() < 1e-6, "{volume}");
    let mut k = Kernel::default();
    let mut facets = build(&mut k, &mesh).unwrap();
    let volume = native::volume(&mut k, &mut facets).unwrap().unwrap();
    assert!((volume - 7080.).abs() < 1e-6, "{volume}");
}

/// The same block with the bar across a corner of the cavity. The corner lies in the bar too, and
/// the bar is the smaller solid: a cavity whose first facet starts there was put in the bar, which
/// does not hold it, and refused. The bar is 16 x 2 x 2, so 8000 - 1000 + 64.
///
/// Then the cavity reaches the block's wall x = 0, so 8000 - 1500 + 64. Its corners there are on
/// the block and do not tell that they are in it. Facets 8 and 9 lie on that wall whole: what the
/// body check says of a ray that starts there is its own matter.
#[test]
fn a_cavity_with_a_corner_in_a_bar_stays_in_its_block_in_every_facet_order() {
    for (name, x, expected, on_the_wall) in [
        ("clear of the block", 5., 7064., 0..0),
        ("on its wall", 0., 6564., 8..10),
    ] {
        let mut mesh = TriMesh::default();
        add_box(&mut mesh, [0.; 3], [20.; 3], true);
        add_box(&mut mesh, [-10., 4., 14.], [6., 6., 16.], true);
        add_box(&mut mesh, [x, 5., 5.], [15.; 3], false);
        for (start, mesh) in facet_orders(&mesh, 12).iter().enumerate() {
            if on_the_wall.contains(&start) {
                continue;
            }
            let mut k = Kernel::default();
            let mut facets =
                build(&mut k, mesh).unwrap_or_else(|_| panic!("{name}, start {start}"));
            let volume = native::volume(&mut k, &mut facets).unwrap().unwrap();
            assert!(
                (volume - expected).abs() < 1e-6,
                "{name}, start {start}: {volume}"
            );
        }
    }
}

/// The same cavity on a wall of the notch, turned and written as files write it: in single
/// precision, with 3 or 4 decimals, or with 6 significant digits (`%.6g`). As written its corners
/// pass through the wall by up to the rounding of the file, about a thousandth of a millimetre
/// with 3 decimals, and the cavity still only touches it.
///
/// The volume is 640 - 3 x 2 x 2 = 628 before rounding. Only x and y are rounded, each by at most
/// `delta`, so a corner moves by at most `sqrt(2) delta` and a section's area changes by at most
/// its perimeter times that: 40 for the prism over its height of 10, and 10 for the cavity over
/// its 2. The volume moves by at most `(40 x 10 + 10 x 2) sqrt(2) delta`.
#[test]
fn a_cavity_that_touched_its_solid_before_the_file_was_rounded_is_not_a_crossing() {
    // a file's name, how it rounds a coordinate, and by how much at most
    type File<'a> = (&'a str, &'a dyn Fn(f64) -> f64, f64);
    let mut mesh = notched_prism();
    add_box(&mut mesh, [1., 5., 4.], [4., 7., 6.], false);
    let digits = |c: f64| format!("{c:.5e}").parse::<f64>().unwrap();
    // the largest coordinate turned is under 15, the prism's diagonal
    let files: [File; 4] = [
        (
            "single precision",
            &|c| f64::from(c as f32),
            15. * f64::from(f32::EPSILON),
        ),
        ("3 decimals", &|c| (c * 1e3).round() / 1e3, 5e-4),
        ("4 decimals", &|c| (c * 1e4).round() / 1e4, 5e-5),
        ("6 significant digits", &digits, 15. * 5e-6),
    ];
    for (file, round, delta) in files {
        for step in 1..12 {
            let angle = f64::from(step) * 0.5;
            let (sin, cos) = (det::sin(angle), det::cos(angle));
            let mut turned = mesh.clone();
            for p in &mut turned.positions {
                let [x, y, z] = [cos * p.x - sin * p.y, sin * p.x + cos * p.y, p.z];
                *p = Vec3::new(round(x), round(y), z);
            }
            let volume =
                converted(&turned).unwrap_or_else(|e| panic!("{file}, angle {angle}: {e}"));
            let moved = 420. * 2f64.sqrt() * delta;
            assert!(
                (volume - 628.).abs() <= moved,
                "{file}, angle {angle}: {volume}"
            );
        }
    }
}
