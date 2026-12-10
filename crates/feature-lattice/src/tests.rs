//! Tests of the lattice templates, the two fields, the mesher's proofs against closed-form
//! volumes, and hostile input.

#![allow(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::float_cmp)]

use std::collections::BTreeSet;
use std::f64::consts::{PI, SQRT_2};

use cad_values::Vec3;
use solidcraft_math::interval::Ivl;

use crate::trig::Series;
use crate::*;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3 { x, y, z }
}

fn struts(cell: CellKind, size: f64, radius: f64, side: f64, tolerance: f64) -> LatticeSpec {
    LatticeSpec {
        fill: Fill::Struts { cell, size, radius: Grade::Constant { value: radius } },
        min: v(0.0, 0.0, 0.0),
        max: v(side, side, side),
        tolerance,
    }
}

/// The volume of one cubic cell of edge `a` cut from the lattice, struts of radius `r < a / 2`:
/// twelve quarter cylinders along the cell's edges, less what three of them share at each corner.
/// Two of them overlap at a corner in an eighth of a Steinmetz bicylinder, `(16/3) r³ / 8`, and all
/// three in an eighth of a tricylinder, `8 (2 - sqrt 2) r³ / 8`; inclusion and exclusion leave
/// `3 (2/3) r³ - (2 - sqrt 2) r³ = sqrt 2 r³` counted twice at each of the 8 corners.
fn cubic_cell_volume(a: f64, r: f64) -> f64 {
    3.0 * PI * r * r * a - 8.0 * SQRT_2 * r * r * r
}

fn check_proofs(spec: &LatticeSpec, mesh: &LatticeMesh) {
    assert!(mesh.deviation <= spec.tolerance, "deviation {} over tolerance {}", mesh.deviation, spec.tolerance);
    assert!(mesh.volume[0] <= mesh.volume[1]);
    assert!(!mesh.triangles.is_empty());
    let n = u32::try_from(mesh.positions.len()).unwrap();
    assert!(mesh.triangles.iter().flatten().all(|&i| i < n));
    let mut edges = std::collections::BTreeMap::<_, [u32; 2]>::new();
    for &[a, b, c] in &mesh.triangles {
        for (from, to) in [(a, b), (b, c), (c, a)] {
            assert_ne!(from, to);
            edges.entry((from.min(to), from.max(to))).or_default()[usize::from(from > to)] += 1;
        }
    }
    for (edge, counts) in edges {
        assert_eq!(counts, [1, 1], "edge {edge:?} is open or inconsistently wound");
    }
}

#[test]
fn templates_have_their_reduced_strut_counts() {
    for (cell, count) in [(CellKind::Cubic, 3), (CellKind::BodyCentred, 8), (CellKind::FaceCentred, 12), (CellKind::Octet, 24)] {
        let s = cell.struts();
        assert_eq!(s.len(), count, "{cell:?}");
        let distinct: BTreeSet<_> = s.iter().map(|&[a, b]| if a <= b { (a, b) } else { (b, a) }).collect();
        assert_eq!(distinct.len(), count, "{cell:?} repeats a strut");
        assert!(s.iter().flatten().flatten().all(|&c| (0..=2).contains(&c)), "{cell:?} leaves its cell");
    }
}

