//! A drawing can say how it shows a day, a revision's date (#22084): `"dates": "day_month_year_slash"`
//! (`21/12/2026`), `"month_day_year_slash"` (`12/21/2026`), `"day_month_year_dot"` (`21.12.2026`) or
//! `"computer"`. Written only when it isn't ISO 8601 (`2026-12-21`), what a new drawing has. A
//! revision's date is still saved as text: a day typed in the drawing's format is saved as ISO, and a
//! saved ISO day shows in the drawing's format. A title block made since says its date cell prints the
//! format beside its label (`"date_format": true`); one saved before says nothing and prints as it did.
//!
//! An older drawing dated its new rows in the order the computer writes dates, so it is set to
//! `"computer"` as it opens: it still does, its dates stay as they were typed and no format is printed
//! beside them, until another is chosen in Drawing Settings. The last release warns about the newer
//! format number, opens what it can read and keeps the rest.
use serde_json::{Value, json};

pub fn step(v: &mut Value) -> crate::Result<()> {
    if let Some(drawing) = v.as_object_mut() {
        drawing.entry("dates").or_insert_with(|| json!("computer"));
    }
    Ok(())
}
