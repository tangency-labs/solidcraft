//! An Unstitch saves `edges` (#34051): points on the edges it opens the body along, in place of
//! `faces` to take out. Designs saved before have no `edges` and take faces out as before; a
//! design without it is written as it was. The last release warns about the newer format number,
//! keeps the field it can't read, and builds such an Unstitch as one with no faces picked: every
//! face of the body its own surface body.
