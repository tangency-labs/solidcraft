//! A plane along a path, and one through a point square to a line, save an optional `distance`: a
//! length along the path from the plane's position, or along the line from its point.
//! Older designs have none and keep their planes where they are.
//! The last release warns and preserves the distance on save, but builds the plane at the
//! position or the point itself.
