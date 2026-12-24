//! Bend notes (RFC 0025, §4.6): a sheet-metal bend's note, `B1 UP 90° R1`, shown in the model at
//! the bend. A note is driven: its text is read from the bend every time it is shown, never saved,
//! so it can't disagree with the part. The record keeps only where it shows: the bend's face by
//! persistent name (so it follows its bend through edits), the annotation plane it lies on, and
//! the label's offset from the bend.
//!
//! When the face is gone the note is kept and reads lost (✕) where it last stood (§5.1).

use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_feature_sheet_metal::flat::{plane_along_axis, round_axis, same_axis};
use solidcraft_geom::PlaneGeom;

use crate::Document;
use crate::eval::{Model, ModelState};
use crate::format::MAX_REAL;
use crate::ids::ObjectId;
use crate::model_ref::{ModelFace, Status};
use crate::sheet::FoldedBend;

/// Bend notes a design may hold.
pub const MAX_BEND_NOTES: usize = 1000;

/// A bend note lies on an annotation plane seen along its bend: one whose normal is within this
/// many degrees of the bend's axis, so the bend shows there as its arc (RFC 0025 §4.6).
pub const PLANE_ALONG_BEND_DEG: f64 = 15.0;

/// Where a bend's note shows. Its text is the bend's own ([`Document::bend_note_shown`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BendNote {
    #[serde(deserialize_with = "crate::notes::read_numbered_note_id")]
    pub id: ObjectId,
    /// The component it belongs to (0 = the design's root).
    #[serde(default, skip_serializing_if = "is_root")]
    pub component: u64,
    /// The bend's inner face, by its persistent name.
    pub face: ModelFace,
    /// The annotation plane it lies on, one of its component's, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane: Option<u64>,
    /// The label's offset from the bend (mm, design frame); none: the default place, a fixed
    /// distance on screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    /// Hidden notes are kept but not drawn.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

fn is_root(component: &u64) -> bool {
    *component == 0
}

/// Whether `at` is a usable offset: finite and within the format's range.
pub fn offset_is_valid(at: Vec3) -> bool {
    [at.x, at.y, at.z].iter().all(|v| v.is_finite() && v.abs() <= MAX_REAL)
}

/// A bend note as the model has it now.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownBendNote {
    /// The bend's note, read from the bend: `B1 UP 90° R1`, its radius in the design's length unit
    /// (no unit written, as a flat pattern's note reads it in its drawing's unit).
    pub text: String,
    /// Where it points: the middle of the bend on its face (design coordinates).
    pub anchor: Vec3,
    /// A point of the bend's axis and its unit direction.
    pub axis: (Vec3, Vec3),
}

impl Document {
    /// The bend note `note` shows on `model` (this design's): its bend found by its face's name,
    /// with the bend's own text, as its sheet's rule reads the angle. A face no longer there, or no
    /// longer round a bend of its sheet, reads lost.
    pub fn bend_note_shown(&self, model: &Model, note: &BendNote) -> std::result::Result<ShownBendNote, Status> {
        if !note.face.path.is_empty() {
            return Err(Status::Unmeasurable("a bend note on a placed component isn't shown yet".into()));
        }
        let state = model.state();
        let sheet = noted_sheet(&state, note)?;
        let bends = self.placed_bends(&state, sheet).map_err(|e| Status::Failed(e.to_string()))?;
        let (bend, radius) = self.noted_bend(model, &state, sheet, note, &bends)?;
        // The bend's middle, moved across the sheet onto the named face.
        let anchor = round_axis(bend.at, bend.axis, radius).unwrap_or(bend.at);
        let (scale, digits) = note_scale(&self.units);
        Ok(ShownBendNote { text: self.bend_text(sheet, &bend.info, scale, digits), anchor, axis: bend.axis })
    }

