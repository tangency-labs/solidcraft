//! Linked face names keep Split Face and Fold piece-role prefixes inside piece qualifiers
//! (`F<fid>:split:link:<digest>`, `F<fid>:fold:link:<digest>`) instead of flattening them to plain
//! `F<fid>:link:<digest>`, so linked split pieces stay distinct when resolving appearances and
//! references (#26115). Older designs saved with plain `F<fid>:link:<digest>` qualifiers need no
//! rewrite: linked faces still carry that form as a synonym, and face appearance lookup recognises
//! legacy split-piece synonym matches so previously saved assemblies show each strip's own colour
//! on reopen. The last release opens a design saved with this change with a warning about the
//! newer format number, reads all features, and falls back to saved pick points for faces whose
//! new `split:link:` / `fold:link:` qualifier it does not recognise (`crates/doc/src/newer_file.rs`).
