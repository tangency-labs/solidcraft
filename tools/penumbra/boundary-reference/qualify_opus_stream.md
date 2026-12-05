# Private whole-frame provenance and denoise staging

The optional Linux staging helper in qualify_opus_stream.py holds the exact
bytes of the currently accepted raw EXR for a future denoising candidate.
It is not a new export route and makes no visual quality claims. It follows
the existing nine-region gate; passing regions alone cannot stage anything.

The private runner supplies a penumbra-opus-v-stream-v1 JSON receipt with:

- the current positive job generation and the exact manifest SHA-256;
- the same observed native job identity as the nine region receipts;
- Completed phase, interrupted=false, replaced=false, and all observed
  zero-valued diagnostics;
- one Complete row per canonical native tile origin, in film order, each
  reporting 64 completed ordinals. Invalid, foreign, omitted or repeated
  rows refuse even if an aggregate work counter says 100%;
- the closed raw EXR basename, its SHA-256 and the stream's independently
  bound snapshot EXR digest (both must equal the observed stream bytes).

Call sealed_qualified_master as a context manager with the active generation,
private manifest and all nine receipts. It snapshots the raw EXR into a
Linux anonymous memfd with a strict size cap, hashes the exact bytes during
copy, checks that the original file identification and metadata did not change,
and applies the kernel write/grow/shrink seals. It then independently
decodes the sealed bytes, checks all pixels and compares the nine tiles
bit for bit. No original path is reopened by the prospective denoiser.
Only pass the verified descriptor to a later evaluation subprocess with
pass_fds and a /proc/self/fd reference. Replacing the source pathname does
not mutate those verified bytes; it still invalidates current provenance.
The wrapper checks source, manifest and completion receipt again before
and after yielding. A later caller should publish no derivative from a
context that raises, even if a subprocess returned successfully.

This approach uses about another full EXR's worth of RAM before decoder
working memory. Only stage after budget admission on the private runner;
do not start this alongside heavy renders. Unsupported sealing, failed
or truncated decode, restart/replacement, and changed hashes all refuse.
Use the separate OIDN quality, temporal, coverage and alpha gates to
review any resulting derivative. This helper never launches OIDN,
exports, uploads or authorizes delivery.
