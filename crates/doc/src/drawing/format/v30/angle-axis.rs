//! An angle dimension's line can now be the axis of a cylinder or cone face (`{"axis": ModelFace}`,
//! #33251), beside the edge it always was, which is saved as before (a bare `ModelEdge`). Older
//! drawings have edges only and open unchanged; nothing is rewritten. The last release warns in the
//! app about the newer format number (its headless commands don't), opens the rest of the drawing
//! without the angles that have an axis, and saves those back as they came, whether the drawing was
//! changed there or not.
