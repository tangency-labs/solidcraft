//! The saved identification colours as the colours of a file, for an export that asks for them.

use solidcraft_kernel::{FacePaint, Paint};

use crate::{Document, ModelState};

fn rgb(color: [u8; 3]) -> [f32; 3] {
    color.map(|channel| f32::from(channel) / 255.0)
}

impl Document {
    /// Whether anything in the design was given an identification colour. The automatic component
    /// colours are none.
    pub fn has_identification_colors(&self) -> bool {
        !self.identification.is_empty() || self.components.iter().any(|c| c.identification_color.is_some())
    }

    /// [`Self::painted`], with the identification colours given to components, bodies and features
    /// in place of the finish they cover, as Component Colors shows them. What has none keeps its
    /// finish, an imported face colour included: also the rest of a body that a marked one was
    /// joined to, whose marked faces are painted one by one.
    pub fn painted_with_identification(&self, state: &ModelState) -> ModelState {
        let mut painted = self.painted(state);
        for body in &mut painted.bodies {
            let marks = self.identification_marks(body);
            if marks.is_empty() {
                continue;
            }
            let mut color = body.body.color();
            let mut paint = body.body.paint().cloned().unwrap_or_else(|| Paint { opacity: 1.0, faces: Vec::new(), name: None, layer: None });
            if let Some(tint) = marks.body {
                color = Some(rgb(tint.color));
                // The finish's name goes with its colour, and the finishes of single faces lie under
                // the mark of their body.
                paint.name = None;
                paint.faces.clear();
            }
            // A marked face stays as see-through as it was, by its own look or its body's, as in the view.
            let own: std::collections::BTreeMap<usize, _> = paint.faces.iter().map(|face| (face.face, face.opacity)).collect();
            let marked: std::collections::BTreeSet<usize> = marks.faces.iter().map(|(face, _)| *face).collect();
            paint.faces.retain(|face| !marked.contains(&face.face));
            let usual = paint.opacity;
            paint.faces.extend(marks.faces.into_iter().map(|(face, color)| FacePaint {
                face,
                color: rgb(color),
                opacity: own.get(&face).copied().unwrap_or(usual),
                name: None,
            }));
            paint.faces.sort_by_key(|face| face.face);
            body.body = body.body.clone().with_color(color).with_paint(Some(paint));
        }
        painted
    }
}