/// The full templates (every strut of a cell, on all six faces) make the same infinite lattice as
/// the reduced ones: each full strut of cell 0 is a reduced strut of one of the 27 cells around it,
/// and each reduced strut of cell 0 is a full strut of cell 0. Both sets repeat by whole cells, so
/// they are equal.
#[test]
fn reduced_templates_make_the_full_lattices() {
    fn corner(bits: usize) -> [i32; 3] {
        std::array::from_fn(|i| if (bits >> i) & 1 == 1 { 2 } else { 0 })
    }
    fn face(axis: usize, upper: bool) -> [i32; 3] {
        std::array::from_fn(|i| if i == axis { if upper { 2 } else { 0 } } else { 1 })
    }
    let key = |a: [i32; 3], b: [i32; 3]| if a <= b { (a, b) } else { (b, a) };
    let mut fcc = Vec::new();
    for axis in 0..3 {
        for upper in [false, true] {
            for bits in 0..8 {
                if ((bits >> axis) & 1 == 1) == upper {
                    fcc.push(key(face(axis, upper), corner(bits)));
                }
            }
        }
    }
    let mut octet = fcc.clone();
    for a in 0..3 {
        for b in (a + 1)..3 {
            for ua in [false, true] {
                for ub in [false, true] {
                    octet.push(key(face(a, ua), face(b, ub)));
                }
            }
        }
    }
    let cubic: Vec<_> = (0..8)
        .flat_map(|bits| (0..3).map(move |axis| (bits, axis)))
        .filter(|(bits, axis)| (bits >> axis) & 1 == 0)
        .map(|(bits, axis)| key(corner(bits), corner(bits | (1 << axis))))
        .collect();
    let bcc: Vec<_> = (0..8).map(|bits| key([1, 1, 1], corner(bits))).collect();
    for (cell, full) in [(CellKind::Cubic, cubic), (CellKind::BodyCentred, bcc), (CellKind::FaceCentred, fcc), (CellKind::Octet, octet)] {
        let reduced = cell.struts();
        let mut around = BTreeSet::new();
        for x in -1..=1 {
            for y in -1..=1 {
                for z in -1..=1 {
                    for &[a, b] in &reduced {
                        let shift = |p: [i32; 3]| [p[0] + 2 * x, p[1] + 2 * y, p[2] + 2 * z];
                        around.insert(key(shift(a), shift(b)));
                    }
                }
            }
        }
        let full: BTreeSet<_> = full.into_iter().collect();
        assert!(full.iter().all(|s| around.contains(s)), "{cell:?}: a full strut is missing");
        let reduced: BTreeSet<(HalfStrutEnd, HalfStrutEnd)> = reduced.iter().map(|&[a, b]| key(a, b)).collect();
        assert!(reduced.iter().all(|s| full.contains(s)), "{cell:?}: a reduced strut is not in the cell");
    }
}

type HalfStrutEnd = [i32; 3];

#[test]
fn quarter_turn_sines_and_cosines_enclose_their_closed_forms() {
    let series = Series::new();
    let half = SQRT_2 / 2.0;
    for (t, sin, cos) in
        [(0.0, 0.0, 1.0), (1.0, 1.0, 0.0), (2.0, 0.0, -1.0), (3.0, -1.0, 0.0), (0.5, half, half), (-0.5, -half, half), (4.5, half, half)]
    {
        let (s, c) = series.sin_cos(Ivl::from(t)).unwrap();
        // the closed forms as doubles are within half an ulp; allow one more
        let near = |e: Ivl, x: f64| e.lo <= x + 1e-16 && x - 1e-16 <= e.hi && e.hi - e.lo < 1e-14;
        assert!(near(s, sin), "sin of {t} quarter turns: {s:?}");
        assert!(near(c, cos), "cos of {t} quarter turns: {c:?}");
    }
    assert!(series.sin_cos(Ivl::from(f64::NAN)).is_none());
    assert!(series.sin_cos(Ivl::from(1e300)).is_none());
}

#[test]
fn a_cubic_cell_encloses_its_closed_form_volume_and_is_closed() {
    let spec = struts(CellKind::Cubic, 4.0, 0.5, 4.0, 0.25);
    let mesh = build_with_cancel(&spec, &Limits::default(), || false).unwrap();
    check_proofs(&spec, &mesh);
    let exact = cubic_cell_volume(4.0, 0.5);
    assert!(mesh.volume[0] <= exact && exact <= mesh.volume[1], "{exact} outside {:?}", mesh.volume);
}

#[test]
fn a_finer_tolerance_narrows_the_volume() {
    let coarse = build_with_cancel(&struts(CellKind::Cubic, 4.0, 0.5, 4.0, 0.5), &Limits::default(), || false).unwrap();
    let fine = build_with_cancel(&struts(CellKind::Cubic, 4.0, 0.5, 4.0, 0.25), &Limits::default(), || false).unwrap();
    let exact = cubic_cell_volume(4.0, 0.5);
    assert!(fine.volume[0] <= exact && exact <= fine.volume[1]);
    assert!(fine.volume[1] - fine.volume[0] < coarse.volume[1] - coarse.volume[0]);
    assert!(fine.deviation < coarse.deviation);
}

