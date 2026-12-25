#!/usr/bin/env bash
# Whether the change from commit $1 to commit $2 is one the macOS check (macos-check.yml) compiles
# for: exit 0 if it is, 1 if not. It is when it changes a Rust file named for macOS, a line of Rust
# or of a Cargo.toml that names macOS or its libraries, or their packages in Cargo.lock. Tests don't
# count: the check does not compile them. Not seen: a package in Cargo.lock whose dependency list alone
# changes, more than three lines below its name.
set -euo pipefail
base=$1 head=$2
# A change that can't be compared is checked.
git diff --name-only "$base" "$head" > /dev/null || exit 0
libraries='objc2?|block2|dispatch2|cocoa|core-foundation|core_foundation|core-graphics|core_graphics|security-framework|security_framework'
code=(':(glob)apps/**/*.rs' ':(glob)crates/**/*.rs' ':(glob)vendor/**/*.rs' ':(glob)solidcore/crates/**/*.rs' ':(glob)**/Cargo.toml' 'Cargo.toml'
  ':(exclude,glob)**/tests/**' ':(exclude,glob)**/*_tests/**' ':(exclude,glob)**/tests.rs' ':(exclude,glob)**/*_tests.rs')
# Every grep reads to the end: one that stops early (-q) fails a large diff under pipefail.
git diff --no-renames --name-only "$base" "$head" -- "${code[@]}" | grep -E '(^|[/_])macos([/_.]|$)' && exit 0
git diff --no-renames "$base" "$head" -- "${code[@]}" \
  | grep -E "^[+-].*(target_os *= *\"macos\"|target_vendor *= *\"apple\"|platform::macos|\\b($libraries)\\b|\\bobjc2_)" && exit 0
git diff "$base" "$head" -- Cargo.lock | grep -E "^[ +-]name = \"($libraries)([a-z0-9_-]*)\"" && exit 0
exit 1
