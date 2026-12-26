//! A UV trim curve attached to an edge use of an arena-named B-rep is owned by its
//! holding edge use under the identity the B-rep's other trims use (upstream
//! `pUVTrimCurve->SetOwner(this)` in `SmEdgeuse::SetUVTrimCurve`), so `SmEdgeuse`
//! `AssertValid` test #6 ("UVTrimCurve->Owner pointer must equal this Edgeuse pointer")
//! stays clean. Under `NamingScheme::Arena` the new curve used to take the raw
//! `(SmEdgeuse_TYPE, index)` key, and `Brep::use_arena_naming` left the reader's trims
//! under the reader's caller keys, where `check_brep` expects the edge use's
//! notification identity
//! (finding `topology.edgeuse_p1--arena-uv-trim-owner-identity`).
//!
//! The solid is the pinned `Solids/box.smb`, vendored byte-for-byte at
//! `tests/data/reader-regressions/box.smb` (provenance in that directory's `README.md`) and
//! read by the Rust reader, so the test does not need an upstream checkout.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use solidcore::curve::curve::{Curve, CurveKind};
use solidcore::geom::attribute::AttributeStore;
use solidcore::geom::tol::USE_DEFAULT;
use solidcore::math::{Point3, Vec3};
use solidcore::surface::cone::Cone;
use solidcore::surface::surface::Surface;
use solidcore::topology::brep::p10::TopologyEnv;
use solidcore::topology::brep::p2::ArenaNotifyState;
use solidcore::topology::brep::p3::new_brep;
use solidcore::topology::brep::p7::read_from_file;
use solidcore::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::brep_cache::{arena_identity, CacheObject};
use solidcore::topology::database_io::FileType;
use solidcore::topology::edgeuse::p1::{set_uv_trim_curve, uv_trim_curve, UvTrimCurveArg};
use solidcore::topology::topology::NotifyRecords;
use solidcore::topology::topology_traverser::Marks;
use solidcore::topology::NamingScheme;
use solidcore::{Brep, Kernel};

/// `Solids/box.smb` at the pinned upstream commit, vendored verbatim
/// (`data/reader-regressions/README.md`).
const BOX: &[u8] = include_bytes!("data/reader-regressions/box.smb");

/// `Solids/box.smb` read by the Rust reader and arena-named, as the difftest reader
/// (`own_reader::read_file`) makes it.
fn arena_box(k: &mut Kernel) -> Brep {
    // `read_from_file` takes the bytes by value, as the reader consumes them.
    let bytes = BOX.to_vec();
    let mut b = Brep::new_with_infinite_region().unwrap();
    let mut records = NotifyRecords::new();
    let mut attributes = AttributeStore::default();
    let key = solidcore::topology::loopuse::notify_ref;
    let mut env = TopologyEnv {
        all_attributes: &[],
        attributes: &mut attributes,
        key_of: &key,
        records: &mut records,
        next_key: 1 << 50,
    };
    read_from_file(k, &mut b, bytes, FileType::Ascii, false, &mut env).unwrap();
    b.use_arena_naming().unwrap();
    b
}

/// The `SmEdgeuse` test #6 lines of a level-2 check.
fn test6_lines(k: &mut Kernel, b: &mut Brep) -> Vec<String> {
    check_brep(k, b, CheckLevel::Level2)
        .unwrap()
        .lines()
        .into_iter()
        .filter(|l| l.contains("Test #6"))
        .collect()
}

#[test]
fn arena_set_uv_trim_curve_owns_the_curve_by_its_holder() {
    let mut k = Kernel::default();
    let mut b = arena_box(&mut k);
    assert_eq!(b.naming(), NamingScheme::Arena);
    assert!(test6_lines(&mut k, &mut b).is_empty());

    // every trim replaced through SetUVTrimCurve, which stores it on the SAME member of
    // the mated pair (possibly the mate of the slot the reader filled) and owns it by
    // that holder; AssertValid test #6 then checks each owner against its holder
    let uses: Vec<_> = b.edgeuses().ids().collect();
    let mut replaced = 0;
    for eu in uses {
        // (`Curve::clone` is the copy constructor: the copy has no owner, so only
        // SetUVTrimCurve can give it one)
        let fresh = {
            let (c, _) = uv_trim_curve(&b, eu).unwrap();
            let Some(c) = c else {
                continue;
            };
            assert!(c.owner().is_some(), "reader trim without owner on {eu:?}");
            c.clone()
        };
        assert_eq!(fresh.owner(), None);
        set_uv_trim_curve(
            &mut b,
            eu,
            UvTrimCurveArg::New(Box::new(fresh)),
            0.0,
            true,
            None,
        )
        .unwrap();
        let (new, _) = uv_trim_curve(&b, eu).unwrap();
        assert!(
            new.and_then(Curve::owner).is_some(),
            "new trim of {eu:?} without owner"
        );
        replaced += 1;
    }
    assert!(replaced > 0, "box has no UV trim curves");
    assert_eq!(test6_lines(&mut k, &mut b), Vec::<String>::new());
}

/// A face made on a cylinder's whole parameter rectangle has a UV trim on every edge use from
/// the start (#18923): the rectangle's own four sides, the seam once on each side of the period,
/// each a straight spline from corner to corner of the domain and owned by its edge use. They
/// used to be dropped, and fitted anew by projection when something asked for them.
#[test]
fn a_face_on_a_whole_cylinder_is_made_with_the_sides_of_its_domain_as_trims() {
    let mut k = Kernel::default();
    let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
    let surface = Surface::from(Cone::new_cylinder_bounded(
        Point3::new(3.0, -2.0, 1.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        2.0,
        0.0,
        360.0,
        3.0,
        false,
        false,
        false,
    ));
    let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
    {
        let mut state = ArenaNotifyState::new(&b);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let this_face = |face| arena_identity(CacheObject::Face(face));
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &this_face,
        };
        create_face_from_surface(&mut k, &mut b, Some(surface), &domain, &mut fenv).unwrap();
    }

    let (lo, hi) = (domain.min(), domain.max());
    // (each side as its two ends: on the high side in u, in v)
    let mut sides = Vec::new();
    for (eu, data) in b.edgeuses().iter() {
        let Some(trim) = data.uv_trim_curve.as_ref() else {
            continue;
        };
        assert!(trim.owner().is_some(), "trim of {eu:?} without owner");
        assert!(
            matches!(trim.kind(), CurveKind::BSpline(_)),
            "{:?}",
            trim.kind()
        );
        let t = trim.natural_interval();
        let mut ends = [t.min(), t.max()].map(|t| {
            let p = trim.evaluate_point(&k, t).unwrap();
            assert!(p.x == lo.x || p.x == hi.x, "{eu:?}: u {:e}", p.x);
            assert!(p.y == lo.y || p.y == hi.y, "{eu:?}: v {:e}", p.y);
            (p.x == hi.x, p.y == hi.y)
        });
        ends.sort_unstable();
        sides.push(ends);
    }
    sides.sort_unstable();
    let (l, h) = (false, true);
    assert_eq!(
        sides,
        [
            [(l, l), (l, h)],
            [(l, l), (h, l)],
            [(l, h), (h, h)],
            [(h, l), (h, h)],
        ]
    );
    assert_eq!(test6_lines(&mut k, &mut b), Vec::<String>::new());
}
