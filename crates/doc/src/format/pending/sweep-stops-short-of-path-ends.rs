//! A Sweep saves `start_offset` and `end_offset`: how far past its path's start it begins and how
//! far before the path's end it stops, lengths along the path (#37695). An older design has neither
//! and sweeps the whole path as before, so no step is needed. The last release warns about the newer
//! format, sweeps the whole path and keeps both fields when it saves.
