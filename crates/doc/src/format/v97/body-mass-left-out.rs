//! A design saves the bodies left out of the mass (`massless_bodies`, by body name), set with
//! `body.mass`: a body there only to be seen, such as a cable or tendon drawn along its route,
//! adds no mass, centre of mass or inertia to physical properties, the bill of materials' weight
//! or a physics export. Older designs list none, so every body weighs what its material says, as
//! before. The last release warns about the newer format number and opens the design with those
//! bodies weighed by their material.
