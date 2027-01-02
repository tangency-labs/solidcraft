//! A Convert Mesh saved by 0.73.0 may have `parts_apart: true` (#40036): the design is from before format 101, whose builds left parts of a
//! mesh that run through each other as shells of their own and named the faces by the mesh's facets,
//! and 0.73.0 kept them so. The step of `mesh-united-facet-numbers.rs` reads the field, and nothing
//! saves it any more: whether the parts can be united is looked at as the design opens, as for one of
//! 0.71.0. This file has no step; it stays so that a design that lists the change is known.
