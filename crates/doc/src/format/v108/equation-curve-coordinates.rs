//! A sketch's equation curve may give its formulas in cylindrical or spherical coordinates
//! (#35574): its record keeps `coordinates` (`"cylindrical"` or `"spherical"`) beside `x`, `y` and
//! `z`, which then hold rho, phi and z, or r, theta and phi. Such a curve is saved as a `polar`
//! record in the sketch's `equations`, never as a flat or a `degrees` one: the last release would
//! read those and take a distance and an angle for x and y. It warns about the newer format and
//! keeps a sketch with a `polar` record as unread instead. An older design has none, and its
//! curves give x, y and z as they did.