    /// The text of each bend of sheet-metal body `body` (the design's own) that one of its shown
    /// bend notes is on, by the bend's number, in that order: what a flat pattern view of `body`
    /// writes along its bend lines. The radius is in `units`, a drawing's length unit, as the flat
    /// DXF writes it: to 3 decimals, 4 in inches. A body with no notes is not folded to find out.
    pub fn flat_bend_notes(&self, model: &Model, body: &str, units: &str) -> Vec<(usize, String)> {
        let notes: Vec<&BendNote> = self.bend_notes.iter().filter(|n| !n.hidden && n.face.path.is_empty() && n.face.body == body).collect();
        let Some(first) = notes.first() else { return Vec::new() };
        let state = model.state();
        let Ok(sheet) = noted_sheet(&state, first) else { return Vec::new() };
        let Ok(bends) = self.placed_bends(&state, sheet) else { return Vec::new() };
        let (scale, digits) = note_scale(units);
        let mut texts: Vec<(usize, String)> = notes
            .iter()
            .filter_map(|note| self.noted_bend(model, &state, sheet, note, &bends).ok())
            .map(|(bend, _)| (bend.info.index, self.bend_text(sheet, &bend.info, scale, digits)))
            .collect();
        texts.sort_by_key(|(index, _)| *index);
        texts.dedup_by_key(|(index, _)| *index);
        texts
    }

    /// The one of `sheet`'s `bends` that `note`'s face lies round, and the face's radius. Flanges on
    /// stretches of one edge bend round one axis: there it is the bend the sheet made the face for,
    /// and ambiguous where the sheet can't tell which that is.
    fn noted_bend<'a>(
        &self,
        model: &Model,
        state: &ModelState,
        sheet: &crate::SurfaceSheet,
        note: &BendNote,
        bends: &'a [FoldedBend],
    ) -> std::result::Result<(&'a FoldedBend, f64), Status> {
        let cylinder = self.face_cylinder(model, &note.face)?;
        let tol = 1e-4 * cylinder.radius.max(1.0);
        let round: Vec<&FoldedBend> = bends.iter().filter(|b| same_axis(b.axis, (cylinder.origin, cylinder.axis), tol)).collect();
        let own = || {
            let joint = sheet.bend_joint_for_face(&note.face.name, state.body(&sheet.body)?)?;
            round.iter().find(|b| b.info.index.checked_sub(1).and_then(|i| sheet.bends.get(i)).is_some_and(|line| line.joint == joint)).copied()
        };
        let bend = match round.as_slice() {
            [] => return Err(Status::lost(format!("face `{}` is no longer round a bend", note.face.name))),
            [bend] => *bend,
            _ => own().ok_or_else(|| Status::Ambiguous(Vec::new()))?,
        };
        Ok((bend, cylinder.radius))
    }

    /// `sheet`'s bends where the design shows its body: the sheet folds in its body's own frame,
    /// and a part moved or turned in an assembly shows them where its component is placed.
    fn placed_bends(&self, state: &ModelState, sheet: &crate::SurfaceSheet) -> crate::Result<Vec<FoldedBend>> {
        let mut bends = sheet.folded_bends()?;
        let Some(body) = state.body(&sheet.body) else { return Ok(bends) };
        let frame = self.body_frame_at(body, &[])?;
        for bend in &mut bends {
            bend.at = crate::apply_point(&frame, bend.at);
            bend.axis = (crate::apply_point(&frame, bend.axis.0), crate::apply_vector(&frame, bend.axis.1));
        }
        Ok(bends)
    }

    /// Bend `info`'s note, its angle as `sheet`'s rule reads it and its radius times `scale` (units
    /// per mm) to at most `digits` decimals: `B1 UP 90° R1`.
    fn bend_text(&self, sheet: &crate::SurfaceSheet, info: &crate::sheet::BendInfo, scale: f64, digits: usize) -> String {
        let display = crate::sheet::AngleDisplay::parse(&self.sheet_rule(Some(&sheet.rule)).angle_display).unwrap_or_default();
        info.note(display, scale, digits)
    }

    /// The inner face of each bend of sheet-metal body `body` (the design's own), by persistent
    /// name, in the bend table's order, with the direction of its axis: what Bend Notes adds a
    /// note on. A bend whose face has no name is left out.
    pub fn bend_faces(&self, model: &Model, body: &str) -> crate::Result<Vec<(ModelFace, Vec3)>> {
        let state = model.state();
        let sheet =
            state.surface_sheets.iter().find(|s| s.body == body).ok_or_else(|| crate::DocError::Invalid(crate::sheet::not_sheet_metal(body)))?;
        let mut faces = Vec::new();
        for bend in self.placed_bends(&state, sheet)? {
            let Some(inner) = round_axis(bend.at, bend.axis, bend.info.radius) else { continue };
            let pick = crate::drawing::dimension::EdgePick::Point(inner);
            if let Ok(face) = self.face_reference(model, &pick, &[])
                && face.body == body
                && !faces.iter().any(|(f, _)| *f == face)
            {
                faces.push((face, bend.axis.1));
            }
        }
        Ok(faces)
    }

    /// The annotation plane of `component` a note on a bend whose axis runs `way` lies on: the
    /// first whose normal is along the axis within [`PLANE_ALONG_BEND_DEG`]. None: no plane sees
    /// the bend so, and the note faces the screen.
    pub fn bend_note_plane(&self, model: &Model, component: u64, way: Vec3) -> Option<u64> {
        let planes: Vec<_> = self.annotations.planes.iter().filter(|p| p.component == component).collect();
        if planes.is_empty() {
            return None;
        }
        let state = model.state();
        let vals = self.param_values().0;
        planes
            .into_iter()
            .find(|p| self.annotation_plane_frame(&vals, &state, p).is_ok_and(|f| plane_along_axis(f.normal(), way, PLANE_ALONG_BEND_DEG)))
            .map(|p| p.id)
    }
}

