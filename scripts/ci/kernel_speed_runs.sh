#!/usr/bin/env bash
# The Kernel speed nightly's runs on this branch's main, newest first, as JSON: [{"id", "head_sha",
# "created_at"}], for kernel_speed_long_term.py. An empty list when GitHub doesn't answer, so the
# nightly itself goes on. A run by hand on another branch reads main's runs too, and then its own run
# is added, as the last night.
set -euo pipefail
runs=$(gh api "repos/$GITHUB_REPOSITORY/actions/workflows/kernel-speed-nightly.yml/runs?branch=main&per_page=100" \
  --jq '[.workflow_runs[] | select(.head_repository.full_name == "'"$GITHUB_REPOSITORY"'") | {id, head_sha, created_at}]') || runs='[]'
jq --argjson id "$GITHUB_RUN_ID" --arg sha "$GITHUB_SHA" --arg now "$(date -u +%FT%TZ)" \
  'if any(.[]; .id == $id) then . else [{id: $id, head_sha: $sha, created_at: $now}] + . end' <<<"${runs:-[]}"
