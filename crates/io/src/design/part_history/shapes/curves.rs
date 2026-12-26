//! Keep native line, arc, circle and spline entities in the finished sketch.
use super::{MAX_SEGMENTS, Result, TOL, size};
use cad_geom::prelude::*;
use cad_values::{Region2, Seg2, Vec2};
use solidcraft_sketch::{CurveKind, Sketch};
use std::f64::consts::TAU;

pub(super) fn spline(sk: &mut Sketch, pts: Vec<usize>, periodic: bool, control: bool, degree: u8) -> Result<()> {
    sk.add_curve(CurveKind::Spline { pts, periodic, control, degree, nurbs: None, handles: vec![] }, None).map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) fn point(sk: &mut Sketch, p: Vec2) -> Result<usize> {
    sk.add_point(p, None).map_err(|e| e.to_string())
}

pub(super) fn segment(sk: &mut Sketch, seg: &Seg2, a: usize, b: usize) -> Result<()> {
    match *seg {
        Seg2::Line { .. } => {
            sk.add_line_pts(a, b, None).map_err(|e| e.to_string())?;
        }
        Seg2::Arc { center, sweep, .. } => {
            let (start, end, from, to) = if sweep > 0. { (seg.start(), seg.end(), a, b) } else { (seg.end(), seg.start(), b, a) };
            sk.add_arc(center, start, end, [None, Some(from), Some(to)], None).map_err(|e| e.to_string())?;
        }
        Seg2::Cubic { p1, p2, .. } => {
            let pts = vec![a, point(sk, p1)?, point(sk, p2)?, b];
            spline(sk, pts, false, true, 3)?;
        }
        Seg2::Conic { apex, w, .. } => {
            let apex = point(sk, apex)?;
            sk.add_curve(CurveKind::Conic { a, b, apex, rho: w / (1. + w) }, None).map_err(|e| e.to_string())?;
        }
        Seg2::Bezier { p, n } => {
            let mut pts = vec![a];
            for &v in p.get(1..n as usize).ok_or("malformed Bezier controls")? {
                pts.push(point(sk, v)?);
            }
            pts.push(b);
            spline(sk, pts, false, true, n)?;
        }
    }
    Ok(())
}

pub(super) fn sketch(regions: &[Region2]) -> Result<Sketch> {
    if regions.is_empty() || size(regions) > MAX_SEGMENTS {
        return Err("empty or oversized sketch".into());
    }
    let mut sk = Sketch::new();
    for ring in regions.iter().flat_map(Region2::loops) {
        if let [Seg2::Arc { center, radius, sweep, .. }] = ring.segs.as_slice()
            && (sweep.abs() - TAU).abs() < 1e-9
        {
            sk.add_circle(*center, *radius, None, None).map_err(|e| e.to_string())?;
            continue;
        }
        if ring.segs.is_empty() || !ring.is_closed(TOL) {
            return Err("open sketch boundary".into());
        }
        let vertices = ring.segs.iter().map(|s| point(&mut sk, s.start())).collect::<Result<Vec<_>>>()?;
        for (i, seg) in ring.segs.iter().enumerate() {
            segment(&mut sk, seg, vertices[i], vertices[(i + 1) % vertices.len()])?;
        }
    }
    Ok(sk)
}
