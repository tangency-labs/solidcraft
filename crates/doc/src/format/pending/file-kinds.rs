//! A design can save its `kind` (#22732): `"part"`, `"assembly"` or `"drawing"`. A part holds no
//! components; an assembly makes no bodies of its own, only holds parts (linked designs, imported
//! files, standard parts, gears), their placements and joints, sketches and construction
//! geometry; a drawing holds only linked designs, their placements and its drawings
//! (`crate::file_kind`). The key is written only when a kind is set. Older designs have none and
//! open as hybrid designs, which hold anything, as before, so nothing is rewritten. The last
//! release does not know the key: it opens a design that has it with a warning about the newer
//! format, builds everything as a hybrid design, and keeps the key when it saves.
