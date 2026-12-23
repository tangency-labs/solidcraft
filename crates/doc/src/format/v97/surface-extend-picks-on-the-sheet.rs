//! A Surface Extend saves `picks_on_bodies: true` (#32918): its points are kept on the bodies they
//! lie on, as a trim keeps its points to keep. The edges and a plane it extends up to are in the
//! sheet's own frame, and the point on a face it extends up to is in that body's frame. Designs
//! saved before it have no `picks_on_bodies` and keep every point in the frame of the component
//! the feature was made in. Evaluation takes those points from there into the frame of the body
//! each lies on, so they need no rewriting: a JSON step could not do it, as it has no placements
//! to take them through. Where the feature's component and the sheet's differ in a design with
//! placed parts, such an extension now meets its edge where it was picked, and it rebuilds once
//! with a note that it came out differently. The last release warns about the newer format number,
//! keeps the field it can't read, and reads the points in the feature's component frame. An
//! extension made from another component than its sheet's, or up to a face of a moved part,
//! then misses its edge or face there, or stops at another face of that part.
