//! Parity of [`MeetingIndex`] with the pair loop it replaced (`reference::old_pairs`), on
//! random bodies' planar faces, on values at the tolerance, and on degenerate input; and the
//! counts a ribbed body takes before and after.

use super::reference::old_pairs;
use super::*;
use crate::geom::extent3d::Extent3d;
use crate::topology::{EdgeId, FaceId};

/// A fixed-seed generator (xorshift64*), so the cases are the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn plane(
    face: u32,
    at: Point3,
    inward: Vec3,
    extent: Extent3d,
    edges: &[u32],
    offset: bool,
) -> PlanarWall {
    PlanarWall {
        face: FaceId::from_index(face),
        at,
        inward,
        extent,
        edges: edges.iter().map(|&e| EdgeId::from_index(e)).collect(),
        corners: Vec::new(),
        offset,
    }
}

/// The top of a block with a slot two walls from its side is no cap of the wall between them,
/// though its interior point lies between their planes: it runs on past the slot
/// (solidcraft#37404). The top of a boss two walls wide is one.
#[test]
fn a_face_that_runs_on_past_the_two_walls_is_no_cap() {
    let z = Vec3::new(0.0, 0.0, 1.0);
    let (a, b) = (Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 2.0));
    let top = Point3::new(5.0, 0.0, 1.0);
    let at = |height: f64| Point3::new(5.0, 5.0, height);
    for (corners, protrudes) in [
        (vec![at(0.0), at(2.0)], true),
        (vec![at(0.0), at(2.0), at(9.0)], false),
        (vec![at(-3.0), at(2.0)], false),
    ] {
        let mut cap = plane(
            2,
            top,
            Vec3::new(1.0, 0.0, 0.0),
            boxed(top, 5.0),
            &[1, 2],
            true,
        );
        cap.corners = corners;
        let walls = [
            plane(0, a, z, boxed(a, 5.0), &[1, 3], true),
            plane(1, b, -z, boxed(b, 5.0), &[2, 4], true),
            cap,
        ];
        let index = MeetingIndex::new(&walls, 1.0e-6, 1.0);
        assert_eq!(index.pairs_with(0), [(1, 2.0)]);
        assert_eq!(index.protrudes(0, 1, 2.0), protrudes);
    }
}

fn boxed(c: Point3, half: f64) -> Extent3d {
    Extent3d {
        min: Point3::new(c.x - half, c.y - half, c.z - half),
        max: Point3::new(c.x + half, c.y + half, c.z + half),
    }
}

/// What the index keeps, as the reference's shape, and its counts.
fn new_pairs(
    planar: &[PlanarWall],
    tolerance: f64,
    wall: f64,
) -> (Vec<(usize, usize, f64)>, MeetingCounts) {
    let index = MeetingIndex::new(planar, tolerance, wall);
    let mut out = Vec::new();
    for i in 0..planar.len() {
        for (j, gap) in index.pairs_with(i) {
            out.push((i, j, gap));
        }
    }
    (out, index.counts())
}

/// The same pairs in the same order with the same gap to the bit.
#[track_caller]
fn assert_parity(planar: &[PlanarWall], tolerance: f64, wall: f64) -> usize {
    let (old, _) = old_pairs(planar, tolerance, wall);
    let (new, _) = new_pairs(planar, tolerance, wall);
    let bits = |v: &[(usize, usize, f64)]| -> Vec<(usize, usize, u64)> {
        v.iter().map(|&(i, j, g)| (i, j, g.to_bits())).collect()
    };
    assert_eq!(bits(&old), bits(&new), "tolerance {tolerance} wall {wall}");
    old.len()
}

const AXES: [Vec3; 6] = [
    Vec3::new(1.0, 0.0, 0.0),
    Vec3::new(-1.0, 0.0, 0.0),
    Vec3::new(0.0, 1.0, 0.0),
    Vec3::new(0.0, -1.0, 0.0),
    Vec3::new(0.0, 0.0, 1.0),
    Vec3::new(0.0, 0.0, -1.0),
];

