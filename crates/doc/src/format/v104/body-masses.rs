//! A design saves the masses given to bodies (`body_masses`, kg by body name), set with
//! `body.mass`'s `mass`: such a body weighs that, not its volume times its material's density,
//! in physical properties, the bill of materials, the joint tools and every export, its inertia
//! scaled to it. Older designs give none, so every body weighs what its material says, as before.
//! The last release warns about the newer format number and opens the design with those bodies
//! weighed by their material.
//!
//! Component links save `given_mass` on each entry of `inherited`: the mass the linked design gave
//! the body when the link last read it (`kg`, absent when it gave none). `mass_set_here`, which a
//! link saves for a body left out of the mass (`linked-body-mass-left-out.rs`), covers a mass given
//! in this design too. Older designs have no `given_mass`: their linked bodies weigh what they did
//! until Update Links reads the design again, which it does even when the file is the same. The
//! last release keeps it as an unknown field.
