#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

cargo build -q -p turbo-picard-cli --bin turbo-picard
target_dir="${CARGO_TARGET_DIR:-$repo_root/target}"
turbo_bin="$target_dir/debug/turbo-picard"
test -x "$turbo_bin"

work_dir="$(mktemp -d "${TMPDIR:-/tmp}/turbo-picard-verify-parity.XXXXXX")"
trap 'rm -rf "$work_dir"' EXIT

cp fixtures/markduplicates/basic/input.sam "$work_dir/secret_input_sample.sam"

help_output="$("$turbo_bin" verify --help)"
printf '%s\n' "$help_output" | grep -q -- '--shareable-report'

set +e
unavail_output="$(
  TURBO_PICARD_FALLBACK_COMMAND="$work_dir/missing-picard" \
    "$turbo_bin" verify --json SortSam \
    I="$work_dir/secret_input_sample.sam" \
    O="$work_dir/should_not_exist.sam" \
    SORT_ORDER=queryname
)"
unavail_rc=$?
set -e
test "$unavail_rc" -eq 2
printf '%s\n' "$unavail_output" | grep -q '"verdict": "unavailable"'

cat >"$work_dir/picard-match.sh" <<SCRIPT
#!/bin/sh
exec "$turbo_bin" "\$@"
SCRIPT
chmod +x "$work_dir/picard-match.sh"

pass_output="$(
  TURBO_PICARD_FALLBACK_COMMAND="$work_dir/picard-match.sh" \
    "$turbo_bin" verify --json SortSam \
    -I "$work_dir/secret_input_sample.sam" \
    --output "$work_dir/should_not_exist.sam" \
    --sort-order queryname \
    --quiet
)"
printf '%s\n' "$pass_output" | grep -q '"verdict": "pass"'
test ! -e "$work_dir/should_not_exist.sam"

cat >"$work_dir/picard-diff.sh" <<SCRIPT
#!/bin/sh
out=''
for arg in "\$@"; do
  case "\$arg" in OUTPUT=*) out="\${arg#OUTPUT=}" ;; esac
done
cp "$work_dir/secret_input_sample.sam" "\$out"
SCRIPT
chmod +x "$work_dir/picard-diff.sh"

set +e
diff_output="$(
  TURBO_PICARD_FALLBACK_COMMAND="$work_dir/picard-diff.sh" \
    "$turbo_bin" verify --json SortSam \
    -I "$work_dir/secret_input_sample.sam" \
    --output "$work_dir/should_not_exist.sam" \
    --sort-order queryname \
    --quiet
)"
diff_rc=$?
set -e
test "$diff_rc" -eq 1
printf '%s\n' "$diff_output" | grep -q '"verdict": "mismatch"'
test ! -e "$work_dir/should_not_exist.sam"

share_output="$(
  TURBO_PICARD_FALLBACK_COMMAND="$work_dir/picard-match.sh" \
    "$turbo_bin" verify --shareable-report SortSam \
    -I "$work_dir/secret_input_sample.sam" \
    --output "$work_dir/should_not_exist.sam" \
    --sort-order queryname \
    --quiet
)"
printf '%s\n' "$share_output" | grep -q '# turbo-picard verify report'
printf '%s\n' "$share_output" | grep -q 'verdict.*`pass`'
if printf '%s\n' "$share_output" | grep -qF "$work_dir"; then
  echo "shareable report leaked working directory path" >&2
  exit 1
fi
if printf '%s\n' "$share_output" | grep -qF 'secret_input_sample.sam'; then
  echo "shareable report leaked input filename" >&2
  exit 1
fi

echo "verify parity check passed"
