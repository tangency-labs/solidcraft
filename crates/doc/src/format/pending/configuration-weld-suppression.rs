//! Save a configuration column that suppresses a weld (#24180 W36): `{"suppress_weld": <weld id>}`
//! (`Column::SuppressWeld(u64)`), one cell a row, `true` or `false`. Older designs have none, and
//! nothing changes for them. A release before this one does not know the column.
