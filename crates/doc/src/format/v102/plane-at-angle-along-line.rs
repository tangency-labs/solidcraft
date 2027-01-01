//! A Plane at Angle about a sketch line saves `along_line`: whether it turns about the line the way
//! it is drawn or the other way, so it keeps its tilt as the line turns (#38476). An older design
//! needs no step: without it the way is read from the line's direction on each evaluation, as
//! before, and editing the plane saves the one it has then. The last release warns about the newer
//! format number and reads the way from the line's direction too, so there the plane tilts to the
//! other side once the line's direction passes 135 degrees.
