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

cp "$work_dir/secret_input_sample.sam" "$work_dir/other.sam"
"$turbo_bin" verify --files "$work_dir/secret_input_sample.sam" "$work_dir/other.sam" \
  --report-dir "$work_dir/result" --json > "$work_dir/result.json"
python3 - "$work_dir" <<'PYTEST'
import json
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

root = Path(sys.argv[1])
bundle = root / "result"
report = json.loads((root / "result.json").read_text())
assert report == json.loads((bundle / "private.json").read_text())
assert report["verdict"] == "pass" and report["outputs"][0]["records_compared"] == 3
suite = ET.parse(bundle / "junit.xml").getroot()
assert suite.attrib["tests"] == "1" and suite.attrib["errors"] == suite.attrib["failures"] == "0"
for filename in ("report.html", "junit.xml", "summary.md"):
    content = (bundle / filename).read_text()
    assert "secret_input_sample" not in content and str(root) not in content
PYTEST

prefix="${TURBO_PICARD_CONDA_PREFIX:-${MAMBA_ROOT_PREFIX:-}/envs/turbo-picard-ci}"
if [[ -n "${TURBO_PICARD_CONDA_PREFIX:-}" || -d "$prefix" ]]; then
  runner="$(command -v micromamba || command -v mamba)"
  version_args=()
  if [[ -n "${TURBO_PICARD_PICARD_VERSION:-}" ]]; then
    version_args=(--expect-picard "$TURBO_PICARD_PICARD_VERSION")
  fi
  TURBO_PICARD_FALLBACK_COMMAND="\"$runner\" run -p \"$prefix\" picard" \
    "$turbo_bin" verify --json "${version_args[@]}" --report-dir "$work_dir/live" SortSam \
    I="$work_dir/secret_input_sample.sam" O="$work_dir/should_not_exist.sam" \
    SORT_ORDER=queryname VALIDATION_STRINGENCY=SILENT QUIET=true > "$work_dir/live.json" || {
      cat "$work_dir/live.json" >&2
      exit 1
    }
  test ! -e "$work_dir/should_not_exist.sam"
  python3 - "$work_dir/live.json" <<'PYTEST'
import json
import sys
from pathlib import Path

report = json.loads(Path(sys.argv[1]).read_text())
assert report["verdict"] == "pass"
assert report["turbo"]["exit_code"] == report["picard"]["exit_code"] == 0
assert report["outputs"][0]["records_compared"] == 3
print("verify compared all three SortSam records with upstream Picard")
PYTEST

  cp fixtures/markduplicates/basic/input.bam "$work_dir/alignment.bam"
  export TURBO_PICARD_FALLBACK_COMMAND="\"$runner\" run -p \"$prefix\" picard"
  "$turbo_bin" verify --json MarkDuplicates I="$work_dir/alignment.bam" \
    O="$work_dir/marked.bam" M="$work_dir/marked.metrics.txt" CREATE_INDEX=true \
    VALIDATION_STRINGENCY=SILENT QUIET=true > "$work_dir/mark.json"
  "$turbo_bin" verify --json BuildBamIndex I="$work_dir/alignment.bam" \
    VALIDATION_STRINGENCY=SILENT QUIET=true > "$work_dir/index.json"
  cmp fixtures/markduplicates/basic/input.bam "$work_dir/alignment.bam"
  for absent in marked.bam marked.metrics.txt marked.bai alignment.bai alignment.bam.bai; do
    test ! -e "$work_dir/$absent"
  done
  python3 - "$work_dir" <<'PYTEST'
import json
import sys
from pathlib import Path

root = Path(sys.argv[1])
for path, kinds in [
    ("mark.json", ["alignment", "bai_queries", "picard_metrics"]),
    ("index.json", ["bai_queries"]),
]:
    report = json.loads((root / path).read_text())
    assert report["verdict"] == "pass"
    assert report["turbo"]["exit_code"] == report["picard"]["exit_code"] == 0
    assert sorted(row["kind"] for row in report["outputs"]) == kinds
    assert all(row["matched"] and row["records_compared"] == 3 for row in report["outputs"])
    print(f"verify compared {report['command']} against Picard using {', '.join(kinds)}")
PYTEST
fi

echo "verify parity check passed"
