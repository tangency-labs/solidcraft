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
    let new = assign_cavities(&k, mesh, &outer, &volumes, &triangles).map_err(|e| format!("{e:?}"));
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
    let new =
        assign_cavities(&k, &mesh, &[0, 1], &volumes, &triangles).map_err(|e| format!("{e:?}"));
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
