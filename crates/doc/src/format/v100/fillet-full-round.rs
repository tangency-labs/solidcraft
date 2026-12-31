//! A fillet with style `full_round` saves three ordered face picks (side, end, side)
//! and omits the radius. The current walls set the size every time it rebuilds.
//! Existing fillets read as before. The last release warns about the newer
//! format, opens what it can read and keeps the rest, including the unknown style.
