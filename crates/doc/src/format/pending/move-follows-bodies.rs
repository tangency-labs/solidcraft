//! A `move` feature can carry `follows_bodies`: its turn is about the moved bodies' own centre,
//! and the value is `origin` less that centre as the move was made. The turn then goes where the
//! earlier steps leave the bodies. Older designs have none and turn about `origin`, so nothing in
//! them is rewritten. The last release warns about the newer format number, opens what it can
//! read and keeps the rest: it turns about `origin`, where the bodies were when the move was made.
