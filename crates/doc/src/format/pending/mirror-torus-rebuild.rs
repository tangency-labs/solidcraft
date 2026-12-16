//! A Mirror whose source bodies hold a torus face (a bent pipe) now keeps that face a torus
//! (#26246), where the copy used to hold a surface of revolution or a spline. Reflections go
//! through no numbered kernel family, so the saved result of such a Mirror is told apart by its
//! fingerprint instead: a design saved before this change holds the old result under the old
//! fingerprint and rebuilds that Mirror once when it is opened, with the torus. Nothing is
//! rewritten. Salted too, as harmless extra rebuilds: a Mirror of features that replays a Revolve,
//! Torus, Sweep, Pipe, Combine or Form (it reflects their tools; a revolved rectangle or a
//! suppressed source salts as well), and source bodies with revolution faces; every feature after
//! such a Mirror rebuilds through the chain fingerprint. A Mirror of bodies without a torus face keeps its fingerprint and its saved result.
//! The last release warns about the newer format number, opens what it can read and keeps the
//! rest; it computes the Mirror's fingerprint without the salt, so it refuses the saved result
//! of such a Mirror and evaluates it again (harmless).
