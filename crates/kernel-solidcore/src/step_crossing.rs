//! solidcore's STEP crossing ([`solidcraft_kernel_api::StepCrossing`]): what a kernel built
//! outside this tree uses to take a record as STEP and give its bodies back as STEP, when it
//! cannot read or write the record itself. solidcore's own STEP writer and reader do the work,
//! as for the Open CASCADE experiment (`backend::occt`); the router installs this at start.

use solidcore_record::brep::Brep;
use solidcraft_kernel_api::{BackendError, RecordMarks, StepCrossing};

use crate::body::Body;

/// solidcore's STEP writer and reader, and its points on a record's faces and edges.
#[derive(Clone, Copy, Debug, Default)]
pub struct SolidcoreStepCrossing;

fn crossing(what: &str, e: impl std::fmt::Display) -> BackendError {
    BackendError::Exchange(format!("STEP crossing, {what}: {e}"))
}

impl StepCrossing for SolidcoreStepCrossing {
    fn write(&self, record: &Brep) -> Result<String, BackendError> {
        let body = Body::from_record(record.clone()).map_err(|e| crossing("the record", e))?;
        crate::step_export(&[&body], "SolidCraft").map_err(|e| crossing("solidcore's STEP writer", e))
    }

    fn read(&self, step: &str) -> Result<Brep, BackendError> {
        let read = crate::step_import(step).map_err(|e| crossing("solidcore's STEP reader", e))?;
        match read.bodies.as_slice() {
            [one] => Ok(one.body.record().clone()),
            // Apart solids would be one record of several regions; STEP gives them as separate
            // parts, so a body crosses alone.
            many => Err(BackendError::Exchange(format!("STEP crossing: the file holds {} bodies, not one", many.len()))),
        }
    }

    fn marks(&self, record: &Brep) -> Result<RecordMarks, BackendError> {
        let body = Body::from_record(record.clone()).map_err(|e| crossing("the record", e))?;
        let arr = |p: solidcore_record::Vec3| [p.x, p.y, p.z];
        let faces = (0..body.face_count())
            .map(|f| crate::surface_untrim::face_point(&body, f).map(arr).map_err(|e| crossing(&format!("a point inside face {f}"), e)))
            .collect::<Result<_, _>>()?;
        let edges = (0..body.edge_count())
            .map(|e| match crate::edge_middle(&body, e) {
                Ok(Some(p)) => Ok(arr(p)),
                Ok(None) => Err(BackendError::Exchange(format!("STEP crossing: edge {e} has no middle point"))),
                Err(err) => Err(crossing(&format!("the middle of edge {e}"), err)),
            })
            .collect::<Result<_, _>>()?;
        Ok(RecordMarks { faces, edges })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_geom::prelude::*;

    fn block() -> Body {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        let rect = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![],
        };
        crate::extrude(&Plane::XY, &[rect], 0.0, 30.0).unwrap().pop().unwrap()
    }

    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-6)
    }

    /// A record crosses to STEP and back as the same body: as many faces and edges, each mark of
    /// the one read back on a face or edge of the first, one to one.
    #[test]
    fn a_record_crosses_to_step_and_back_with_its_ids_matched_by_marks() {
        let record = block().record().clone();
        let step = SolidcoreStepCrossing.write(&record).unwrap();
        let back = SolidcoreStepCrossing.read(&step).unwrap();
        let (ours, theirs) = (SolidcoreStepCrossing.marks(&record).unwrap(), SolidcoreStepCrossing.marks(&back).unwrap());
        assert_eq!((ours.faces.len(), ours.edges.len()), (6, 12));
        assert_eq!((theirs.faces.len(), theirs.edges.len()), (6, 12));
        // The body read back stands in for the kernel: a face mark lies on the face whose plane it
        // is on (a point inside a box's face is on no other face's plane), an edge mark on the edge
        // whose middle it is (a line's middle is the same whatever its parameter).
        let back = Body::from_record(back).unwrap();
        let on_face = |p: [f64; 3]| {
            (0..back.face_count()).find(|&f| {
                back.planar_face(f).is_some_and(|pl| {
                    let n = pl.x.cross(pl.y);
                    (solidcore_record::Vec3::new(p[0], p[1], p[2]) - pl.origin).dot(n).abs() < 1e-6
                })
            })
        };
        let (faces, edges) = solidcraft_kernel_api::ids_from_marks(
            &ours,
            |p| on_face(p).map(|i| i as u64),
            |p| theirs.edges.iter().position(|&q| near(p, q)).map(|i| i as u64),
        )
        .unwrap();
        assert_eq!((faces.len(), edges.len()), (6, 12));
    }

    /// A file of no body does not cross.
    #[test]
    fn a_file_of_no_body_is_refused() {
        let empty = SolidcoreStepCrossing.read("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n");
        assert!(matches!(empty, Err(BackendError::Exchange(_))), "{empty:?}");
    }
}
