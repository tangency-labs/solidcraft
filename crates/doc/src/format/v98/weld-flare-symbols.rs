//! A weld's symbol may be saved with the elementary kind `flare_v_butt` or `flare_bevel_butt`: the
//! flare-V and flare-bevel symbols of a butt weld with groove `flare_v` or `flare_bevel` (ISO
//! 2553:2019 Table 1 No. 8 and 9). Older designs never have them: a flare groove weld had no
//! symbol. The last release does not know the two kinds: it warns about the newer format and
//! preserves the weld data it cannot read when saving.
