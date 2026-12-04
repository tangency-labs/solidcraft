//! IFC data: a design opened from an IFC file saves the file's building model in `"ifc"` (the
//! project, site, buildings and storeys, materials and layer sets, and each element with its
//! class, GlobalId, property sets, quantities and the names of the bodies that show it). An
//! older design has none, which reads as a design without a building model; nothing in it is
//! rewritten. The last release doesn't know the section: it asks for an update, opens the design's
//! bodies and components as they are, and keeps the section for the next save.
//! An element's optional `classification` also records its exact occurrence entity, schema,
//! subtype, ObjectType and any schema-required numeric attributes (lengths in millimetres and
//! areas in square millimetres). An explicit assignment is distinguished from source metadata so
//! export cannot silently replace a user's choice. Older designs without it retain their family.
//!
//! `"ifc_proxy_ids"` also keeps the GlobalIds allocated by a successful IFC export for
//! unmapped bodies. Keys use the saved feature, body slot or frame line, and occurrence path,
//! not labels. A design with no building model also keeps its project's GlobalId there, under
//! the key `project`; its site, building and relationship ids are derived from it. Older designs
//! have no entries; their first export allocates them. The last release preserves this unknown
//! section too.