/// Points on the surface itself: `(1, 0.5, 0)` is exactly a radius from the strut along X, so
/// intervals cannot decide it and the exact rationals do. The closed point is inside; a point
/// 1/16 mm further out is not.
#[test]
fn points_on_the_surface_are_decided_exactly() {
    let spec = struts(CellKind::Cubic, 4.0, 0.5, 4.0, 0.25);
    let solid = spec.solid();
    assert!(solid.inside([1.0, 0.5, 0.0]).unwrap());
    assert!(solid.inside([1.0, 0.0, 0.5]).unwrap());
    assert!(!solid.inside([1.0, 0.5625, 0.0]).unwrap());
    // outside the box, even on a strut
    assert!(!solid.inside([-1.0, 0.0, 0.0]).unwrap());
}

#[test]
fn every_cell_kind_meshes_closed() {
    for &cell in CellKind::ALL {
        let spec = struts(cell, 4.0, 0.4, 4.0, 0.5);
        let mesh = build_with_cancel(&spec, &Limits::default(), || false).unwrap_or_else(|e| panic!("{cell:?}: {e}"));
        check_proofs(&spec, &mesh);
    }
}

/// The network gyroid at level 0 fills half of a whole period cube: `p -> (a, a, a) - p` maps the
/// cube to itself and turns `g` into `-g` (each angle becomes `2π` less itself, which negates its
/// sine and keeps its cosine), so it swaps `g <= 0` and `g >= 0`, and `g = 0` has no volume.
#[test]
fn a_gyroid_period_at_level_zero_encloses_half_the_cube() {
    let spec = LatticeSpec {
        fill: Fill::Gyroid { period: 4.0, level: Grade::Constant { value: 0.0 } },
        min: v(0.0, 0.0, 0.0),
        max: v(4.0, 4.0, 4.0),
        tolerance: 0.25,
    };
    let mesh = build_with_cancel(&spec, &Limits::default(), || false).unwrap();
    check_proofs(&spec, &mesh);
    assert!(mesh.volume[0] <= 32.0 && 32.0 <= mesh.volume[1], "{:?}", mesh.volume);
}

/// The gyroid's grid corners at whole quarter turns are decided exactly: at the anchor every sine
/// is 0, so `g = 0`, on the surface at level 0, and inside the closed solid.
#[test]
fn gyroid_points_at_quarter_turns_are_decided_exactly() {
    let spec = LatticeSpec {
        fill: Fill::Gyroid { period: 4.0, level: Grade::Constant { value: 0.0 } },
        min: v(0.0, 0.0, 0.0),
        max: v(4.0, 4.0, 4.0),
        tolerance: 0.25,
    };
    let solid = spec.solid();
    assert!(solid.inside([0.0, 0.0, 0.0]).unwrap());
    // x one quarter turn on: sin X = 1, cos Y = 1, so g = 1 > 0
    assert!(!solid.inside([1.0, 0.0, 0.0]).unwrap());
    // and three quarter turns: sin X = -1, so g = -1
    assert!(solid.inside([3.0, 0.0, 0.0]).unwrap());
}

/// A radius graded from `r0` to `r1` lies between the two constant radii everywhere, so the
/// graded solid lies between theirs and so does its volume.
#[test]
fn a_graded_radius_lies_between_its_ends() {
    let (r0, r1) = (0.3, 0.6);
    let radius = Grade::Linear { from: v(0.0, 0.0, 0.0), to: v(0.0, 0.0, 4.0), start: r0, end: r1 };
    let spec = LatticeSpec {
        fill: Fill::Struts { cell: CellKind::Cubic, size: 4.0, radius },
        min: v(0.0, 0.0, 0.0),
        max: v(4.0, 4.0, 4.0),
        tolerance: 0.25,
    };
    let mesh = build_with_cancel(&spec, &Limits::default(), || false).unwrap();
    check_proofs(&spec, &mesh);
    assert!(mesh.volume[0] <= cubic_cell_volume(4.0, r1));
    assert!(cubic_cell_volume(4.0, r0) <= mesh.volume[1]);
}

#[test]
fn the_radius_at_both_grade_ends_and_midpoint() {
    let (r0, r1) = (0.3, 0.6);
    let radius = Grade::Linear { from: v(0.0, 0.0, 1.0), to: v(0.0, 0.0, 3.0), start: r0, end: r1 };
    let spec = LatticeSpec {
        fill: Fill::Struts { cell: CellKind::Cubic, size: 4.0, radius },
        min: v(0.0, 0.0, 0.0),
        max: v(4.0, 4.0, 4.0),
        tolerance: 0.25,
    };
    let solid = spec.solid();
    for (z, below, above) in [(1.0, 0.29, 0.31), (2.0, 0.44, 0.46), (3.0, 0.59, 0.61)] {
        assert!(solid.inside([below, 0.0, z]).unwrap(), "below the radius at z={z}");
        assert!(!solid.inside([above, 0.0, z]).unwrap(), "above the radius at z={z}");
    }
}

