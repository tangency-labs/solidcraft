//! Notes: text anchored to a point in model space, drawn in the viewport as a small
//! screen-facing callout (#1631). Personal design documentation — reminders, decisions,
//! warnings — saved with the design, not collaboration. A note marked as part of the requirements
//! (#36559) is instead an instruction for whoever makes the part; every other note stays personal.
//!
//! A note belongs to a component (0, the root, for one saved before components had notes), and a
//! note written in Annotate mode lies on that mode's annotation plane (RFC 0025, §4.1): it is
//! listed under the plane, hidden with it and removed with it. It stays a screen-facing callout.

use cad_values::Vec3;
use serde::{Deserialize, Deserializer, Serialize};

use crate::ids::ObjectId;

/// Longest text a note may hold (characters).
pub const MAX_NOTE_CHARS: usize = 4000;

/// A note: an anchor point in model space (mm, design coordinates) and the text shown at
/// its projection. The callout always faces the screen because it is drawn in screen space.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    #[serde(deserialize_with = "read_numbered_note_id")]
    pub id: ObjectId,
    /// The point the note is anchored to (design coordinates, mm).
    pub anchor: Vec3,
    /// The note's text (may span lines).
    pub text: String,
    /// Hidden notes are kept but not drawn (`browser.visibility` shows and hides them).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// The component it belongs to (0 = the design's root).
    #[serde(default, skip_serializing_if = "is_root")]
    pub component: u64,
    /// The annotation plane it lies on, one of its component's, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane: Option<u64>,
    /// Part of the requirements: an instruction for whoever makes or checks the part. Off for a
    /// personal note, and for every note saved before notes had this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requirement: bool,
    /// The colour its callout is filled with; without one it has the panel's.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "read_color")]
    pub color: Option<NoteColor>,
}

/// The colours a note can have, to tell important, open and done ones apart at a glance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NoteColor {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
}

impl NoteColor {
    /// Every colour, in the order they are offered.
    pub const ALL: [NoteColor; 6] = [NoteColor::Red, NoteColor::Orange, NoteColor::Yellow, NoteColor::Green, NoteColor::Blue, NoteColor::Purple];

    /// Its name in the commands and in a design file.
    pub fn name(self) -> &'static str {
        match self {
            NoteColor::Red => "red",
            NoteColor::Orange => "orange",
            NoteColor::Yellow => "yellow",
            NoteColor::Green => "green",
            NoteColor::Blue => "blue",
            NoteColor::Purple => "purple",
        }
    }

    pub fn from_name(name: &str) -> Option<NoteColor> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// The full hue (sRGB); the callout's fill is mixed from it and the theme's panel.
    pub fn hue(self) -> [u8; 3] {
        match self {
            NoteColor::Red => [214, 69, 65],
            NoteColor::Orange => [230, 135, 40],
            NoteColor::Yellow => [235, 205, 50],
            NoteColor::Green => [70, 165, 85],
            NoteColor::Blue => [65, 130, 220],
            NoteColor::Purple => [150, 95, 205],
        }
    }
}

/// A colour this version doesn't know, whatever its form, leaves the note without one rather than refusing the design.
fn read_color<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<NoteColor>, D::Error> {
    Ok(serde_json::Value::deserialize(d)?.as_str().and_then(NoteColor::from_name))
}

fn is_root(component: &u64) -> bool {
    *component == 0
}

// A note's or bend note's id loads only as a whole number, as before notes held an ObjectId: no
// version writes a text id yet. This refusal stays until the stage that gives notes random ids
// (#1017).
pub(crate) fn read_numbered_note_id<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<ObjectId, D::Error> {
    u64::deserialize(d).map(ObjectId::numbered)
}

impl Note {
    /// True when the text is usable: not empty and within [`MAX_NOTE_CHARS`].
    pub fn text_is_valid(text: &str) -> bool {
        !text.trim().is_empty() && text.chars().count() <= MAX_NOTE_CHARS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u64) -> Note {
        Note {
            id: ObjectId::numbered(id),
            anchor: Vec3::new(1.0, 2.0, 3.0),
            text: format!("Check clearance here.\nLine {id}"),
            hidden: false,
            component: 0,
            plane: None,
            requirement: false,
            color: None,
        }
    }

