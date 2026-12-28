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
            [one] => {
                // A face the reader could not build is left out of the body, which still comes in;
                // such a body does not cross (an open sheet read whole, `refused` set, still does).
                let left_out: Vec<&str> =
                    read.report.issues.iter().filter(|i| i.kind == crate::step_in::IssueKind::FaceLeftOut).map(|i| i.detail.as_str()).collect();
                if one.body.face_count() < one.file_faces || !left_out.is_empty() {
                    let why = one
                        .refused
                        .clone()
                        .or_else(|| left_out.first().map(|d| (*d).to_string()))
                        .unwrap_or_else(|| format!("{} of the file's {} faces came in", one.body.face_count(), one.file_faces));
                    return Err(BackendError::Exchange(format!("STEP crossing: the body came in with faces left out ({why})")));
                }
                Ok(one.body.record().clone())
            }
            // Apart solids would be one record of several regions; STEP gives them as separate
            // parts, so a body crosses alone.
            many => Err(BackendError::Exchange(format!("STEP crossing: the file holds {} bodies, not one", many.len()))),
        }
    }

    fn marks(&self, record: &Brep) -> Result<RecordMarks, BackendError> {
        let body = Body::from_record(record.clone()).map_err(|e| crossing("the record", e))?;
        let arr = |p: solidcore_record::Vec3| [p.x, p.y, p.z];
        let faces = crate::surface_untrim::face_points(&body).map_err(|e| crossing("a point inside each face", e))?.into_iter().map(arr).collect();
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

    fn block() -> Body {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        let rect = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![],
        };
        crate::extrude(&Plane::XY, &[rect], 0.0, 30.0).unwrap().pop().unwrap()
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
        // The body read back stands in for the kernel: solidcore says which of its faces and
        // edges each mark lies on.
        let back = Body::from_record(back).unwrap();
        let at = |p: [f64; 3]| solidcore_record::Vec3::new(p[0], p[1], p[2]);
        let (faces, edges) = solidcraft_kernel_api::ids_from_marks(
            &ours,
            |p| back.face_at(at(p), 1e-6).map(|f| f as u64),
            |p| back.nearest_edge(at(p), 1e-6).ok().flatten().map(|(e, _)| e as u64),
        )
        .unwrap();
        assert_eq!((faces.len(), edges.len()), (6, 12));
    }

    /// A body the reader leaves a face out of does not cross: the box with one face's plane
    /// pointing at nothing comes in with five faces, and the crossing refuses it.
    #[test]
    fn a_body_with_a_face_left_out_is_refused() {
        let step = SolidcoreStepCrossing.write(block().record()).unwrap();
        let plane = step.find("PLANE('").expect("a box's STEP has planes");
        let close = plane + step[plane..].find(')').unwrap();
        let bad = format!("{}PLANE('',#999999{}", &step[..plane], &step[close..]);
        let imp = crate::step_import(&bad).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        assert!(imp.bodies[0].body.face_count() < 6, "{:?}", imp.warnings);
        let refused = SolidcoreStepCrossing.read(&bad);
        assert!(matches!(&refused, Err(BackendError::Exchange(m)) if m.contains("faces left out")), "{refused:?}");
    }

    /// A file of no body does not cross.
    #[test]
    fn a_file_of_no_body_is_refused() {
        let empty = SolidcoreStepCrossing.read("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n");
        assert!(matches!(empty, Err(BackendError::Exchange(_))), "{empty:?}");
    }
}
