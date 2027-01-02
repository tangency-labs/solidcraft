//! A design may save `body_mass_caveats`: records that a [`Document::body_masses`] entry no longer
//! describes every solid on that body name after a join, pattern join, mirror combine or split.
//! Older designs have none, and every body weighs as before with no extra messages. The last
//! release warns about the newer format number, opens the design and keeps the field for the next
//! save.