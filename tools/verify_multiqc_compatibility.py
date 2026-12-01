#!/usr/bin/env python3

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
from collections.abc import Mapping
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[1]

EXPECTED_MULTIQC_DATASETS: tuple[str, ...] = (
    "multiqc_picard_AlignmentSummaryMetrics",
    "multiqc_picard_baseContent",
    "multiqc_picard_gcbias",
    "multiqc_picard_HsMetrics",
    "multiqc_picard_insertSize",
    "multiqc_picard_dups",
    "multiqc_picard_quality_by_cycle",
    "multiqc_picard_quality_score_distribution",
    "multiqc_picard_QualityYieldMetrics",
    "multiqc_picard_RnaSeqMetrics",
    "multiqc_picard_validatesamfile",
    "multiqc_picard_wgsmetrics",
)


def validate_multiqc_data(data: Mapping[str, Any]) -> list[str]:
    """Validate that MultiQC parsed non-empty metrics for all 12 Picard submodules."""
    raw_data = data.get("report_saved_raw_data")
    if not isinstance(raw_data, Mapping):
        return ["multiqc_data.json is missing report_saved_raw_data object"]

    errors: list[str] = []
    for dataset_key in EXPECTED_MULTIQC_DATASETS:
        dataset = raw_data.get(dataset_key)
        if not isinstance(dataset, Mapping) or not dataset:
            errors.append(f"MultiQC dataset {dataset_key} is missing or empty")
            continue
        if dataset_key == "multiqc_picard_validatesamfile" and not any(
            isinstance(entry, Mapping) and entry.get("file_validation_status") == "pass" for entry in dataset.values()
        ):
            errors.append("MultiQC ValidateSamFile dataset did not record file_validation_status == 'pass'")
    return errors


def resolve_turbo_picard_bin(repo_root: Path = REPO_ROOT) -> Path:
    env_bin = os.environ.get("TURBO_PICARD_BIN")
    if env_bin:
        candidate = Path(env_bin)
        if not candidate.is_file():
            raise FileNotFoundError(f"TURBO_PICARD_BIN does not point to an executable file: {candidate}")
        return candidate

    for profile in ("release", "debug"):
        candidate = repo_root / "target" / profile / "turbo-picard"
        if candidate.is_file():
            return candidate

    raise FileNotFoundError("turbo-picard binary not found; set TURBO_PICARD_BIN or build it first")


def resolve_multiqc_cmd() -> list[str]:
    multiqc_bin = shutil.which("multiqc")
    if multiqc_bin is not None:
        return [multiqc_bin]
    return [sys.executable, "-m", "multiqc"]