/// A random body's faces: points on a grid a half wall apart so many gaps are two walls,
/// normals along the axes with a small tilt now and then, edges from a small pool.
fn random_walls(rng: &mut Rng, n: usize, tolerance: f64, wall: f64) -> Vec<PlanarWall> {
    let mut out = Vec::new();
    for k in 0..n {
        let axis = AXES[rng.below(6) as usize];
        let mut m = axis;
        match rng.below(4) {
            0 => {
                // tilted by about the angle the tolerance allows over the box
                let t = tolerance * rng.unit() * 3.0 / 10.0;
                m = (m + Vec3::new(t, -t, t)).unitize_or_z();
            }
            1 => m *= 1.0 + 1.0e-12 * rng.unit(),
            _ => {}
        }
        let g = |rng: &mut Rng| (rng.below(8) as f64) * wall;
        let mut at = Point3::new(g(rng), g(rng), g(rng));
        if rng.below(3) == 0 {
            at.x += tolerance * (rng.below(5) as f64 - 2.0);
        }
        let half = 1.0 + rng.below(5) as f64;
        let e0 = rng.below(12) as u32;
        let edges = [
            e0,
            (e0 + 1 + rng.below(3) as u32) % 12,
            rng.below(12) as u32,
        ];
        out.push(plane(
            k as u32,
            at,
            m,
            boxed(at, half),
            &edges,
            rng.below(7) != 0,
        ));
    }
    out
}

#[test]
fn random_bodies_pair_as_before() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut kept = 0;
    for seed in 0..400u64 {
        let tolerance = [1.0e-7, 1.0e-6, 1.0e-4, 1.0e-3, 0.0][(seed % 5) as usize];
        let wall = [0.5, 1.0, 1.25][(seed % 3) as usize];
        let planar = random_walls(&mut rng, 10 + (seed % 50) as usize, tolerance, wall);
        kept += assert_parity(&planar, tolerance, wall);
    }
    assert!(kept > 100, "only {kept} pairs kept: the cases test little");
}

/// Two faces facing each other `2 wall + d` apart, for `d` at the tolerance and a few ulps
/// either side; the cap shares an edge with both.
#[test]
fn a_gap_exactly_at_the_tolerance_pairs_as_before() {
    let tolerance = 1.0e-6;
    let wall_h = 1.0;
    let mut kept = 0;
    for steps in -6..=6i32 {
        for sign in [-1.0, 1.0] {
            let mut gap: f64 = 2.0 * wall_h + sign * tolerance;
            for _ in 0..steps.unsigned_abs() {
                let up = (steps > 0) == (gap > 0.0);
                gap = f64::from_bits(if up {
                    gap.to_bits() + 1
                } else {
                    gap.to_bits() - 1
                });
            }
            let a = Point3::new(0.0, 0.0, 0.0);
            let b = Point3::new(0.0, 0.0, gap);
            let mid = Point3::new(0.0, 3.0, gap / 2.0);
            let planar = vec![
                plane(0, a, Vec3::new(0.0, 0.0, 1.0), boxed(a, 5.0), &[1, 3], true),
                plane(
                    1,
                    b,
                    Vec3::new(0.0, 0.0, -1.0),
                    boxed(b, 5.0),
                    &[2, 4],
                    true,
                ),
                plane(
                    2,
                    mid,
                    Vec3::new(0.0, -1.0, 0.0),
                    boxed(mid, 5.0),
                    &[1, 2],
                    true,
                ),
            ];
            kept += assert_parity(&planar, tolerance, wall_h);
        }
    }
    assert!(
        kept > 0 && kept < 26,
        "no gap or all gaps within the tolerance: {kept}"
    );
}

/// Normals opposite to within a tolerance over the box edge, tilted by amounts either side of
/// the bound `tolerance / D`.
#[test]
fn normals_exactly_at_the_angular_bound_pair_as_before() {
    let tolerance = 1.0e-6;
    let size = 5.0;
    let mut kept = 0;
    for k in 0..40 {
        // the joint box reaches z = 2 + size: D = 2 + size
        let tilt = tolerance / (size + 2.0) * (0.9 + 0.005 * f64::from(k));
        let a = Point3::new(0.0, 0.0, 0.0);
        let b = Point3::new(0.0, 0.0, 2.0);
        let mid = Point3::new(0.0, 3.0, 1.0);
        let mb = Vec3::new(tilt, 0.0, -1.0);
        let planar = vec![
            plane(
                0,
                a,
                Vec3::new(0.0, 0.0, 1.0),
                boxed(a, size),
                &[1, 3],
                true,
            ),
            plane(1, b, mb, boxed(b, size), &[2, 4], true),
            plane(
                2,
                mid,
                Vec3::new(0.0, -1.0, 0.0),
                boxed(mid, size),
                &[1, 2],
                true,
            ),
        ];
        kept += assert_parity(&planar, tolerance, 1.0);
    }
    assert!(kept > 0 && kept < 40, "the bound is not crossed: {kept}");
}

