//! Save a configuration column that suppresses a weld (#24180 W36): `{"suppress_weld": <weld id>}`
//! (`Column::SuppressWeld(u64)`), one cell a row, `true` or `false`. Activating a row writes the
//! design's `suppressed_welds` list, not the weld records. Older designs have none, and nothing
//! changes for them. The last release reads a design with the column as a newer file and leaves
//! out its configuration table, as for earlier new column kinds; every weld is still read.
