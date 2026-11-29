//! Reading IFC curves and face-based shapes into plain points.
//!
//! Everything here is in the item's own coordinates, scaled to millimetres;
//! `import` places the results in the world.

use crate::step::{StepEntity, StepFile, StepValue};
use solidcraft_kernel::services::faceted_exchange::decode_geometry::{self as geometry, CurvePlane, ParametricLine};

/// Unit sizes the readers need: lengths to millimetres, angles to radians.
pub(crate) struct Scales<'a> {
    pub length: f64,
    pub angle: f64,
    pub watch: &'a dyn crate::watch::Watch,
}

/// One flat face: its outer ring and the rings cut out of it.
pub(crate) struct Face {
    pub outer: Vec<[f64; 3]>,
    pub holes: Vec<Vec<[f64; 3]>>,
    /// The shell or face set of its item it belongs to, counted from 0.
    pub shell: usize,
    pub open: bool,
}

const MAX_CURVE_WORK: usize = 100_000;

struct CurveBudget<'a> {
    left: usize,
    watch: &'a dyn crate::watch::Watch,
}

impl CurveBudget<'_> {
    fn spend(&mut self, work: usize) -> Option<()> {
        if self.watch.cancelled() {
            return None;
        }
        self.left = self.left.checked_sub(work)?;
        Some(())
    }
}

fn coordinates(v: &StepValue, scale: f64) -> Option<Vec<f64>> {
    v.as_list()?.iter().map(|c| c.as_f64().map(|x| x * scale)).collect()
}

fn point2(file: &StepFile, v: &StepValue, s: &Scales) -> Option<[f64; 2]> {
    let c = coordinates(file.deref(v)?.attr(0), s.length)?;
    Some([*c.first()?, *c.get(1)?])
}

fn point3(file: &StepFile, v: &StepValue, s: &Scales) -> Option<[f64; 3]> {
    let c = coordinates(file.deref(v)?.attr(0), s.length)?;
    Some([*c.first()?, *c.get(1)?, c.get(2).copied().unwrap_or(0.0)])
}

// IFC sampling policy, not a property of the circular curve itself.
pub(crate) const CIRCLE_SIDES: u16 = crate::geometry::CIRCLE_SIDES as u16;

struct CurveReader<const N: usize> {
    point: fn(&[f64]) -> Option<[f64; N]>,
    plane: fn(&StepFile, &StepValue, &Scales) -> CurvePlane<N>,
    arc: fn([f64; N], [f64; N], [f64; N], u16) -> Vec<[f64; N]>,
    line: fn([f64; N], &[f64], f64) -> Option<ParametricLine<N>>,
}

const PLANAR: CurveReader<2> = CurveReader {
    point: |c| Some([*c.first()?, *c.get(1)?]),
    plane: |file, v, s| {
        let p = file.deref(v);
        let origin = p.and_then(|p| point2(file, p.attr(0), s)).unwrap_or([0.0; 2]);
        let reference = p.and_then(|p| file.deref(p.attr(if p.name == "IFCAXIS2PLACEMENT3D" { 2 } else { 1 })));
        let dir = reference
            .and_then(|d| coordinates(d.attr(0), 1.0))
            .map(|c| [c.first().copied().unwrap_or(1.0), c.get(1).copied().unwrap_or(0.0)])
            .unwrap_or([1.0, 0.0]);
        CurvePlane::planar(origin, dir)
    },
    arc: geometry::arc_through,
    line: |origin, c, magnitude| ParametricLine::planar(origin, [*c.first()?, *c.get(1)?], magnitude),
};

const SPATIAL: CurveReader<3> = CurveReader {
    point: |c| Some([*c.first()?, *c.get(1)?, c.get(2).copied().unwrap_or(0.0)]),
    plane: |file, v, s| {
        let p = file.deref(v);
        let origin = p.and_then(|p| point3(file, p.attr(0), s)).unwrap_or([0.0; 3]);
        let direction = |attr| {
            let c = coordinates(file.deref(p?.attr(attr))?.attr(0), 1.0)?;
            Some([*c.first()?, c.get(1).copied().unwrap_or(0.0), c.get(2).copied().unwrap_or(0.0)])
        };
        let (normal, reference) =
            if p.is_some_and(|p| p.name == "IFCAXIS2PLACEMENT3D") { (direction(1), direction(2)) } else { (None, direction(1)) };
        CurvePlane::spatial(origin, normal, reference)
    },
    arc: geometry::spatial_arc_through,
    line: |origin, c, magnitude| {
        ParametricLine::spatial(origin, [*c.first()?, c.get(1).copied().unwrap_or(0.0), c.get(2).copied().unwrap_or(0.0)], magnitude)
    },
};

