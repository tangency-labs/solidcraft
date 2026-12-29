//! A Surface Fillet or Surface Chamfer saves `picks_on_bodies: true` (#37978): the points `a` and `b`
//! are each kept in the frame of the body they lie on, as a trim keeps its points to keep, so they
//! stay on it when its part moves. Designs saved before it have no `picks_on_bodies`: their points
//! are in the frame of the component the feature was made in, and are read as before, both in the
//! frame of the first surface, so what was built right stays. They need no rewriting: a JSON step
//! could not do it, as it has no placements to take the points through. Picked again, the feature
//! saves the new field. The last release warns about the newer format number, keeps the field it
//! can't read and reads both points in the first surface's frame: a fillet of surfaces placed apart
//! can then be refused there, or keep another side.
