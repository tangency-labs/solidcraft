//! Which of a face's trim loops is its exterior, from the certified signed area of each loop's
//! exact pcurves (solidcore's `loop_area_sign`, through `solidcore_ops::pcurve`). A loop whose
//! sign the kernel cannot certify is an error, never a guess at the exterior.
use super::*;

pub(super) fn positive_loop(face: &b::Face, _body: &Body) -> Result<usize> {
    let edge_loops: Vec<_> = face.loops.iter().enumerate().filter_map(|(i, l)| matches!(l, Loop::Edges { .. }).then_some(i)).collect();
    // A valid record has one exterior. Vertex loops are collapsed interior boundaries.
    if let [only] = edge_loops.as_slice() {
        return Ok(*only);
    }
    let mut outer = None;
    for (i, wire) in face.loops.iter().enumerate() {
        let Loop::Edges { edges } = wire else { continue };
        if edges.is_empty() {
            return Err(invalid("empty face trim"));
        }
        let uses: Vec<_> = edges.iter().map(|use_| (&*use_.pcurve, use_.forward)).collect();
        match solidcore_ops::pcurve::loop_is_clockwise(&uses) {
            Ok(Some(false)) if outer.is_none() => outer = Some(i),
            Ok(Some(false)) => return Err(invalid("face has multiple positively oriented exterior trims")),
            Ok(Some(true)) => {}
            Ok(None) => return Err(KernelError::TooLarge("exact trim orientation could not be certified".into())),
            Err(e) => return Err(invalid(format!("trim orientation: {e}"))),
        }
    }
    outer.ok_or_else(|| invalid("face has no positively oriented exterior trim"))
}
