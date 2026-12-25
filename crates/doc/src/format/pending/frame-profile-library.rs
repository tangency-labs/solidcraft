//! A design saves its profile library (`frame_profiles`): named frame profiles, each a built-in
//! profile or a drawn section, with its placement points and stock data, and `frame_profiles_issued`, the
//! highest entry number it has given, so a removed entry's id is never given again. A frame member saves
//! `profile: {"source": "library_profile", "id": ...}` when it is made from one, and `point` when it
//! sits on its line by a named placement point. A profile copied from a library entry saves
//! `origin`, the library receipt materials and looks keep (the library, the entry, its revision then and
//! a hash of the values copied). An older design has none of these and builds as before.
//! The last release opens a design with this change with a warning about the newer format and keeps
//! what it can't read.