/// A planar profile, with any duplicate closing vertex removed.
pub(crate) fn curve_points(file: &StepFile, s: &Scales, curve: &StepEntity) -> Option<Vec<[f64; 2]>> {
    let mut budget = CurveBudget { left: MAX_CURVE_WORK, watch: s.watch };
    geometry::open_ring(PLANAR.read(file, s, curve, 0, &mut budget)?)
}

/// A spatial sweep path; its endpoints are retained, even for closed paths.
pub(crate) fn path_points(file: &StepFile, s: &Scales, curve: &StepEntity) -> Option<Vec<[f64; 3]>> {
    let mut budget = CurveBudget { left: MAX_CURVE_WORK, watch: s.watch };
    let points = SPATIAL.read(file, s, curve, 0, &mut budget)?;
    (points.len() >= 2).then_some(points)
}

impl<const N: usize> CurveReader<N> {
    fn read(&self, file: &StepFile, s: &Scales, curve: &StepEntity, depth: u32, budget: &mut CurveBudget) -> Option<Vec<[f64; N]>> {
        budget.spend(1)?;
        if depth > 6 {
            return None;
        }
        let point = |v: &StepValue| (self.point)(&coordinates(file.deref(v)?.attr(0), s.length)?);
        match curve.name.as_str() {
            "IFCPOLYLINE" => {
                let list = curve.attr(0).as_list()?;
                budget.spend(list.len())?;
                list.iter()
                    .map(|p| {
                        budget.spend(1)?;
                        point(p)
                    })
                    .collect()
            }
            "IFCINDEXEDPOLYCURVE" => {
                let list = file.deref(curve.attr(0))?.attr(0).as_list()?;
                budget.spend(list.len())?;
                let all = list.iter().map(|v| (self.point)(&coordinates(v, s.length)?)).collect::<Option<Vec<_>>>()?;
                let Some(segments) = curve.attr(1).as_list() else { return Some(all) };
                let mut out = Vec::new();
                for segment in segments {
                    budget.spend(1)?;
                    let StepValue::Typed(kind, indices) = segment else { return None };
                    let indices = indices.as_list()?;
                    budget.spend(indices.len())?;
                    let picked = indices
                        .iter()
                        .map(|i| {
                            let at = i.as_f64()?;
                            if at < 1.0 || at.fract() != 0.0 {
                                return None;
                            }
                            all.get((at as usize).checked_sub(1)?).copied()
                        })
                        .collect::<Option<Vec<_>>>()?;
                    let piece = match (kind.as_str(), picked.as_slice()) {
                        ("IFCARCINDEX", [a, b, c]) => (self.arc)(*a, *b, *c, CIRCLE_SIDES),
                        ("IFCLINEINDEX", [_, _, ..]) => picked,
                        _ => return None,
                    };
                    budget.spend(piece.len())?;
                    geometry::append_piece(&mut out, piece);
                }
                Some(out)
            }
            "IFCCOMPOSITECURVE" => {
                let mut out = Vec::new();
                for segment in curve.attr(0).as_list()? {
                    let segment = file.deref(segment)?;
                    let mut piece = self.read(file, s, file.deref(segment.attr(2))?, depth + 1, budget)?;
                    if segment.attr(1).as_enum() == Some("F") {
                        piece.reverse();
                    }
                    budget.spend(piece.len())?;
                    geometry::append_piece(&mut out, piece);
                }
                Some(out)
            }
            "IFCTRIMMEDCURVE" => {
                let basis = file.deref(curve.attr(0))?;
                let trim = |v: &StepValue| {
                    let mut found = (None, None);
                    for item in v.as_list().unwrap_or(&[]) {
                        match item {
                            StepValue::Typed(_, inner) => found.0 = inner.as_f64(),
                            other => found.1 = point(other),
                        }
                    }
                    found
                };
                let (start, end) = (trim(curve.attr(1)), trim(curve.attr(2)));
                match basis.name.as_str() {
                    "IFCCIRCLE" => {
                        let plane = (self.plane)(file, basis.attr(0), s);
                        let radius = basis.attr(1).as_f64()? * s.length;
                        let angle = |(parameter, p): (Option<f64>, Option<[f64; N]>)| plane.trim_angle(parameter.map(|u| u * s.angle), p);
                        Some(plane.arc(radius, angle(start)?, angle(end)?, curve.attr(3).as_enum() != Some("F"), CIRCLE_SIDES))
                    }
                    "IFCLINE" => {
                        let origin = point(basis.attr(0))?;
                        let vector = file.deref(basis.attr(1))?;
                        let dir = coordinates(file.deref(vector.attr(0))?.attr(0), 1.0)?;
                        let line = (self.line)(origin, &dir, vector.attr(1).as_f64().unwrap_or(1.0) * s.length)?;
                        let at = |(parameter, p): (Option<f64>, Option<[f64; N]>)| p.or_else(|| parameter.map(|u| line.at(u)));
                        Some(vec![at(start)?, at(end)?])
                    }
                    _ => None,
                }
            }
            "IFCCIRCLE" => Some((self.plane)(file, curve.attr(0), s).circle(curve.attr(1).as_f64()? * s.length, CIRCLE_SIDES)),
            _ => None,
        }
    }
}

