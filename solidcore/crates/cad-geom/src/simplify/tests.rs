use super::*;

/// A sphere of radius `r` as a scan reads it: `n` × 2`n` quads, each triangle's corners its own
/// points (the same position repeated where triangles meet).
fn sphere(r: f64, n: u32) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let at = |i: u32, j: u32| {
        let (t, p) = (
            std::f64::consts::PI * f64::from(i) / f64::from(n),
            std::f64::consts::TAU * f64::from(j) / f64::from(2 * n),
        );
        let (st, ct, sp, cp) = (det::sin(t), det::cos(t), det::sin(p), det::cos(p));
        // The poles exactly, and the seam the same as the start, so corners weld.
        let (st, sp, cp) = (
            if i == 0 || i == n { 0.0 } else { st },
            if j == 2 * n { 0.0 } else { sp },
            if j == 2 * n { 1.0 } else { cp },
        );
        Vec3::new(r * st * cp, r * st * sp, r * ct)
    };
    let (mut pos, mut tris) = (Vec::new(), Vec::new());
    let mut tri = |a: Vec3, b: Vec3, c: Vec3| {
        let k = pos.len() as u32;
        pos.extend([a, b, c]);
        tris.push([k, k + 1, k + 2]);
    };
    for i in 0..n {
        for j in 0..2 * n {
            let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
            if i > 0 {
                tri(a, c, d);
            }
            if i + 1 < n {
                tri(a, b, c);
            }
        }
    }
    (pos, tris)
}

fn volume(l: &Level) -> f64 {
    l.triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| l.positions[i as usize]);
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

/// Each side of a closed surface is shared by exactly two triangles, once each way.
fn closed(l: &Level) -> bool {
    let mut sides: Vec<(u32, u32)> = l
        .triangles
        .iter()
        .flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])])
        .collect();
    sides.sort_unstable();
    let n = sides.len();
    sides.dedup();
    sides.len() == n
        && sides
            .iter()
            .all(|(a, b)| sides.binary_search(&(*b, *a)).is_ok())
}

/// A finely meshed sphere comes down to each target, closed, with its volume and shape kept
/// within the error each level reports, and the errors grow as the levels coarsen.
#[test]
fn a_sphere_comes_down_to_each_target_within_its_error() {
    let (pos, tris) = sphere(50.0, 100);
    let full = tris.len();
    let made = levels(&pos, &tris, &[full / 4, full / 16, full / 64]);
    assert_eq!(made.len(), 3);
    let exact = 4.0 / 3.0 * std::f64::consts::PI * det::powi(50.0f64, 3);
    let mut last = 0.0;
    for (l, target) in made.iter().zip([full / 4, full / 16, full / 64]) {
        assert!(
            l.triangles.len() <= target,
            "{} > {target}",
            l.triangles.len()
        );
        assert!(closed(l), "closed and consistently wound");
        assert!(l.error >= last, "the error grows: {} after {last}", l.error);
        last = l.error;
        // Each point within the error of the sphere (its faces' planes lie within their sag of it).
        let sag = 50.0 * (1.0 - det::cos(std::f64::consts::PI / 100.0));
        for p in &l.positions {
            assert!(
                (p.len() - 50.0).abs() <= l.error + sag + 1e-9,
                "{} from the centre, error {}",
                p.len(),
                l.error
            );
        }
        assert!(
            (volume(l) - exact).abs() < exact * 0.02,
            "volume {} vs {exact}",
            volume(l)
        );
        // A 600-triangle sphere of radius 50 bows in by about 0.4 at its triangles' centres at
        // best; finer levels a fraction of that.
        assert!(l.error < 1.0, "error {}", l.error);
    }
    // The same mesh simplifies the same way.
    let again = levels(&pos, &tris, &[full / 4, full / 16, full / 64]);
    assert!(
        made.iter()
            .zip(&again)
            .all(|(a, b)| a.triangles == b.triangles && a.positions == b.positions)
    );
}