/// Units per mm and the decimals a bend note's radius is written with in length unit `units`: 4 in
/// inches, as the flat DXF writes it, 3 in every other unit.
fn note_scale(units: &str) -> (f64, usize) {
    let (scale, _) = crate::display_units::unit_scale(units);
    (scale, if scale == crate::display_units::unit_scale("in").0 { 4 } else { 3 })
}

/// The sheet-metal body of `state` that `note`'s face is on.
fn noted_sheet<'a>(state: &'a ModelState, note: &BendNote) -> std::result::Result<&'a crate::SurfaceSheet, Status> {
    let sheet = state.surface_sheets.iter().find(|s| s.body == note.face.body);
    sheet.ok_or_else(|| Status::lost(format!("`{}` is no longer sheet metal", note.face.body)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u64) -> BendNote {
        BendNote {
            id: ObjectId::numbered(id),
            component: 0,
            face: ModelFace { body: "Sheet1".into(), origin_feature: 3, name: "f3:bend1:in".into(), path: Vec::new() },
            plane: None,
            at: None,
            hidden: false,
        }
    }

    #[test]
    fn a_design_with_bend_notes_survives_a_round_trip() {
        let mut doc = Document::new("Bent");
        doc.bend_notes.push(note(1));
        doc.bend_notes.push(BendNote { component: 2, plane: Some(5), at: Some(Vec3::new(4.0, 0.0, -2.5)), hidden: true, ..note(2) });
        let json = serde_json::to_string(&doc).unwrap();
        let back: Document = serde_json::from_str(&json).unwrap();
        assert_eq!(back.bend_notes, doc.bend_notes);
        let first = serde_json::to_value(&doc.bend_notes[0]).unwrap();
        for key in ["component", "plane", "at", "hidden"] {
            assert!(first.get(key).is_none(), "a root note at its default place saves no `{key}`: {first}");
        }
    }

    #[test]
    fn a_design_saved_before_bend_notes_opens_with_none() {
        let json = serde_json::to_string(&Document::new("Old")).unwrap();
        assert!(!json.contains("bend_notes"));
        assert!(serde_json::from_str::<Document>(&json).unwrap().bend_notes.is_empty());
    }

    #[test]
    fn an_offset_must_be_finite_and_in_range() {
        assert!(offset_is_valid(Vec3::new(1.0, -2.0, 3.0)));
        assert!(!offset_is_valid(Vec3::new(f64::NAN, 0.0, 0.0)));
        assert!(!offset_is_valid(Vec3::new(0.0, MAX_REAL * 2.0, 0.0)));
    }
}
