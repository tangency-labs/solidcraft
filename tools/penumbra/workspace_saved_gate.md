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
or different normalized request/options/resource summaries is not a
migration candidate. In particular, preserve denoise and indirect clamp
when the native Penumbra path refuses them; do not make a shot pass by
silently disabling either control. The gate never writes setup, changes the
default, submits a render or enables fallback. `request_compatible` is a
preflight result only: cold reopen, output parity and staged default
migration are independent gates.

The tests adapt an archived genuine Penumbra status to emulate preflight
and simulate a matching legacy result; the denoise refusal text was also
observed in the native smoke. These tests are CPU-only replay and do not
qualify any native migration.
