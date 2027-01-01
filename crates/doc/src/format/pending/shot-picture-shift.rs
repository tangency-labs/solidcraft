//! The camera of a saved render setup can have a `shift`: how far the lens moves the picture, right
//! and up, as shares of the picture's height. It is saved only when it isn't zero. An older design
//! has none, and its shots open with the picture where it was. The last release warns about the
//! newer design format, cannot read a camera with a shift, so it leaves the render setup out, and
//! keeps it as it came when saving.
