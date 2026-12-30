//! A revolve and a sweep can take a thin wall along sketch curves as their profile, saved as
//! `thin` with the same fields as a thin extrude's, and only when there is one. A design without
//! it turns or sweeps its profiles, as it always did. The last release warns and preserves `thin`
//! on save, but builds the feature from the sketch's closed profiles instead of the wall, or
//! reports that it has no profile when the wall's curves are open.
