//! A design saves `joins_saved_as_one`, the ids of the joins that keep pieces which only touch in one
//! body because an older build saved them so (#37253), for Use Rebuilt Body to offer the separate bodies
//! of those only. An older design gets none until it is opened with its saved bodies, so no step is
//! needed. The last release opens a design with them with a warning about the newer format, shows the
//! same bodies and keeps everything in it.
