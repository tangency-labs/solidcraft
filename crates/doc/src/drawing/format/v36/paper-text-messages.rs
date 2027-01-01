//! The words SolidCraft gives a drawing can be built-in messages (#19884), so they print in the
//! drawing's language and follow a change of it: a new title block's labels, a new table's headings, a
//! new view label's words, and the note a built-in template gives its first sheet's cells. Each is still saved as its English text, which is all the last release reads; the messages
//! are in `paper_words` at the drawing's top level, by where they go (`"<sheet id>/title": {"words":
//! {"message": "drawing.paper.cell.title", "text": "Title"}}`). Text someone typed is only the text.
//! A cell that reads the name of the drawing's file (`drawing.file_name`, the built-in block's Reference)
//! is saved there too, by its parts' places (`"file_name": [0]`) in what the value then reads (`"reads"`, so a
//! value another release changes keeps what it has), and reads the drawing's number to a
//! release without that field. One that reads the title of what its sheet documents (`component.title`, the
//! built-in block's Title: the description, else the name) is saved there the same way (`"title": [0]`), and
//! reads the name to such a release, as the Title always did.
//!
//! An older drawing has typed text only: it prints as it did, in English, and no step rewrites it, as
//! its English can't be told from English typed on purpose. What it prints that it doesn't save (a
//! design nobody named, a bend's direction, a callout's words, the decimal mark of a mass or a scale)
//! follows the drawing's language and profile from now on, so an older drawing is marked
//! `prints_as_saved` as it opens and prints them as it did, until its language or profile is set again.
//!
//! The last release warns about the newer format number, opens the drawing with its words in English
//! and keeps `paper_words` and the mark through a save.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    if let Some(drawing) = v.as_object_mut() {
        drawing.entry("prints_as_saved").or_insert(Value::Bool(true));
    }
    Ok(())
}
