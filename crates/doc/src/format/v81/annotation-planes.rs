//! Save the design's model annotations (RFC 0025): `annotations`, with each component's ISO or ASME
//! choice (`standards`) and its annotation planes (`planes`), each with its sketch, feature control
//! frames and datum features attached to faces and edges by persistent name. Older designs have
//! none and open exactly as before: a missing `annotations` is empty, and nothing is rewritten.
//! The last release warns about the newer format number, opens the design with its geometry and
//! keeps the `annotations` section it can't read, writing it back unchanged when it saves.
