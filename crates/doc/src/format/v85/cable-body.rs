//! A design can hold a cable's body (part of #3719): a `cable_body` feature in the top
//! assembly's timeline with the id of the saved cable route it follows (`route`). It sweeps the
//! route's outside diameter along the cable where the parts are placed, and is rebuilt as they
//! move. Older designs need no transformation: they have no such feature. The last release warns
//! about the newer format, opens what it can read, and keeps the feature it cannot read when
//! saving.
