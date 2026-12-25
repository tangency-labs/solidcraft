//! A detail view's parent may be a flat pattern view (#35304): the detail draws its region of the
//! flat, and a flat pattern dimension may be on it. Nothing new is written: the detail saves as any
//! detail does, its `"parent"` naming the flat pattern view and its region on that view's plane, and
//! the dimension as any flat pattern dimension does. Older drawings have no such detail, so nothing
//! in them is rewritten. The last release refuses a view made from a flat pattern view, so it can't
//! read a drawing saved with one: it warns that the drawing is from a newer format, opens the rest of
//! the design and keeps the drawing through a save.
