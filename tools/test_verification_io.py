from __future__ import annotations

import hashlib
import json
import statistics
import unittest
from pathlib import Path

from tools.build_marketing_site import verification_io_table

ROOT = Path(__file__).resolve().parents[1]
RESULTS = ROOT / "benchmarks/verification-io/2026-12-19-colab.json"


class VerificationIoTests(unittest.TestCase):
    def test_published_results_use_all_measured_runs(self) -> None:
        data = json.loads(RESULTS.read_text())
        readme = RESULTS.with_name("README.md").read_text()
        assert hashlib.sha256(RESULTS.read_bytes()).hexdigest() in readme
        assert data["candidate_commit"] in readme
        assert data["records"] == 2_000_000
        assert data["repeats"] == 5
        assert data["warmups"] == 1
        assert data["threads"] == 2
        assert data["input"]["bytes"] == 590_280_710
        table = verification_io_table(data)
        assert table in (ROOT / "docs/site/evidence/index.html").read_text()
        cases = data["cases"]
        assert set(cases) == {"checksum", "alignment-replay", "existing-files"}
        for case, versions in cases.items():
            assert set(versions) == ({"candidate"} if case == "existing-files" else {"candidate", "baseline"})
            command = versions["candidate"]["runs"][0]["argv"]
            expected = {"checksum": "CREATE_MD5_FILE=true", "alignment-replay": "verify", "existing-files": "--files"}
            assert expected[case] in command
            for sample in versions.values():
                runs = sample["runs"]
                assert len(runs) == data["repeats"]
                assert all(row["argv"] == command for row in runs)
                seconds = statistics.median(row["wall_seconds"] for row in runs)
                rss = statistics.median(row["peak_rss_kib"] for row in runs)
                assert sample["median_seconds"] == seconds > 0
                assert sample["median_peak_rss_kib"] == rss > 0
                assert f"{seconds:.3f} s" in table
                assert f"{seconds:.3f} s" in readme
                assert f"{rss / 1024:.3f}".rstrip("0").rstrip(".") + " MiB" in table
