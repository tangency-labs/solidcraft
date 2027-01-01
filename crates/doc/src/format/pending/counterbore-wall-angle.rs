//! A hole's counterbore, near or far, may say how far its wall leans out from the hole's axis
//! (`cb_angle`, #37694), with `cb_diameter` the seat's at its floor. Older designs have none:
//! their counterbores keep the straight wall they were drilled with, and nothing in them is
//! rewritten. The last release opens a design that has one with a warning about the newer format,
//! drills the counterbore with a straight wall, and puts `cb_angle` back in the file when saving.
