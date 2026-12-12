//! A design's properties can carry `also_export`: a list of `stl`, `3mf` and `step`, the files
//! every save of that design also writes beside it with the same name (Also save as STL, 3MF or
//! STEP, `metadata.also_export`). It is saved only when set. An older design has none, so its
//! saves write only the design, as they did, and it needs no step. The last release opens a
//! design that has it with the newer-file warning, writes no extra files, and keeps the key,
//! which it doesn't read, when it saves (metadata keeps every key as it is).
