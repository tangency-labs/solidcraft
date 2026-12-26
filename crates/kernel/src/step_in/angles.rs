//! Whether a STEP representation's shapes read an angle: a file that names no plane angle unit is
//! only told of where one is read (#37899).

use std::collections::HashSet;

use super::p21::{Exchange, Param};

/// The curve an edge on geometry `id` is read on, as the topology reader takes it: the 3D curve
/// of a surface curve (never its pcurves), the basis of a trimmed curve (the edge's vertices
/// bound it, not its trims) and the parent of a curve replica.
fn edge_basis(ex: &Exchange, mut id: u64) -> Option<u64> {
    for _ in 0..32 {
        let e = ex.get(id)?;
        let wraps =
            matches!(e.name(), "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" | "BOUNDED_SURFACE_CURVE" | "TRIMMED_CURVE" | "CURVE_REPLICA");
        if e.is_complex() || !wraps {
            return Some(id);
        }
        id = e.params().get(1)?.as_ref_id()?;
    }
    None
}

/// Whether reading the representation items `items` reads a number as an angle: a cone's semi
/// angle, or the parameters that trim a circle or an ellipse where the curve is not an edge's (a
/// swept profile). An edge is followed to its 3D curve only, and a PCURVE not at all, as neither
/// its trims nor its pcurves are used. Nor are the bounds of a RECTANGULAR_TRIMMED_SURFACE, which
/// is read by its basis. A mapped item is not followed: its representation has its own context.
/// `seen` holds the entities already looked at, and is not looked at again.
pub(super) fn reads_angle(ex: &Exchange, items: &[u64], seen: &mut HashSet<u64>) -> bool {
    fn refs(p: &Param, out: &mut Vec<u64>, depth: usize) {
        match p {
            Param::Ref(r) => out.push(*r),
            Param::List(v) if depth < 4 => v.iter().for_each(|x| refs(x, out, depth + 1)),
            Param::Typed { value, .. } if depth < 4 => refs(value, out, depth + 1),
            _ => {}
        }
    }
    let named = |p: Option<&Param>, names: &[&str]| p.and_then(Param::as_ref_id).and_then(|id| ex.get(id)).is_some_and(|e| names.contains(&e.name()));
    // A swept profile's range is read where both trims give a parameter, whichever of
    // parameters and points the curve prefers.
    let parameter = |p: Option<&Param>| p.and_then(Param::as_list).is_some_and(|trim| trim.iter().any(|t| !matches!(t, Param::Ref(_))));
    let mut queue = items.to_vec();
    while let Some(id) = queue.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(e) = ex.get(id) else { continue };
        let p = e.params();
        let angle = match e.name() {
            "MAPPED_ITEM" | "PCURVE" => continue,
            "EDGE_CURVE" => {
                queue.extend(p.get(3).and_then(Param::as_ref_id).and_then(|c| edge_basis(ex, c)));
                continue;
            }
            "CONICAL_SURFACE" => true,
            "TRIMMED_CURVE" => named(p.get(1), &["CIRCLE", "ELLIPSE"]) && parameter(p.get(2)) && parameter(p.get(3)),
            _ => false,
        };
        if angle {
            return true;
        }
        for p in e.records().iter().flat_map(|r| &r.params) {
            refs(p, &mut queue, 0);
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::reads_angle;
    use crate::step_in::p21;

    /// Angles are read for a cone and for a circle that is not an edge's and is trimmed by two
    /// parameters, preferred or not; not for a plane, a circle with a trim that is a point only,
    /// the bounds of a trimmed cylinder, or a mapped item's representation.
    #[test]
    fn only_angle_entities_read_an_angle() {
        let ex = p21::parse(
            "ISO-10303-21;HEADER;FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;DATA;
             #1=CONICAL_SURFACE('',$,1.,0.5);
             #2=ADVANCED_FACE('',(),#1,.T.);
             #3=PLANE('',$);
             #4=CIRCLE('',$,1.);
             #5=TRIMMED_CURVE('',#4,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(1.)),.T.,.PARAMETER.);
             #6=TRIMMED_CURVE('',#4,(#8,PARAMETER_VALUE(0.)),(#8,PARAMETER_VALUE(1.)),.T.,.CARTESIAN.);
             #7=MAPPED_ITEM('',#2,#3);
             #8=CARTESIAN_POINT('',(1.,0.,0.));
             #9=TRIMMED_CURVE('',#4,(#8),(PARAMETER_VALUE(1.)),.T.,.CARTESIAN.);
             #10=CYLINDRICAL_SURFACE('',$,1.);
             #11=RECTANGULAR_TRIMMED_SURFACE('',#10,0.,1.,0.,1.,.T.,.T.);
             #12=RECTANGULAR_TRIMMED_SURFACE('',#1,0.,1.,0.,1.,.T.,.T.);
             ENDSEC;END-ISO-10303-21;",
        )
        .unwrap()
        .exchange;
        let reads = |item: u64| reads_angle(&ex, &[item], &mut HashSet::new());
        assert!(reads(2));
        assert!(reads(5));
        assert!(!reads(3));
        assert!(reads(6));
        assert!(!reads(7));
        assert!(!reads(9));
        assert!(!reads(11));
        assert!(reads(12));
    }

    /// An edge is read on its 3D curve: neither the trims around it nor its pcurves, listed by
    /// the surface curve or by a SEAM_EDGE, read an angle.
    #[test]
    fn an_edge_reads_no_angle_from_its_trims_or_pcurves() {
        let ex = p21::parse(
            "ISO-10303-21;HEADER;FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;DATA;
             #1=CIRCLE('',$,1.);
             #2=TRIMMED_CURVE('',#1,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(1.)),.T.,.PARAMETER.);
             #3=DEFINITIONAL_REPRESENTATION('',(#2),$);
             #4=PCURVE('',$,#3);
             #5=SURFACE_CURVE('',#2,(#4),.CURVE_3D.);
             #6=EDGE_CURVE('',$,$,#5,.T.);
             #7=SEAM_EDGE('',*,*,#6,.T.,#4);
             #8=SEAM_CURVE('',#2,(#4,#4),.CURVE_3D.);
             #9=EDGE_CURVE('',$,$,#8,.T.);
             #10=INTERSECTION_CURVE('',#2,(#4,#4),.CURVE_3D.);
             #11=EDGE_CURVE('',$,$,#10,.T.);
             ENDSEC;END-ISO-10303-21;",
        )
        .unwrap()
        .exchange;
        let reads = |item: u64| reads_angle(&ex, &[item], &mut HashSet::new());
        assert!(reads(2));
        for item in [6, 7, 9, 11] {
            assert!(!reads(item), "#{item}");
        }
    }
}