/// A flat sheet comes down to a few triangles with no error, and its open outline stays put.
#[test]
fn a_flat_sheet_keeps_its_outline() {
    let n = 40u32;
    let at = |i: u32, j: u32| Vec3::new(f64::from(i), f64::from(j) * 0.5, 0.0);
    let (mut pos, mut tris) = (Vec::new(), Vec::new());
    for i in 0..n {
        for j in 0..n {
            for t in [
                [at(i, j), at(i + 1, j), at(i + 1, j + 1)],
                [at(i, j), at(i + 1, j + 1), at(i, j + 1)],
            ] {
                let k = pos.len() as u32;
                pos.extend(t);
                tris.push([k, k + 1, k + 2]);
            }
        }
    }
    let made = levels(&pos, &tris, &[tris.len() / 16]);
    let l = made.first().unwrap();
    assert!(l.triangles.len() <= tris.len() / 16);
    assert!(l.error < 1e-6, "flat: {}", l.error);
    assert!(l.positions.iter().all(|p| p.z.abs() < 1e-9));
    let b = l.positions.iter().fold(Aabb3::EMPTY, |mut b, p| {
        b.add(*p);
        b
    });
    assert!(
        b.min.dist(Vec3::ZERO) < 1e-9 && b.max.dist(Vec3::new(40.0, 20.0, 0.0)) < 1e-9,
        "{b:?}"
    );
    let area: f64 = l
        .triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| l.positions[i as usize]);
            (b - a).cross(c - a).len() / 2.0
        })
        .sum();
    assert!(
        (area - 800.0).abs() < 1e-6,
        "the sheet is still whole: {area}"
    );
}

/// A box's 12 triangles, each face's corners its own points, as a B-rep part's mesh has them.
fn boxed(size: Vec3) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let at = |i: u32| {
        Vec3::new(
            if i & 1 != 0 { size.x } else { 0.0 },
            if i & 2 != 0 { size.y } else { 0.0 },
            if i & 4 != 0 { size.z } else { 0.0 },
        )
    };
    // Each face's corners in turn, counter-clockwise seen from outside.
    let faces = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let (mut pos, mut tris) = (Vec::new(), Vec::new());
    for [a, b, c, d] in faces {
        let k = pos.len() as u32;
        pos.extend([a, b, c, d].map(at));
        tris.push([k, k + 1, k + 2]);
        tris.push([k, k + 2, k + 3]);
    }
    (pos, tris)
}

/// How far `p` lies from the nearest of `l`'s triangles (infinite when it has none).
fn to_level(l: &Level, p: Vec3) -> f64 {
    l.triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| l.positions[i as usize]);
            closest_on_triangle(p, a, b, c).dist(p)
        })
        .fold(f64::INFINITY, f64::min)
}

/// A thin plate's level keeps only part of a face (#32627: three or more placements of a panel
/// 1200 × 3 × 2400 drew one triangle of its large face from far away). Every level stays
/// within the plate, so measured only from the level to the plate its error would be the
/// thickness, and the viewport would draw it while the plate is hundreds of pixels across. The
/// error is also how far the plate lies from the level, so the part it leaves out counts.
#[test]
fn a_level_that_leaves_out_part_of_a_thin_plate_reports_the_part_left_out() {
    let (pos, tris) = boxed(Vec3::new(1200.0, 3.0, 2400.0));
    let made = levels(&pos, &tris, &[tris.len() / 4]);
    assert!(!made.is_empty(), "the box simplifies to a quarter");
    for l in &made {
        let centres = tris.iter().map(|t| {
            let [a, b, c] = t.map(|i| pos[i as usize]);
            (a + b + c) * (1.0 / 3.0)
        });
        let worst = pos
            .iter()
            .copied()
            .chain(centres)
            .map(|p| to_level(l, p))
            .fold(0.0, f64::max);
        assert!(
            worst <= l.error + 1e-9,
            "{} triangles leave the plate up to {worst} mm away, but report {}",
            l.triangles.len(),
            l.error
        );
    }
}

