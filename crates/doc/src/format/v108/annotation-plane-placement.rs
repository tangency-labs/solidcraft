//! The sketch of an annotation plane on a face can save `plane_placement`: where the plane's part stood in the
//! design when the plane was put on the face, as a matrix. The face's plane is saved in the design's frame and
//! the plane's dimensions are projected in the part's own, so on a part that stood turned they measured a wrong
//! length (#43408). Left out for a part that was neither moved nor turned, and on every other sketch. Older
//! designs have none and measure what they did; nothing is rewritten. `annotation.check` names the planes among
//! them that are known to have been put on a turned part. The last release warns about the newer format number,
//! opens the design with its annotations, says that it doesn't read the field and keeps it when it saves; there
//! such a dimension measures as before. (On the plane itself, where unknown fields are refused, the field would
//! have hidden every annotation of the design in that release.)
