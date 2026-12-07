//! The tests of `blend::fillet_classification` that build blends: they run above the blend layer.

use crate::blend::fillet_classification::*;
use crate::blend::fillet_geom::p1::{FilletBrep, FilletEdge};
use crate::error::SolidError;
use crate::intersect::curve_class::p1::CurveClassification;
use crate::kernel::Kernel;
use crate::math::Point3;

#[test]
fn attached_classification_keeps_partial_writes_on_both_error_kinds() {
    let k = Kernel::default();
    let mut pseudo = FilletBrep::new();
    let start = pseudo.brep_mut().add_vertex(Point3::ZERO).unwrap();
    let end = pseudo
        .brep_mut()
        .add_vertex(Point3::new(1.0, 0.0, 0.0))
        .unwrap();
    let rail = pseudo.new_fillet_edge(start, end, None).unwrap();
    let mut record = FilletEdge::with_corner(None);
    record.set_curve_class(Some(CurveClassification::new(&k)));
    pseudo.insert_fillet_edge(rail, record);
    let original = core::ptr::from_ref(pseudo.brep());
    for missing in [false, true] {
        let error = pseudo
            .with_rail_classification(rail, |body, class| {
                assert!(core::ptr::eq(body, original));
                class.set_curve(
                    Some(FilletClassObject::Curve(FilletBody::Pseudo, rail)),
                    false,
                );
                class.set_src_zone_tol_3d(if missing { 0.25 } else { 0.125 });
                if missing {
                    Err::<(), _>(SolidError::unported(
                        "classification test boundary",
                        "blend.fillet_solver_p5",
                    ))
                } else {
                    Err(SolidError::sm_err("classification test boundary"))
                }
            })
            .unwrap_err();
        assert_eq!(error.is_unported(), missing);
        let class = pseudo.fillet_edge(rail).unwrap().curve_class().unwrap();
        assert_eq!(
            class.curve(),
            Some(FilletClassObject::Curve(FilletBody::Pseudo, rail))
        );
        assert_eq!(class.src_zone_tol_3d(), if missing { 0.25 } else { 0.125 });
    }
}
