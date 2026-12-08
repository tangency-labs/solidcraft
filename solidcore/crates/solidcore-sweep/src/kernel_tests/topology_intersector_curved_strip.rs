//! The tests of `boolean::topology_intersector::curved_strip` that build sweeps: they run above it, in `solidcore-sweep`.

use crate::boolean::topology_intersector::curved_strip::net_of;
use crate::curve::curve::p2::Curve;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::topology::Brep;

/// The fixture of `tests/wr_614_coincident_strip_crossing.rs`
/// (`curved_strip_join_union_is_one_valid_solid`): the body and the kept part, read
/// with every fix on.
fn curved_strip_join(k: &mut Kernel) -> (Brep, Brep) {
    use crate::geom::attribute::AttributeStore;
    use crate::topology::api_files::read_brep_from_file;
    use crate::topology::brep::p10::TopologyEnv;
    use crate::topology::topology::NotifyRecords;
    let mut load = |bytes: &[u8]| {
        let fresh = Brep::new();
        let mut store = AttributeStore::new();
        let mut records = NotifyRecords::new();
        let key_of = |e| fresh.owner_identity(e);
        let mut env = TopologyEnv {
            all_attributes: &[],
            attributes: &mut store,
            key_of: &key_of,
            records: &mut records,
            next_key: 1 << 50,
        };
        let mut b = read_brep_from_file(k, Some(bytes.to_vec()), false, false, &mut env).unwrap();
        b.refresh_cached_topology();
        b
    };
    let body = load(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../solidcore-kernel/tests/data/curved_strip_join_body.smb"
    )));
    let kept = load(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../solidcore-kernel/tests/data/curved_strip_join_kept.smb"
    )));
    (body, kept)
}

/// [`net_of`]'s bound is the bound of the definition a B-spline surface keeps (a screw
/// sweep's wall, the net of its sweep), as it is a procedural blend's (the fixture's
/// blend faces, A among them: MEASURED 1.21e-8), and 0 for a plain B-spline surface.
#[test]
fn a_kept_definition_gives_the_net_its_bound() {
    use crate::nurbs::b_spline_curve::KnotType;
    use crate::nurbs::b_spline_surface::{BSplineSurfaceForm, CanonicalSurfaceData};
    use crate::topology::brep::p1::faces;
    let mut k = Kernel::default();
    let profile: Vec<Curve> = [(4.1, 0.0), (5.0, 0.0), (5.0, 0.9), (4.1, 0.9)]
        .iter()
        .zip([(5.0, 0.0), (5.0, 0.9), (4.1, 0.9), (4.1, 0.0)].iter())
        .map(|(&(ar, az), &(br, bz))| {
            Curve::from(crate::curve::line::Line::from_points(
                Point3::new(ar, 0.0, az),
                Point3::new(br, 0.0, bz),
                3,
            ))
        })
        .collect();
    let screw = crate::sweep::screw::screw_sweep(
        &mut k,
        &profile,
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(0.0, 0.0, 1.0),
        1.0,
        1.0,
        1e-4,
    )
    .unwrap();
    let (body, kept) = curved_strip_join(&mut k);
    let mut checked = [0, 0];
    for b in [&screw, &body, &kept] {
        for f in faces(b, None).unwrap() {
            let Some(surface) = b.face(f).unwrap().surface.as_ref() else {
                continue;
            };
            let Some(definition) = surface.procedural_definition() else {
                continue;
            };
            let (_, bound) = net_of(surface).unwrap();
            assert!(bound > 0.0, "{bound:e}");
            assert_eq!(bound.to_bits(), definition.bound().to_bits());
            match surface.kind() {
                SurfaceKind::BSpline(_) => checked[0] += 1,
                SurfaceKind::ProceduralBlend(_) => checked[1] += 1,
                other => panic!("{other:?}"),
            }
        }
    }
    assert!(checked[0] > 0 && checked[1] > 0, "{checked:?}");
    let plain = BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: 1,
        v_degree: 1,
        control_points: &[
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
        ],
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &[2, 2],
        v_multiplicities: &[2, 2],
        u_knots: &[0.0, 1.0],
        v_knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: Some(&[1.0; 4]),
        uv_domain: None,
    })
    .unwrap();
    let (_, bound) = net_of(&Surface::from(plain)).unwrap();
    assert_eq!(bound, 0.0);
}
