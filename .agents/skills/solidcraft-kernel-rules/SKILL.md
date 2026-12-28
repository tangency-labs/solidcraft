---
name: solidcraft-kernel-rules
description: "Use when changing geometry, the kernel or solidcore, or any test or golden expectation: one implementation in solidcore, no new fix flags, valid input never becomes a refusal, and test changes only with a derivation."
---

# Kernel rules

The kernel is `solidcore/`. Where code goes is in `.agents/skills/solidcraft-layers/SKILL.md`; these are the rules for changing it.

## A big new kernel feature? Build it in scx
- [scx](https://github.com/tangency-labs/scx) will become the default kernel. A big kernel feature nobody has started goes there, not in `solidcore/`; its open work is in [scx's issues](https://github.com/tangency-labs/scx/issues).
- Fixes to solidcore stay welcome here, and a big kernel PR that is already open can be finished here (CONTRIBUTING.md, "New kernel work goes in scx").

## One implementation
- Every kernel job (an intersection, a fit, a mesh, a STEP reader, a blend) has exactly one implementation, in solidcore. Two implementations of one job is a bug. One feature's math (a cam profile, a flat pattern, shaft spline teeth) is not a kernel job: it goes in a SolidCraft feature crate and calls the kernel through `kernel-api` (`.agents/skills/solidcraft-layers/SKILL.md`).
- Before you write one, search solidcore for the existing one and improve it. Don't add a parallel version beside it.
- When two versions exist, the one that stays is chosen by measurement (results, accuracy, speed), keeping the best parts of each. The other is deleted in the same series.

## No fix flags
- A fix runs always. Don't add an off-by-default switch, a "legacy" mode or a flag that keeps the old wrong path alive.
- When a fix changes results, show which results move and why the new ones are right.

## Valid input never becomes a refusal
- If the old result was a valid solid, the change must still produce a valid result. A new refusal there is a regression.
- A clear, typed refusal that names the reason is right when the old result was invalid (open, non-manifold or self-intersecting), deleted data without saying so, or built nothing.
- Refuse with the reason, never with a bare status code, and never return a wrong body as success.

## Tests
- Never take an expected value from your own run, never loosen a bound to fit what the new code produces, never mark a test `#[ignore]`, and never move a known-failing test's inputs until it passes.
- Changing or deleting a line of an existing test or golden needs a `Test change: <reason>` line in the PR body. The reason derives why the old value was wrong: a certified bound, a rounding analysis, an enclosure, a closed-form answer. "Matches the new output" is not a reason.
- A bound made "only more conservative" still needs that derivation, and the affected units' results unchanged against the latest `main`'s (`solidcore/crates/goldens/README.md`).
- You may always add a new case beside the old one.
- A test fixed by your change: drop its line from `tests/KNOWN_FAILING_TESTS` in the same PR. Kernel cases go in `solidcore/crates/solidcore/tests/kernel_cases/` (`.agents/skills/solidcraft-tests/SKILL.md`).

## Speed
- Run `cargo xtask perf --area <area>` (or `--ladder`) before you push a kernel speed change: it builds your branch and main on your machine and compares the rig's cases side by side. CI does not time pull requests; it compares speed nightly on main and opens an issue naming the cases and the day's merged pull requests (`tests/kernel-cases/README.md`, "The speed and quality gate").

## The PR
- A kernel result change is not a changed default: write `Changes a default: no`.
- Another result raises its family's number: add `crates/kernel/src/result_versions/pending/<family>-<slug>.txt` with one line, `<family>: <why>`. Never edit the table.
- Give expected and measured values, and the unit or rig results before and after.
- Follow `solidcore/AGENTS.md` and its reference docs for the area.
