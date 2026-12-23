//! A sheet metal bend saves `keeps_overhang` where a cut left a strip of a panel past the bend's
//! end: that strip is the part's own, not a corner the bend parts from its panel, and stays
//! (#37295). It is saved with the built model only, never with the features, so an older design
//! needs no step: one without it is built again as it opens, which sets it. The last release warns
//! about the newer format number and builds the model again without it, so the strip is missing
//! there (85009.27 mm³ of 85101.27 in the issue's part). Saved from there and opened here, the
//! strip is back.
