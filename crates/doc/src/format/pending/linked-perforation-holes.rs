//! A linked Import feature saves `"link_holes"`, by the file's body index: what the holes of
//! the linked design's perforation fields take off each body there, as one record of a volume, an
//! area, a centroid and an inertia in the imported geometry's frame (`null` for a body without
//! holes). The body weighs in the assembly what it weighs in its design. An older design has none
//! and needs no step: its linked bodies weigh as before, as plates without the holes, until Update
//! Links reads the design again. The last release opens such a design with the newer-file warning
//! and weighs its linked bodies without the holes, because its typed reading leaves the field out;
//! saving there keeps it, as `newer_file` does.
