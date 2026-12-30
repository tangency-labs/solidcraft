//! A Fillet and a Chamfer save `ends`: how they end at the end of a picked edge past which the part goes on
//! (scx PF9234, behaviour decisions 206 and 216): `stop_at_wall` (a new one's), `as_before`, `square` or `run_on`, always written. An older
//! design has none and reads as `as_before`, so its fillets and chamfers rebuild as they were; the word is
//! written at the next save, so that a later default never changes them. Where any end asks for `square` or
//! `run_on`, `end_styles` lists each end's own rule: its place (`vertex`), the direction the edge leaves it
//! in (`along`), its `end`, and `picked` where the user chose it for that end rather than the last build
//! recording what it used.
//! The last release warns about the newer format number, opens what it can read and keeps the rest: it
//! ignores both and ends every fillet and chamfer as before.
