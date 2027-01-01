from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path
from typing import TYPE_CHECKING, Any

import pytest

if TYPE_CHECKING:
    from tools import duel
else:
    import duel

HOST = {"cpu_model": "Test CPU", "nproc": 8, "mem_gb": 50, "os": "linux"}


def timing(tool: str, wall: float, *, run_id: str = "20261122T000000Z-a", **extra: object) -> dict[str, Any]:
    record: dict[str, Any] = {
        "schema": duel.SCHEMA,
        "kind": "timing",
        "run_id": run_id,
        "git_sha": "abc123",
        "host": HOST,
        "threads": 8,
        "task": "wgs",
        "dataset": "30x",
        "tool": tool,
        "variant": "default",
        "repeat": "1",
        "wall_s": wall,
        "user_s": wall * 2,
        "sys_s": 0.0,
        "peak_tree_rss_bytes": 100 * 2**20,
        "exit_code": 0,
        "thread_cpu_s": {"turbo-picard": wall * 2},
    }
    record.update(extra)
    return record


def tools() -> duel.Tools:
    return duel.Tools("tp", "picard", "riker", "dupblaster", "fastdup", "samtools")


class PlanTests(unittest.TestCase):
    def test_plan_races_every_competitor_and_picard_reference(self) -> None:
        ds = duel.Dataset("4x", "/d/4x.bam", "/d/4x.qg.bam", picard_reference=True, repeats=3, warmup=True)
        plan = duel.build_plan([ds], duel.Context("/r.fa", tools(), 8), "/w", list(duel.TASKS))
        by_task: dict[str, set[str]] = {}
        for trial in plan:
            by_task.setdefault(trial.task, set()).add(trial.tool)
        assert by_task["wgs"] == {"turbo-picard", "riker", "picard"}
        assert by_task["multi"] == {"turbo-picard", "riker", "picard"}
        assert by_task["markdup-coord"] == {"turbo-picard", "fastdup", "samtools", "dupblaster", "picard"}
        assert by_task["markdup-qgroup"] == {"turbo-picard", "dupblaster", "picard"}
        turbo = [t for t in plan if t.tool == "turbo-picard"]
        assert all(t.env.get("TURBO_PICARD_REQUIRE_NATIVE") == "1" for t in turbo)
        assert all(t.repeats == 1 for t in plan if t.tool == "picard")

    def test_picard_bundle_runs_wgs_separately_because_picard_rejects_it_in_cmm(self) -> None:
        ds = duel.Dataset("4x", "/d/4x.bam", None, picard_reference=True, repeats=1, warmup=False)
        plan = duel.build_plan([ds], duel.Context("/r.fa", tools(), 8), "/w", ["multi"])
        picard = next(t for t in plan if t.tool == "picard")
        cmm, wgs = picard.shell.split(" && ")
        assert "PROGRAM=CollectWgsMetrics" not in cmm
        assert "CollectWgsMetrics" in wgs
        assert "COUNT_UNPAIRED=true" in wgs
        turbo = next(t for t in plan if t.tool == "turbo-picard")
        assert "PROGRAM=CollectWgsMetrics" in turbo.shell

    def test_perf_symbols_drop_trailing_report_columns(self) -> None:
        rows = duel.parse_perf_report("    19.40%  turbo-picard  turbo-picard  [.] <GcBias>::new        -      -")
        assert rows[0]["symbol"] == "<GcBias>::new"

    def test_qgroup_task_is_skipped_without_query_grouped_input(self) -> None:
        ds = duel.Dataset("30x", "/d/30x.bam", None, picard_reference=False, repeats=2, warmup=False)
        plan = duel.build_plan([ds], duel.Context("/r.fa", tools(), 8), "/w", ["markdup-qgroup"])
        assert plan == []

    def test_dataset_spec_parses(self) -> None:
        ds = duel.parse_dataset("name=15x,coord=/a.bam,qgroup=/b.bam,picard=true,repeats=2,warmup=false")
        assert ds == duel.Dataset("15x", "/a.bam", "/b.bam", picard_reference=True, repeats=2, warmup=False)