#[test]
fn duplicated_and_degenerate_faces_pair_as_before() {
    let tolerance = 1.0e-6;
    let z = Vec3::new(0.0, 0.0, 1.0);
    let origin = Point3::new(0.0, 0.0, 0.0);
    let top = Point3::new(0.0, 0.0, 2.0);
    let mid = Point3::new(0.0, 3.0, 1.0);
    let mk = |at: Point3, m: Vec3, e: Extent3d, edges: &[u32]| plane(0, at, m, e, edges, true);
    let empty_box = Extent3d {
        min: origin,
        max: origin,
    };
    let inside_out = Extent3d {
        min: Point3::new(1.0, 1.0, 1.0),
        max: Point3::new(-1.0, -1.0, -1.0),
    };
    let nan = f64::NAN;
    let inf = f64::INFINITY;
    // face 1's point is 2 from the origin, its box's largest absolute coordinate 0.75: it goes
    // to the full scan, and still pairs with face 0
    let far = || {
        vec![
            mk(origin, z, boxed(origin, 5.0), &[1, 3]),
            mk(top, -z, boxed(Point3::new(0.0, 0.0, 0.5), 0.25), &[2, 4]),
            mk(mid, Vec3::new(0.0, -1.0, 0.0), boxed(mid, 5.0), &[1, 2]),
        ]
    };
    let cases: Vec<Vec<PlanarWall>> = vec![
        // duplicates
        vec![
            mk(origin, z, boxed(origin, 5.0), &[1, 3]),
            mk(origin, z, boxed(origin, 5.0), &[1, 3]),
            mk(top, -z, boxed(top, 5.0), &[2, 4]),
            mk(top, -z, boxed(top, 5.0), &[2, 4]),
            mk(mid, Vec3::new(0.0, -1.0, 0.0), boxed(mid, 5.0), &[1, 2]),
        ],
        // empty and inside-out boxes
        vec![
            mk(origin, z, empty_box, &[1, 3]),
            mk(top, -z, empty_box, &[2, 4]),
            mk(mid, Vec3::new(0.0, -1.0, 0.0), inside_out, &[1, 2]),
        ],
        vec![
            mk(origin, z, inside_out, &[1, 3]),
            mk(top, -z, inside_out, &[2, 4]),
            mk(mid, Vec3::new(0.0, -1.0, 0.0), boxed(mid, 5.0), &[1, 2]),
        ],
        // not finite
        vec![
            mk(Point3::new(nan, 0.0, 0.0), z, boxed(origin, 5.0), &[1, 3]),
            mk(top, -z, boxed(top, 5.0), &[2, 4]),
            mk(mid, Vec3::new(0.0, -1.0, 0.0), boxed(mid, 5.0), &[1, 2]),
        ],
        vec![
            mk(
                origin,
                Vec3::new(nan, 0.0, 1.0),
                boxed(origin, 5.0),
                &[1, 3],
            ),
            mk(top, -z, boxed(top, 5.0), &[2, 4]),
            mk(mid, Vec3::new(0.0, -1.0, 0.0), boxed(mid, 5.0), &[1, 2]),
        ],
        vec![
            mk(origin, z, boxed(origin, inf), &[1, 3]),
            mk(top, -z, boxed(top, 5.0), &[2, 4]),
            mk(mid, Vec3::new(0.0, -1.0, 0.0), boxed(mid, 5.0), &[1, 2]),
        ],
        // huge
        vec![
            mk(origin, z, boxed(origin, 1.0e300), &[1, 3]),
            mk(top, -z, boxed(top, 1.0e300), &[2, 4]),
            mk(mid, Vec3::new(0.0, -1.0, 0.0), boxed(mid, 1.0e300), &[1, 2]),
        ],
        vec![
            mk(
                Point3::new(1.0e300, 0.0, 0.0),
                z,
                boxed(origin, 5.0),
                &[1, 3],
            ),
            mk(Point3::new(1.0e300, 0.0, 2.0), -z, boxed(top, 5.0), &[2, 4]),
            mk(mid, Vec3::new(0.0, -1.0, 0.0), boxed(mid, 5.0), &[1, 2]),
        ],
        // a point far outside its box
        far(),
    ];
    for (n, planar) in cases.iter().enumerate() {
        for tol in [
            tolerance,
            0.0,
            -1.0e-6,
            f64::NAN,
            f64::INFINITY,
            1.0e300,
            0.5,
        ] {
            for w in [1.0, 0.0, -1.0, f64::NAN, f64::INFINITY, 1.0e300] {
                let (old, _) = old_pairs(planar, tol, w);
                let (new, _) = new_pairs(planar, tol, w);
                let bits = |v: &[(usize, usize, f64)]| -> Vec<(usize, usize, u64)> {
                    v.iter().map(|&(i, j, g)| (i, j, g.to_bits())).collect()
                };
                assert_eq!(bits(&old), bits(&new), "case {n} tol {tol} wall {w}");
            }
        }
    }
    // the far point is a real fallback: face 1 is out of the cells and scans every later face
    let planar = far();
    let index = MeetingIndex::new(&planar, tolerance, 1.0);
    let cells = index.cells.as_ref().expect("cells");
    assert_eq!(cells.indexed, vec![true, false, true]);
    assert_eq!(cells.wild, vec![1]);
    assert!(index.pairs_with(1).is_empty());
    assert_eq!(index.counts().full_scans, 1);
    assert_eq!(assert_parity(&planar, tolerance, 1.0), 1);
}

