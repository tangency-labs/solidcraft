# Opus mesh-byte provenance

A native occurrence inventory can preserve the original IDs, triangle counts, bounds, saved material bindings and saved master while somebody has changed the actual triangles. Use the separate mesh provenance check on both read-only archive files before interpreting an inventory pass as source fidelity.

```sh
python3 tools/penumbra/opus_mesh_provenance.py ORIGINAL.sc CANDIDATE.sc --require-unchanged-originals
python3 tools/penumbra/opus_mesh_provenance_tests.py
```

The caller provides the authoritative original. The tool does not authorize or modify files. It verifies referenced archive blobs against their native content addresses, checks format and index range, and compares original mesh definitions by their document feature and definition name. It distinguishes exact bytes, positions, triangle indices, corner normals and counts. Original feature/occurrence records and the original saved master are checked separately. ZIP contents are never extracted. Receipts disclose aggregate counts only, not private IDs, hashes or coordinates.

## Qualified diagnostic findings

- The archived original compared with itself passed the exact mesh provenance gate: all 511 referenced mesh definitions remain byte-identical.
- The existing 701-body Opus V perimeter compatibility copy contains all 511 original mesh definitions and 190 additions. It retained the original master and its original feature/occurrence metadata. **510** original mesh blobs are byte-identical. Exactly **one** original blob differs, in its triangle-index bytes alone. Position bytes, normal bytes, and vertex/triangle counts did not change.
- The strict preservation gate therefore correctly rejects that copy, independently of whether it repeats a historical successful compatibility image. An exact native saved-intent comparison and a connectivity-repaired derivative can both be useful, but they prove different things.

This is archival diagnostics, not proof of load-time native fidelity, optical correctness or any Final render. No source was changed.
