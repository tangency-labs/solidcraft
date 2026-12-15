//! A Surface Extend saves the points that pick its edges, and the point on a face it extends up to,
//! where they lie on their own bodies (#32918): the edges in the sheet's frame, the face point in
//! the target's frame, as a trim saves its points to keep. A plane it extends up to is saved in the
//! sheet's frame too. Before, they were saved in the frame of the component the feature was made
//! in, which is the sheet's frame unless the extension was made from another component while the
//! sheet's part was moved. Older designs need no rewriting: in every design without placed parts,
//! and wherever the extension was made in the sheet's own component, the points are the same. The
//! few that are not, extensions up to a body or face made from another component on a moved part
//! and saved by 0.64 or 0.65, rebuild once with a note that they came out differently (their edges
//! may need picking again). The last release warns about the newer format number and reads the
//! points in the feature's component frame, so an extension made from another component on a moved
//! sheet misses its edge there and fails instead of building.