#[test]
fn exact_gyroid_phase_lines_include_the_boundary() {
    let constant = Grade::Constant { value: 1.0 };
    let clamped = Grade::Linear { from: v(2.0, 2.0, 2.0), to: v(3.0, 3.0, 3.0), start: 1.0, end: 0.0 };
    let below = Grade::Constant { value: 0.99 };
    for (level, inside) in [(constant, true), (clamped, true), (below, false)] {
        let spec = LatticeSpec { fill: Fill::Gyroid { period: 4.0, level }, min: Vec3::ZERO, max: v(4.0, 4.0, 4.0), tolerance: 0.22 };
        let solid = spec.solid();
        for p in [[0.0625, 1.0, 0.0], [0.0, 0.0625, 1.0], [1.0, 0.0, 0.0625]] {
            assert_eq!(solid.inside(p).unwrap(), inside, "{p:?}");
        }
    }
}

#[test]
fn graded_gyroid_classifies_equal_field_values_at_different_levels() {
    let level = Grade::Linear { from: Vec3::ZERO, to: v(0.0, 0.0, 2.0), start: 0.5, end: 1.4 };
    let spec = LatticeSpec { fill: Fill::Gyroid { period: 4.0, level }, min: Vec3::ZERO, max: v(4.0, 4.0, 4.0), tolerance: 0.22 };
    let solid = spec.solid();
    let delta = 1.0 / 1024.0;
    // Along the z axis the field is sin(πz/2). Both points have value cos(π/16),
    // between the two levels 0.89375 and 1.00625. The surrounding boxes are small enough
    // to retain those signs: each partial derivative of the field is at most π in magnitude.
    for (z, inside, state) in [(0.875, false, field::BoxState::Outside), (1.125, true, field::BoxState::Inside)] {
        assert_eq!(solid.inside([0.0, 0.0, z]).unwrap(), inside);
        assert_eq!(solid.box_state([delta, delta, z - delta], [2.0 * delta, 2.0 * delta, z + delta]), state);
    }
}

#[test]
fn hostile_parameters_are_refused_with_their_cause() {
    let good = struts(CellKind::Octet, 4.0, 0.4, 8.0, 0.5);
    let refused = |spec: LatticeSpec| match build_with_cancel(&spec, &Limits::default(), || false) {
        Err(LatticeError::Parameter(why)) => why,
        other => panic!("{spec:?} gave {other:?}"),
    };
    let mut s = good;
    s.fill = Fill::Struts { cell: CellKind::Octet, size: f64::NAN, radius: Grade::Constant { value: 0.4 } };
    assert!(refused(s).contains("cell size"));
    s.fill = Fill::Struts { cell: CellKind::Octet, size: 4.0, radius: Grade::Constant { value: -0.4 } };
    assert!(refused(s).contains("positive"));
    s.fill = Fill::Struts { cell: CellKind::Octet, size: 4.0, radius: Grade::Constant { value: 5.0 } };
    let why = refused(s);
    assert!(why.contains("less than half the cell size") && why.contains("search checks only the current cell and its neighbours"));
    s.fill =
        Fill::Struts { cell: CellKind::Cubic, size: 4.0, radius: Grade::Linear { from: Vec3::ZERO, to: v(0.0, 0.0, 2.0), start: 0.5, end: 2.1 } };
    assert_eq!(
        refused(s),
        "the strut radius must be less than half the cell size (2 mm), not 2.1: the search checks only the current cell and its neighbours"
    );
    s.fill = Fill::Struts {
        cell: CellKind::Octet,
        size: 4.0,
        radius: Grade::Linear { from: v(0.0, 0.0, 0.0), to: v(0.0, 0.0, 0.0), start: 0.2, end: 0.4 },
    };
    assert!(refused(s).contains("apart"));
    let mut s = good;
    s.max = v(8.0, -1.0, 8.0);
    assert!(refused(s).contains("upper corner"));
    let mut s = good;
    s.tolerance = 0.0;
    assert!(refused(s).contains("tolerance"));
    let mut s = good;
    s.min = v(f64::INFINITY, 0.0, 0.0);
    assert!(refused(s).contains("corners"));
    let mut s = good;
    s.fill = Fill::Gyroid { period: 4.0, level: Grade::Constant { value: 1.5 } };
    assert!(refused(s).contains("level"));
}

