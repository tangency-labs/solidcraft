//! A design saves the masses given to bodies (`body_masses`, kg by body name), set with
//! `body.mass`'s `mass`: such a body weighs that, not its volume times its material's density,
//! in physical properties, the bill of materials, the joint tools and every export, its inertia
//! scaled to it. Older designs give none, so every body weighs what its material says, as before.
//! The last release warns about the newer format number and opens the design with those bodies
//! weighed by their material.