/// The faces of a face-based item, or `None` when it is not one this reader
/// knows. `approximate` is set when curved faces or edges were flattened.
pub(crate) fn faces(file: &StepFile, s: &Scales, item: &StepEntity, approximate: &mut bool) -> Option<Vec<Face>> {
    let mut out = Vec::new();
    match item.name.as_str() {
        "IFCFACETEDBREP" | "IFCADVANCEDBREP" => shell(file, s, file.deref(item.attr(0))?, approximate, &mut out)?,
        "IFCFACETEDBREPWITHVOIDS" | "IFCADVANCEDBREPWITHVOIDS" => {
            shell(file, s, file.deref(item.attr(0))?, approximate, &mut out)?;
            for void in item.attr(1).as_list().unwrap_or(&[]) {
                shell(file, s, file.deref(void)?, approximate, &mut out)?;
            }
        }
        "IFCFACEBASEDSURFACEMODEL" | "IFCSHELLBASEDSURFACEMODEL" => {
            for set in item.attr(0).as_list()? {
                shell(file, s, file.deref(set)?, approximate, &mut out)?;
            }
        }
        "IFCPOLYGONALFACESET" => {
            let all: Vec<[f64; 3]> = file
                .deref(item.attr(0))?
                .attr(0)
                .as_list()?
                .iter()
                .map(|c| coordinates(c, s.length).and_then(|c| Some([*c.first()?, *c.get(1)?, *c.get(2)?])))
                .collect::<Option<_>>()?;
            // PnIndex, when given, stands between the faces and the points.
            let remap: Option<Vec<usize>> = item.attr(3).as_list().map(|l| l.iter().filter_map(|i| i.as_f64().map(|x| x as usize)).collect());
            let ring = |indices: &StepValue| -> Option<Vec<[f64; 3]>> {
                indices
                    .as_list()?
                    .iter()
                    .map(|i| {
                        let mut index = i.as_f64()? as usize;
                        if let Some(map) = &remap {
                            index = *map.get(index.checked_sub(1)?)?;
                        }
                        all.get(index.checked_sub(1)?).copied()
                    })
                    .collect()
            };
            for face in item.attr(2).as_list()? {
                let face = file.deref(face)?;
                let holes = match face.name.as_str() {
                    "IFCINDEXEDPOLYGONALFACEWITHVOIDS" => face.attr(1).as_list().unwrap_or(&[]).iter().map(&ring).collect::<Option<_>>()?,
                    _ => Vec::new(),
                };
                out.push(Face { outer: ring(face.attr(0))?, holes, shell: 0, open: item.attr(1).as_enum() == Some("F") });
            }
        }
        _ => return None,
    }
    Some(out)
}

/// The faces of a connected face set or shell, as the next shell of their item.
fn shell(file: &StepFile, s: &Scales, set: &StepEntity, approximate: &mut bool, out: &mut Vec<Face>) -> Option<()> {
    let shell = out.last().map_or(0, |face| face.shell + 1);
    for face in set.attr(0).as_list()? {
        let face = file.deref(face)?;
        // An advanced face lies on a surface; only a plane is truly flat.
        if face.name == "IFCADVANCEDFACE" && file.deref(face.attr(1)).is_some_and(|sf| sf.name != "IFCPLANE") {
            *approximate = true;
        }
        let mut outer = None;
        let mut holes = Vec::new();
        for bound in face.attr(0).as_list()? {
            let bound = file.deref(bound)?;
            let mut ring = loop_points(file, s, file.deref(bound.attr(0))?, approximate)?;
            if bound.attr(1).as_enum() == Some("F") {
                ring.reverse();
            }
            if ring.len() < 3 {
                continue;
            }
            if bound.name == "IFCFACEOUTERBOUND" && outer.is_none() {
                outer = Some(ring);
            } else {
                holes.push(ring);
            }
        }
        // Without a marked outer bound the first one is it.
        let outer = match outer {
            Some(ring) => ring,
            None if !holes.is_empty() => holes.remove(0),
            None => continue,
        };
        out.push(Face { outer, holes, shell, open: set.name != "IFCCLOSEDSHELL" });
    }
    Some(())
}