/// Normals opposite to within the bound whose cells differ: `-ma` and `mb` straddle a cell
/// boundary, so the pair is found only in a neighbouring cell.
#[test]
fn a_pair_across_neighbouring_normal_cells_pairs_as_before() {
    let tolerance = 1.0e-6;
    // the widest bound is face 0's, its box reaching 5 from the origin
    let width = 2.0 * (tolerance / 5.0);
    let a = Point3::new(0.0, 0.0, 0.0);
    let b = Point3::new(0.0, 0.0, 2.0);
    let mid = Point3::new(0.0, 3.0, 1.0);
    let normals = [
        // `-ma` just under a boundary in x and y, `mb` just over it
        (
            Vec3::new(-0.975 * width, -0.975 * width, 1.0),
            Vec3::new(1.025 * width, 1.025 * width, -1.0),
        ),
        // `-ma` just over the boundary at 0, `mb` just under it
        (
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(-0.025 * width, -0.025 * width, -1.0),
        ),
    ];
    for (ma, mb) in normals {
        let planar = vec![
            plane(0, a, ma, boxed(a, 5.0), &[1, 3], true),
            plane(1, b, mb, boxed(b, 5.0), &[2, 4], true),
            plane(
                2,
                mid,
                Vec3::new(0.0, -1.0, 0.0),
                boxed(mid, 5.0),
                &[1, 2],
                true,
            ),
        ];
        let index = MeetingIndex::new(&planar, tolerance, 1.0);
        let cells = index.cells.as_ref().expect("cells");
        assert_eq!(cells.width.to_bits(), width.to_bits());
        assert_eq!(cells.indexed, vec![true, true, true]);
        assert!(cells.wild.is_empty());
        let (from, to) = (cell_of(-ma, width), cell_of(mb, width));
        assert_ne!(from, to, "same cell: {ma:?} {mb:?}");
        assert!(from.iter().zip(&to).all(|(p, q)| (p - q).abs() <= 1));
        let kept: Vec<usize> = index.pairs_with(0).iter().map(|&(j, _)| j).collect();
        assert_eq!(kept, vec![1]);
        assert_eq!(index.counts().full_scans, 0);
        assert_eq!(assert_parity(&planar, tolerance, 1.0), 1);
    }
}

