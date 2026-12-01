#!/usr/bin/env python3

from __future__ import annotations

import importlib.util
import sys
import unittest
from pathlib import Path
from typing import Any

MODULE_PATH = Path(__file__).with_name("verify_multiqc_compatibility.py")
SPEC = importlib.util.spec_from_file_location("verify_multiqc_compatibility", MODULE_PATH)
assert SPEC is not None
verify_multiqc_compatibility = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
sys.modules["verify_multiqc_compatibility"] = verify_multiqc_compatibility
SPEC.loader.exec_module(verify_multiqc_compatibility)


def _complete_payload() -> dict[str, Any]:
    raw_data: dict[str, dict[str, dict[str, object]]] = {}
    for dataset in verify_multiqc_compatibility.EXPECTED_MULTIQC_DATASETS:
        if dataset == "multiqc_picard_validatesamfile":
            raw_data[dataset] = {"sample1.ValidateSamFile": {"file_validation_status": "pass", "ERROR_count": 0}}
        else:
            raw_data[dataset] = {"sample1": {"TOTAL_READS": 10}}
    return {"report_saved_raw_data": raw_data}


class VerifyMultiqcCompatibilityTests(unittest.TestCase):
    def test_accepts_complete_twelve_dataset_payload(self) -> None:
        errors = verify_multiqc_compatibility.validate_multiqc_data(_complete_payload())
        assert errors == []

    def test_rejects_missing_or_empty_datasets(self) -> None:
        payload = _complete_payload()
        del payload["report_saved_raw_data"]["multiqc_picard_RnaSeqMetrics"]
        payload["report_saved_raw_data"]["multiqc_picard_dups"] = {}

        errors = verify_multiqc_compatibility.validate_multiqc_data(payload)
        assert errors == [
            "MultiQC dataset multiqc_picard_dups is missing or empty",
            "MultiQC dataset multiqc_picard_RnaSeqMetrics is missing or empty",
        ]

    def test_rejects_failed_validate_sam_status(self) -> None:
        payload = _complete_payload()
        payload["report_saved_raw_data"]["multiqc_picard_validatesamfile"] = {
            "sample1.ValidateSamFile": {"file_validation_status": "fail", "ERROR_count": 1}
        }

        errors = verify_multiqc_compatibility.validate_multiqc_data(payload)
        assert errors == ["MultiQC ValidateSamFile dataset did not record file_validation_status == 'pass'"]

    def test_rejects_missing_report_saved_raw_data(self) -> None:
        errors = verify_multiqc_compatibility.validate_multiqc_data({})
        assert errors == ["multiqc_data.json is missing report_saved_raw_data object"]


if __name__ == "__main__":
    unittest.main()
