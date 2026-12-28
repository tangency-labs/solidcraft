//! A cable route's cable is now solved in the frame of its first anchor's part, not the
//! world's, wherever the solve has to pick a side its anchors leave open (the first bow of a
//! slack span with no direction to keep). The Cable feature, Route Check and Accept
//! Installation all solve it so, and a cable whose anchors sit as before on its first part is
//! moved with that part instead of being solved again. Nothing new is saved. A Cable feature of
//! set lengths has its fingerprint salted (`cable_part_frame_salt`), so a design saved before
//! evaluates it once again on open, and a slack cable can rebuild bowed to its other side, with
//! the usual changed-result note and saved-result protection, and no legacy switch; a route with an
//! accepted installation keeps following it. The last release solves in the world's frame
//! again, so the same cables can bow back there.
