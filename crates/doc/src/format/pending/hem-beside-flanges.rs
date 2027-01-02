//! A hem saves `beside_flanges`, one value for each of its `edges`: whether it takes only the part
//! of the edge that the edge flanges before it leave free (#46670). Every new hem has it, as a flange
//! can be put in before it later. Absent, or `false`, the edge is read as before, so an older design
//! needs no rewrite and keeps its hem where it was built, even one that runs into a flange. The last
//! release warns about the newer format number, opens the design and reads every edge as before, so
//! a hem it could not build there it still refuses, or runs into the flange; it keeps the value.