/// Input from a file is hostile: points that are not finite, indices out of range, triangles
/// with a repeated corner and empty meshes are left out, never a panic.
#[test]
fn hostile_meshes_never_panic() {
    let p = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    assert!(levels(&[], &[], &[1]).is_empty());
    assert!(levels(&[p(0.0, 0.0)], &[[0, 0, 0]], &[1]).is_empty());
    assert!(
        levels(
            &[p(f64::NAN, 0.0), p(1.0, 0.0), p(0.0, 1.0)],
            &[[0, 1, 2]],
            &[0]
        )
        .is_empty()
    );
    assert!(
        levels(
            &[p(0.0, 0.0), p(1.0, 0.0), p(0.0, 1.0)],
            &[[0, 1, 99]],
            &[0]
        )
        .is_empty()
    );
    let (pos, mut tris) = sphere(5.0, 12);
    tris.push([0, 1, u32::MAX]);
    tris.push([2, 2, 3]);
    let made = levels(&pos, &tris, &[usize::MAX, 100, 0]);
    assert!(made.iter().all(|l| {
        l.triangles
            .iter()
            .flatten()
            .all(|i| (*i as usize) < l.positions.len())
    }));
    // A triangle that went nowhere in a level (u32::MAX) or past the level's vertices has no
    // fan: on a 32-bit target, u32::MAX + 1 overflows usize.
    let fans = Fans {
        vertex: vec![u32::MAX, 5, 0],
        start: vec![0, 1],
        around: vec![0],
    };
    assert!(fans.of(0).is_empty());
    assert!(fans.of(1).is_empty());
    assert_eq!(fans.of(2), &[0]);
    assert!(fans.of(usize::MAX).is_empty());
}

#[test]
fn unused_welded_vertices_need_no_collapse_state() {
    let pos = [
        Vec3::new(-10.0, 0.0, 0.0),
        Vec3::new(-0.0, 0.0, 0.0),
        Vec3::new(10.0, 0.0, 0.0),
        Vec3::X,
        Vec3::ZERO,
        Vec3::Y,
        Vec3::new(1.0, 1.0, 0.0),
        Vec3::new(f64::NAN, 0.0, 0.0),
        Vec3::new(20.0, 0.0, 0.0),
    ];
    let tris = [[4, 3, 5], [1, 4, 2], [3, 6, 5], [2, 7, 3], [8, 3, u32::MAX]];
    let (mesh, source) = Collapser::new(&pos, &tris, WeldOrder::Positions).unwrap();
    // The first zero is the representative even though a later corner carries its index.
    assert_eq!(source, [1, 3, 5, 6]);
    assert_eq!(mesh.pos[0][0].to_bits(), (-0.0_f64).to_bits());
    assert_eq!(mesh.tris, [[0, 1, 2], [1, 3, 2]]);
    assert_eq!(mesh.seed, [0, 0, 0, 1]);
    assert_eq!(mesh.quadric.len(), source.len());
    assert_eq!(mesh.around.len(), source.len());

    // Removing unused source vertices and invalid faces yields the same simplified surface.
    let clean = levels(&[pos[1], pos[3], pos[5], pos[6]], &mesh.tris, &[1]);
    let sparse = levels(&pos, &tris, &[1]);
    assert_eq!(clean.len(), 1);
    assert_eq!(sparse.len(), 1);
    assert_eq!(clean[0].triangles, sparse[0].triangles);
    let bits = |level: &Level| {
        level
            .positions
            .iter()
            .map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])
            .collect::<Vec<_>>()
    };
    assert_eq!(bits(&clean[0]), bits(&sparse[0]));
    assert_eq!(clean[0].error.to_bits(), sparse[0].error.to_bits());
}

