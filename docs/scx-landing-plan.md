# Landing scx in SolidCraft: the plan and the working rules

The public plan, with its progress, is [tangency-labs/solidcraft#42580](https://github.com/tangency-labs/solidcraft/issues/42580).
Where the two differ, the issue is right. This file adds the rules we work by. Dates are 2026.

## Target

- scx is the default kernel and runs all new work. What it can't do it refuses; there is no fallback.
- For a few weeks solidcore stays in the same app, only to open existing designs that fail on scx or
  come out with a different shape. The user is told, can file an issue from the message, and can
  open the design with solidcore.
- A design runs on one kernel, never on a mix.
- The maintainers decide on the switch: no common part worse, saved designs open the same, at least
  as fast. (Their comment of 12-28 on #42580. "The same app" is how we read it.)

## Order

1. Groundwork: Rust 1.100 (#42572, merged), the neutral interchange (#42711 and the pull request
   stacked on it), `scx-cadir-model` on crates.io, fewer readers of solidcore's record.
2. The prototype's fixes that help on either kernel, and its format changes through main's process.
3. scx beside solidcore, off by default, chosen per design; the connecting code one family at a time;
   both kernels compared every night.
4. The switch, and solidcore's removal a few weeks later.

## Taking a version of scx

- A release of scx is one exact commit on scx's public main. There is no separate stable branch
  (Brett, 12-28).
- Three confirm it, and any of them can stop it (Brett, 12-28: no yes from them per version):
  - the scx coordinator: the commit is on main, its gate passed, nothing known in it is wrong, API
    breaks are named;
  - the SolidCraft side: SolidCraft builds against the packed crates and passes the tests below;
  - the publishing session: the packages are right. It publishes them.
- SolidCraft's tests before a release: a timed run that also opens a set of saved designs (no API
  break), or the full suite and the whole comparison of saved designs (API break). scx's own gate does not see everything: scx cafe8b1dce
  passed it and made modelled threads 10 to 13 times slower.
- Planned: a short timed set on every scx main that passed its gate, and the full suite every night.
- `scx-cadir-model` is agreed for crates.io, owned by tangency-labs. crates.io for the other 48 crates is
  proposed on #42580 and not agreed yet. The 14-day wait of `docs/dependencies.md` applies to no scx
  crate that tangency-labs owns (the maintainers, 12-28, #42580).
- The model cache is keyed on scx's results digest (`scx_epoch`), so a packed release must give the
  digest of a git checkout of the same commit.

## Prototype builds

- Prereleases come from brett19/solidcraft, only on an scx commit that is on scx main, after the full
  suite and the comparison of saved designs with the build before. Windows app and command-line tool.
- No build goes out with a new silent wrong shape where the build before refused or was right.
- `scx-prototype` is moved to each prerelease's commit.

## Tests

- A test proves the shape within the design's tolerance, with the truth from its input. No digits are
  recorded, and no test is loosened.
- A changed test says why ("Test change:") and has a line in `xtask/port-test-changes.txt`.
- A kernel fix lands in scx with its own test there.
- Behaviour that differs from main is listed in [`scx-behaviour-decisions.md`](scx-behaviour-decisions.md).
