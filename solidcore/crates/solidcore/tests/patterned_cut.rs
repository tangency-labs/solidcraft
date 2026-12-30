//! A tool copied (`SmApiBrepCopy`), moved (`SmApiTranslate`) and cut again, as a
//! patterned cut does (SolidCraft #1717): the copy's surfaces carry their faces'
//! tolerances, and the second cut's curve classification makes the moved face's
//! trimmed surface cache on the lent B-rep instead of deferring.
use solidcore::boolean::api_brep::boolean_difference;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::object::ObjectRef;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::{Point3, Vec3};
use solidcore::primitive::api_primitives::{create_box, create_sphere};
use solidcore::topology::brep::{p1, p2, p3};
use solidcore::topology::proto_topology::p1::api_transform::{api_translate, TransformObject};
use solidcore::{Brep, Kernel};

fn copy(k: &mut Kernel, b: &Brep, n: u64) -> solidcore::Result<Brep> {
    let named = |entity, domain: u64| {
        let r = p3::topology_ref(0, entity);
        ObjectRef {
            type_code: r.type_code,
            key: ObjectKey(domain + r.type_code as u64 * 1_000_000 + (r.key.0 & 0xffff_ffff)),
        }
    };
    let target_key = |entity| named(entity, n * 100_000_000);
    let mut state = p2::ArenaNotifyState::new(&Brep::new());
    let mut env = state.env(None);
    env.key_of = &target_key;
    p3::api_brep_copy(k, &mut env, Some(b), &|entity| named(entity, 0))
}

fn volume(k: &Kernel, b: &mut Brep) -> solidcore::Result<f64> {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-6, &attrs)
}

#[test]
fn copied_faces_keep_their_tolerance_on_their_surfaces() {
    let mut k = Kernel::default();
    let ball = create_sphere(&mut k, Point3::new(12.0, 20.0, 0.0), 10.0).unwrap();
    let copied = copy(&mut k, &ball, 1).unwrap();
    for f in p1::faces(&copied, None).unwrap() {
        let face = copied.face(f).unwrap();
        let surface = face.surface.as_ref().unwrap();
        assert_eq!(surface.owner_zone_tol_3d(), Some(face.tolerance));
    }
}

#[test]
fn patterned_sphere_cut_matches_two_separate_cuts() {
    let mut k = Kernel::default();
    let mut patterned = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 30.0, 20.0, 5.0).unwrap();
    let ball = create_sphere(&mut k, Point3::new(12.0, 20.0, 0.0), 10.0).unwrap();
    for i in 0..2_u32 {
        let mut tool = copy(&mut k, &ball, u64::from(i) + 1).unwrap();
        let shift = Vec3::new(5.0 * f64::from(i), 0.0, 0.0);
        api_translate(&mut k, Some(TransformObject::Brep(&mut tool)), shift).unwrap();
        patterned = boolean_difference(&mut k, patterned, tool).unwrap();
        solidcore::topology::integrity::check(&patterned).unwrap();
    }

    let mut separate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 30.0, 20.0, 5.0).unwrap();
    for x in [12.0, 17.0] {
        let tool = create_sphere(&mut k, Point3::new(x, 20.0, 0.0), 10.0).unwrap();
        separate = boolean_difference(&mut k, separate, tool).unwrap();
        solidcore::topology::integrity::check(&separate).unwrap();
    }

    assert_eq!(
        p1::num_faces(&patterned),
        p1::num_faces(&separate),
        "same faces"
    );
    let a = volume(&k, &mut patterned).unwrap();
    let b = volume(&k, &mut separate).unwrap();
    assert!((a - b).abs() <= 1e-9 * a.abs().max(b.abs()), "{a} vs {b}");
}

