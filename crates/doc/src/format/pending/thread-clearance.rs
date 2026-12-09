//! A modelled Thread can save `"clearance"`, a length expression (#4087): its whole profile moves
//! that far away from the material, radially, so a printed bolt and nut fit (a hole's thread grows
//! by it, a shaft's shrinks by it; pitch and flanks unchanged). An older design has no clearance
//! and needs no step: its threads keep their own size and save the same bytes. The last release
//! warns about the newer format number and asks for an update instead of building such a thread
//! at the thread's own size, because its typed reading leaves the field out.
