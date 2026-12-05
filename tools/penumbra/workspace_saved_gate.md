# Named saved-shot migration gate

Run `node --test tools/penumbra/workspace_saved_gate.test.mjs`.

The manual desktop opt-in takes the existing named setup unchanged on a
clean persisted GPU shot. This gate matches that native request form in
`crates/engine/src/cmd/render/jobs.rs`: compare
`render.preflight({setup})` (legacy `gpu-path`) against
`render.preflight({setup, experimental_executor: "penumbra"})`.
Saved job options, bindings and resources remain authoritative. Do not mix
a saved job with transient quality or settings overrides.
An installed Penumbra host does not replace legacy implicitly.

A legacy or Penumbra refusal, different generation/resolution/profile,
parameter warning, or different normalized request/options/resources is
not a migration candidate. A status reply, incomplete receipt or image
with contradictory dimensions cannot replace a genuine `render.preflight`.
Copy the legacy receipt before the second call so a reused RPC buffer
cannot overwrite the baseline. Compare saved coat, denoiser and indirect
clamp receipts as well as options and resource summaries. For opaque
shots, differing advertised dielectric boundary support is not a capture
change; for refractive shots, a capability mismatch remains a blocker.
Equal request captures still say nothing about the rendered image.

In particular, preserve denoise and indirect clamp when the native
Penumbra path refuses them; do not make a shot pass by silently disabling
either control. The gate never writes setup, changes the default,
submits a render or enables fallback. `request_compatible` is a preflight
result only: cold reopen, output parity and staged default migration are
independent gates.

The tests adapt an archived genuine Penumbra preflight to the complete
current reply shape and simulate a matching legacy result; the denoise
refusal text was also observed in the native smoke. These tests are CPU-
only replay and do not qualify any native migration.

## Cold-reopen compatibility

The separate `savedReopenPenumbraGate` requires two independent host session
bindings for the same persisted design bytes, with SHA-256 observed from the
actual file opened by each session. The host, not this headless adapter, must
create the fresh session and compute those digests. Scene generations are
checked independently within each session; they need not match across opens.
Each session checks the exact named settings before and after the two executor
preflights. The gate rejects changes during either check and then compares the
entire persisted settings record and both normalized renderer captures across
the reopen. This catches settings/binding loss and render-resource drift even
if the candidate and legacy preflights agree within both sessions. It does not
write or open files, render pixels or change the default. Tests exercise the
contract with simulated fresh-session bindings; they are not native cold-open
or visual-parity evidence.
