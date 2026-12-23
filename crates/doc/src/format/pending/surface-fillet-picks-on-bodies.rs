//! A Surface Fillet and a Surface Chamfer save `picks_on_bodies: true` (#37978): each of their two
//! points is kept in the frame of the body it is on, as a Surface Extend's are. Designs saved
//! before it have no `picks_on_bodies`, and both points are read as they always were, in the frame
//! of the first surface, so they need no rewriting. In every design a round or bevel made alone
//! (`trim` none) now goes where the surfaces are shown: an older one between surfaces of a moved
//! part moves there, and rebuilds once with a note that it came out differently. The last release
//! warns about the newer format number, keeps the field it can't read, and reads both points in
//! the frame of the first surface: with the two surfaces in parts placed apart it can round
//! another corner.
