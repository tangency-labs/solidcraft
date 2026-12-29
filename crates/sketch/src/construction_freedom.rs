//! Which freedoms of a sketch move its drawing, and which move construction geometry only
//! (#28954). A drawing that is fully placed can still count freedoms: a construction line drawn
//! as an aid whose far end nobody placed.

use crate::solver::{Analysis, Hold, SolveReport, solve_with};
use crate::{CurveKind, Sketch};

/// The sketch's construction geometry, by index ([`Sketch::construction_parts`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConstructionParts {
    pub curves: Vec<bool>,
    pub points: Vec<bool>,
}

impl ConstructionParts {
    pub fn curve(&self, i: usize) -> bool {
        self.curves.get(i).copied().unwrap_or(false)
    }
    pub fn point(&self, i: usize) -> bool {
        self.points.get(i).copied().unwrap_or(false)
    }
}

impl Sketch {
    /// The construction curves (centerlines and infinite lines too) and the points that only
    /// they use. A spline's tangent handles and control polygon and the source of an offset are
    /// left out: they shape the drawing. So is a point on its own, which a hole can be placed on.
    pub fn construction_parts(&self) -> ConstructionParts {
        let sources: std::collections::HashSet<&str> = self
            .offsets
            .iter()
            .flat_map(|o| &o.sources)
            .chain(self.freeform_chain_offsets.iter().flat_map(|o| &o.sources))
            .map(|(id, _)| id.as_str())
            .chain(self.freeform_offsets.iter().map(|o| o.source.as_str()))
            .collect();
        let curves: Vec<bool> = self
            .curves
            .iter()
            .map(|c| (c.construction || c.centerline || c.infinite) && c.spline_guide_owner().is_none() && !sources.contains(c.id.as_str()))
            .collect();
        let mut points = vec![false; self.points.len()];
        for construction in [true, false] {
            for (c, _) in self.curves.iter().zip(&curves).filter(|(_, is)| **is == construction) {
                for p in c.kind.point_ids() {
                    if let Some(slot) = points.get_mut(p) {
                        *slot = construction;
                    }
                }
            }
        }
        ConstructionParts { curves, points }
    }
}

/// The freedoms left to show ([`SolveReport::shown_dof`]) without those that move construction
/// geometry only. `report` is the solve of `sk` as it stands. With everything else held in place,
/// the freedoms the constraints still leave are those of the construction geometry alone; the
/// rest move the drawing, also where construction geometry carries it.
pub fn drawing_dof(sk: &Sketch, report: &SolveReport) -> usize {
    let shown = report.shown_dof();
    if report.dof == 0 || !report.ok() {
        return shown;
    }
    let parts = sk.construction_parts();
    if !parts.curves.contains(&true) {
        return shown;
    }
    let hold = Hold {
        points: (0..sk.points.len()).filter(|&i| !parts.point(i)).collect(),
        radii: (0..sk.curves.len())
            .filter(|&i| !parts.curve(i) && sk.curves.get(i).is_some_and(|c| matches!(c.kind, CurveKind::Circle { .. } | CurveKind::Ellipse { .. })))
            .collect(),
    };
    let alone = solve_with(&mut sk.clone(), &hold, None, Analysis::Freedom, None);
    if !alone.ok() {
        return shown;
    }
    // An infinite line's points sliding along it are construction freedoms on both sides.
    let wires = report.wires.as_ref().map_or(0, |w| w.dof);
    report.dof.saturating_sub(alone.dof).saturating_add(wires).min(shown)
}
