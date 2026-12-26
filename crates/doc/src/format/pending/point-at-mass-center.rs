//! A construction point can stand at the center of mass of bodies: it saves their names
//! (`{"type": "mass_center", "bodies": [...]}`), not where it was. Older designs have no such
//! point and open unchanged. The last release warns that the design is newer, and keeps the
//! point as it was saved without placing it.
