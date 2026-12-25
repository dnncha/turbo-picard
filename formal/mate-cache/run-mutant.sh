#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"

check_mutant() {
  local label="$1"
  local cfg="$2"
  local spec="$3"
  local expected="$4"
  set +e
  output="$("$here/run-tlc.sh" "$cfg" "$spec" 2>&1)"
  status=$?
  set -e
  if [ "$status" -eq 0 ]; then
    echo "FAIL: mutant ${label} passed, so the harness cannot fail" >&2
    exit 1
  fi
  if ! grep -q "Invariant ${expected} is violated" <<<"$output"; then
    echo "FAIL: mutant ${label} failed for unexpected reason (expected ${expected})" >&2
    printf '%s\n' "$output" >&2
    exit 1
  fi
  echo "PASS  Mutant ${label} rejected: Invariant ${expected} is violated"
}

check_mutant "MateCacheBroken (drop was_spilled)" "$here/mutants/Broken.cfg" "$here/mutants/MateCacheBroken.tla" "PairsCanonical"
check_mutant "MateCacheUnmarkedEvict (omit mark_spilled on evict)" "$here/mutants/UnmarkedEvict.cfg" "$here/mutants/MateCacheUnmarkedEvict.tla" "PairsCanonical"
check_mutant "MateCacheDropUnpaired (drop unpaired leftover)" "$here/mutants/DropUnpaired.cfg" "$here/mutants/MateCacheDropUnpaired.tla" "FinishedUnpairedComplete"
