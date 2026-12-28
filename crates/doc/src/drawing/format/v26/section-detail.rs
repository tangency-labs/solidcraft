//! A detail view's parent may be a section view (#30348): the detail draws its region of the
//! section with the section's cut, its hatching cut to the region. Nothing new is written: the
//! detail saves as any detail does, its `"parent"` naming the section view. Older drawings have no
//! such detail, so nothing in them is rewritten. The last release refuses a detail of a section
//! view, so it refuses a drawing saved with one, as a newer drawing it can't read.
