//! A saved cable route can hold the cable's length (part of #3719): `lengths` on the route, one
//! a span in mm, and on each anchor an optional `direction` (the cable's direction there, in
//! the component's own frame) and a `slides` flag (a ring or guide the cable slides through,
//! instead of a tie). With them, `route.check` solves the shape the cable takes at every pose.
//! Older designs have none of them: their routes are paths, as before, so nothing is rewritten.
//! The last release does not know the keys: it opens a design that has them with a warning
//! about the newer format, and drops them when it saves the route.