/// A face left out of the cells after a face in them: the pair is found through the faces
/// left out, not by the full scan.
#[test]
fn a_wild_face_after_an_indexed_one_pairs_as_before() {
    let tolerance = 1.0e-6;
    let z = Vec3::new(0.0, 0.0, 1.0);
    let a = Point3::new(0.0, 0.0, 0.0);
    let b = Point3::new(0.0, 0.0, 2.0);
    let mid = Point3::new(0.0, 3.0, 1.0);
    let planar = vec![
        plane(0, a, z, boxed(a, 5.0), &[1, 3], true),
        // its box is inside out: wild
        plane(
            1,
            b,
            -z,
            Extent3d {
                min: Point3::new(5.0, 5.0, 2.0),
                max: Point3::new(-5.0, -5.0, 2.0),
            },
            &[2, 4],
            true,
        ),
        plane(
            2,
            mid,
            Vec3::new(0.0, -1.0, 0.0),
            boxed(mid, 5.0),
            &[1, 2],
            true,
        ),
    ];
    let index = MeetingIndex::new(&planar, tolerance, 1.0);
    let cells = index.cells.as_ref().expect("cells");
    assert_eq!(cells.indexed, vec![true, false, true]);
    assert_eq!(cells.wild, vec![1]);
    let kept: Vec<usize> = index.pairs_with(0).iter().map(|&(j, _)| j).collect();
    assert_eq!(kept, vec![1]);
    assert_eq!(index.counts().full_scans, 0, "face 0 went to the full scan");
    assert_eq!(assert_parity(&planar, tolerance, 1.0), 1);
}

/// Three offset-face triples near the largest float whose gap is finite: face 0's offset
/// `p . m` is `inf - inf`; its reach `p . m + 2 wall` overflows; its reach is finite but its
/// window of offsets is not. Each face 0 is tested against every later face, and pairs as
/// before.
#[test]
fn offsets_that_overflow_near_the_largest_float_pair_as_before() {
    let triple = |m: Vec3, pa: Point3, pb: Point3, pc: Point3, boxes: [Extent3d; 3]| {
        let [ea, eb, ec] = boxes;
        vec![
            plane(0, pa, m, ea, &[1, 3], true),
            plane(1, pb, -m, eb, &[2, 4], true),
            plane(2, pc, Vec3::new(0.0, 0.0, 1.0), ec, &[1, 2], false),
        ]
    };
    let mut cases = Vec::new();
    {
        // each term of `pa . m` overflows, one each way; `pb - pa` does not
        let m = Vec3::new(1.4, 1.4, 0.0);
        let s = 1.0e306;
        let pa = Point3::new(1.5e308, -1.5e308, 0.0);
        let pb = Point3::new(pa.x + s, pa.y + s, 0.0);
        let pc = Point3::new(pa.x + s / 2.0, pa.y + s / 2.0, 0.0);
        assert!(pa.dot(m).is_nan());
        let wall = (pb - pa).dot(m) / 2.0;
        let boxes = [boxed(pa, s), boxed(pb, s), boxed(pc, s)];
        cases.push((triple(m, pa, pb, pc, boxes), 1.0e-6, wall, false));
    }
    let m = Vec3::new(1.0, 0.0, 0.0);
    let h = 1.0e306;
    let pa = Point3::new(1.6e308, 0.0, 0.0);
    let pb = Point3::new(f64::MAX, 0.0, 0.0);
    let pc = Point3::new(1.7e308, 0.0, 0.0);
    let eb = Extent3d {
        min: Point3::new(pb.x - h, -h, -h),
        max: Point3::new(f64::MAX, h, h),
    };
    let gap = (pb - pa).dot(m);
    let tolerance = 1.0e300;
    {
        // two walls are the gap and half a tolerance: `pa . m + 2 wall` passes the largest float
        let wall = (gap + tolerance / 2.0) / 2.0;
        assert!(pa.dot(m).is_finite() && (pa.dot(m) + 2.0 * wall).is_infinite());
        let boxes = [boxed(pa, h), eb, boxed(pc, h)];
        cases.push((triple(m, pa, pb, pc, boxes), tolerance, wall, false));
    }
    {
        // two walls are the gap less a tenth of a tolerance: the reach is finite, the window's
        // top is not
        let wall = (gap - tolerance / 10.0) / 2.0;
        let reach = pa.dot(m) + 2.0 * wall;
        assert!(reach.is_finite() && (reach + tolerance).is_infinite());
        let boxes = [boxed(pa, h), eb, boxed(pc, h)];
        cases.push((triple(m, pa, pb, pc, boxes), tolerance, wall, true));
    }
    for (n, (planar, tolerance, wall, indexed)) in cases.iter().enumerate() {
        let index = MeetingIndex::new(planar, *tolerance, *wall);
        let cells = index.cells.as_ref().expect("cells");
        assert_eq!(cells.indexed.first(), Some(indexed), "case {n}");
        let kept: Vec<usize> = index.pairs_with(0).iter().map(|&(j, _)| j).collect();
        assert_eq!(kept, vec![1], "case {n}");
        assert_eq!(index.counts().full_scans, 1, "case {n}");
        assert_eq!(assert_parity(planar, *tolerance, *wall), 1, "case {n}");
    }
}