def _run_checked(cmd: list[str], env: Mapping[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    proc = subprocess.run(cmd, check=False, env=env, capture_output=True, text=True)
    if proc.returncode != 0:
        detail = proc.stderr.strip() or proc.stdout.strip()
        raise RuntimeError(f"command {' '.join(cmd)} failed ({proc.returncode}): {detail}")
    return proc


def _run_turbo(turbo_bin: Path, command: str, *args: str) -> None:
    env = dict(os.environ)
    env["TURBO_PICARD_REQUIRE_NATIVE"] = "1"
    _run_checked([str(turbo_bin), command, *args], env=env)


def _write_synthetic_inputs(work_dir: Path) -> dict[str, Path]:
    ref_seq = ("AATTACGTAT" * 60) + ("ACGTACGTAC" * 80) + ("GCGCGTACGC" * 60)
    assert len(ref_seq) == 2000

    ref_fa = work_dir / "ref.fa"
    ref_fa.write_text(f">chr1\n{ref_seq}\n", encoding="utf-8")
    (work_dir / "ref.fa.fai").write_text("chr1\t2000\t6\t2000\t2001\n", encoding="utf-8")

    baits = work_dir / "baits.interval_list"
    baits.write_text(
        "@HD\tVN:1.6\tSO:coordinate\n@SQ\tSN:chr1\tLN:2000\nchr1\t101\t350\t+\tbait-1\nchr1\t601\t850\t+\tbait-2\n",
        encoding="utf-8",
    )

    targets = work_dir / "targets.interval_list"
    targets.write_text(
        "@HD\tVN:1.6\tSO:coordinate\n@SQ\tSN:chr1\tLN:2000\nchr1\t121\t320\t+\ttarget-1\nchr1\t621\t820\t+\ttarget-2\n",
        encoding="utf-8",
    )

    ref_flat = work_dir / "refFlat.txt"
    ref_flat.write_text(
        "GENE1\tTX1\tchr1\t+\t100\t1400\t150\t1350\t2\t100,800,\t600,1400,\n",
        encoding="utf-8",
    )

    read_len = 50
    qual1 = "IIIIIIIIIIFFFFFFFFFF::::::::::5555555555EEEEEEEEEE"
    qual2 = "EEEEEEEEEE5555555555::::::::::FFFFFFFFFFIIIIIIIIII"
    assert len(qual1) == read_len
    assert len(qual2) == read_len

    pairs: list[tuple[int, int]] = [
        (120, 210),
        (140, 230),
        (150, 240),
        (150, 240),
        (160, 250),
        (180, 270),
        (200, 290),
        (220, 310),
        (620, 700),
        (650, 730),
        (680, 760),
        (710, 790),
        (740, 820),
        (820, 920),
        (850, 950),
        (850, 950),
        (880, 980),
        (940, 1040),
        (1000, 1100),
        (1060, 1160),
        (1120, 1220),
        (1180, 1280),
        (1240, 1340),
        (1450, 1560),
        (1510, 1620),
        (1570, 1680),
        (1630, 1740),
        (1690, 1800),
        (1750, 1860),
    ]

    sam_lines = [
        "@HD\tVN:1.6\tSO:queryname",
        "@SQ\tSN:chr1\tLN:2000",
        "@RG\tID:rg1\tSM:sample1\tLB:lib1\tPL:ILLUMINA\tPU:unit1",
    ]
    for idx, (p1, p2) in enumerate(pairs):
        seq1 = ref_seq[p1 - 1 : p1 - 1 + read_len]
        seq2 = ref_seq[p2 - 1 : p2 - 1 + read_len]
        tlen = (p2 + read_len) - p1
        sam_lines.append(
            f"pair_{idx}\t99\tchr1\t{p1}\t60\t{read_len}M\t=\t{p2}\t{tlen}\t{seq1}\t{qual1}\tRG:Z:rg1\tMC:Z:{read_len}M\tNM:i:0"
        )
        sam_lines.append(
            f"pair_{idx}\t147\tchr1\t{p2}\t60\t{read_len}M\t=\t{p1}\t{-tlen}\t{seq2}\t{qual2}\tRG:Z:rg1\tMC:Z:{read_len}M\tNM:i:0"
        )

    input_sam = work_dir / "input.sam"
    input_sam.write_text("\n".join(sam_lines) + "\n", encoding="utf-8")

    return {
        "ref_fa": ref_fa,
        "baits": baits,
        "targets": targets,
        "ref_flat": ref_flat,
        "input_sam": input_sam,
    }


def run_multiqc_verification(turbo_bin: Path | None = None) -> tuple[str, list[str]]:
    resolved_bin = resolve_turbo_picard_bin() if turbo_bin is None else turbo_bin
    multiqc_cmd = resolve_multiqc_cmd()

    version_proc = _run_checked([*multiqc_cmd, "--version"])
    multiqc_version = version_proc.stdout.strip() or version_proc.stderr.strip()

    with tempfile.TemporaryDirectory(prefix="turbo-picard-multiqc-") as tmp:
        root = Path(tmp)
        work_dir = root / "work"
        outputs_dir = root / "outputs"
        charts_dir = root / "charts"
        multiqc_dir = root / "multiqc_out"
        work_dir.mkdir()
        outputs_dir.mkdir()
        charts_dir.mkdir()

        inputs = _write_synthetic_inputs(work_dir)
        sample_bam = work_dir / "sample1.bam"
        marked_bam = work_dir / "sample1.marked.bam"

        _run_turbo(
            resolved_bin,
            "SortSam",
            f"I={inputs['input_sam']}",
            f"O={sample_bam}",
            "SORT_ORDER=coordinate",
            "VALIDATION_STRINGENCY=SILENT",
            "QUIET=true",
        )

        common = ("VALIDATION_STRINGENCY=SILENT", "QUIET=true")
        invocations: list[tuple[str, tuple[str, ...]]] = [
            (
                "CollectAlignmentSummaryMetrics",
                (
                    f"I={sample_bam}",
                    f"O={outputs_dir / 'sample1.alignment_summary_metrics'}",
                    f"REFERENCE_SEQUENCE={inputs['ref_fa']}",
                    *common,
                ),
            ),
            (
                "CollectBaseDistributionByCycle",
                (
                    f"I={sample_bam}",
                    f"O={outputs_dir / 'sample1.base_distribution_by_cycle_metrics'}",
                    f"CHART_OUTPUT={charts_dir / 'base_dist.pdf'}",
                    *common,
                ),
            ),
            (
                "CollectGcBiasMetrics",
                (
                    f"I={sample_bam}",
                    f"O={outputs_dir / 'sample1.gc_bias_detail_metrics'}",
                    f"SUMMARY_OUTPUT={outputs_dir / 'sample1.gc_bias_summary_metrics'}",
                    f"CHART_OUTPUT={charts_dir / 'gc_bias.pdf'}",
                    f"REFERENCE_SEQUENCE={inputs['ref_fa']}",
                    *common,
                ),
            ),
            (
                "CollectHsMetrics",
                (
                    f"I={sample_bam}",
                    f"O={outputs_dir / 'sample1.hs_metrics'}",
                    f"BAIT_INTERVALS={inputs['baits']}",
                    f"TARGET_INTERVALS={inputs['targets']}",
                    f"REFERENCE_SEQUENCE={inputs['ref_fa']}",
                    *common,
                ),
            ),
            (
                "CollectInsertSizeMetrics",
                (
                    f"I={sample_bam}",
                    f"O={outputs_dir / 'sample1.insert_size_metrics'}",
                    f"HISTOGRAM_FILE={charts_dir / 'insert_size.pdf'}",
                    *common,
                ),
            ),
            (
                "MarkDuplicates",
                (
                    f"I={sample_bam}",
                    f"O={marked_bam}",
                    f"METRICS_FILE={outputs_dir / 'sample1.markdup_metrics'}",
                    *common,
                ),
            ),
            (
                "MeanQualityByCycle",
                (
                    f"I={sample_bam}",
                    f"O={outputs_dir / 'sample1.mean_quality_by_cycle_metrics'}",
                    f"CHART_OUTPUT={charts_dir / 'mean_qual.pdf'}",
                    *common,
                ),
            ),
            (
                "QualityScoreDistribution",
                (
                    f"I={sample_bam}",
                    f"O={outputs_dir / 'sample1.quality_score_distribution_metrics'}",
                    f"CHART_OUTPUT={charts_dir / 'qual_dist.pdf'}",
                    *common,
                ),
            ),
            (
                "CollectQualityYieldMetrics",
                (
                    f"I={sample_bam}",
                    f"O={outputs_dir / 'sample1.quality_yield_metrics'}",
                    *common,
                ),
            ),
            (
                "CollectRnaSeqMetrics",
                (
                    f"I={sample_bam}",
                    f"O={outputs_dir / 'sample1.rnaseq_metrics'}",
                    f"REF_FLAT={inputs['ref_flat']}",
                    "STRAND_SPECIFICITY=NONE",
                    *common,
                ),
            ),
            (
                "ValidateSamFile",
                (
                    f"I={sample_bam}",
                    f"O={outputs_dir / 'sample1.ValidateSamFile.txt'}",
                    "MODE=SUMMARY",
                    *common,
                ),
            ),
            (
                "CollectWgsMetrics",
                (
                    f"I={sample_bam}",
                    f"O={outputs_dir / 'sample1.wgs_metrics'}",
                    f"REFERENCE_SEQUENCE={inputs['ref_fa']}",
                    *common,
                ),
            ),
        ]

        for command, cmd_args in invocations:
            _run_turbo(resolved_bin, command, *cmd_args)

        _run_checked([*multiqc_cmd, "--force", "--no-ansi", "--outdir", str(multiqc_dir), str(outputs_dir)])

        json_path = multiqc_dir / "multiqc_data" / "multiqc_data.json"
        if not json_path.is_file():
            return multiqc_version, [f"MultiQC did not produce {json_path}"]

        parsed = json.loads(json_path.read_text(encoding="utf-8"))
        if not isinstance(parsed, Mapping):
            return multiqc_version, ["multiqc_data.json top-level value is not an object"]
        errors = validate_multiqc_data(parsed)
        if errors:
            raw_data = parsed.get("report_saved_raw_data")
            present = sorted(raw_data.keys()) if isinstance(raw_data, Mapping) else []
            errors.append(f"Observed report_saved_raw_data keys: {present}")
        return multiqc_version, errors


def main() -> int:
    multiqc_version, errors = run_multiqc_verification()
    if errors:
        for error in errors:
            print(error, file=sys.stderr)
        return 1
    print(f"MultiQC compatibility passed ({multiqc_version}): {len(EXPECTED_MULTIQC_DATASETS)} Picard datasets parsed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
