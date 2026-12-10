//! Assemble one kernel region query from the canonical face, edge uses and shared vertices.
use super::pcurve_pieces;
pub use solidcore::eval::forms_view_queries::native_face::{
    contains, project_hull, segment_touches_box, visibility_outside, PreparedFace, QueryError,
    Region, RegionBoundary, CANCELLED,
};
use solidcore::eval::{forms_view_queries::native_face::FaceBuilder, SurfaceEval};
/// Homogeneous coefficients of a surface visibility hull.
pub use solidcore::nurbs::math::CPoint as Control;
use solidcore_convert::vec3;
use solidcore_record::brep::{Brep, Loop, Surface};
type Result<T> = std::result::Result<T, QueryError>;
const MAX_CONTROLS: usize = solidcore::eval::form_guide_curves::MAX_CONTROLS;
fn spend(remaining: &mut usize, work: usize) -> Result<()> {
    *remaining = remaining.checked_sub(work).ok_or(QueryError::Budget)?;
    Ok(())
}
fn tensor_work<T>(u: &[f64], v: &[f64], rows: &[Vec<T>]) -> Result<usize> {
    if rows.is_empty()
        || rows.len() > MAX_CONTROLS
        || u.len() > MAX_CONTROLS
        || v.len() > MAX_CONTROLS
    {
        return Err("raw Form tensor exceeds its borrowed-size budget".into());
    }
    let columns = rows.first().map_or(0, Vec::len);
    let count = rows
        .len()
        .checked_mul(columns)
        .ok_or("raw Form tensor size overflowed")?;
    if columns == 0 || count > MAX_CONTROLS || rows.iter().any(|row| row.len() != columns) {
        return Err("raw Form tensor has an invalid or excessive coefficient shape".into());
    }
    count
        .checked_mul(4)
        .and_then(|work| work.checked_add(u.len()))
        .and_then(|work| work.checked_add(v.len()))
        .ok_or_else(|| "raw Form tensor work size overflowed".into())
}
fn preflight_surface(surface: &Surface, remaining: &mut usize) -> Result<()> {
    let work = match surface {
        Surface::Plane { .. } | Surface::PlaneThrough { .. } => 12,
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => tensor_work(u_knots, v_knots, points)?,
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => tensor_work(u_knots, v_knots, homogeneous)?,
        _ => {
            return Err(
                "exact Form region selection requires the raw planar or NURBS skin form".into(),
            )
        }
    };
    spend(remaining, work)
}
/// Prepare the retained native face on the shared selection work account.
pub fn prepare(body: &Brep, native_face: usize, remaining: &mut usize) -> Result<PreparedFace> {
    let face = body
        .faces
        .get(native_face)
        .ok_or("Form face identity is outside its exact body")?;
    if face
        .domain
        .iter()
        .any(|range| !range[0].is_finite() || !range[1].is_finite() || range[0] >= range[1])
    {
        return Err("Form face has no finite raw parameter domain".into());
    }
    if face.loops.is_empty() || face.loops.len() > 4096 {
        return Err("Form face exceeds its trim-loop budget".into());
    }
    spend(remaining, face.loops.len())?;
    preflight_surface(face.parameters(), remaining)?;
    let source = solidcore_convert::surface(face.parameters()).map_err(|e| e.to_string())?;
    let surface = SurfaceEval::new(&source)?;
    let mut builder = FaceBuilder::new(surface, face.domain, native_face, remaining)?;
    for wire in &face.loops {
        let Loop::Edges { edges } = wire else {
            continue;
        };
        if edges.is_empty() || edges.len() > 4096 {
            return Err("Form face trim loop exceeds its edge budget".into());
        }
        let mut first = None;
        let mut previous = None;
        for use_ in edges {
            let edge = body
                .edges
                .get(use_.edge as usize)
                .ok_or("Form trim lost its native edge")?;
            let mut pieces = pcurve_pieces(&use_.pcurve, edge.interval, remaining)?;
            if !use_.forward {
                pieces.reverse();
                for piece in &mut pieces {
                    piece.reverse();
                }
            }
            let [a, b] = builder.append(pieces)?;
            let [start, end] = if use_.forward {
                edge.vertices
            } else {
                [edge.vertices[1], edge.vertices[0]]
            };
            if let Some((point, vertex, previous_tolerance)) = previous {
                if vertex != start {
                    return Err(
                        "Form trim loop does not retain one native vertex at its join".into(),
                    );
                }
                let native = body
                    .vertices
                    .get(vertex as usize)
                    .ok_or("Form trim lost its shared native vertex")?;
                builder.join(
                    point,
                    a,
                    vec3(native.point.into()),
                    native.tolerance,
                    [previous_tolerance, edge.tolerance],
                    remaining,
                )?;
            } else {
                first = Some((a, start, edge.tolerance));
            }
            previous = Some((b, end, edge.tolerance));
        }
        if let (Some((a, first_vertex, first_tolerance)), Some((b, last_vertex, last_tolerance))) =
            (first, previous)
        {
            if first_vertex != last_vertex {
                return Err("Form trim loop is not closed in native topology".into());
            }
            let native = body
                .vertices
                .get(first_vertex as usize)
                .ok_or("Form trim lost its closing native vertex")?;
            builder.join(
                b,
                a,
                vec3(native.point.into()),
                native.tolerance,
                [last_tolerance, first_tolerance],
                remaining,
            )?;
        }
    }
    builder.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore::geom::certified::next_down;
    use solidcore_record::brep::Curve2;
    #[test]
    fn raw_source_size_and_work_are_checked_before_homogeneous_conversion() {
        let curve = Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0, 0.0], [1.0, 0.0]],
        };
        assert_eq!(
            pcurve_pieces(&curve, [0.0, 1.0], &mut 0).unwrap_err(),
            QueryError::Budget
        );
        // The record passes its 12-unit conversion; extracting the span then exhausts the same account.
        assert_eq!(
            pcurve_pieces(&curve, [0.0, 1.0], &mut 12).unwrap_err(),
            QueryError::Budget
        );
        let count = MAX_CONTROLS - 1;
        let mut knots = vec![0.0, 0.0];
        knots.extend((1..count - 1).map(|k| k as f64));
        knots.extend([count as f64 - 1.0; 2]);
        let oversized = Curve2::Spline {
            knots: knots.clone(),
            points: (0..count).map(|k| [k as f64, 0.0]).collect(),
        };
        let mut budget = usize::MAX;
        assert_eq!(
            pcurve_pieces(&oversized, [0.0, 1.0], &mut budget)
                .unwrap_err()
                .to_string(),
            "raw Form pcurve exceeds its borrowed-size budget"
        );
        assert_eq!(budget, usize::MAX);
        let plane = Surface::Plane {
            origin: [0.0; 3],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        };
        assert!(preflight_surface(&plane, &mut 0).is_err());
        let oversized = Surface::Spline {
            u_knots: knots,
            v_knots: vec![0., 0., 1., 1.],
            points: (0..count)
                .map(|k| vec![[k as f64, 0., 0.], [k as f64, 1., 0.]])
                .collect(),
        };
        assert_eq!(
            preflight_surface(&oversized, &mut budget)
                .unwrap_err()
                .to_string(),
            "raw Form tensor exceeds its borrowed-size budget"
        );
        assert_eq!(budget, usize::MAX);
        let ragged = Surface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![vec![[0.0; 3]], vec![[0.0; 3]; 2]],
        };
        assert_eq!(
            preflight_surface(&ragged, &mut budget)
                .unwrap_err()
                .to_string(),
            "raw Form tensor has an invalid or excessive coefficient shape"
        );
        assert_eq!(budget, usize::MAX);
    }

    #[test]
    fn prepare_retains_the_original_surface_evaluation_error() {
        use solidcore::eval::EvalError;
        use solidcore_record::brep::{Face, VERSION};
        use std::error::Error;

        // A 2x2 net needs at least four U knots for a degree-one surface.
        // The size/shape checks pass so that the surface evaluator sees it.
        let face = Face {
            surface: Surface::Spline {
                u_knots: vec![0.0, 1.0],
                v_knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![vec![[0.0; 3]; 2]; 2],
            },
            nurbs: None,
            domain: [[0.0, 1.0]; 2],
            loops: vec![Loop::Edges { edges: Vec::new() }],
        };
        let body = Brep {
            version: VERSION,
            tolerance: 1e-6,
            regions: Vec::new(),
            shells: Vec::new(),
            faces: vec![face],
            edges: Vec::new(),
            vertices: Vec::new(),
        };
        let error = prepare(&body, 0, &mut 1_000).err().unwrap();
        let cause = error
            .source()
            .and_then(|cause| cause.downcast_ref::<EvalError>());
        assert_eq!(cause, Some(&EvalError::Invalid("spline degree".into())));
    }

    #[test]
    fn rational_pcurve_preserves_normal_weights_and_refuses_subnormals_before_use() {
        let line = |w| Curve2::RationalSpline {
            knots: vec![0., 0., 1., 1.],
            homogeneous: vec![[0., 0., w], [w, 0., w]],
        };
        let w = f64::MIN_POSITIVE;
        let pieces = pcurve_pieces(&line(w), [0., 1.], &mut 128).unwrap();
        assert_eq!(pieces.len(), 1);
        assert_eq!(
            pieces[0].nominal_controls(),
            &[[0., 0., 0., w], [w, 0., 0., w]]
        );
        assert!(pcurve_pieces(&line(next_down(w)), [0., 1.], &mut 128).is_err());
        assert!(pcurve_pieces(&line(w), [2., 3.], &mut 128).is_err());
        assert!(pcurve_pieces(&line(w), [1., 0.], &mut 128).is_err());
    }
    #[test]
    fn native_pcurve_knot_insertion_preserves_a_constant_subnormal_coordinate() {
        let s = f64::from_bits(1);
        let curve = Curve2::Spline {
            knots: vec![0., 0., 0., 0.5, 1., 1., 1.],
            points: [0., 0.25, 0.75, 1.].map(|y| [s, y]).to_vec(),
        };
        let (left, right) = match pcurve_pieces(&curve, [0., 1.], &mut 100_000)
            .unwrap()
            .as_slice()
        {
            [left, right] => (
                *left.nominal_controls().last().unwrap(),
                right.nominal_controls()[0],
            ),
            _ => panic!("expected two native spans"),
        };
        assert_eq!(left[0], s);
        assert_eq!(right[0], s);
    }
}