/// A ribbed floor: `ribs` ribs of two walls' width, each side and its cap sharing edges, on a
/// floor. Returns the faces.
fn ribbed(ribs: u32, wall_h: f64) -> Vec<PlanarWall> {
    let (height, length) = (7.0, 50.0);
    let mut out = Vec::new();
    let mut floor_edges = Vec::new();
    for k in 0..ribs {
        let x = 10.0 * f64::from(k);
        let w = 2.0 * wall_h;
        let (l, r, bl, br) = (4 * k, 4 * k + 1, 4 * k + 2, 4 * k + 3);
        let side = |x: f64| Extent3d {
            min: Point3::new(x, 0.0, 0.0),
            max: Point3::new(x, length, height),
        };
        let at = |x: f64, z: f64| Point3::new(x, length / 2.0, z);
        out.push(plane(
            0,
            at(x, height / 2.0),
            Vec3::new(1.0, 0.0, 0.0),
            side(x),
            &[l, bl],
            true,
        ));
        out.push(plane(
            0,
            at(x + w, height / 2.0),
            Vec3::new(-1.0, 0.0, 0.0),
            side(x + w),
            &[r, br],
            true,
        ));
        let cap = Extent3d {
            min: Point3::new(x, 0.0, height),
            max: Point3::new(x + w, length, height),
        };
        out.push(plane(
            0,
            at(x + wall_h, height),
            Vec3::new(0.0, 0.0, -1.0),
            cap,
            &[l, r],
            true,
        ));
        floor_edges.extend([bl, br]);
    }
    let floor = Extent3d {
        min: Point3::new(0.0, 0.0, 0.0),
        max: Point3::new(10.0 * f64::from(ribs), length, 0.0),
    };
    out.push(plane(
        0,
        Point3::new(5.0, 25.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        floor,
        &floor_edges,
        true,
    ));
    for (k, w) in out.iter_mut().enumerate() {
        w.face = FaceId::from_index(k as u32);
    }
    out
}

/// Prints the counts before and after on a ribbed body: `cargo test -p solidcore-offset --lib
/// meeting_index -- --ignored --nocapture`.
#[test]
#[ignore = "prints counts"]
fn bench_counts_on_a_ribbed_body() {
    for ribs in [25, 50, 100, 200] {
        let planar = ribbed(ribs, 1.0);
        let (old, a) = old_pairs(&planar, 1.0e-6, 1.0);
        let (new, b) = new_pairs(&planar, 1.0e-6, 1.0);
        assert_eq!(old.len(), new.len());
        println!(
            "faces {:4}  pairs kept {:4}  pairs tested {:7} -> {:5}  cap scans {:7} -> {:5}",
            planar.len(),
            old.len(),
            a.pairs,
            b.pairs,
            a.cap_scans,
            b.cap_scans
        );
    }
}

#[test]
fn a_ribbed_body_takes_far_fewer_tests_and_pairs_as_before() {
    let planar = ribbed(100, 1.0);
    let kept = assert_parity(&planar, 1.0e-6, 1.0);
    assert_eq!(kept, 100, "each rib's two sides pair");
    let (_, old) = old_pairs(&planar, 1.0e-6, 1.0);
    let (_, new) = new_pairs(&planar, 1.0e-6, 1.0);
    assert!(
        new.pairs * 20 < old.pairs,
        "pairs tested {} -> {}",
        old.pairs,
        new.pairs
    );
    assert!(
        new.cap_scans * 20 < old.cap_scans,
        "cap scans {} -> {}",
        old.cap_scans,
        new.cap_scans
    );
    // other wall: no pairs and still the same
    assert_parity(&planar, 1.0e-6, 0.75);
}