#[test]
fn a_build_past_its_limits_is_refused_not_returned() {
    let spec = struts(CellKind::Octet, 4.0, 0.4, 8.0, 0.05);
    match build_with_cancel(&spec, &Limits { max_cells: 10_000, max_vertices: 1_000_000 }, || false) {
        Err(LatticeError::CellBudget { max: 10_000, .. }) => {}
        other => panic!("{other:?}"),
    }
    let spec = struts(CellKind::Octet, 4.0, 0.4, 8.0, 0.5);
    match build_with_cancel(&spec, &Limits { max_cells: 100_000_000, max_vertices: 100 }, || false) {
        Err(LatticeError::VertexBudget { max: 100, .. }) => {}
        other => panic!("{other:?}"),
    }
}

/// A gyroid level near the bottom of `g`'s range keeps only small pockets round `g`'s minima. The
/// box `[1, 1.2]³` with period 4 lies about the point `(π/2, π/2, π/2)` in angle, where `g = 0`,
/// and `g` changes there by less than 0.7 across it, so it never comes down to -1.49.
#[test]
fn a_box_with_no_material_is_refused_as_empty() {
    let spec = LatticeSpec {
        fill: Fill::Gyroid { period: 4.0, level: Grade::Constant { value: -1.49 } },
        min: v(1.0, 1.0, 1.0),
        max: v(1.2, 1.2, 1.2),
        tolerance: 0.05,
    };
    assert_eq!(build_with_cancel(&spec, &Limits::default(), || false), Err(LatticeError::Empty));
}

#[test]
fn a_spec_goes_to_json_and_back() {
    let spec = LatticeSpec {
        fill: Fill::Struts {
            cell: CellKind::BodyCentred,
            size: 5.0,
            radius: Grade::Linear { from: v(0.0, 0.0, 0.0), to: v(0.0, 0.0, 20.0), start: 0.4, end: 0.8 },
        },
        min: v(0.0, 0.0, 0.0),
        max: v(20.0, 20.0, 20.0),
        tolerance: 0.2,
    };
    let json = serde_json::to_string(&spec).unwrap();
    assert!(json.contains("\"cell\":\"body_centred\""), "{json}");
    let back: LatticeSpec = serde_json::from_str(&json).unwrap();
    assert_eq!(back, spec);
}

#[test]
fn cancellation_stops_an_in_progress_certificate() {
    let spec = struts(CellKind::Cubic, 4.0, 0.5, 4.0, 0.25);
    let polls = std::cell::Cell::new(0);
    let cancelled = || {
        polls.set(polls.get() + 1);
        polls.get() >= 12
    };
    assert_eq!(build_with_cancel(&spec, &Limits::default(), cancelled), Err(LatticeError::Cancelled));
}

#[test]
fn cancellation_stops_each_phase_after_polygonisation() {
    let polls = std::cell::Cell::new(0);
    let cancelled = || {
        polls.set(polls.get() + 1);
        polls.get() >= 2
    };

    let cells = [[0, 0, 0], [1, 0, 0]];
    let mixed = [[0, 0, 0]].into_iter().collect();
    assert_eq!(mesh::reach(&cells, &mixed, 2, &|| false), Ok(Some(1)));
    assert_eq!(mesh::reach(&cells, &mixed, 2, &cancelled), Err(LatticeError::Cancelled));

    polls.set(0);
    let tetra = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]];
    assert_eq!(mesh::check_closed(4, &tetra, &|| false), Ok(()));
    assert_eq!(mesh::check_closed(4, &tetra, &cancelled), Err(LatticeError::Cancelled));

    polls.set(0);
    let solid = struts(CellKind::Cubic, 4.0, 0.5, 4.0, 0.25).solid();
    let refine = |watch: &dyn Fn() -> bool| mesh::volume(&solid, vec![[0.0; 3], [1.0, 0.0, 0.0]], 1.0, Ivl::from(0.0), 16, watch);
    assert!(refine(&|| false).is_ok());
    assert_eq!(refine(&cancelled), Err(LatticeError::Cancelled));
}
