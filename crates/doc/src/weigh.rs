//! What bodies weigh together: which of them count, and by how much. The Center of Mass command
//! and the construction geometry placed by the mass both read it here, so the two agree.

use cad_values::Vec3;
use solidcraft_kernel as kernel;

use crate::eval::{append_warning, joined_into};
use crate::{BodyName, DocError, Document, Feature, ModelBody, ModelState, Result};

/// What one body adds to a centre of mass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weight {
    /// mm³
    pub volume: f64,
    /// g/cm³
    pub density: f64,
    /// The body's own centre of mass.
    pub centroid: Vec3,
}

/// Why a body adds nothing to a centre of mass.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoWeight {
    /// A surface body, or a mesh that does not close.
    #[error("it encloses no volume")]
    Open,
    /// Include in Mass is off for it ([`Document::adds_mass`]).
    #[error("it is left out of the mass (body.mass)")]
    LeftOut,
    #[error("its measure is not finite")]
    NotFinite,
    #[error("{0}")]
    Unmeasured(String),
}

/// Which measure of a body to weigh it by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measured {
    /// One already worked out for the body, where there is one: enough for a figure to read.
    Kept,
    /// The body's own integration. A measure kept for a placed copy can be its definition's,
    /// moved, which differs in the last digits, and a step of the timeline must not depend on
    /// what was measured before it was evaluated.
    Own,
}

/// What `b` weighs, by its exact volume and the density of its material, or why it does not
/// count. `definitions` is the model `b` is a body of, or the one it is a placed copy from.
pub fn weigh(doc: &Document, definitions: &ModelState, b: &ModelBody, measured: Measured) -> std::result::Result<Weight, NoWeight> {
    if !b.is_closed() {
        return Err(NoWeight::Open);
    }
    if !doc.adds_mass(b.definition_name()) {
        return Err(NoWeight::LeftOut);
    }
    #[cfg(test)]
    crate::eval::cost_tests::count(|c| c.weighed += 1);
    // Volume and centre alone: the topology counts a full measure adds are not wanted here,
    // and on curved faces counting them can take as long as the integration (#24991).
    // A perforated sheet's holes are not in its B-rep: they are taken off what it measures.
    let perforated = definitions.surface_sheets.iter().any(|sheet| sheet.body == b.definition_name() && !sheet.perforations.is_empty());
    let mass = if perforated {
        measure_body(b, Some(definitions), measured).map(|m| (m.volume, m.centroid)).map_err(|e| e.to_string())
    } else if measured == Measured::Kept && b.has_cached_measure() {
        b.measure().map(|m| (m.volume, m.centroid)).map_err(|e| e.to_string())
    } else {
        kernel::measure_mass(&b.body).map(|m| (m.volume, m.centroid)).map_err(|e| e.to_string())
    };
    match mass {
        Ok((volume, centroid)) if volume.is_finite() && centroid.is_finite() => {
            Ok(Weight { volume, density: doc.density(b.definition_name()), centroid })
        }
        Ok(_) => Err(NoWeight::NotFinite),
        Err(e) => Err(NoWeight::Unmeasured(e)),
    }
}

/// The centre of mass of bodies weighed together, or `None` where they weigh nothing.
pub fn center(weights: &[Weight]) -> Option<Vec3> {
    let parts: Vec<_> = weights.iter().map(|w| (w.volume, w.density, w.centroid)).collect();
    cad_geom::mass::weighted_center(&parts)
}

/// `b`'s full measure, a sheet's with the holes of its perforation fields (#732), which its body
/// does not have, taken off. `definitions` as for [`weigh`].
pub fn measure_body(b: &ModelBody, definitions: Option<&ModelState>, measured: Measured) -> Result<kernel::BodyMeasure> {
    let mut m = match measured {
        Measured::Kept => b.measure()?,
        Measured::Own => kernel::measure(&b.body)?,
    };
    if let Some(state) = definitions
        && let Some(sheet) = state.surface_sheets.iter().find(|sheet| sheet.body == b.definition_name() && !sheet.perforations.is_empty())
    {
        let definition = state.body(b.definition_name()).ok_or_else(|| DocError::Invalid(format!("missing sheet body `{}`", sheet.body)))?;
        // A body transfer moves the geometry and sheet metadata together. Apply only
        // the placement relative to the current definition, so holes move once.
        let inverse = crate::mat_inverse(&definition.source_transform)
            .ok_or_else(|| DocError::Invalid(format!("invalid sheet placement for `{}`", sheet.body)))?;
        let placement = crate::mat_mul(&b.source_transform, &inverse);
        sheet.correct_perforation_properties(&mut m, &placement)?;
    }
    Ok(m)
}

/// The bodies a step of the timeline weighs, as they are at that step.
pub(crate) struct Weighed {
    /// The bodies that count, by the names of their definitions.
    pub bodies: Vec<String>,
    pub weights: Vec<Weight>,
}

impl Weighed {
    /// The bodies `names` of step `f`, which starts from the model `st`, each where `placed` (the
    /// same model as the step's component sees it) has it. A body an earlier Combine joined into
    /// another is that body now, as it is for a boolean's target (#17807), and the step says so.
    /// One that has no volume or cannot be measured is left out with a warning, and one left out
    /// of the mass without. A body that is not there, or nothing left to weigh, is an error with
    /// the reason: the step never falls back to the origin or to the other bodies alone.
    pub fn at_step(
        doc: &Document,
        f: &Feature,
        st: &ModelState,
        placed: &ModelState,
        names: &[BodyName],
        warning: &mut Option<String>,
    ) -> Result<Self> {
        let mut found: Vec<&ModelBody> = Vec::new();
        for BodyName(name) in names {
            let b = match placed.body(name) {
                Some(b) => b,
                None => {
                    let joined = joined_into(doc, st, f, name).and_then(|base| placed.body(base)).ok_or_else(|| {
                        DocError::Invalid(format!(
                            "`{name}` is not among the bodies at this step (it was deleted, or is made later in the timeline): edit the step and choose its bodies again"
                        ))
                    })?;
                    append_warning(warning, format!("`{name}` is part of `{}` now", joined.name));
                    joined
                }
            };
            if !found.iter().any(|x| x.name == b.name) {
                found.push(b);
            }
        }
        let mut out = Weighed { bodies: Vec::new(), weights: Vec::new() };
        let (mut skipped, mut left_out) = (Vec::new(), Vec::new());
        for b in found {
            match weigh(doc, st, b, Measured::Own) {
                Ok(w) => {
                    out.weights.push(w);
                    let own = b.definition_name();
                    if !out.bodies.iter().any(|x| x == own) {
                        out.bodies.push(own.to_string());
                    }
                }
                // Stopped, not measured: nothing is known about the body.
                Err(NoWeight::Unmeasured(e)) if kernel::watch::cancelled() => return Err(DocError::Invalid(e)),
                Err(NoWeight::LeftOut) => left_out.push(format!("Include in Mass is off for `{}`", b.name)),
                Err(why) => skipped.push(format!("`{}` is not weighed: {why}", b.name)),
            }
        }
        if out.weights.is_empty() {
            skipped.append(&mut left_out);
            let why = if skipped.is_empty() { "no bodies are chosen".to_string() } else { skipped.join("; ") };
            return Err(DocError::Invalid(format!("there is no mass to find a center of: {why}")));
        }
        for note in skipped {
            append_warning(warning, note);
        }
        Ok(out)
    }

    pub fn center(&self) -> Result<Vec3> {
        center(&self.weights).ok_or_else(|| DocError::Invalid("the center of mass of these bodies is not finite".into()))
    }
}
