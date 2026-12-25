//! A Mirror whose source bodies hold the ball where three equal rounds meet now keeps that face on
//! its sphere (#39662), where the copy used to hold a spline. Reflections go through no numbered
//! kernel family, so the saved result of such a Mirror is told apart by its fingerprint instead: a
//! design saved before this change holds the old result under the old fingerprint and rebuilds
//! that Mirror, and what follows it, once when it is opened. Nothing is rewritten. Salted too, as
//! a harmless extra rebuild: a Mirror of features that replays a Combine after a Fillet. Any other
//! Mirror keeps its fingerprint and its saved result.
//! The last release warns about the newer format number, opens what it can read and keeps the
//! rest; it computes the Mirror's fingerprint without the salt, so it refuses the saved result
//! of such a Mirror and evaluates it again (harmless).
