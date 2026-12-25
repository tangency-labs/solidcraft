//! What a Section Analysis draws of the model it cuts (#40154), [`SectionShow`]: the model cut
//! open, its cut faces alone, or the whole model with the outlines of the cut over it. What is
//! drawn follows from the section's planes ([`Session::section_drawn`]); what is cut away, which
//! picks and exports go by, is [`Session::section_cuts`]: nothing, while only outlines are drawn.

use std::collections::BTreeMap;

use solidcraft_doc::SectionShow;

use crate::{SLICE_MIN_MM, SectionPlane, SectionState, Session, section_cuts};

/// The walls `planes` are drawn with. The cut faces alone are shown from both sides: one plane
/// then keeps a sliver behind it ([`SLICE_MIN_MM`]), its own wall staying where the plane is.
/// Several planes, and slices, keep what they keep of the model cut open.
fn walls(planes: &[SectionPlane], slices: &BTreeMap<u64, f64>, show: SectionShow) -> Vec<SectionPlane> {
    let mut walls = section_cuts(planes, slices);
    if show == SectionShow::Face
        && let [c] = walls[..]
    {
        walls.push(SectionPlane { id: c.id, origin: solidcraft_kernel::form_maths::translate(c.origin, c.normal, -SLICE_MIN_MM), normal: -c.normal });
    }
    walls
}

impl SectionState {
    /// The walls the section is drawn with, whatever it shows of the model.
    pub fn drawn(&self) -> Vec<SectionPlane> {
        walls(&self.planes, &self.slices, self.show_as)
    }

    /// The half-spaces the section hides: none while it draws outlines on the whole model.
    pub fn cuts(&self) -> Vec<SectionPlane> {
        if self.show_as == SectionShow::Outline { Vec::new() } else { self.drawn() }
    }
}

impl Session {
    /// The walls the section on show is drawn with, for a picture of it.
    pub fn section_drawn(&self) -> Vec<SectionPlane> {
        walls(&self.section, &self.section_slices, self.section_show)
    }

    /// The half-spaces the section hides now: none while it draws outlines on the whole model.
    pub fn section_cuts(&self) -> Vec<SectionPlane> {
        if self.section_show == SectionShow::Outline { Vec::new() } else { self.section_drawn() }
    }
}
