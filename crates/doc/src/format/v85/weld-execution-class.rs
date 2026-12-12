//! Save a design's execution class to EN 1090-2 (#24180 W43): `weld_execution_class`, `EXC1` to
//! `EXC4`, saved only when set. Older designs have none, and nothing changes for them; a class
//! name a build does not know is dropped on reading. The last release warns about the newer format
//! and keeps the field it cannot read when saving.
