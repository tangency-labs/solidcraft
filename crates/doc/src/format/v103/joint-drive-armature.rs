//! A joint value's dynamics also save its armature (the rotor inertia a motor adds, `armature`)
//! and a position drive (`drive`: stiffness, damping, target), set with `joint.dynamics`, which
//! the OpenUSD physics export writes. Older designs have neither, so their joints have no drive
//! and no armature, as before. The last release warns about the newer format number and opens
//! the design without them.
