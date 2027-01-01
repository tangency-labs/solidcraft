//! A configuration can suppress one occurrence (#33176). Saved: a configuration table column
//! `{"suppress_occurrence": <occurrence id>}`, whose cells are `true` or `false` like the other
//! suppression columns, and `configs.suppressed_occurrences`, the ids of the occurrences the
//! active row suppresses now (left out of the file when there are none). An older design has
//! neither: every occurrence is placed, as before. The last release opens a design that has
//! such a column with a warning about the newer format: it can't read that configuration table,
//! so it opens the design without the table, every occurrence placed, and saving keeps the table
//! as it came.
