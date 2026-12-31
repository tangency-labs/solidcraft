//! A sketch keeps the notes written on its curves and points (`notes`, by id). Older sketches
//! have none. They are for reading only: they solve and rebuild nothing. The last release warns
//! about the newer format, opens the sketch without its notes and keeps them in the file.
