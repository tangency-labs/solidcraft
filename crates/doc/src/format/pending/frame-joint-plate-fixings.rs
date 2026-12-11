//! Joint Plate (#21885): saves a joint plate's fixing (`fixing`: bolt, rivet, setscrew or
//! plug_weld, left out for bolts), a setscrew's `thread` without a rule set, the members' steel
//! grade in the rule set (`steel`, S355 when missing), and the rule set snapshot's setscrew
//! thread engagement limit (`rules.snapshot.setscrew_engagement`, missing in snapshots made
//! before setscrews). Older plates have no `fixing` and hold bolts; no step.
//! The last release warns about the newer format number, opens what it can read and keeps the rest.
