//! solidcore's T-splines ([`TSplines`]): kernel-api's plain T-spline read into
//! `solidcore_nurbs::tspline`'s, which does the maths, and written back as plain values. Errors keep
//! solidcore's words.

use solidcore_nurbs::tspline::{Segment, SplineError, TMesh, TSpline};
use solidcraft_kernel_api::tspline::{CageSquare, TRun, TSplineDef, TSplineError};
use solidcraft_kernel_api::{TSplines, Vec3};

use super::Solidcore;
use crate::Result;
use crate::body::Body;

fn invalid(e: SplineError) -> TSplineError {
    TSplineError::Invalid(e.to_string().into())
}

/// The T-spline `ts` describes, checked.
fn spline(ts: &TSplineDef) -> std::result::Result<TSpline, TSplineError> {
    let segments: Vec<Segment> = ts
        .runs
        .iter()
        .map(|r| match *r {
            TRun::Column { i, j0, j1 } => Segment::Column { i, j0, j1 },
            TRun::Row { j, i0, i1 } => Segment::Row { j, i0, i1 },
        })
        .collect();
    let mesh = TMesh::from_segments(ts.s.clone(), ts.t.clone(), &segments).map_err(invalid)?;
    TSpline::new(mesh, ts.degree, &ts.points, &ts.weights).map_err(invalid)
}

/// `ts` in plain values: its grid lines, the maximal runs of present edges along each column and
/// then each row, and its points and weights.
fn plain(ts: &TSpline) -> TSplineDef {
    let mesh = ts.mesh();
    let (ns, nt) = (mesh.s_knots().len(), mesh.t_knots().len());
    let mut runs = Vec::new();
    for i in 0..ns {
        let mut from = None;
        for j in 0..nt {
            let here = j + 1 < nt && mesh.column_edge(i, j);
            match (here, from) {
                (true, None) => from = Some(j),
                (false, Some(f)) => {
                    runs.push(TRun::Column { i, j0: f, j1: j });
                    from = None;
                }
                _ => {}
            }
        }
    }
    for j in 0..nt {
        let mut from = None;
        for i in 0..ns {
            let here = i + 1 < ns && mesh.row_edge(i, j);
            match (here, from) {
                (true, None) => from = Some(i),
                (false, Some(f)) => {
                    runs.push(TRun::Row { j, i0: f, i1: i });
                    from = None;
                }
                _ => {}
            }
        }
    }
    TSplineDef { degree: ts.degree(), s: mesh.s_knots().to_vec(), t: mesh.t_knots().to_vec(), runs, points: ts.points(), weights: ts.weights() }
}

impl TSplines for Solidcore {
    fn tspline_flat_cage(&self, size: [f64; 2], spans: [usize; 2], degree: usize) -> std::result::Result<TSplineDef, TSplineError> {
        TSpline::flat_cage(size, spans, degree).map(|ts| plain(&ts)).map_err(invalid)
    }

    fn tspline_check(&self, ts: &TSplineDef) -> std::result::Result<TSplineDef, TSplineError> {
        spline(ts).map(|t| plain(&t))
    }

    fn tspline_frame_vertices(&self, ts: &TSplineDef) -> std::result::Result<Vec<bool>, TSplineError> {
        Ok(spline(ts)?.frame_vertices())
    }

    fn tspline_cage_lines(&self, ts: &TSplineDef) -> std::result::Result<Vec<[usize; 2]>, TSplineError> {
        Ok(spline(ts)?.cage_lines())
    }

    fn tspline_cage_squares(&self, ts: &TSplineDef) -> std::result::Result<Vec<CageSquare>, TSplineError> {
        let squares = spline(ts)?.cage_squares().map_err(invalid)?;
        Ok(squares.into_iter().map(|q| CageSquare { at: q.at, point: q.point, outline: q.outline }).collect())
    }

    fn tspline_edge_shares(&self, ts: &TSplineDef, delta: &mut [Vec3]) -> std::result::Result<(), TSplineError> {
        spline(ts)?.edge_shares(delta);
        Ok(())
    }

    fn tspline_split(&self, ts: &TSplineDef, squares: &[[f64; 2]]) -> std::result::Result<TSplineDef, TSplineError> {
        spline(ts)?.split_squares(squares).map(|t| plain(&t)).map_err(invalid)
    }

    fn tspline_merge(&self, ts: &TSplineDef, squares: &[[f64; 2]]) -> std::result::Result<TSplineDef, TSplineError> {
        spline(ts)?.merge_squares(squares).map(|t| plain(&t)).map_err(invalid)
    }

    fn tspline_sheet(&self, ts: &TSplineDef, one_face: bool) -> Result<Body> {
        let spline = spline(ts).map_err(|e| crate::KernelError::Invalid(format!("T-spline: {e}")))?;
        if one_face { crate::tspline_sheet(&spline.as_one_tensor()) } else { crate::tspline_sheet(&spline) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The plain form round-trips: a T-spline written out and read back is the same T-spline, so
    /// every call through the interface sees what solidcore's own calls see.
    #[test]
    fn a_tspline_round_trips_through_its_plain_form() {
        let flat = TSpline::flat_cage([100.0, 60.0], [4, 4], 3).unwrap();
        let split = flat.split_squares(&[[1.5, 1.5]]).unwrap();
        for ts in [&flat, &split] {
            let def = plain(ts);
            let back = spline(&def).unwrap();
            assert_eq!(plain(&back), def);
            assert_eq!(back.cage_lines(), ts.cage_lines());
            assert_eq!(back.frame_vertices(), ts.frame_vertices());
        }
        assert_eq!(Solidcore.tspline_split(&plain(&flat), &[[1.5, 1.5]]).unwrap(), plain(&split));
        let merged = Solidcore.tspline_merge(&plain(&split), &[[1.25, 1.25], [1.75, 1.25], [1.25, 1.75], [1.75, 1.75]]).unwrap();
        assert_eq!(merged, plain(&flat));
    }

    /// The sheet through the interface is the sheet solidcore makes of the same T-spline.
    #[test]
    fn the_sheet_is_solidcores_own() {
        let flat = TSpline::flat_cage([100.0, 60.0], [4, 4], 3).unwrap();
        let split = flat.split_squares(&[[1.5, 1.5]]).unwrap();
        let def = plain(&split);
        let one = Solidcore.tspline_sheet(&def, true).unwrap();
        assert_eq!(one.record(), crate::tspline_sheet(&split.as_one_tensor()).unwrap().record());
        let faces = Solidcore.tspline_sheet(&def, false).unwrap();
        assert_eq!(faces.record(), crate::tspline_sheet(&split).unwrap().record());
        let mut bad = def;
        bad.weights[0] = -1.0;
        assert!(matches!(Solidcore.tspline_check(&bad), Err(TSplineError::Invalid(_))));
    }
}