class ParserTests(unittest.TestCase):
    def test_stat_ticks_survive_spaces_in_thread_names(self) -> None:
        stat = "42 (tokio worker 3) S 1 2 3 4 5 6 7 8 9 10 250 50 0 0"
        assert duel.parse_stat_ticks(stat) == ("tokio worker 3", 300)

    def test_status_rss_in_bytes(self) -> None:
        assert duel.parse_status_rss("Name:\tx\nVmRSS:\t  2048 kB\n") == 2048 * 1024

    def test_perf_report_rows_are_ranked(self) -> None:
        text = "\n".join(
            [
                "# Overhead  Command  Shared Object  Symbol",
                "    12.50%  turbo-picard  turbo-picard  [.] wgs_metrics::accumulate",
                "    40.00%  turbo-picard  libdeflate.so  [.] deflate_decompress_bmi2",
                "     1.00%  bash  [kernel.kallsyms]  [k] clear_page",
            ]
        )
        rows = duel.parse_perf_report(text)
        assert rows[0]["symbol"] == "deflate_decompress_bmi2"
        assert [r["pct"] for r in rows] == [40.0, 12.5, 1.0]

    def test_numeric_deviation_matches_snake_case_fields(self) -> None:
        rows = duel.numeric_deviation(
            {"MEAN_COVERAGE": "30.0", "PCT_EXC_DUPE": "0.1", "SAMPLE": "x"},
            {"mean_coverage": "30.0", "pct_exc_dupe": "0.2"},
        )
        assert rows[0][0] == "PCT_EXC_DUPE"
        assert abs(rows[0][3] - 1.0) < 1e-9
        assert rows[1][3] == 0.0

    def test_picard_metrics_parse_first_row(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "m.txt"
            path.write_text("## htsjdk\n\n## METRICS CLASS\tx\nA\tB\n1\t2\n\n")
            assert duel.parse_picard_metrics(path) == {"A": "1", "B": "2"}


class ReportTests(unittest.TestCase):
    def test_speed_loss_names_rival_ratio_and_diagnosis(self) -> None:
        records = [timing("turbo-picard", 200.0), timing("riker", 150.0), timing("picard", 2000.0)]
        markdown, losses = duel.render_scoreboard(records, "20261122T000000Z-a")
        speed = [loss for loss in losses if loss["kind"] == "speed"]
        assert len(speed) == 1
        assert "riker" in speed[0]["summary"]
        assert "1.33x slower" in speed[0]["summary"]
        assert "cores busy" in speed[0]["diagnosis"]
        assert "10.0x" in markdown

    def test_no_loss_when_turbo_wins_everything(self) -> None:
        records = [
            timing("turbo-picard", 100.0, peak_tree_rss_bytes=50 * 2**20),
            timing("riker", 150.0),
        ]
        markdown, losses = duel.render_scoreboard(records, "20261122T000000Z-a")
        assert losses == []
        assert "None." in markdown

    def test_memory_loss_is_reported_even_when_faster(self) -> None:
        records = [
            timing("turbo-picard", 100.0, peak_tree_rss_bytes=400 * 2**20),
            timing("riker", 150.0, peak_tree_rss_bytes=100 * 2**20),
        ]
        _, losses = duel.render_scoreboard(records, "20261122T000000Z-a")
        assert [loss["kind"] for loss in losses] == ["memory"]

    def test_refused_native_path_is_the_worst_speed_loss(self) -> None:
        records = [timing("turbo-picard", 1.0, exit_code=3), timing("dupblaster", 50.0)]
        _, losses = duel.render_scoreboard(records, "20261122T000000Z-a")
        assert losses[0]["kind"] == "refused"

    def test_accuracy_loss_outranks_everything_and_fails_report(self) -> None:
        records = [
            timing("turbo-picard", 200.0),
            timing("riker", 150.0),
            {
                "schema": duel.SCHEMA,
                "kind": "accuracy",
                "run_id": "20261122T000000Z-a",
                "git_sha": "abc123",
                "task": "wgs",
                "dataset": "30x",
                "tool": "turbo-picard",
                "variant": "default",
                "against": "picard",
                "verdict": "differs",
                "detail": {},
            },
        ]
        _, losses = duel.render_scoreboard(records, "20261122T000000Z-a")
        assert losses[0]["kind"] == "accuracy"
        with tempfile.TemporaryDirectory() as tmp:
            results = Path(tmp) / "r.jsonl"
            results.write_text("".join(json.dumps(r) + "\n" for r in records))
            status = duel.main(
                [
                    "report",
                    "--ledger",
                    str(Path(tmp) / "ledger.jsonl"),
                    "--add",
                    str(results),
                    "--scoreboard",
                    str(Path(tmp) / "S.md"),
                    "--losses",
                    str(Path(tmp) / "l.json"),
                ]
            )
            assert status == 1
            losses_file = json.loads((Path(tmp) / "l.json").read_text())
            assert losses_file["losses"][0]["kind"] == "accuracy"

    def test_trend_against_previous_run(self) -> None:
        records = [
            timing("turbo-picard", 300.0, run_id="20261101T000000Z-a"),
            timing("turbo-picard", 150.0, run_id="20261122T000000Z-b"),
            timing("riker", 200.0, run_id="20261122T000000Z-b"),
        ]
        markdown, _ = duel.render_scoreboard(records, "20261122T000000Z-b")
        assert "300.0s → 150.0s (2.00x)" in markdown

    def test_turbo_only_rerun_still_races_carried_over_rivals(self) -> None:
        records = [
            timing("turbo-picard", 300.0, run_id="20261122T000000Z-a"),
            timing("riker", 200.0, run_id="20261122T000000Z-a"),
            timing("turbo-picard", 150.0, run_id="20261123T000000Z-b"),
        ]
        markdown, losses = duel.render_scoreboard(records, "20261123T000000Z-b")
        assert "riker (from 20261122T000000Z-a)" in markdown
        assert [loss["kind"] for loss in losses] == []
        slower = [*records, timing("turbo-picard", 250.0, run_id="20261124T000000Z-c")]
        _, losses = duel.render_scoreboard(slower, "20261124T000000Z-c")
        assert [loss["kind"] for loss in losses] == ["speed"]

    def test_partial_rerun_preserves_omitted_dataset_cells_and_losses(self) -> None:
        other_host = {"cpu_model": "Other CPU", "nproc": 8, "mem_gb": 50, "os": "linux"}
        records = [
            timing("turbo-picard", 200.0, run_id="20261122T000000Z-other", dataset="10x", host=other_host),
            timing("turbo-picard", 300.0, run_id="20261123T000000Z-a", dataset="4x", task="wgs"),
            timing("riker", 200.0, run_id="20261123T000000Z-a", dataset="4x", task="wgs"),
            timing(
                "turbo-picard",
                1.0,
                run_id="20261123T000000Z-a",
                dataset="15x",
                task="markdup-qgroup",
                exit_code=3,
            ),
            timing(
                "dupblaster",
                50.0,
                run_id="20261123T000000Z-a",
                dataset="15x",
                task="markdup-qgroup",
            ),
            timing("turbo-picard", 400.0, run_id="20261123T000000Z-a", dataset="15x", task="multi"),
            timing("riker", 150.0, run_id="20261123T000000Z-a", dataset="15x", task="multi"),
            {
                "schema": duel.SCHEMA,
                "kind": "profile",
                "run_id": "20261123T000000Z-a",
                "git_sha": "abc123",
                "host": HOST,
                "task": "multi",
                "dataset": "15x",
                "tool": "turbo-picard",
                "variant": "default",
                "hot": [{"pct": 42.5, "dso": "turbo-picard", "symbol": "hotspot_fn"}],
            },
            {
                "schema": duel.SCHEMA,
                "kind": "accuracy",
                "run_id": "20261123T000000Z-a",
                "git_sha": "abc123",
                "task": "multi",
                "dataset": "15x",
                "tool": "turbo-picard",
                "variant": "default",
                "against": "picard",
                "verdict": "exact",
                "detail": {},
            },
            timing("turbo-picard", 150.0, run_id="20261124T000000Z-b", dataset="4x", task="wgs"),
        ]
        markdown, losses = duel.render_scoreboard(records, "20261124T000000Z-b")
        assert "## markdup-qgroup · 15x · Test CPU x8" in markdown
        assert "## multi · 15x · Test CPU x8" in markdown
        assert "10x · Other CPU" not in markdown
        assert "**turbo-picard** (from 20261123T000000Z-a)" in markdown
        assert [(loss["kind"], loss["task"], loss["dataset"]) for loss in losses] == [
            ("refused", "markdup-qgroup", "15x"),
            ("speed", "multi", "15x"),
        ]
        assert losses[1]["hot"] == ["42.5% hotspot_fn"]
        multi_section = markdown.split("## multi · 15x · Test CPU x8")[1].split("## wgs · 4x")[0]
        assert "turbo-picard trend on this host" not in multi_section
        expected_row = "| 2 | **turbo-picard** (from 20261123T000000Z-a) | default | 400.0 | 800.0 | 100 |  | exact |"
        assert expected_row in multi_section

    def test_scratch_is_emptied_between_rounds_and_after_a_task(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "4x" / "markdup-coord"
            (out / "scratch" / "st-sort").mkdir(parents=True)
            (out / "scratch" / "st-sort" / "leftover.tmp").write_bytes(b"x" * 64)
            (out / "turbo.md.bam").write_bytes(b"bam")
            trial = duel.Trial(
                "markdup-coord",
                "4x",
                "turbo-picard",
                "default",
                "true",
                {},
                {"bam": str(out / "turbo.md.bam")},
                1,
                False,
                "true",
            )
            duel.clean_outputs(trial)
            assert list((out / "scratch").iterdir()) == []
            (out / "scratch" / "again.tmp").write_bytes(b"y")
            (out / "turbo.md.bam").write_bytes(b"bam")
            duel.drop_bulky_outputs([trial])
            assert list((out / "scratch").iterdir()) == []
            assert not (out / "turbo.md.bam").exists()

    def test_ledger_rejects_unknown_records(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "l.jsonl"
            path.write_text(json.dumps({"schema": 99, "kind": "timing"}) + "\n")
            with pytest.raises(ValueError, match=r"l\.jsonl:1"):
                duel.load_records([path])

    def test_ledger_add_is_idempotent(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            results = Path(tmp) / "r.jsonl"
            ledger = Path(tmp) / "ledger.jsonl"
            results.write_text(json.dumps(timing("turbo-picard", 1.0)) + "\n" + json.dumps(timing("riker", 2.0)) + "\n")
            for _ in range(2):
                duel.main(
                    [
                        "report",
                        "--ledger",
                        str(ledger),
                        "--add",
                        str(results),
                        "--scoreboard",
                        str(Path(tmp) / "S.md"),
                        "--losses",
                        str(Path(tmp) / "l.json"),
                    ]
                )
            assert len(ledger.read_text().splitlines()) == 2


REPO = Path(__file__).resolve().parent.parent


def write_full_multi_bundle(
    picard_prefix: Path,
    *,
    turbo_prefix: Path | None = None,
    riker_prefix: Path | None = None,
    drift_turbo_isize: bool = False,
    drift_riker_gcbias: bool = False,
    riker_mean_q_with_read_end: bool = True,
) -> None:
    wgs_text = (
        "## htsjdk\n\n"
        "## METRICS CLASS\tpicard.analysis.WgsMetrics\n"
        "GENOME_TERRITORY\tMEAN_COVERAGE\tPCT_EXC_DUPE\tPCT_10X\n"
        "1000\t30.0\t0.05\t0.98\n\n"
        "## HISTOGRAM\tjava.lang.Integer\n"
        "coverage\thigh_quality_coverage_count\n"
        "30\t1000\n"
    )
    align_text = (
        "## htsjdk\n\n"
        "## METRICS CLASS\tpicard.analysis.AlignmentSummaryMetrics\n"
        "CATEGORY\tTOTAL_READS\tPCT_PF_READS_ALIGNED\n"
        "FIRST_OF_PAIR\t500\t0.99\n"
        "SECOND_OF_PAIR\t500\t0.97\n"
        "PAIR\t1000\t0.98\n"
    )
    isize_text = (
        "## htsjdk\n\n"
        "## METRICS CLASS\tpicard.analysis.InsertSizeMetrics\n"
        "MEDIAN_INSERT_SIZE\tMEAN_INSERT_SIZE\tPAIR_ORIENTATION\n"
        "350\t355.5\tFR\n"
        "200\t205.0\tRF\n"
    )
    gc_sum_text = (
        "## htsjdk\n\n"
        "## METRICS CLASS\tpicard.analysis.GcBiasSummaryMetrics\n"
        "ACCUMULATION_LEVEL\tWINDOW_SIZE\tAT_DROPOUT\tGC_DROPOUT\tGC_NC_0_19\tGC_NC_20_39\tGC_NC_40_59\tGC_NC_60_79\tGC_NC_80_100\n"
        "ALL\t100\t1.2\t0.8\t0.95\t1.01\t1.00\t0.98\t0.90\n"
    )
    gc_det_text = (
        "## htsjdk\n\n"
        "## METRICS CLASS\tpicard.analysis.GcBiasDetailMetrics\n"
        "GC\tWINDOWS\tREAD_STARTS\tNORMALIZED_COVERAGE\n"
        "40\t100\t50\t1.00\n"
        "50\t200\t110\t1.10\n"
    )
    base_text = (
        "## htsjdk\n\n"
        "## METRICS CLASS\tpicard.analysis.BaseDistributionByCycleMetrics\n"
        "READ_END\tCYCLE\tPCT_A\tPCT_C\tPCT_G\tPCT_T\tPCT_N\n"
        "1\t1\t25.0\t25.0\t25.0\t25.0\t0.0\n"
        "1\t2\t30.0\t20.0\t20.0\t30.0\t0.0\n"
        "2\t3\t20.0\t30.0\t30.0\t20.0\t0.0\n"
        "2\t4\t10.0\t40.0\t40.0\t10.0\t0.0\n"
    )
    qcycle_text = (
        "## htsjdk\n\n## HISTOGRAM\tjava.lang.Integer\nCYCLE\tMEAN_QUALITY\n1\t37.0\n2\t36.0\n3\t35.0\n4\t34.0\n"
    )
    qdist_text = "## htsjdk\n\n## HISTOGRAM\tjava.lang.Byte\nQUALITY\tCOUNT_OF_Q\n30\t600\n37\t400\n"
    picard_files = {
        ".wgs_metrics": wgs_text,
        ".alignment_summary_metrics": align_text,
        ".insert_size_metrics": isize_text,
        ".gc_bias.summary_metrics": gc_sum_text,
        ".gc_bias.detail_metrics": gc_det_text,
        ".base_distribution_by_cycle_metrics": base_text,
        ".quality_by_cycle_metrics": qcycle_text,
        ".quality_distribution_metrics": qdist_text,
    }
    for suffix, content in picard_files.items():
        Path(f"{picard_prefix}{suffix}").write_text(content)
    if turbo_prefix is not None:
        for suffix, content in picard_files.items():
            body = (
                content.replace("355.5", "400.0") if drift_turbo_isize and suffix == ".insert_size_metrics" else content
            )
            Path(f"{turbo_prefix}{suffix}").write_text(body)
    if riker_prefix is not None:
        Path(f"{riker_prefix}.wgs-metrics.txt").write_text(
            "genome_territory\tmean_coverage\tfrac_exc_dupe\tfrac_10x\n1000\t30.0\t0.05\t0.98\n"
        )
        Path(f"{riker_prefix}.alignment-metrics.txt").write_text(
            "category\ttotal_reads\tfrac_pf_reads_aligned\n"
            "FIRST_OF_PAIR\t500\t0.99\n"
            "SECOND_OF_PAIR\t500\t0.97\n"
            "PAIR\t1000\t0.98\n"
        )
        Path(f"{riker_prefix}.isize-metrics.txt").write_text(
            "pair_orientation\tmedian_insert_size\tmean_insert_size\nFR\t350\t355.5\nRF\t200\t205.0\n"
        )
        gc_norm = "0.50" if drift_riker_gcbias else "0.95"
        Path(f"{riker_prefix}.gcbias-summary.txt").write_text(
            "window_size\tat_dropout\tgc_dropout\tgc_0_19_normcov\tgc_20_39_normcov\tgc_40_59_normcov\tgc_60_79_normcov\tgc_80_100_normcov\n"
            f"100\t1.2\t0.8\t{gc_norm}\t1.01\t1.00\t0.98\t0.90\n"
        )
        Path(f"{riker_prefix}.gcbias-detail.txt").write_text(
            "gc\twindows\tread_starts\tnormalized_coverage\n40\t100\t50\t1.00\n50\t200\t110\t1.10\n"
        )
        Path(f"{riker_prefix}.base-distribution-by-cycle.txt").write_text(
            "read_end\tcycle\tfrac_a\tfrac_c\tfrac_g\tfrac_t\tfrac_n\n"
            "1\t1\t0.25\t0.25\t0.25\t0.25\t0.0\n"
            "1\t2\t0.30\t0.20\t0.20\t0.30\t0.0\n"
            "2\t1\t0.20\t0.30\t0.30\t0.20\t0.0\n"
            "2\t2\t0.10\t0.40\t0.40\t0.10\t0.0\n"
        )
        if riker_mean_q_with_read_end:
            Path(f"{riker_prefix}.mean-quality-by-cycle.txt").write_text(
                "read_end\tcycle\tmean_quality\n1\t1\t37.0\n1\t2\t36.0\n2\t1\t35.0\n2\t2\t34.0\n"
            )
        else:
            Path(f"{riker_prefix}.mean-quality-by-cycle.txt").write_text(
                "cycle\tmean_quality\n1\t37.0\n2\t36.0\n1\t35.0\n2\t34.0\n"
            )
        Path(f"{riker_prefix}.quality-score-distribution.txt").write_text("quality\tfrac_bases\n30\t0.6\n37\t0.4\n")


class ExtendedParserAndRefTests(unittest.TestCase):
    def test_parse_picard_table_reads_metrics_and_histogram_sections(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "m.txt"
            path.write_text(
                "## htsjdk\n\n"
                "## METRICS CLASS\tpicard.analysis.AlignmentSummaryMetrics\n"
                "CATEGORY\tTOTAL_READS\n"
                "FIRST_OF_PAIR\t10\n"
                "SECOND_OF_PAIR\t12\n\n"
                "## HISTOGRAM\tjava.lang.Integer\n"
                "CYCLE\tMEAN_QUALITY\n"
                "1\t37.0\n"
                "2\t36.5\n"
            )
            metrics = duel.parse_picard_table(path)
            assert metrics == [
                {"CATEGORY": "FIRST_OF_PAIR", "TOTAL_READS": "10"},
                {"CATEGORY": "SECOND_OF_PAIR", "TOTAL_READS": "12"},
            ]
            assert duel.parse_picard_metrics(path) == {"CATEGORY": "FIRST_OF_PAIR", "TOTAL_READS": "10"}
            hist = duel.parse_picard_table(path, section="## HISTOGRAM")
            assert hist == [{"CYCLE": "1", "MEAN_QUALITY": "37.0"}, {"CYCLE": "2", "MEAN_QUALITY": "36.5"}]
            assert duel.parse_picard_table(path, section="## MISSING") == []

    def test_parse_tsv_rows(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "r.tsv"
            path.write_text("# comment\nA\tB\n1\t2\n3\t4\n")
            assert duel.parse_tsv_rows(path) == [{"A": "1", "B": "2"}, {"A": "3", "B": "4"}]
            assert duel.parse_tsv_first_row(path) == {"A": "1", "B": "2"}

    def test_numeric_deviation_supports_aliases_scales_pct_to_frac_and_skip_keys(self) -> None:
        rows = duel.numeric_deviation(
            {"GC": "50", "PCT_A": "25.0", "PCT_EXC_DUPE": "0.1", "GC_NC_0_19": "0.95", "MEAN": "10.0"},
            {"gc": "99", "frac_a": "0.25", "frac_exc_dupe": "0.1", "gc_0_19_normcov": "0.95", "mean": "10.0"},
            aliases={
                "PCT_A": (("frac_a", 100.0),),
                "GC_NC_0_19": (("gc_0_19_normcov", 1.0),),
            },
            skip_keys=frozenset({"GC"}),
        )
        by_key = {key: (ref, other, rel) for key, ref, other, rel in rows}
        assert "GC" not in by_key
        assert by_key["PCT_A"] == (25.0, 25.0, 0.0)
        assert by_key["PCT_EXC_DUPE"] == (0.1, 0.1, 0.0)
        assert by_key["GC_NC_0_19"] == (0.95, 0.95, 0.0)
        assert by_key["MEAN"] == (10.0, 10.0, 0.0)

    def test_parse_picard_ref_explicit_and_shorthand(self) -> None:
        assert duel.parse_picard_ref("dataset=30x,task=wgs,wgs=/ref/p.wgs.txt") == (
            "30x",
            "wgs",
            {"wgs": "/ref/p.wgs.txt"},
        )
        assert duel.parse_picard_ref("dataset=30x,task=wgs,path=/ref/p.wgs.txt") == (
            "30x",
            "wgs",
            {"wgs": "/ref/p.wgs.txt"},
        )
        assert duel.parse_picard_ref("dataset=30x,task=multi,bundle-prefix=/ref/p.bundle") == (
            "30x",
            "multi",
            {"bundle-prefix": "/ref/p.bundle"},
        )
        assert duel.parse_picard_ref("dataset=30x,task=multi,path=/ref/p.bundle") == (
            "30x",
            "multi",
            {"bundle-prefix": "/ref/p.bundle"},
        )
        assert duel.parse_picard_ref(
            "dataset=30x,task=markdup-coord,dupkeys=/ref/p.dupkeys,metrics=/ref/p.metrics"
        ) == (
            "30x",
            "markdup-coord",
            {"dupkeys": "/ref/p.dupkeys", "metrics": "/ref/p.metrics"},
        )
        assert duel.parse_picard_ref("dataset=30x,task=markdup-coord,path=/ref/p.dupkeys") == (
            "30x",
            "markdup-coord",
            {"dupkeys": "/ref/p.dupkeys"},
        )
        assert duel.parse_picard_ref("dataset=30x,task=markdup-coord,path=/ref/p.bam") == (
            "30x",
            "markdup-coord",
            {"bam": "/ref/p.bam"},
        )
        assert duel.parse_picard_ref("dataset=30x,task=markdup-coord,path=/ref/p.metrics") == (
            "30x",
            "markdup-coord",
            {"metrics": "/ref/p.metrics"},
        )
        with pytest.raises(ValueError, match="dataset and task"):
            duel.parse_picard_ref("dataset=30x,wgs=/ref/p.wgs.txt")
        with pytest.raises(ValueError, match="at least one output"):
            duel.parse_picard_ref("dataset=30x,task=wgs")


class MultiAndExternalRefAccuracyTests(unittest.TestCase):
    def test_accuracy_multi_grades_turbo_and_riker_across_all_subtools(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            picard_prefix = root / "picard.bundle"
            turbo_prefix = root / "turbo.bundle"
            riker_prefix = root / "riker"
            write_full_multi_bundle(picard_prefix, turbo_prefix=turbo_prefix, riker_prefix=riker_prefix)
            targets = [
                duel.AccuracyTarget("turbo-picard", "default", {"bundle-prefix": str(turbo_prefix)}),
                duel.AccuracyTarget("riker", "threads-8", {"bundle-prefix": str(riker_prefix)}),
            ]
            rows = duel.accuracy_multi("multi", "4x", {"bundle-prefix": str(picard_prefix)}, targets, REPO)
            by_tool = {row["tool"]: row for row in rows}
            assert by_tool["turbo-picard"]["verdict"] == "exact"
            assert by_tool["turbo-picard"]["detail"]["files_compared"] == 8
            assert by_tool["turbo-picard"]["detail"]["mismatches"] == {}
            assert by_tool["riker"]["verdict"] == "exact"
            riker_tools = by_tool["riker"]["detail"]["tools"]
            assert set(riker_tools) == {
                "wgs",
                "alignment",
                "isize",
                "gcbias-summary",
                "gcbias-detail",
                "base-distribution-by-cycle",
                "mean-quality-by-cycle",
                "quality-score-distribution",
            }
            for tool_name, stats in riker_tools.items():
                assert stats["fields_compared"] > 0, tool_name
                assert stats["worst"] == [], tool_name

    def test_accuracy_multi_detects_turbo_and_riker_drift_and_reset_cycles_without_read_end(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            picard_prefix = root / "picard.bundle"
            turbo_prefix = root / "turbo.bundle"
            riker_prefix = root / "riker"
            write_full_multi_bundle(
                picard_prefix,
                turbo_prefix=turbo_prefix,
                riker_prefix=riker_prefix,
                drift_turbo_isize=True,
                drift_riker_gcbias=True,
                riker_mean_q_with_read_end=False,
            )
            targets = [
                duel.AccuracyTarget("turbo-picard", "default", {"bundle-prefix": str(turbo_prefix)}),
                duel.AccuracyTarget("riker", "threads-8", {"bundle-prefix": str(riker_prefix)}),
            ]
            rows = duel.accuracy_multi("multi", "4x", {"bundle-prefix": str(picard_prefix)}, targets, REPO)
            by_tool = {row["tool"]: row for row in rows}
            assert by_tool["turbo-picard"]["verdict"] == "differs"
            assert ".insert_size_metrics" in by_tool["turbo-picard"]["detail"]["mismatches"]
            assert by_tool["riker"]["verdict"] == "differs"
            riker_tools = by_tool["riker"]["detail"]["tools"]
            assert riker_tools["mean-quality-by-cycle"]["fields_compared"] == 4
            assert riker_tools["mean-quality-by-cycle"]["worst"] == []
            assert riker_tools["gcbias-summary"]["worst"][0][0] == "GC_NC_0_19"

    def test_run_plan_grades_with_external_picard_refs_when_picard_did_not_run(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            ref_dir = root / "refs"
            ref_dir.mkdir()
            work_dir = root / "work" / "30x" / "wgs"
            work_dir.mkdir(parents=True)
            picard_wgs = ref_dir / "picard.30x.wgs.txt"
            wgs_content = (
                "## htsjdk\n\n"
                "## METRICS CLASS\tpicard.analysis.WgsMetrics\n"
                "GENOME_TERRITORY\tMEAN_COVERAGE\tPCT_EXC_DUPE\n"
                "1000\t30.0\t0.05\n\n"
                "## HISTOGRAM\tjava.lang.Integer\n"
                "coverage\thigh_quality_coverage_count\n"
                "30\t1000\n"
            )
            picard_wgs.write_text(wgs_content)
            turbo_out = work_dir / "turbo.wgs.txt"
            riker_prefix = work_dir / "riker"
            trials = [
                duel.Trial(
                    "wgs",
                    "30x",
                    "turbo-picard",
                    "default",
                    f"cp {duel.q(str(picard_wgs))} {duel.q(str(turbo_out))}",
                    {},
                    {"wgs": str(turbo_out)},
                    1,
                    False,
                    "echo turbo 0.1",
                ),
                duel.Trial(
                    "wgs",
                    "30x",
                    "riker",
                    "threads-8",
                    f"printf 'genome_territory\\tmean_coverage\\tfrac_exc_dupe\\n1000\\t30.0\\t0.05\\n' > {duel.q(str(riker_prefix))}.wgs-metrics.txt",
                    {},
                    {"wgs-prefix": str(riker_prefix)},
                    1,
                    False,
                    "echo riker 0.1",
                ),
            ]
            results = root / "results.jsonl"
            duel.run_plan(
                trials,
                results,
                git_sha="deadbeef",
                threads=8,
                run_id="20261125T000000Z-a",
                repo=REPO,
                picard_refs={("30x", "wgs"): {"wgs": str(picard_wgs)}},
            )
            records = duel.load_records([results])
            acc = {r["tool"]: r for r in records if r["kind"] == "accuracy"}
            assert acc["turbo-picard"]["verdict"] == "exact"
            assert acc["riker"]["verdict"] == "exact"

    def test_report_picard_ref_remaps_workdir_handles_carryover_metrics_fallback_and_idempotency(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            workdir = root / "synced_work"
            refs = root / "refs"
            refs.mkdir()

            wgs_dir = workdir / "30x" / "wgs"
            wgs_dir.mkdir(parents=True)
            picard_wgs = refs / "picard.wgs.txt"
            wgs_content = (
                "## htsjdk\n\n"
                "## METRICS CLASS\tpicard.analysis.WgsMetrics\n"
                "GENOME_TERRITORY\tMEAN_COVERAGE\tPCT_EXC_DUPE\n"
                "1000\t30.0\t0.05\n\n"
                "## HISTOGRAM\tjava.lang.Integer\n"
                "coverage\thigh_quality_coverage_count\n"
                "30\t1000\n"
            )
            picard_wgs.write_text(wgs_content)
            (wgs_dir / "turbo.wgs.txt").write_text(wgs_content)
            (wgs_dir / "riker.wgs-metrics.txt").write_text(
                "genome_territory\tmean_coverage\tfrac_exc_dupe\n1000\t30.0\t0.05\n"
            )

            md_dir = workdir / "30x" / "markdup-coord"
            md_dir.mkdir(parents=True)
            picard_md_metrics = refs / "picard.md.metrics"
            md_metrics_content = (
                "## htsjdk\n\n"
                "## METRICS CLASS\tpicard.sam.DuplicationMetrics\n"
                "LIBRARY\tUNPAIRED_READS_EXAMINED\tREAD_PAIRS_EXAMINED\tREAD_PAIR_DUPLICATES\tPERCENT_DUPLICATION\n"
                "lib1\t0\t100\t10\t0.100000\n"
            )
            picard_md_metrics.write_text(md_metrics_content)
            (md_dir / "turbo.md.metrics").write_text(md_metrics_content)
            (md_dir / "fastdup.md.metrics").write_text(md_metrics_content.replace("0.100000", "0.120000"))
            (md_dir / "samtools.md.metrics").write_text(
                "SINGLE: 0\nPAIRED: 200\nDUPLICATE PAIR: 20\nDUPLICATE SINGLE: 0\n"
            )

            multi_dir = workdir / "30x" / "multi"
            multi_dir.mkdir(parents=True)
            picard_multi = refs / "picard.bundle"
            write_full_multi_bundle(
                picard_multi,
                turbo_prefix=multi_dir / "turbo.bundle",
                riker_prefix=multi_dir / "riker",
            )

            ledger = root / "ledger.jsonl"
            records = [
                timing(
                    "turbo-picard",
                    100.0,
                    run_id="20261123T000000Z-a",
                    dataset="30x",
                    task="wgs",
                    outputs={"wgs": "/content/duel/work/30x/wgs/turbo.wgs.txt"},
                ),
                timing(
                    "riker",
                    150.0,
                    run_id="20261123T000000Z-a",
                    dataset="30x",
                    task="wgs",
                    outputs={"wgs-prefix": "/content/duel/work/30x/wgs/riker"},
                ),
                timing(
                    "turbo-picard",
                    120.0,
                    run_id="20261123T000000Z-a",
                    dataset="30x",
                    task="markdup-coord",
                    outputs={
                        "bam": "/content/duel/work/30x/markdup-coord/turbo.md.bam",
                        "metrics": "/content/duel/work/30x/markdup-coord/turbo.md.metrics",
                    },
                ),
                timing(
                    "fastdup",
                    140.0,
                    run_id="20261123T000000Z-a",
                    dataset="30x",
                    task="markdup-coord",
                    outputs={
                        "bam": "/content/duel/work/30x/markdup-coord/fastdup.md.bam",
                        "metrics": "/content/duel/work/30x/markdup-coord/fastdup.md.metrics",
                    },
                ),
                timing(
                    "samtools",
                    200.0,
                    run_id="20261123T000000Z-a",
                    dataset="30x",
                    task="markdup-coord",
                    outputs={
                        "bam": "/content/duel/work/30x/markdup-coord/samtools.md.bam",
                        "metrics": "/content/duel/work/30x/markdup-coord/samtools.md.metrics",
                    },
                ),
                timing(
                    "turbo-picard",
                    130.0,
                    run_id="20261123T000000Z-a",
                    dataset="30x",
                    task="multi",
                    outputs={"bundle-prefix": "/content/duel/work/30x/multi/turbo.bundle"},
                ),
                timing(
                    "riker",
                    180.0,
                    run_id="20261123T000000Z-a",
                    dataset="30x",
                    task="multi",
                    outputs={"bundle-prefix": "/content/duel/work/30x/multi/riker"},
                ),
                timing(
                    "turbo-picard",
                    50.0,
                    run_id="20261124T000000Z-b",
                    dataset="4x",
                    task="wgs",
                    outputs={"wgs": "/content/duel/work/4x/wgs/turbo.wgs.txt"},
                ),
            ]
            ledger.write_text("".join(json.dumps(r) + "\n" for r in records))
            scoreboard = root / "S.md"
            losses_path = root / "l.json"
            argv = [
                "report",
                "--ledger",
                str(ledger),
                "--scoreboard",
                str(scoreboard),
                "--losses",
                str(losses_path),
                "--workdir",
                str(workdir),
                "--repo",
                str(REPO),
                "--picard-ref",
                f"dataset=30x,task=wgs,wgs={picard_wgs}",
                "--picard-ref",
                f"dataset=30x,task=markdup-coord,metrics={picard_md_metrics}",
                "--picard-ref",
                f"dataset=30x,task=multi,bundle-prefix={picard_multi}",
            ]
            status_first = duel.main(argv)
            assert status_first == 0
            line_count_first = len(ledger.read_text().splitlines())
            assert line_count_first == len(records) + 7

            status_second = duel.main(argv)
            assert status_second == 0
            assert len(ledger.read_text().splitlines()) == line_count_first

            loaded = duel.load_records([ledger])
            acc_map = {(r["task"], r["tool"]): r for r in loaded if r["kind"] == "accuracy"}
            assert acc_map[("wgs", "turbo-picard")]["run_id"] == "20261123T000000Z-a"
            assert acc_map[("wgs", "turbo-picard")]["verdict"] == "exact"
            assert acc_map[("wgs", "riker")]["verdict"] == "exact"
            assert acc_map[("markdup-coord", "turbo-picard")]["verdict"] == "exact"
            assert acc_map[("markdup-coord", "turbo-picard")]["detail"]["mode"] == "metrics"
            assert acc_map[("markdup-coord", "fastdup")]["verdict"] == "differs"
            assert acc_map[("markdup-coord", "samtools")]["verdict"] == "exact"
            assert acc_map[("multi", "turbo-picard")]["verdict"] == "exact"
            assert acc_map[("multi", "riker")]["verdict"] == "exact"

            md_text = scoreboard.read_text()
            assert (
                "| 1 | **turbo-picard** (from 20261123T000000Z-a) | default | 120.0 | 240.0 | 100 |  | exact |"
                in md_text
            )
            assert "| 2 | fastdup (from 20261123T000000Z-a) | default | 140.0 | 280.0 | 100 |  | differs |" in md_text

    def test_report_picard_ref_prefers_dupkeys_and_exits_one_on_turbo_accuracy_loss(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            md_dir = root / "work" / "30x" / "markdup-coord"
            md_dir.mkdir(parents=True)
            ref_dupkeys = root / "picard.dupkeys"
            ref_dupkeys.write_text("read1\t1024\nread2\t1024\n")
            turbo_dupkeys = md_dir / "turbo.md.bam.dupkeys"
            turbo_dupkeys.write_text("read1\t1024\nread3\t1024\n")
            ledger = root / "ledger.jsonl"
            ledger.write_text(
                json.dumps(
                    timing(
                        "turbo-picard",
                        100.0,
                        dataset="30x",
                        task="markdup-coord",
                        outputs={"bam": "/remote/30x/markdup-coord/turbo.md.bam"},
                    )
                )
                + "\n"
            )
            losses_path = root / "l.json"
            status = duel.main(
                [
                    "report",
                    "--ledger",
                    str(ledger),
                    "--scoreboard",
                    str(root / "S.md"),
                    "--losses",
                    str(losses_path),
                    "--workdir",
                    str(root / "work"),
                    "--repo",
                    str(REPO),
                    "--picard-ref",
                    f"dataset=30x,task=markdup-coord,dupkeys={ref_dupkeys}",
                ]
            )
            assert status == 1
            losses_data = json.loads(losses_path.read_text())
            assert losses_data["losses"][0]["kind"] == "accuracy"
            assert losses_data["losses"][0]["detail"]["flag_disagreements"] == 2

    def test_failed_perf_profile_preserves_trial_outputs_for_accuracy(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out_dir = root / "work" / "4x" / "wgs"
            out_dir.mkdir(parents=True)
            turbo_wgs = out_dir / "turbo.wgs.txt"
            picard_wgs = out_dir / "picard.wgs.txt"
            wgs_text = (
                "## METRICS CLASS\tpicard.analysis.CollectWgsMetrics$WgsMetrics\n"
                "GENOME_TERRITORY\tMEAN_COVERAGE\n"
                "1000\t4.0\n\n"
                "## HISTOGRAM\tjava.lang.Integer\n"
                "coverage\thigh_quality_coverage_count\n"
                "0\t100\n"
            )
            fake_perf = root / "fake-perf"
            fake_perf.write_text("#!/bin/sh\nexit 1\n")
            fake_perf.chmod(0o755)
            plan = [
                duel.Trial(
                    "wgs",
                    "4x",
                    duel.TURBO,
                    "default",
                    f"cat <<'EOF' > {turbo_wgs}\n{wgs_text}EOF",
                    {},
                    {"wgs": str(turbo_wgs)},
                    1,
                    False,
                    "echo 1.0",
                ),
                duel.Trial(
                    "wgs",
                    "4x",
                    duel.PICARD,
                    "reference",
                    f"cat <<'EOF' > {picard_wgs}\n{wgs_text}EOF",
                    {},
                    {"wgs": str(picard_wgs)},
                    1,
                    False,
                    "echo 3.5.0",
                ),
            ]
            results = root / "results.jsonl"
            duel.run_plan(
                plan,
                results,
                git_sha="deadbeef",
                threads=2,
                run_id="20270101T000000Z-p",
                perf=str(fake_perf),
                repo=REPO,
            )
            rows = [json.loads(line) for line in results.read_text().splitlines()]
            acc = [row for row in rows if row["kind"] == "accuracy"]
            assert len(acc) == 1
            assert acc[0]["tool"] == duel.TURBO
            assert acc[0]["verdict"] == "exact"
            assert not any(row["kind"] == "profile" for row in rows)


if __name__ == "__main__":
    unittest.main()
