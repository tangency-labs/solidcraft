//! The tests of `topology::brep::p9` that build sweeps: they run above it, in `solidcore-sweep`.

use crate::curve::curve::Curve;
use crate::error::topology::TopologyFailure;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::math::Vec3;
use crate::topology::brep::p9::brep_faces;
use crate::topology::brep::p9::is_oriented_sheet;
use crate::topology::brep::p9::orient_sheet_surfaces;
use crate::topology::brep::p9::swap_face_uv;
use crate::topology::brep::p9::OrientSheetNote;
use crate::topology::brep::p9::OP;
use crate::topology::edge;

/// The face-orientation repair's final status 1 (upstream `TRUE`) comes back as
/// [`OrientSheetNote::Reoriented`] on the success path, and a caller that stops on it
/// (the Boolean slice with its statuses passed on, the split by a sheet) gets the
/// status 1 it got before.
#[test]
fn issue_15020_reorienting_a_sheet_returns_its_note_with_the_result() {
    let mut k = Kernel::default();
    let lines = [
        (Point3::ZERO, Point3::new(1.0, 0.0, 0.0)),
        (Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)),
    ]
    .map(|(a, b)| Curve::from(crate::curve::line::Line::from_points(a, b, 3)));
    let mut b = crate::sweep::api_brep::create_linear_sweep(
        &mut k,
        &[Some(&lines[0]), Some(&lines[1])],
        Vec3::Z,
        1.0,
        false,
    )
    .unwrap();
    b.set_editing_enabled(true);
    let faces = brep_faces(&b).unwrap();
    assert_eq!(faces.len(), 2);
    let mut records = crate::topology::topology::NotifyRecords::new();
    let mut attributes = crate::geom::attribute::AttributeStore::default();
    let mut env = edge::NotifyEnv {
        records: &mut records,
        attributes: &mut attributes,
        context: None,
        key_of: &crate::topology::loopuse::notify_ref,
    };

    // an oriented sheet: SM_SUCCESS, no note
    assert!(is_oriented_sheet(&mut k, &b).unwrap());
    let r = orient_sheet_surfaces(&mut k, &mut b, Some(faces[0]), true, &mut env);
    assert_eq!(r, Ok(None));

    // turn one face over: the repair walks the faces and returns its note
    let mut marks = crate::topology::topology_traverser::Marks::default();
    swap_face_uv(&k, &mut b, &mut marks, faces[1], &mut env).unwrap();
    assert!(!is_oriented_sheet(&mut k, &b).unwrap());
    let r = orient_sheet_surfaces(&mut k, &mut b, Some(faces[0]), true, &mut env);
    assert_eq!(r, Ok(Some(OrientSheetNote::Reoriented)));
    assert!(is_oriented_sheet(&mut k, &b).unwrap());

    // a caller that stops on the note gets the status 1 the repair returned before
    let e = OrientSheetNote::stop_on_note(r).unwrap_err();
    assert_eq!(e.sm_status(), Some(1));
    assert_eq!(e.upstream_status(), Some(1));
    assert_eq!(e.operation(), OP);
    assert_eq!(e.kind(), crate::error::ErrorKind::Failed);
    assert_eq!(e.entity(), None);
    assert_eq!(
        e.topology_failure(),
        Some(&TopologyFailure::SheetReoriented)
    );
    assert_eq!(OrientSheetNote::stop_on_note(Ok(None)), Ok(()));
}
