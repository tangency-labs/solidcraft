//! IGES 5.3 export: each body's solids as manifold solid B-reps (186, with their voids), its
//! sheets as open shells (514 form 2) and its closed surfaces as closed shells (514 form 1),
//! written by scx's IGES writer ([`scx_iges::write_bodies`]), whose geometry is the STEP writer's,
//! exact. Body names, body colours and face colours are written.

use crate::{ExportBody, KernelError, Result, StepHeader};

/// [`iges_export_bodies`] with the curves of sketches beside the bodies.
///
/// # Errors
/// As [`iges_export_bodies`]; the unported refusal for any curve: scx's IGES writer writes bodies
/// alone (scx PF10918).
pub fn iges_export_bodies_with_curves(bodies: &[ExportBody], curves: &[crate::CurveSet], header: &StepHeader) -> Result<String> {
    crate::step_out::no_curves(curves, "an IGES file")?;
    iges_export_bodies(bodies, header)
}

/// IGES text (5.3, millimetres) for bodies.
pub fn iges_export_bodies(bodies: &[ExportBody], header: &StepHeader) -> Result<String> {
    let mut prepared = Vec::with_capacity(bodies.len());
    for eb in bodies {
        eb.body.require_brep("IGES export")?;
        let (colour, faces) = crate::step_out::export_colours(eb, "IGES export")?;
        prepared.push((eb.body.scx()?, colour, faces));
    }
    let list: Vec<scx_iges::Body> = bodies
        .iter()
        .zip(&prepared)
        .map(|(eb, (b, colour, faces))| scx_iges::Body { name: &eb.name, body: b, colour: colour.as_ref(), faces })
        .collect();
    let file_name = scx_p21::FileName {
        name: header.file_name.clone(),
        time_stamp: header.time_stamp.clone(),
        author: vec![header.author.clone()],
        organization: vec![header.organization.clone()],
        preprocessor_version: "SolidCraft".into(),
        originating_system: "SolidCraft".into(),
        ..scx_p21::FileName::default()
    };
    let opts = scx_iges::WriteOptions::default().with_file_name(file_name);
    let written = crate::scx::with_cx(|cx| scx_iges::write_bodies(&list, &opts, cx)).map_err(|e| match e {
        scx_iges::IgesError::Nothing => KernelError::Invalid("nothing to export".into()),
        e => KernelError::Failed(format!("IGES export: {e}")),
    })?;
    // A sampled or deferred body is written as built, and the file says so (scx's Provenance).
    let (text, provenance) = written.into_parts();
    crate::validation::note_export_provenance(provenance.lines());
    Ok(text)
}