/// A small honeycomb from #2495. All hexagons
/// are disjoint and inside the plate: 24 prisms remove area 3 sqrt(3) R^2 / 2
/// each through the 3 mm thickness. Moving the entire construction changes no volume.
#[test]
fn honeycomb_6_by_4_plate_cuts_at_and_away_from_origin() {
    use solidcore::boolean::api_brep::union_all_breps;
    use solidcore::curve::curve::Curve;
    use solidcore::primitive::api_curves::create_line_segment;
    use solidcore::sweep::api_brep::create_linear_sweep;

    for (ox, oy) in [(0.0, 0.0), (-150.0, -75.0)] {
        let mut k = Kernel::default();
        let mut plate = create_box(&mut k, Point3::new(ox, oy, 0.0), 300.0, 150.0, 3.0).unwrap();
        let radius = 4.041451884327381;
        let (cx, cy, rows) = (7.625, 8.749056610490435, 4);
        let mut tools = Vec::new();
        for row in 0..rows {
            for column in 0..6 {
                let points: Vec<_> = (0..6)
                    .map(|i| {
                        let angle = (30.0 + 60.0 * f64::from(i)).to_radians();
                        Point3::new(
                            ox + cx
                                + 8.5 * f64::from(column)
                                + radius * solidcore::math::det::cos(angle),
                            oy + cy
                                + 14.722431864335457 * f64::from(row)
                                + radius * solidcore::math::det::sin(angle),
                            -1.0,
                        )
                    })
                    .collect();
                let curves: Vec<Curve> = points
                    .iter()
                    .zip(points.iter().cycle().skip(1))
                    .take(6)
                    .map(|(&a, &b)| create_line_segment(a, b).unwrap().into())
                    .collect();
                let refs: Vec<_> = curves.iter().map(Some).collect();
                tools.push(
                    create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), 5.0, true)
                        .unwrap(),
                );
            }
        }
        let tool = union_all_breps(&mut k, tools).unwrap().unwrap();
        plate = boolean_difference(&mut k, plate, tool).unwrap();
        solidcore::topology::integrity::check(&plate).unwrap();
        assert!(p2::is_manifold_solid(&plate).unwrap());
        let want =
            300.0 * 150.0 * 3.0 - 24.0 * (3.0 * 3.0_f64.sqrt() / 2.0) * radius * radius * 3.0;
        let got = volume(&k, &mut plate).unwrap();
        assert!(
            (got - want).abs() < 1e-4,
            "origin ({ox}, {oy}): {got} vs {want}"
        );
    }
}

/// Square pockets cut in one operation into a plate: each splits a small face off the plate's, and
/// the corners and edges of it are told to be on neither side by the small face and the one loop
/// of the plate's they are on, however many pockets the plate's face has by then. A kernel that
/// works alone cuts the same body with the same work counted.
#[test]
fn pockets_of_a_pattern_are_not_looked_up_among_all_the_others() {
    use solidcore::boolean::api_brep::union_all_breps;

    let run = |alone: bool| {
        let mut k = Kernel::default();
        if alone {
            k.set_cancel_token(solidcore::CancelToken::after_polls(u64::MAX));
        }
        let plate = create_box(&mut k, Point3::ZERO, 80.0, 80.0, 6.0).unwrap();
        let mut tools = Vec::new();
        for i in 0..49 {
            let at = Point3::new(
                4.0 + 10.0 * f64::from(i % 7),
                4.0 + 10.0 * f64::from(i / 7),
                2.0,
            );
            tools.push(create_box(&mut k, at, 5.0, 5.0, 4.0).unwrap());
        }
        let tool = union_all_breps(&mut k, tools).unwrap().unwrap();
        k.work_counters.reset();
        let mut cut = boolean_difference(&mut k, plate, tool).unwrap();
        let asked = k.work_counters.split_face_classifications();
        let of_every_loop = k.work_counters.split_child_classifications();
        assert!(asked >= 49, "each pocket asks: {asked}");
        assert!(of_every_loop <= asked + 64, "{of_every_loop} for {asked}");
        solidcore::topology::integrity::check(&cut).unwrap();
        let want = 80.0 * 80.0 * 6.0 - 49.0 * 5.0 * 5.0 * 4.0;
        let counts = format!("{:?}", k.work_counters);
        let body = format!("{cut:?}");
        assert!((volume(&k, &mut cut).unwrap() - want).abs() < 1e-6);
        (counts, body)
    };
    let (alone, beside) = (run(true), run(false));
    assert_eq!(alone.0, beside.0);
    assert!(alone.1 == beside.1, "the bodies differ");
}
