//! The identification colour of a body, a component or the design root saves how far it reaches
//! (`body_reach` and `component_reach` in the `identification` section): the features there were
//! when it was set, but for those after the rollback marker. A body a later feature joins to the
//! marked one keeps its own look (#45740). Older designs have none: their colours cover their whole
//! bodies as they open, as before, and what is joined to them from then on keeps its own look. The
//! last release opens a design that has them with a warning, shows each colour on its whole body and
//! keeps the reach it cannot read.