#[test]
fn indexed_facets_weld_in_corner_order() {
    let positions = [
        Vec3::new(-10.0, 0.0, 0.0),
        Vec3::X,
        Vec3::ZERO,
        Vec3::new(1.0, 1.0, 0.0),
        Vec3::new(-0.0, 0.0, 0.0),
        Vec3::Y,
        Vec3::new(f64::NAN, 0.0, 0.0),
    ];
    let triangles = [[2, 1, u32::MAX], [4, 1, 5], [2, 4, 3], [1, 3, 5], [2, 6, 5]];
    let (mesh, source) = Collapser::new(&positions, &triangles, WeldOrder::Facets).unwrap();
    // Triangles with missing vertices are omitted before expansion. The first zero in the
    // remaining corner stream wins, even though its storage index follows the other zero.
    assert_eq!(source, [4, 1, 5, 3]);
    assert_eq!(mesh.pos[0][0].to_bits(), (-0.0_f64).to_bits());
    assert_eq!(mesh.tris, [[0, 1, 2], [1, 3, 2]]);

    let expanded = [
        positions[4],
        positions[1],
        positions[5],
        positions[2],
        positions[4],
        positions[3],
        positions[1],
        positions[3],
        positions[5],
        positions[2],
        positions[6],
        positions[5],
    ];
    let reference = levels(
        &expanded,
        &[[0, 1, 2], [3, 4, 5], [6, 7, 8], [9, 10, 11]],
        &[1],
    );
    let indexed = levels_from_indexed_facets(&positions, &triangles, &[1]);
    assert_eq!(indexed.len(), 1);
    assert_eq!(indexed[0].triangles, reference[0].triangles);
    assert_eq!(indexed[0].positions, reference[0].positions);
    assert_eq!(indexed[0].error.to_bits(), reference[0].error.to_bits());
}

/// Timing, not a check (`SOLIDCORE_TESS_BENCH_STL=part.stl cargo test --release -p
/// cad-geom --lib simplify_timing -- --ignored --nocapture`): the levels of a binary STL.
#[test]
#[ignore = "timing, not a check"]
fn simplify_timing() {
    let Some(path) = std::env::var_os("SOLIDCORE_TESS_BENCH_STL") else {
        return;
    };
    let bytes = std::fs::read(path).unwrap();
    let n = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
    let f = |o: usize| f64::from(f32::from_le_bytes(bytes[o..o + 4].try_into().unwrap()));
    let (mut pos, mut tris) = (Vec::with_capacity(n * 3), Vec::with_capacity(n));
    for t in 0..n {
        let o = 84 + t * 50 + 12;
        let k = pos.len() as u32;
        for v in 0..3 {
            pos.push(Vec3::new(
                f(o + v * 12),
                f(o + v * 12 + 4),
                f(o + v * 12 + 8),
            ));
        }
        tris.push([k, k + 1, k + 2]);
    }
    let started = std::time::Instant::now();
    let made = levels(&pos, &tris, &[n / 4, n / 16, n / 64]);
    eprintln!(
        "{n} triangles: levels in {:.2} s",
        started.elapsed().as_secs_f64()
    );
    for l in &made {
        eprintln!("  {} triangles, error {:.3} mm", l.triangles.len(), l.error);
    }
}

fn level(positions: Vec<Vec3>, triangles: Vec<[u32; 3]>) -> Level {
    Level {
        positions,
        triangles,
        error: 0.0,
    }
}

/// The normal of the corner of triangle `t` of `mesh` that stands at `at`.
fn normal_at(mesh: &cad_mesh::Mesh, t: usize, at: Vec3) -> Vec3 {
    let tri = mesh.triangles[t];
    let k = tri
        .iter()
        .position(|&i| mesh.positions[i as usize] == at)
        .expect("the triangle has a corner there");
    mesh.normals[tri[k] as usize]
}

/// Triangles that fan around one vertex and turn from their neighbour by 14°, but by 56° from the
/// farthest, are one smoothing fan: every corner at the vertex is lit by the same normal, so the
/// lighting does not jump across an edge that is not a crease.
#[test]
fn a_fan_of_gently_turning_triangles_has_one_normal_at_its_centre() {
    let o = Vec3::new(0.0, 0.0, 0.0);
    let rim: Vec<Vec3> = (0..5)
        .map(|k| {
            let a = f64::from(k * 20).to_radians();
            Vec3::new(1.0, det::cos(a), det::sin(a))
        })
        .collect();
    let mut positions = vec![o];
    positions.extend(rim.iter().copied());
    let triangles: Vec<[u32; 3]> = (0..4).map(|k| [0, k + 1, k + 2]).collect();
    let mesh = level(positions, triangles).smoothed();
    assert_eq!(mesh.triangles.len(), 4);
    let first = normal_at(&mesh, 0, o);
    for t in 1..4 {
        let n = normal_at(&mesh, t, o);
        assert!(
            n.dot(first) > 1.0 - 1e-12,
            "triangle {t}: {n:?} vs {first:?}"
        );
    }
    // Along a shared edge the two triangles agree at both ends.
    for (t, shared) in [(0, rim[1]), (1, rim[2]), (2, rim[3])] {
        let (a, b) = (normal_at(&mesh, t, shared), normal_at(&mesh, t + 1, shared));
        assert!(a.dot(b) > 1.0 - 1e-12, "triangle {t}: {a:?} vs {b:?}");
    }
}