    #[test]
    fn a_design_with_notes_survives_a_round_trip() {
        let mut doc = crate::Document::new("Noted");
        doc.notes.push(note(1));
        doc.notes.push(Note {
            id: ObjectId::numbered(2),
            anchor: Vec3::new(-4.0, 0.0, 6.5),
            text: "Adjust after the test print".into(),
            hidden: true,
            component: 3,
            plane: Some(7),
            requirement: true,
            color: Some(NoteColor::Green),
        });
        let json = serde_json::to_string(&doc).unwrap();
        let back: crate::Document = serde_json::from_str(&json).unwrap();
        assert_eq!(back, doc);
        assert_eq!(back.notes.len(), 2);
        assert!(back.notes[1].hidden);
        assert_eq!((back.notes[0].requirement, back.notes[1].requirement), (false, true));
        assert_eq!((back.notes[1].component, back.notes[1].plane), (3, Some(7)));
        assert_eq!((back.notes[0].color, back.notes[1].color), (None, Some(NoteColor::Green)));
    }

    #[test]
    fn a_note_color_this_version_does_not_know_opens_as_none() {
        for color in NoteColor::ALL {
            let saved = serde_json::to_value(Note { color: Some(color), ..note(1) }).unwrap();
            assert_eq!(saved["color"], color.name());
            assert_eq!(serde_json::from_value::<Note>(saved).unwrap().color, Some(color));
        }
        let mut saved = serde_json::to_value(note(1)).unwrap();
        assert!(saved.get("color").is_none(), "a note without a color saves as before");
        for unknown in [serde_json::json!("teal"), serde_json::json!([1, 2, 3]), serde_json::Value::Null] {
            saved["color"] = unknown;
            assert_eq!(serde_json::from_value::<Note>(saved.clone()).unwrap(), note(1));
        }
    }

    #[test]
    fn a_design_saved_before_notes_loads_with_none() {
        // An older design file: no `notes` key at all.
        let json = serde_json::to_string(&crate::Document::new("Old")).unwrap();
        let back: crate::Document = serde_json::from_str(&json).unwrap();
        assert!(back.notes.is_empty());
    }

    #[test]
    fn hidden_notes_are_not_written_when_they_are_visible() {
        let mut doc = crate::Document::new("Noted");
        doc.notes.push(note(1));
        let json = serde_json::to_string(&doc).unwrap();
        let saved = serde_json::to_value(&doc.notes[0]).unwrap();
        // The note's own saved fields, not the whole file: a design's other fields may carry the
        // word "hidden" (a pending format name, `format_pending`) without a hidden note being written.
        assert!(saved.get("hidden").is_none(), "a shown note saves as before");
        assert!(saved.get("component").is_none() && saved.get("plane").is_none(), "a root note on no plane saves as before");
        assert!(serde_json::from_str::<crate::Document>(&json).unwrap().notes[0].text.starts_with("Check"));
    }

    /// #36559: a note is personal unless it says otherwise, and a personal one saves exactly the
    /// fields it always did.
    #[test]
    fn a_note_is_part_of_the_requirements_only_when_it_says_so() {
        let old = r#"{"id":1,"anchor":[1.0,2.0,3.0],"text":"Remember this"}"#;
        let loaded: Note = serde_json::from_str(old).unwrap();
        assert!(!loaded.requirement, "a note saved before is personal");
        assert_eq!(serde_json::to_string(&loaded).unwrap(), old, "and saves as it did");
        let required = Note { requirement: true, ..loaded };
        assert_eq!(serde_json::to_string(&required).unwrap(), r#"{"id":1,"anchor":[1.0,2.0,3.0],"text":"Remember this","requirement":true}"#);
    }

    #[test]
    fn note_text_must_be_non_empty_and_bounded() {
        assert!(Note::text_is_valid("Extra thickness added for strength."));
        assert!(!Note::text_is_valid("   "));
        assert!(!Note::text_is_valid(&"x".repeat(MAX_NOTE_CHARS + 1)));
        assert!(Note::text_is_valid(&"x".repeat(MAX_NOTE_CHARS)));
    }
}
