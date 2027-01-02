//! Body names inside face and edge names (#45671).
//!
//! A face with no history to be named from has its number on its body (`Leg:face:2`), an edge there the
//! numbers of its two faces (`Leg:face:0|Leg:face:2`): so does every face of a body past
//! [`crate::naming::MAX_DEPTH`] features of its own, and of any body past that many in designs saved
//! before. When the body gets another name, what is stored by such a name follows it here.

use std::collections::BTreeMap;

use crate::persistent_name::EdgeName;
use crate::saved_sections::SectionGeometry;
use crate::{Document, Feature, PlaneRef};

/// What separates the parts of a name.
const SEPARATORS: [char; 9] = ['|', ',', '#', '~', '@', '[', ']', '(', ')'];

/// `name` with body `old`, whose own name holds a separator, written as `plain` where it names a face:
/// at the start of a name, or of one inside it, and before the face's number.
fn stand_in(name: &str, old: &str, plain: &str) -> String {
    let start = name.len() - crate::naming::legacy_name(name).unwrap_or(name).len();
    let numbered = format!("{old}:face:");
    let mut out = String::with_capacity(name.len());
    let mut from = 0;
    for (at, _) in name.match_indices(&numbered) {
        let first = at == start || matches!(name.as_bytes().get(at.wrapping_sub(1)), Some(b'|' | b'[' | b'(' | b',' | b':'));
        if first && name.as_bytes().get(at + numbered.len()).is_some_and(u8::is_ascii_digit) {
            out.push_str(&name[from..at]);
            out.push_str(plain);
            from = at + old.len();
        }
    }
    out.push_str(&name[from..]);
    out
}

/// Give the bodies in face or edge name `name` their new names (`renames`, old to new, all at once).
/// The name is read, not searched: `Leg` is not found in `Leg2:face:1`. A name that holds none of the
/// bodies stays exactly as it is, and so does one that can't be read. Whether it changed.
pub fn rename_bodies_in_face_name(name: &mut String, renames: &BTreeMap<String, String>) -> bool {
    if !name.contains(":face:") {
        return false;
    }
    let mut read = name.clone();
    let mut bodies: BTreeMap<String, String> = BTreeMap::new();
    for (k, (old, new)) in renames.iter().enumerate() {
        let plain = if old.contains(SEPARATORS) { format!("\u{1}{k}") } else { old.clone() };
        if plain != *old {
            read = stand_in(&read, old, &plain);
        }
        bodies.insert(plain, new.clone());
    }
    let Ok(edge) = EdgeName::parse(crate::naming::legacy_name(&read).unwrap_or(&read)) else { return false };
    let mut held = false;
    for face in &edge.faces {
        if !face.reads_whole() {
            return false;
        }
        face.map(&mut |id, _| Some(id), &mut |body| {
            held |= bodies.contains_key(body);
            None
        });
    }
    if !held {
        return false;
    }
    let new = crate::remap_topology(&read, &BTreeMap::new(), &bodies);
    if new == *name {
        return false;
    }
    *name = new;
    true
}

/// [`rename_bodies_in_face_name`] of each of `names`.
pub(crate) fn rename_bodies_in_each<'a>(names: impl IntoIterator<Item = &'a mut String>, renames: &BTreeMap<String, String>) {
    for name in names {
        rename_bodies_in_face_name(name, renames);
    }
}

/// The face, edge and vertex names a sketch link holds.
pub(crate) fn link_names(link: &mut solidcraft_sketch::Link) -> impl Iterator<Item = &mut String> {
    let one = link.face_name.iter_mut().chain(&mut link.edge_name).chain(&mut link.vertex_name);
    one.chain(&mut link.omit_edges).chain(&mut link.curve_edges)
}