/// A triangle with a real but tiny area (legs of 10 µm: twice its area is 1e-10) is kept.
#[test]
fn a_small_triangle_with_an_area_is_kept_when_smoothed() {
    let level = level(
        vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1e-5, 0.0, 0.0),
            Vec3::new(0.0, 1e-5, 0.0),
        ],
        vec![[0, 1, 2]],
    );
    let mesh = level.smoothed();
    assert_eq!(mesh.triangles.len(), 1);
    assert!(mesh.normals.iter().all(|n| n.z > 0.999_999));
}

/// Two triangles that meet at a right angle keep a normal of their own each along the shared
/// edge: a crease stays sharp. A triangle with no area is left out.
#[test]
fn a_crease_stays_sharp_when_smoothed() {
    let (a, b) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
    let level = level(
        vec![
            a,
            b,
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(2.0, 2.0, 2.0),
        ],
        vec![[0, 1, 2], [1, 0, 3], [4, 4, 4]],
    );
    let mesh = level.smoothed();
    assert_eq!(
        mesh.triangles.len(),
        2,
        "the triangle with no area is left out"
    );
    let (n0, n1) = (normal_at(&mesh, 0, a), normal_at(&mesh, 1, a));
    assert!(n0.dot(n1).abs() < 1e-9, "{n0:?} vs {n1:?}");
}

/// Corner normals `(0, 0, 1)` and `(-0, 0, 1)` light the same: a mesh of such facets is flat.
#[test]
fn flat_facets_are_flat_whatever_the_sign_of_a_zero_normal() {
    let mut mesh = cad_mesh::Mesh {
        positions: vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ],
        normals: vec![Vec3::new(0.0, 0.0, 1.0); 3],
        triangles: vec![[0, 1, 2]],
        ..Default::default()
    };
    assert!(mesh.is_flat_lit());
    mesh.normals[1] = Vec3::new(-0.0, -0.0, 1.0);
    assert!(mesh.is_flat_lit());
    mesh.normals[2] = Vec3::new(0.0, 0.6, 0.8);
    assert!(!mesh.is_flat_lit());
}

/// A flat top whose corners are a rounding error off its plane is lit straight up exactly, so
/// every triangle of it shades alike (the studio lighting turns any leftover into a direction).
#[test]
fn a_flat_top_with_rounding_noise_is_lit_exactly_along_its_axis() {
    let positions = vec![
        Vec3::new(0.0, 0.0, 10.0),
        Vec3::new(8.0, 0.0, 10.0 + 2e-15),
        Vec3::new(8.0, 3.0, 10.0),
        Vec3::new(0.0, 5.0, 10.0 - 2e-15),
    ];
    let mesh = level(positions, vec![[0, 1, 2], [0, 2, 3]]).smoothed();
    assert_eq!(mesh.normals.len(), 6);
    for n in &mesh.normals {
        assert_eq!((n.x, n.y, n.z), (0.0, 0.0, 1.0));
    }
}

