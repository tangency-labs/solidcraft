//! An imported mesh body can carry `fan_diagonals`: pairs of its vertex indices naming the
//! sides a polygon fan split added inside a face, which an OBJ's `f` with more than three
//! corners produces when the file is imported (#26924). The viewport keeps those sides out of
//! the drawn edges, whatever their fold. It is saved only when the body has marks. An older
//! design has none, and its imported meshes draw their edges as they did. The last release
//! opens a design that has it with a warning about the newer format and keeps the key, which
//! it doesn't read, when it saves.
