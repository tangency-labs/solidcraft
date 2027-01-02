//! A new Extrude, Revolve or Sweep can make a body of its own of each picked region, also of regions
//! that share an edge (#14126): its `touching` is then `each_region`. Older designs don't have the
//! value and build as they did, so no step is needed. The last release opens a design that has it
//! with a warning about the newer format, can't read that feature and keeps it as it came.