/// Two corners at one point leave a segment, whichever two they are: the nearest point is that
/// segment's. The segment runs from the origin to (10, 0, 0), so over its middle the nearest
/// point to (4, 3, 0) is (4, 0, 0), and past its ends it is the end.
#[test]
fn a_triangle_with_two_corners_at_one_point_is_measured_as_its_segment() {
    let (o, e) = (Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0));
    let near = [
        (Vec3::new(4.0, 3.0, 0.0), Vec3::new(4.0, 0.0, 0.0)),
        (Vec3::new(-2.0, 1.0, 0.0), o),
        (Vec3::new(13.0, 0.0, 4.0), e),
    ];
    for [a, b, c] in [
        [o, o, e],
        [o, e, o],
        [e, o, o],
        [e, e, o],
        [e, o, e],
        [o, e, e],
    ] {
        for (p, want) in near {
            let got = closest_on_triangle(p, a, b, c);
            assert!(
                got.dist(want) < 1e-12,
                "{a:?} {b:?} {c:?}, from {p:?}: {got:?}, not {want:?}"
            );
        }
    }
    let q = closest_on_triangle(Vec3::new(4.0, 3.0, 0.0), e, e, e);
    assert_eq!(q, e, "three corners at one point are that point");
}

/// tangency-labs/solidcraft#42198: a point past a triangle's box by more than the reach is further
/// than the reach from the triangle, and a point within the reach is never past the box. The points
/// lie on a grid round a leaning triangle, and at the reach itself off each side of its box.
#[test]
fn a_point_past_a_triangle_s_box_is_further_than_the_reach() {
    let [a, b, c] = [
        Vec3::new(1.0, 2.0, 0.5),
        Vec3::new(4.0, 2.5, 1.5),
        Vec3::new(2.0, 5.0, 3.0),
    ];
    let (mut past, mut kept) = (0, 0);
    for reach in [0.0, 0.1, 0.75] {
        for i in 0..20_i32 {
            for j in 0..20_i32 {
                for k in 0..20_i32 {
                    let p = Vec3::new(f64::from(i), f64::from(j), f64::from(k)) * 0.35;
                    let away = closest_on_triangle(p, a, b, c).dist(p);
                    if is_past_triangle_box(p, a, b, c, reach) {
                        assert!(away > reach, "{p:?} is {away} away, reach {reach}");
                        past += 1;
                    } else {
                        kept += 1;
                    }
                }
            }
        }
    }
    assert!(past > 0 && kept > 0, "{past} past the box, {kept} not");
    let (low, high) = (Vec3::new(1.0, 2.0, 0.5), Vec3::new(4.0, 5.0, 3.0));
    let inside = Vec3::new(2.0, 3.0, 1.5);
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        let off = |side: Vec3, by: f64| inside + axis * ((side - inside).dot(axis) + by);
        for (at, out) in [(low, -1.0), (high, 1.0)] {
            let is_past = |by: f64| is_past_triangle_box(off(at, out * by), a, b, c, 0.25);
            assert!(
                !is_past(0.0) && !is_past(0.25) && is_past(0.5),
                "{axis:?} {out}"
            );
        }
    }
}

