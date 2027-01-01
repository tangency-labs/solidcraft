//! Component links save what they took of the linked design's settings for simulators, so that
//! Update Links follows the design and a choice made in the assembly stays (the rule `massless`,
//! `given_mass` and `mass_set_here` have for the mass).
//!
//! Each entry of `inherited` saves `collision`, the collision shape the linked design gave the body
//! when the link last read it, and `collision_set_here`, saved only when true, whether
//! `body.collision` set the body in this design. The link's `tree` saves `overrides`, the
//! `physical_override` of each component that has one in the linked design, and
//! `overrides_set_here`, the components whose override was set or cleared in this design, both by
//! the components' ids in the linked design.
//!
//! Older designs have none of these: their linked parts collide and weigh as they did until Update
//! Links reads the design again, which it does even when the file is the same; opening a design
//! never changes them. A shape or an override such a design already has was set there by hand and
//! stays. The last release warns about the newer format number, opens the design with the shapes
//! and overrides it holds, and keeps the four values as unknown fields.
