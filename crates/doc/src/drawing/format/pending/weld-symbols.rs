//! Drawings save their weld symbols (W50, #24180): `weld_symbols` on their views, each naming a weld
//! of its view's design by id, with its elbow on paper and where along the weld's joint its arrow
//! lands. What a symbol says is read from its weld and never saved. An older drawing has none and
//! opens unchanged. The last release warns about the newer format number, opens what it can read
//! and keeps the rest: it sets the weld symbols aside and writes them back when it saves.
