//! Joint Plate (#21885): saves the joint plate's rule set: the resolved Eurocode snapshot, mode,
//! preset, bolt and its options. A snapshot may also carry the company set that tightened it
//! (`company`: its name, base, edge and pitch factors, bolt sizes, plate thicknesses and
//! punching), left out when there is none. Older designs have none and mean the None set; no step.
//! The last release warns about the newer format number, opens what it can read and keeps the rest.