/// The corner points of a face bound's loop.
fn loop_points(file: &StepFile, s: &Scales, bound: &StepEntity, approximate: &mut bool) -> Option<Vec<[f64; 3]>> {
    match bound.name.as_str() {
        "IFCPOLYLOOP" => bound.attr(0).as_list()?.iter().map(|p| point3(file, p, s)).collect(),
        "IFCEDGELOOP" => {
            let mut ring: Vec<[f64; 3]> = Vec::new();
            for oriented in bound.attr(0).as_list()? {
                let oriented = file.deref(oriented)?;
                let edge = file.deref(oriented.attr(2))?;
                let vertex = |v: &StepValue| point3(file, file.deref(v)?.attr(0), s);
                let (start, end) = (vertex(edge.attr(0))?, vertex(edge.attr(1))?);
                // A polyline edge carries its own points; any other curve is
                // taken as the chord between its ends.
                let mut points = match file.deref(edge.attr(2)) {
                    Some(curve) if curve.name == "IFCPOLYLINE" => {
                        let mut points = curve.attr(0).as_list()?.iter().map(|p| point3(file, p, s)).collect::<Option<Vec<_>>>()?;
                        if edge.attr(3).as_enum() == Some("F") {
                            points.reverse();
                        }

                        points
                    }
                    Some(curve) if curve.name == "IFCLINE" => vec![start, end],
                    _ => {
                        *approximate = true;
                        vec![start, end]
                    }
                };
                if oriented.attr(3).as_enum() == Some("F") {
                    points.reverse();
                }
                // Each edge ends where the next begins.
                points.pop();
                ring.extend(points);
            }
            Some(ring)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_indexed_segments_do_not_become_lines() {
        for segment in ["IFCUNKNOWNINDEX((1,2,3))", "IFCARCINDEX((1,2))", "IFCLINEINDEX((1,2.5,3))"] {
            let file = crate::step::parse(&format!(
                "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
                 #1=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(1.,0.,0.),(1.,1.,0.)));\n\
                 #2=IFCINDEXEDPOLYCURVE(#1,({segment}),.F.);\nENDSEC;\nEND-ISO-10303-21;"
            ))
            .unwrap();
            let scales = Scales { length: 1.0, angle: 1.0, watch: &crate::watch::Unwatched };
            let curve = file.get(2).unwrap();
            assert!(curve_points(&file, &scales, curve).is_none());
            assert!(path_points(&file, &scales, curve).is_none());
        }
    }

    #[test]
    fn shared_composite_children_have_a_total_budget_and_inner_cancellation() {
        let file = crate::step::parse(
            "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
            #1=IFCCARTESIANPOINT((0.,0.,0.));\n#2=IFCCARTESIANPOINT((1.,0.,0.));\n\
            #3=IFCPOLYLINE((#1,#2));\n#4=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#3);\n\
            #5=IFCCOMPOSITECURVE((#4,#4,#4,#4),.F.);\nENDSEC;\nEND-ISO-10303-21;",
        )
        .unwrap();
        let scales = Scales { length: 1.0, angle: 1.0, watch: &crate::watch::Unwatched };
        for path in [false, true] {
            let read = |budget: &mut CurveBudget| {
                if path {
                    SPATIAL.read(&file, &scales, file.get(5).unwrap(), 0, budget).map(|points| points.len())
                } else {
                    PLANAR.read(&file, &scales, file.get(5).unwrap(), 0, budget).map(|points| points.len())
                }
            };
            assert!(read(&mut CurveBudget { left: 100, watch: scales.watch }).is_some());
            assert!(read(&mut CurveBudget { left: 12, watch: scales.watch }).is_none());
            struct Stop(std::sync::atomic::AtomicUsize);
            impl crate::watch::Watch for Stop {
                fn cancelled(&self) -> bool {
                    self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 2
                }
                fn progress(&self, _: &'static str, _: usize, _: usize) {}
            }
            let stop = Stop(0.into());
            assert!(read(&mut CurveBudget { left: 100, watch: &stop }).is_none());
            assert_eq!(stop.0.load(std::sync::atomic::Ordering::Relaxed), 3);
        }
    }
}
