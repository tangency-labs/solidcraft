//! Save which point of which sketch a tack or spot was put at: the `from_edges` of a fixed point or of a click on a
//! face gains `sketch`, with the sketch's feature id (`sketch`), the point's id in it (`point`) and where that was then
//! (`at`), so the weld goes with the sketch as it changes. It may stand without a `part`, for tacks on a sketch alone.
//! Older designs have none: their points stay where they were put. The last release warns about the newer format and
//! preserves the weld data it cannot read when saving.