/// On a thin triangle the areas that weigh its corners cancel when taken as differences of
/// products. `p` lies in the first triangle, so it is its own nearest point; the differences
/// put the answer 0.0027 away, farther than a second triangle that passes 0.001 above `p`.
#[test]
fn a_point_in_a_thin_triangle_is_its_own_nearest_point() {
    let p = Vec3::new(0.7, 3e-8, 0.0);
    let thin = [Vec3::ZERO, Vec3::X, Vec3::new(1.5, 1e-7, 0.0)];
    let above = [(-1.0, -1.0), (2.0, -1.0), (0.5, 2.0)].map(|(x, y)| Vec3::new(x, y, 0.001));
    for k in 0..3 {
        let from = |t: [Vec3; 3]| closest_on_triangle(p, t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
        assert!(from(thin).dist(p) < 1e-12, "{:?}", from(thin));
        assert!(
            from(thin).dist(p) < from(above).dist(p),
            "the face `p` lies on wins"
        );
    }
}

/// Triangles from thin down to corners in one line but for rounding, in a direction whose
/// coordinates do round, and points over them at height `h`, whose distance is therefore `h`.
/// With length `l`, width `w` and rounding `e`, the point found inside is off by about `e l² / w`
/// and the nearest edge by at most `w`. The smaller of the two is at most `l √e`, 1.5e-7 here.
#[test]
fn the_nearest_point_of_a_triangle_holds_as_it_thins_to_a_line() {
    let u = Vec3::new(3.0, 5.0, 7.0) * (1.0 / 83f64.sqrt());
    let v = Vec3::new(5.0, -3.0, 0.0) * (1.0 / 34f64.sqrt());
    let w = u.cross(v);
    let origin = Vec3::new(0.1, 0.2, 0.3);
    let at = |x: f64, y: f64, z: f64| origin + u * x + v * y + w * z;
    let bound = 10.0 * f64::EPSILON.sqrt();
    for width in [1.0, 1e-3, 1e-6, 1e-8, 1e-10, 1e-13, 0.0] {
        let [a, b, c] = [at(0.0, 0.0, 0.0), at(10.0, 0.0, 0.0), at(4.0, width, 0.0)];
        for h in [0.0, 1e-3, 1.0, 30.0] {
            for i in 1..100 {
                let x = f64::from(i) * 0.1;
                let top = width * (x / 4.0).min((10.0 - x) / 6.0);
                let p = at(x, 0.5 * top, h);
                for [a, b, c] in [[a, b, c], [b, c, a], [c, a, b], [a, c, b]] {
                    let q = closest_on_triangle(p, a, b, c);
                    let off = q.dist(p) - h;
                    assert!(
                        off.abs() < bound,
                        "width {width}, over {x} at {h}: {q:?} is {off} off"
                    );
                }
            }
        }
    }
}

/// Far from a triangle, the distances to all its points nearly agree, so it is the point that
/// shows a mistake. Each `want` is exact: `p` less its part along the triangle's normal.
#[test]
fn the_nearest_point_of_a_triangle_holds_for_a_point_far_away() {
    let v = Vec3::new;
    let oblique = [Vec3::ZERO, v(1.0, -1.0, 0.0), v(1.0, 0.0, -1.0)];
    let flat = [Vec3::ZERO, Vec3::X, Vec3::Y];
    let far = v(67_108_864.5, 67_108_863.75, 67_108_863.75);
    for (t, p, want) in [
        (oblique, far, v(0.5, -0.25, -0.25)),
        (flat, v(0.25, 0.25, 1e8), v(0.25, 0.25, 0.0)),
        (flat, v(0.5, 0.25, -1e8), v(0.5, 0.25, 0.0)),
    ] {
        for [i, j, k] in [
            [0, 1, 2],
            [1, 2, 0],
            [2, 0, 1],
            [0, 2, 1],
            [2, 1, 0],
            [1, 0, 2],
        ] {
            let q = closest_on_triangle(p, t[i], t[j], t[k]);
            assert!(q.dist(want) < 1e-7, "{t:?} from {p:?}: {q:?}, not {want:?}");
        }
    }
}

/// A pick on a face must be at distance 0 from it, or another face through the same point can win
/// by a rounding error. The faces are level, so each point is exactly on its triangle: inside, on
/// the diagonal two triangles share, on a side and at a corner.
#[test]
fn a_point_on_a_level_face_is_given_back_exactly() {
    let v = Vec3::new;
    let [a, b, c, d] =
        [(0.1, 0.2), (30.1, 0.2), (30.1, 20.3), (0.1, 20.3)].map(|(x, y)| v(x, y, 10.7));
    for p in [
        v(7.3, 4.1, 10.7),
        v(21.9, 13.7, 10.7),
        v(11.3, 0.2, 10.7),
        v(30.1, 7.7, 10.7),
        a,
        b,
        c,
    ] {
        let given_back = |t: [Vec3; 3]| {
            (0..3).all(|k| closest_on_triangle(p, t[k], t[(k + 1) % 3], t[(k + 2) % 3]) == p)
        };
        assert!(given_back([a, b, c]) || given_back([a, c, d]), "{p:?}");
    }
    let (p, wall) = (
        v(7.3, 4.1, 10.7),
        [v(4.3, 4.1, 10.7), v(17.9, 4.1, 10.7), v(17.9, 4.1, 19.1)],
    );
    let to = |t: [Vec3; 3]| closest_on_triangle(p, t[0], t[1], t[2]).dist(p);
    assert!(
        to([a, b, c]) <= to(wall),
        "a wall standing on the face does not take the pick"
    );
}
