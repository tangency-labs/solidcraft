//! An annotation plane can hold surface textures (`textures`, beside its `frames` and `datums`,
//! #36560): each an id, the face it is on (`controls`), its place on the plane (`at`) and its
//! `indication`, the surface texture record in the standard and the unit it names. Older designs have
//! none, open as before and are not rewritten. The last release warns about the newer format number,
//! opens a design that has one with its geometry but without its `annotations` section, which it can't
//! read, and writes that section back unchanged when it saves.