impl Feature {
    /// Give the bodies in the face and edge names stored beside the feature's kind their new names.
    /// Those in its kind are the caller's.
    pub fn rename_bodies_in_face_names(&mut self, renames: &BTreeMap<String, String>) {
        let lists = self.face_names.iter_mut().chain(&mut self.edge_names).chain(&mut self.old_cap_names);
        let walls = self.sheet_walls.iter_mut().flat_map(|w| w.walls.iter_mut().chain([&mut w.face]));
        let kept = self.name_kept_by.iter_mut().flatten().map(|(_, name)| name);
        let pieces = self.piece_axes.iter_mut().flat_map(|axis| std::iter::once(&mut axis.pieces).chain(axis.faces.iter_mut().map(|(name, _)| name)));
        rename_bodies_in_each(lists.chain(walls).chain(kept).chain(pieces), renames);
    }
}

impl Document {
    /// Give the bodies in the face and edge names stored outside the features, the drawings and the
    /// annotations their new names.
    pub(crate) fn rename_bodies_in_kept_face_names(&mut self, renames: &BTreeMap<String, String>) {
        rename_bodies_in_each(self.appearances.faces.iter_mut().filter_map(|look| look.name.as_mut()), renames);
        let joints = self.assembly.joints.iter_mut().flat_map(|j| [&mut j.a, &mut j.b]);
        for origin in joints.chain(self.assembly.origins.iter_mut().map(|o| &mut o.origin)) {
            rename_bodies_in_each(origin.snap.face_names_mut(), renames);
        }
        for pick in self.welds.iter_mut().flat_map(|w| w.settings.picks.values_mut().flatten()) {
            rename_bodies_in_each(pick.name.iter_mut().chain(pick.from_edges.iter_mut().flat_map(|from| &mut from.edges)), renames);
        }
        rename_bodies_in_each(self.print_faces.values_mut().chain(self.plugin_screens.values_mut()).map(|face| &mut face.name), renames);
        for column in &mut self.configs.columns {
            if let crate::config::Column::FaceAppearance(target) = column {
                rename_bodies_in_each([&mut target.name], renames);
            }
        }
        rename_bodies_in_each(self.bend_notes.iter_mut().map(|note| &mut note.face.name), renames);
        if self.kept_faces.keys().any(|name| name.contains(":face:")) || self.kept_faces.values().any(|kept| kept.name.contains(":face:")) {
            for (mut name, mut kept) in std::mem::take(&mut self.kept_faces) {
                rename_bodies_in_each([&mut name, &mut kept.name], renames);
                self.kept_faces.insert(name, kept);
            }
        }
        for attachment in self.saved_sections.iter_mut().flat_map(|section| &mut section.planes).filter_map(|plane| plane.attachment.as_mut()) {
            if let SectionGeometry::Face(name) | SectionGeometry::Bore(name) | SectionGeometry::Edge(name) = &mut attachment.support.geometry {
                rename_bodies_in_each([name], renames);
            }
        }
        // An attached canvas follows with its attachment ([`Document::rename_canvas_body`]).
        for canvas in &mut self.canvases {
            if let PlaneRef::Face { name: Some(name), anchor: None, .. } = &mut canvas.plane {
                rename_bodies_in_each([name], renames);
            }
        }
        for item in self.named_selections.iter_mut().flat_map(|x| x.items.iter_mut()) {
            let picked = matches!(item.get("type").and_then(serde_json::Value::as_str), Some("face" | "edge"));
            if picked && let Some(serde_json::Value::String(name)) = item.get_mut("name") {
                rename_bodies_in_each([name], renames);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn renamed(name: &str, renames: &[(&str, &str)]) -> String {
        let renames = renames.iter().map(|(old, new)| ((*old).to_string(), (*new).to_string())).collect();
        let mut out = name.to_string();
        rename_bodies_in_face_name(&mut out, &renames);
        out
    }

    #[test]
    fn a_face_number_follows_its_body_and_no_other() {
        let leg = [("Leg", "Bank")];
        for (old, new) in [
            ("Leg:face:2", "Bank:face:2"),
            ("Leg:face:0|Leg:face:2", "Bank:face:0|Bank:face:2"),
            ("Leg:face:0|Leg:face:2~1", "Bank:face:0|Bank:face:2~1"),
            ("Leg:face:3@F9.2", "Bank:face:3@F9.2"),
            ("F8:blend(Leg:face:0|Leg:face:2)", "F8:blend(Bank:face:0|Bank:face:2)"),
            ("F2:top#[F2:side:l4,Leg:face:1]", "F2:top#[Bank:face:1,F2:side:l4]"),
            // Another body, and what is no face's number.
            ("Leg2:face:1", "Leg2:face:1"),
            ("Leg (2):face:1", "Leg (2):face:1"),
            ("My Leg:face:1", "My Leg:face:1"),
            ("My,Leg:face:1", "My,Leg:face:1"),
            ("Leg", "Leg"),
            ("F2:side:Leg", "F2:side:Leg"),
            ("F7:face:1", "F7:face:1"),
        ] {
            assert_eq!(renamed(old, &leg), new, "{old}");
        }
        // The faces of an edge stand in the order of their names.
        assert_eq!(renamed("Leg:face:0|M:face:2", &[("Leg", "Z")]), "M:face:2|Z:face:0");
    }

    #[test]
    fn body_names_with_separators_are_read_whole() {
        assert_eq!(renamed("Body56 (2):face:1|Body56 (2):face:3", &[("Body56 (2)", "Bank 1")]), "Bank 1:face:1|Bank 1:face:3");
        assert_eq!(renamed("Body56 (2):face:1", &[("Body56", "Bank 1")]), "Body56 (2):face:1");
        assert_eq!(renamed("Wall, left:face:1|Wall, left:face:3", &[("Wall, left", "W")]), "W:face:1|W:face:3");
        assert_eq!(renamed("W:face:1|W:face:3", &[("W", "Wall, left")]), "Wall, left:face:1|Wall, left:face:3");
        assert_eq!(renamed("A|B:face:0", &[("A|B", "C")]), "C:face:0");
        // A name is found as a whole, so any body's name can stand in it, and be read again.
        for other in ["A|B", "A (", "A]b", "x~1", "Bank #1", "p@F3.1"] {
            let edge = format!("{other}:face:0|{other}:face:1");
            assert_eq!(renamed("C:face:0|C:face:1", &[("C", other)]), edge);
            assert_eq!(renamed(&edge, &[(other, "C")]), "C:face:0|C:face:1");
        }
    }

    /// Neither a body whose name ends in the renamed one's after a separator, nor any body beside it.
    #[test]
    fn another_body_with_a_separator_in_its_name_keeps_its_faces() {
        for name in [
            "My|Leg:face:1",
            "My|Leg:face:0|My|Leg:face:1",
            "F2:top#[My,Leg:face:1]",
            "Side|Left:face:3",
            "A|B:face:0|A|B:face:1",
            "A,B:face:0|A,B:face:1",
            "F9:side:l2|F2:top",
        ] {
            assert_eq!(renamed(name, &[("Leg", "Bank")]), name);
        }
        assert_eq!(renamed("X|A|B:face:1", &[("A|B", "C")]), "X|A|B:face:1");
        // Nor is a name changed twice, where the new body's name ends in the old one's.
        for (old, new) in [("Leg", "Side|Left"), ("Leg", "Left|Leg"), ("Leg", "x,Leg"), ("A|B", "X|A|B"), ("Leg", "My Leg")] {
            for text in [format!("{old}:face:3"), format!("{old}:face:0|{old}:face:2")] {
                let once = renamed(&text, &[(old, new)]);
                assert_eq!(once, text.replace(&format!("{old}:"), &format!("{new}:")));
                assert_eq!(renamed(&once, &[(old, new)]), once, "{old} -> {new}");
            }
        }
    }

    #[test]
    fn renames_of_one_step_are_made_at_once() {
        let swap = [("A", "B"), ("B", "A"), ("A, 1", "B, 1"), ("B, 1", "A, 1")];
        assert_eq!(renamed("A:face:1|B:face:2", &swap), "A:face:2|B:face:1");
        assert_eq!(renamed("A, 1:face:1", &swap), "B, 1:face:1");
        assert_eq!(renamed("B, 1:face:1", &swap), "A, 1:face:1");
    }
}
