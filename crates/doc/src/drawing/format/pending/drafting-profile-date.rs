//! A drawing's drafting profile can say how it shows a day (#22084): `"date": "day_month_year_slash"`
//! (`21/12/2026`), `"month_day_year_slash"` (`12/21/2026`) or `"day_month_year_dot"` (`21.12.2026`).
//! Written only when it isn't ISO 8601 (`2026-12-21`), the default. A revision's date is still saved
//! as the text typed: a day typed in the drawing's format is saved as ISO, and any saved ISO day shows
//! in the drawing's format, so nothing already saved changes. An older drawing has no `date` and reads
//! as it did. A title block made since says its date cell prints the format beside its label
//! (`"date_format": true`); one saved before says nothing and prints as it did. The last release warns about the newer format number, opens what it can read and keeps
//! the rest.
