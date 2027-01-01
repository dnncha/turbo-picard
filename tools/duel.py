#!/usr/bin/env python3
from __future__ import annotations

import argparse
import contextlib
import importlib
import json
import os
import platform
import re
import shlex
import shutil
import statistics
import subprocess
import sys
import threading
import time
import uuid
from collections.abc import Mapping, Sequence
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any

SCHEMA = 1
TURBO = "turbo-picard"
PICARD = "picard"
UTILISATION_FLOOR = 0.6
CLOCK_TICKS = os.sysconf("SC_CLK_TCK") if hasattr(os, "sysconf") else 100
TASKS = ("wgs", "multi", "markdup-coord", "markdup-qgroup")
BUNDLE_PROGRAMS = (
    "CollectAlignmentSummaryMetrics",
    "CollectInsertSizeMetrics",
    "CollectBaseDistributionByCycle",
    "MeanQualityByCycle",
    "QualityScoreDistribution",
    "CollectGcBiasMetrics",
    "CollectWgsMetrics",
)
MULTI_PICARD_CHECKS: tuple[tuple[str, str], ...] = (
    (".alignment_summary_metrics", "metrics"),
    (".insert_size_metrics", "metrics"),
    (".quality_distribution_metrics", "metrics"),
    (".quality_by_cycle_metrics", "metrics"),
    (".base_distribution_by_cycle_metrics", "metrics"),
    (".gc_bias.detail_metrics", "metrics"),
    (".gc_bias.summary_metrics", "metrics"),
    (".wgs_metrics", "wgs-metrics"),
)
GC_SUMMARY_ALIASES: dict[str, tuple[tuple[str, float], ...]] = {
    "GC_NC_0_19": (("gc_0_19_normcov", 1.0),),
    "GC_NC_20_39": (("gc_20_39_normcov", 1.0),),
    "GC_NC_40_59": (("gc_40_59_normcov", 1.0),),
    "GC_NC_60_79": (("gc_60_79_normcov", 1.0),),
    "GC_NC_80_100": (("gc_80_100_normcov", 1.0),),
}
GC_DETAIL_ALIASES: dict[str, tuple[tuple[str, float], ...]] = {
    "NORMALIZED_COVERAGE": (("normalized_coverage", 1.0), ("norm_coverage", 1.0)),
}
BASE_DIST_ALIASES: dict[str, tuple[tuple[str, float], ...]] = {
    "PCT_A": (("pct_a", 1.0), ("frac_a", 100.0)),
    "PCT_C": (("pct_c", 1.0), ("frac_c", 100.0)),
    "PCT_G": (("pct_g", 1.0), ("frac_g", 100.0)),
    "PCT_T": (("pct_t", 1.0), ("frac_t", 100.0)),
    "PCT_N": (("pct_n", 1.0), ("frac_n", 100.0)),
}
MEAN_QUALITY_ALIASES: dict[str, tuple[tuple[str, float], ...]] = {
    "MEAN_QUALITY": (("mean_quality", 1.0), ("mean_q", 1.0)),
}
MARKDUP_METRICS_ALIASES: dict[str, tuple[tuple[str, float], ...]] = {
    "UNPAIRED_READS_EXAMINED": (("unpaired_reads_examined", 1.0), ("single", 1.0)),
    "READ_PAIRS_EXAMINED": (("read_pairs_examined", 1.0), ("paired", 0.5)),
    "UNPAIRED_READ_DUPLICATES": (("unpaired_read_duplicates", 1.0), ("duplicate_single", 1.0)),
    "READ_PAIR_DUPLICATES": (("read_pair_duplicates", 1.0), ("duplicate_pair", 0.5)),
    "READ_PAIR_OPTICAL_DUPLICATES": (("read_pair_optical_duplicates", 1.0), ("duplicate_pair_optical", 0.5)),
    "PERCENT_DUPLICATION": (("percent_duplication", 1.0), ("frac_duplication", 1.0)),
}


@dataclass(frozen=True)
class Tools:
    turbo: str
    picard: str
    riker: str
    dupblaster: str
    fastdup: str
    samtools: str


@dataclass(frozen=True)
class Context:
    ref: str
    tools: Tools
    threads: int


@dataclass(frozen=True)
class Dataset:
    name: str
    coord_bam: str
    qgroup_bam: str | None
    picard_reference: bool
    repeats: int
    warmup: bool


@dataclass(frozen=True)
class Trial:
    task: str
    dataset: str
    tool: str
    variant: str
    shell: str
    env: dict[str, str]
    outputs: dict[str, str]
    repeats: int
    warmup: bool
    version_shell: str


@dataclass
class Measurement:
    wall_s: float
    user_s: float
    sys_s: float
    peak_tree_rss_bytes: int
    exit_code: int
    thread_cpu_s: dict[str, float] = field(default_factory=dict)


def q(value: str) -> str:
    return shlex.quote(value)


def wgs_trials(ds: Dataset, ctx: Context, out: str) -> list[Trial]:
    ref, tools, threads = ctx.ref, ctx.tools, ctx.threads
    i = ds.coord_bam
    common = f"I={q(i)} R={q(ref)} VALIDATION_STRINGENCY=SILENT QUIET=true"
    trials = [
        Trial(
            "wgs",
            ds.name,
            TURBO,
            "default",
            f"{q(tools.turbo)} CollectWgsMetrics {common} O={q(out)}/turbo.wgs.txt",
            {"TURBO_PICARD_REQUIRE_NATIVE": "1"},
            {"wgs": f"{out}/turbo.wgs.txt"},
            ds.repeats,
            ds.warmup,
            f"{q(tools.turbo)} --version",
        ),
        Trial(
            "wgs",
            ds.name,
            TURBO,
            f"max-threads-{threads}",
            f"{q(tools.turbo)} CollectWgsMetrics {common} O={q(out)}/turbo-max.wgs.txt",
            {"TURBO_PICARD_REQUIRE_NATIVE": "1", "TURBO_PICARD_MAX_THREADS": str(threads)},
            {"wgs": f"{out}/turbo-max.wgs.txt"},
            ds.repeats,
            ds.warmup,
            f"{q(tools.turbo)} --version",
        ),
        Trial(
            "wgs",
            ds.name,
            "riker",
            f"threads-{threads}",
            f"{q(tools.riker)} wgs -i {q(i)} -r {q(ref)} -o {q(out)}/riker --threads {threads}",
            {},
            {"wgs-prefix": f"{out}/riker"},
            ds.repeats,
            ds.warmup,
            f"{q(tools.riker)} --version",
        ),
    ]
    if ds.picard_reference:
        trials.append(
            Trial(
                "wgs",
                ds.name,
                PICARD,
                "reference",
                f"{q(tools.picard)} CollectWgsMetrics {common} O={q(out)}/picard.wgs.txt",
                {},
                {"wgs": f"{out}/picard.wgs.txt"},
                1,
                False,
                f"{q(tools.picard)} CollectWgsMetrics --version",
            )
        )
    return trials


def multi_trials(ds: Dataset, ctx: Context, out: str) -> list[Trial]:
    ref, tools, threads = ctx.ref, ctx.tools, ctx.threads
    programs = " ".join(f"PROGRAM={p}" for p in BUNDLE_PROGRAMS)
    picard_programs = " ".join(f"PROGRAM={p}" for p in BUNDLE_PROGRAMS if p != "CollectWgsMetrics")
    common = f"I={q(ds.coord_bam)} REFERENCE_SEQUENCE={q(ref)} {programs} VALIDATION_STRINGENCY=SILENT QUIET=true"
    picard_common = (
        f"I={q(ds.coord_bam)} REFERENCE_SEQUENCE={q(ref)} {picard_programs} VALIDATION_STRINGENCY=SILENT QUIET=true"
    )
    trials = [
        Trial(
            "multi",
            ds.name,
            TURBO,
            "default",
            f"{q(tools.turbo)} CollectMultipleMetrics {common} O={q(out)}/turbo.bundle",
            {"TURBO_PICARD_REQUIRE_NATIVE": "1"},
            {"bundle-prefix": f"{out}/turbo.bundle"},
            ds.repeats,
            ds.warmup,
            f"{q(tools.turbo)} --version",
        ),
        Trial(
            "multi",
            ds.name,
            "riker",
            f"threads-{threads}",
            f"{q(tools.riker)} multi -i {q(ds.coord_bam)} -r {q(ref)} -o {q(out)}/riker"
            f" --threads {threads} --tools wgs alignment basic isize gcbias",
            {},
            {"bundle-prefix": f"{out}/riker"},
            ds.repeats,
            ds.warmup,
            f"{q(tools.riker)} --version",
        ),
    ]
    if ds.picard_reference:
        trials.append(
            Trial(
                "multi",
                ds.name,
                PICARD,
                "reference",
                f"{q(tools.picard)} CollectMultipleMetrics {picard_common} O={q(out)}/picard.bundle"
                f" && {q(tools.picard)} CollectWgsMetrics I={q(ds.coord_bam)} R={q(ref)}"
                f" O={q(out)}/picard.bundle.wgs_metrics COUNT_UNPAIRED=true VALIDATION_STRINGENCY=SILENT QUIET=true",
                {},
                {"bundle-prefix": f"{out}/picard.bundle"},
                1,
                False,
                f"{q(tools.picard)} CollectMultipleMetrics --version",
            )
        )
    return trials


def markdup_coord_trials(ds: Dataset, ctx: Context, out: str) -> list[Trial]:
    tools, threads = ctx.tools, ctx.threads
    i = ds.coord_bam
    st = q(tools.samtools)
    scratch = f"{out}/scratch"
    trials = [
        Trial(
            "markdup-coord",
            ds.name,
            TURBO,
            "default",
            f"{q(tools.turbo)} MarkDuplicates I={q(i)} O={q(out)}/turbo.md.bam M={q(out)}/turbo.md.metrics"
            f" TMP_DIR={q(scratch)} VALIDATION_STRINGENCY=SILENT",
            {"TURBO_PICARD_REQUIRE_NATIVE": "1"},
            {"bam": f"{out}/turbo.md.bam", "metrics": f"{out}/turbo.md.metrics"},
            ds.repeats,
            ds.warmup,
            f"{q(tools.turbo)} --version",
        ),
        Trial(
            "markdup-coord",
            ds.name,
            "fastdup",
            f"threads-{threads}",
            f"{q(tools.fastdup)} --input {q(i)} --output {q(out)}/fastdup.md.bam"
            f" --metrics {q(out)}/fastdup.md.metrics --num-threads {threads}",
            {},
            {"bam": f"{out}/fastdup.md.bam", "metrics": f"{out}/fastdup.md.metrics"},
            ds.repeats,
            ds.warmup,
            f"{q(tools.fastdup)} --version",
        ),
        Trial(
            "markdup-coord",
            ds.name,
            "samtools",
            f"clearflags-collate-fixmate-sort-markdup-{threads}",
            f"{st} view -u --remove-flags 1024 {q(i)}"
            f" | {st} collate -@ {threads} -O -u - {q(scratch)}/st-collate"
            f" | {st} fixmate -@ {threads} -m -u - -"
            f" | {st} sort -@ {threads} -u -T {q(scratch)}/st-sort -"
            f" | {st} markdup -@ {threads} --no-PG -f {q(out)}/samtools.md.metrics -T {q(scratch)}/st-md"
            f" --output-fmt bam,level=5 - {q(out)}/samtools.md.bam",
            {},
            {"bam": f"{out}/samtools.md.bam", "metrics": f"{out}/samtools.md.metrics"},
            ds.repeats,
            ds.warmup,
            f"{st} --version",
        ),
        Trial(
            "markdup-coord",
            ds.name,
            "dupblaster",
            f"collate-dupblaster-sort-{threads}",
            f"{st} collate -@ {threads} -O -u {q(i)} {q(scratch)}/db-collate"
            f" | {q(tools.dupblaster)} --metrics-prefix {q(out)}/dupblaster -l 0"
            f" | {st} sort -@ {threads} -l 5 -T {q(scratch)}/db-sort -o {q(out)}/dupblaster.md.bam -",
            {},
            {"bam": f"{out}/dupblaster.md.bam", "metrics": f"{out}/dupblaster.duplicate-metrics.tsv"},
            ds.repeats,
            ds.warmup,
            f"{q(tools.dupblaster)} --version",
        ),
    ]
    if ds.picard_reference:
        trials.append(
            Trial(
                "markdup-coord",
                ds.name,
                PICARD,
                "reference",
                f"{q(tools.picard)} MarkDuplicates I={q(i)} O={q(out)}/picard.md.bam M={q(out)}/picard.md.metrics"
                f" TMP_DIR={q(scratch)} VALIDATION_STRINGENCY=SILENT",
                {},
                {"bam": f"{out}/picard.md.bam", "metrics": f"{out}/picard.md.metrics"},
                1,
                False,
                f"{q(tools.picard)} MarkDuplicates --version",
            )
        )
    return trials


def markdup_qgroup_trials(ds: Dataset, ctx: Context, out: str) -> list[Trial]:
    tools = ctx.tools
    if ds.qgroup_bam is None:
        return []
    i = ds.qgroup_bam
    scratch = f"{out}/scratch"
    trials = []
    for level in (5, 0):
        trials.append(
            Trial(
                "markdup-qgroup",
                ds.name,
                TURBO,
                f"level-{level}",
                f"{q(tools.turbo)} MarkDuplicates I={q(i)} O={q(out)}/turbo.qg{level}.bam"
                f" M={q(out)}/turbo.qg{level}.metrics TMP_DIR={q(scratch)} COMPRESSION_LEVEL={level}"
                " VALIDATION_STRINGENCY=SILENT",
                {"TURBO_PICARD_REQUIRE_NATIVE": "1"},
                {"bam": f"{out}/turbo.qg{level}.bam", "metrics": f"{out}/turbo.qg{level}.metrics"},
                ds.repeats,
                ds.warmup,
                f"{q(tools.turbo)} --version",
            )
        )
        trials.append(
            Trial(
                "markdup-qgroup",
                ds.name,
                "dupblaster",
                f"level-{level}",
                f"{q(tools.dupblaster)} -i {q(i)} -o {q(out)}/dupblaster.qg{level}.bam"
                f" --metrics-prefix {q(out)}/dupblaster.qg{level} -l {level}",
                {},
                {
                    "bam": f"{out}/dupblaster.qg{level}.bam",
                    "metrics": f"{out}/dupblaster.qg{level}.duplicate-metrics.tsv",
                },
                ds.repeats,
                ds.warmup,
                f"{q(tools.dupblaster)} --version",
            )
        )
    if ds.picard_reference:
        trials.append(
            Trial(
                "markdup-qgroup",
                ds.name,
                PICARD,
                "reference",
                f"{q(tools.picard)} MarkDuplicates I={q(i)} O={q(out)}/picard.qg.bam M={q(out)}/picard.qg.metrics"
                f" TMP_DIR={q(scratch)} VALIDATION_STRINGENCY=SILENT",
                {},
                {"bam": f"{out}/picard.qg.bam", "metrics": f"{out}/picard.qg.metrics"},
                1,
                False,
                f"{q(tools.picard)} MarkDuplicates --version",
            )
        )
    return trials


BUILDERS = {
    "wgs": wgs_trials,
    "multi": multi_trials,
    "markdup-coord": markdup_coord_trials,
    "markdup-qgroup": markdup_qgroup_trials,
}


def build_plan(datasets: list[Dataset], ctx: Context, workdir: str, tasks: list[str]) -> list[Trial]:
    plan: list[Trial] = []
    for ds in datasets:
        for task in tasks:
            out = f"{workdir}/{ds.name}/{task}"
            plan.extend(BUILDERS[task](ds, ctx, out))
    return plan


def parse_stat_ticks(stat_text: str) -> tuple[str, int]:
    open_paren = stat_text.index("(")
    close_paren = stat_text.rindex(")")
    comm = stat_text[open_paren + 1 : close_paren]
    fields = stat_text[close_paren + 2 :].split()
    return comm, int(fields[11]) + int(fields[12])


def parse_status_rss(status_text: str) -> int:
    for line in status_text.splitlines():
        if line.startswith("VmRSS:"):
            return int(line.split()[1]) * 1024
    return 0


def process_tree(root: int) -> list[int]:
    proc = Path("/proc")
    if not proc.is_dir():
        return [root]
    children: dict[int, list[int]] = {}
    for entry in proc.iterdir():
        if not entry.name.isdigit():
            continue
        try:
            stat = (entry / "stat").read_text()
        except OSError:
            continue
        ppid = int(stat[stat.rindex(")") + 2 :].split()[1])
        children.setdefault(ppid, []).append(int(entry.name))
    tree, stack = [], [root]
    while stack:
        pid = stack.pop()
        tree.append(pid)
        stack.extend(children.get(pid, []))
    return tree


class TreeSampler:
    def __init__(self, root: int, interval_s: float = 0.2) -> None:
        self.root = root
        self.interval_s = interval_s
        self.peak_rss = 0
        self.thread_ticks: dict[tuple[int, int], tuple[str, int]] = {}
        self.stop = threading.Event()
        self.thread = threading.Thread(target=self.loop, daemon=True)

    def loop(self) -> None:
        while not self.stop.is_set():
            self.sample()
            self.stop.wait(self.interval_s)

    def sample(self) -> None:
        total = 0
        for pid in process_tree(self.root):
            base = Path(f"/proc/{pid}")
            try:
                total += parse_status_rss((base / "status").read_text())
                for task in (base / "task").iterdir():
                    comm, ticks = parse_stat_ticks((task / "stat").read_text())
                    self.thread_ticks[(pid, int(task.name))] = (comm, ticks)
            except (OSError, ValueError, IndexError):
                continue
        self.peak_rss = max(self.peak_rss, total)

    def thread_cpu_by_comm(self) -> dict[str, float]:
        by_comm: dict[str, float] = {}
        for comm, ticks in self.thread_ticks.values():
            by_comm[comm] = by_comm.get(comm, 0.0) + ticks / CLOCK_TICKS
        return dict(sorted(by_comm.items(), key=lambda item: -item[1])[:12])


def measure(shell: str, env: dict[str, str], log_path: Path) -> Measurement:
    full_env = {**os.environ, **env}
    with log_path.open("w") as log:
        start = time.monotonic()
        proc = subprocess.Popen(["bash", "-o", "pipefail", "-c", shell], env=full_env, stdout=log, stderr=log)
        sampler = TreeSampler(proc.pid)
        sampler.thread.start()
        _, status, usage = os.wait4(proc.pid, 0)
        wall = time.monotonic() - start
        sampler.stop.set()
        sampler.thread.join()
    proc.returncode = os.waitstatus_to_exitcode(status)
    peak = max(sampler.peak_rss, usage.ru_maxrss * 1024)
    return Measurement(
        wall_s=round(wall, 3),
        user_s=round(usage.ru_utime, 3),
        sys_s=round(usage.ru_stime, 3),
        peak_tree_rss_bytes=peak,
        exit_code=proc.returncode,
        thread_cpu_s=sampler.thread_cpu_by_comm(),
    )


def host_fingerprint() -> dict[str, Any]:
    model = ""
    cpuinfo = Path("/proc/cpuinfo")
    if cpuinfo.exists():
        for line in cpuinfo.read_text().splitlines():
            if line.startswith("model name"):
                model = line.split(":", 1)[1].strip()
                break
    mem_kb = 0
    meminfo = Path("/proc/meminfo")
    if meminfo.exists():
        mem_kb = int(meminfo.read_text().split()[1])
    return {
        "cpu_model": model,
        "nproc": os.cpu_count(),
        "mem_gb": round(mem_kb / 1024 / 1024),
        "os": platform.platform(),
    }


def host_class(host: dict[str, Any]) -> str:
    return f"{host.get('cpu_model', '?')} x{host.get('nproc', '?')}"


def tool_version(shell: str) -> str:
    try:
        done = subprocess.run(["bash", "-c", shell], capture_output=True, text=True, timeout=60, check=False)
    except subprocess.TimeoutExpired:
        return "unknown"
    text = (done.stdout + done.stderr).strip().splitlines()
    return text[0][:120] if text else "unknown"


def clean_outputs(trial: Trial) -> None:
    for path in trial.outputs.values():
        for candidate in Path(path).parent.glob(Path(path).name + "*"):
            if candidate.is_file():
                candidate.unlink()
    empty_scratch(Path(next(iter(trial.outputs.values()))).parent)


PERF_LINE = re.compile(r"^\s*([0-9.]+)%\s+(\S+)\s+(\S+)\s+\[[.k]\]\s+(.+?)\s*$")


def clean_symbol(symbol: str) -> str:
    return re.split(r"\s{2,}", symbol.strip())[0]


def parse_perf_report(text: str, limit: int = 25) -> list[dict[str, Any]]:
    rows: list[dict[str, Any]] = []
    for line in text.splitlines():
        match = PERF_LINE.match(line)
        if match:
            symbol = clean_symbol(match.group(4))
            rows.append({"pct": float(match.group(1)), "dso": match.group(3), "symbol": symbol})
    return sorted(rows, key=lambda row: -row["pct"])[:limit]


def perf_works(perf: str) -> bool:
    try:
        done = subprocess.run(
            [perf, "record", "-q", "-o", "/dev/null", "--", "true"],
            capture_output=True,
            timeout=10,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return False
    return done.returncode == 0


def profile_trial(trial: Trial, perf: str, out_dir: Path) -> list[dict[str, Any]]:
    data = out_dir / f"{trial.tool}.{trial.variant}.perf.data"
    record = f"{q(perf)} record -F 499 -q -o {q(str(data))} -- bash -o pipefail -c {q(trial.shell)}"
    done = subprocess.run(["bash", "-c", record], env={**os.environ, **trial.env}, capture_output=True, check=False)
    if done.returncode != 0 or not data.exists():
        return []
    report = subprocess.run(
        [
            perf,
            "report",
            "-i",
            str(data),
            "--stdio",
            "--no-children",
            "--sort",
            "comm,dso,symbol",
            "--percent-limit",
            "0.3",
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    (out_dir / f"{trial.tool}.{trial.variant}.perf.txt").write_text(report.stdout)
    data.unlink()
    return parse_perf_report(report.stdout)


def group_plan(plan: list[Trial]) -> list[list[Trial]]:
    groups: dict[tuple[str, str], list[Trial]] = {}
    for trial in plan:
        groups.setdefault((trial.task, trial.dataset), []).append(trial)
    return list(groups.values())


def run_plan(
    plan: list[Trial],
    results: Path,
    *,
    git_sha: str,
    threads: int,
    run_id: str,
    perf: str | None = None,
    samtools: str = "samtools",
    repo: Path = Path(),
    picard_refs: dict[tuple[str, str], dict[str, str]] | None = None,
) -> None:
    for group in group_plan(plan):
        run_trials(group, results, git_sha=git_sha, threads=threads, run_id=run_id, perf=perf)
        with results.open("a") as sink:
            for row in accuracy_for_group(group, samtools=samtools, repo=repo, picard_refs=picard_refs):
                record = {"schema": SCHEMA, "kind": "accuracy", "run_id": run_id, "git_sha": git_sha, **row}
                sink.write(json.dumps(record) + "\n")
        drop_bulky_outputs(group)


def run_trials(plan: list[Trial], results: Path, *, git_sha: str, threads: int, run_id: str, perf: str | None) -> None:
    host = host_fingerprint()
    versions: dict[str, str] = {}
    perf_enabled = perf if (perf and perf_works(perf)) else None
    with results.open("a") as sink:
        for trial in plan:
            out_dir = Path(next(iter(trial.outputs.values()))).parent
            (out_dir / "scratch").mkdir(parents=True, exist_ok=True)
            versions.setdefault(trial.version_shell, tool_version(trial.version_shell))
            rounds = (["warmup"] if trial.warmup else []) + [str(n) for n in range(1, trial.repeats + 1)]
            for label in rounds:
                clean_outputs(trial)
                log = out_dir / f"{trial.tool}.{trial.variant}.{label}.log"
                m = measure(trial.shell, trial.env, log)
                record = {
                    "schema": SCHEMA,
                    "kind": "timing",
                    "run_id": run_id,
                    "git_sha": git_sha,
                    "host": host,
                    "threads": threads,
                    "cache": "warm" if trial.warmup or label != "1" else "first",
                    "task": trial.task,
                    "dataset": trial.dataset,
                    "tool": trial.tool,
                    "variant": trial.variant,
                    "tool_version": versions[trial.version_shell],
                    "repeat": label,
                    "command": trial.shell,
                    "env": trial.env,
                    "outputs": trial.outputs,
                    **asdict(m),
                }
                if m.exit_code != 0:
                    record["log_tail"] = log.read_text(errors="replace")[-2000:]
                sink.write(json.dumps(record) + "\n")
                sink.flush()
                print(
                    f"{trial.dataset} {trial.task} {trial.tool}/{trial.variant} {label}: {m.wall_s}s rc={m.exit_code}"
                )
                if m.exit_code != 0:
                    break
            else:
                if perf_enabled and trial.tool == TURBO:
                    hot = profile_trial(trial, perf_enabled, out_dir)
                    if hot:
                        profile = {
                            "schema": SCHEMA,
                            "kind": "profile",
                            "run_id": run_id,
                            "git_sha": git_sha,
                            "host": host,
                            "task": trial.task,
                            "dataset": trial.dataset,
                            "tool": trial.tool,
                            "variant": trial.variant,
                            "hot": hot,
                        }
                        sink.write(json.dumps(profile) + "\n")
                        sink.flush()


def parse_picard_table(path: Path, section: str = "## METRICS CLASS") -> list[dict[str, str]]:
    lines = path.read_text().splitlines()
    for index, line in enumerate(lines):
        if line.startswith(section):
            if index + 1 >= len(lines):
                return []
            header = lines[index + 1].split("\t")
            rows: list[dict[str, str]] = []
            for data_line in lines[index + 2 :]:
                if not data_line.strip() or data_line.startswith("#"):
                    break
                rows.append(dict(zip(header, data_line.split("\t"), strict=False)))
            return rows
    return []


def parse_picard_metrics(path: Path) -> dict[str, str]:
    rows = parse_picard_table(path)
    return rows[0] if rows else {}


def parse_tsv_rows(path: Path) -> list[dict[str, str]]:
    lines = [line for line in path.read_text().splitlines() if line.strip() and not line.startswith("#")]
    if len(lines) < 2 or "\t" not in lines[0]:
        return []
    header = lines[0].split("\t")
    return [dict(zip(header, line.split("\t"), strict=False)) for line in lines[1:]]


def parse_tsv_first_row(path: Path) -> dict[str, str]:
    rows = parse_tsv_rows(path)
    return rows[0] if rows else {}


def parse_metrics_row(path: Path) -> dict[str, str]:
    row = parse_picard_metrics(path)
    if row:
        return row
    row = parse_tsv_first_row(path)
    if row:
        return row
    parsed: dict[str, str] = {}
    for line in path.read_text().splitlines():
        if ":" not in line or line.startswith("#"):
            continue
        key, value = line.split(":", 1)
        normalized = "_".join(key.strip().lower().split())
        if normalized:
            parsed[normalized] = value.strip()
    return parsed


def numeric_deviation(
    reference: dict[str, str],
    other: dict[str, str],
    *,
    aliases: Mapping[str, Sequence[tuple[str, float]]] | None = None,
    skip_keys: frozenset[str] = frozenset(),
) -> list[tuple[str, float, float, float]]:
    rows: list[tuple[str, float, float, float]] = []
    for key, raw in reference.items():
        if key in skip_keys:
            continue
        candidate: str | None = None
        scale = 1.0
        if aliases and key in aliases:
            for col_name, col_scale in aliases[key]:
                found = other.get(col_name)
                if found is not None:
                    candidate = found
                    scale = col_scale
                    break
        if candidate is None:
            candidate = other.get(key.lower(), other.get(key))
            scale = 1.0
        if candidate is None and key.startswith("PCT_"):
            candidate = other.get("frac_" + key[4:].lower())
            scale = 1.0
        if candidate is None:
            continue
        try:
            ref_value, other_value = float(raw), float(candidate) * scale
        except ValueError:
            continue
        denominator = abs(ref_value) if ref_value else 1.0
        rows.append((key, ref_value, other_value, abs(other_value - ref_value) / denominator))
    return sorted(rows, key=lambda row: -row[3])


def find_prefixed(prefix: str, suffix: str) -> Path | None:
    base = Path(prefix)
    if base.parent.exists():
        matches = sorted(base.parent.glob(base.name + "*" + suffix))
        if matches:
            return matches[0]
    if base.is_dir():
        direct = base / suffix
        if direct.is_file():
            return direct
    return None


@dataclass(frozen=True)
class AccuracyTarget:
    tool: str
    variant: str
    outputs: dict[str, str]
    run_id: str = ""
    git_sha: str = ""


def make_accuracy_row(
    task: str,
    dataset: str,
    target: AccuracyTarget,
    verdict: str,
    detail: dict[str, Any],
) -> dict[str, Any]:
    row: dict[str, Any] = {
        "task": task,
        "dataset": dataset,
        "tool": target.tool,
        "variant": target.variant,
        "against": PICARD,
        "verdict": verdict,
        "detail": detail,
    }
    if target.run_id:
        row["run_id"] = target.run_id
    if target.git_sha:
        row["git_sha"] = target.git_sha
    return row


def duplicate_keys(samtools: str, bam: str, sink: Path) -> int:
    shell = (
        f"{q(samtools)} view -f 1024 {q(bam)} | awk -F'\\t' '{{print $1\"\\t\"and($2,2496)}}'"
        f" | LC_ALL=C sort -S 4G --parallel=4 > {q(str(sink))}"
    )
    subprocess.run(["bash", "-o", "pipefail", "-c", shell], check=True)
    with sink.open() as handle:
        return sum(1 for _ in handle)


def symmetric_difference(left: Path, right: Path) -> int:
    done = subprocess.run(
        ["bash", "-c", f"LC_ALL=C comm -3 {q(str(left))} {q(str(right))} | wc -l"],
        capture_output=True,
        text=True,
        check=True,
    )
    return int(done.stdout.strip())


def resolve_dupkeys(outputs: dict[str, str], samtools: str) -> tuple[Path, int] | None:
    explicit = outputs.get("dupkeys")
    if explicit and Path(explicit).exists():
        path = Path(explicit)
        with path.open() as handle:
            return path, sum(1 for _ in handle)
    bam = outputs.get("bam")
    if bam:
        bam_path = Path(bam)
        sidecar = Path(bam + ".dupkeys")
        if sidecar.exists() and (not bam_path.exists() or sidecar.stat().st_mtime >= bam_path.stat().st_mtime):
            with sidecar.open() as handle:
                return sidecar, sum(1 for _ in handle)
        if bam_path.exists():
            count = duplicate_keys(samtools, bam, sidecar)
            return sidecar, count
    return None


def run_parity_compare(
    repo: Path,
    mode: str,
    label: str,
    picard_path: Path,
    turbo_path: Path,
) -> tuple[bool, str]:
    tools_dir = Path(__file__).resolve().parent
    if repo.resolve() == tools_dir.parent and mode in ("metrics", "wgs-metrics"):
        if str(tools_dir) not in sys.path:
            sys.path.insert(0, str(tools_dir))
        parity_compare = importlib.import_module("parity_compare")

        try:
            if mode == "wgs-metrics":
                parity_compare.compare_wgs_metrics(picard_path, turbo_path, label)
            else:
                parity_compare.compare_metrics(picard_path, turbo_path, label)
            return True, ""
        except SystemExit as exc:
            return False, str(exc.code or "")
    done = subprocess.run(
        [
            sys.executable,
            str(repo / "tools/parity_compare.py"),
            mode,
            "--label",
            label,
            "--picard",
            str(picard_path),
            "--turbo",
            str(turbo_path),
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    return done.returncode == 0, (done.stdout + done.stderr).strip()


def accuracy_markdup(
    task: str,
    dataset: str,
    ref_outputs: dict[str, str],
    targets: list[AccuracyTarget],
    *,
    samtools: str,
    repo: Path,
) -> list[dict[str, Any]]:
    ref_dup = resolve_dupkeys(ref_outputs, samtools)
    ref_metrics_raw = ref_outputs.get("metrics")
    ref_metrics_path = Path(ref_metrics_raw) if ref_metrics_raw and Path(ref_metrics_raw).exists() else None
    if ref_dup is None and ref_metrics_path is None:
        return []
    picard_metrics = parse_picard_metrics(ref_metrics_path) if ref_metrics_path is not None else {}
    rows: list[dict[str, Any]] = []
    for target in targets:
        if target.tool == PICARD:
            continue
        if ref_dup is not None:
            target_dup = resolve_dupkeys(target.outputs, samtools)
            if target_dup is not None:
                diff = symmetric_difference(ref_dup[0], target_dup[0])
                rows.append(
                    make_accuracy_row(
                        task,
                        dataset,
                        target,
                        "exact" if diff == 0 else "differs",
                        {"picard_duplicates": ref_dup[1], "duplicates": target_dup[1], "flag_disagreements": diff},
                    )
                )
                continue
        target_metrics_raw = target.outputs.get("metrics")
        if ref_metrics_path is None or not target_metrics_raw or not Path(target_metrics_raw).exists():
            continue
        if target.tool == TURBO:
            ok, msg = run_parity_compare(
                repo,
                "metrics",
                f"{dataset} {target.variant}",
                ref_metrics_path,
                Path(target_metrics_raw),
            )
            verdict = "exact" if ok else "differs"
            detail: dict[str, Any] = {"mode": "metrics", "comparator": msg[-1500:]}
        else:
            deviations = numeric_deviation(
                picard_metrics,
                parse_metrics_row(Path(target_metrics_raw)),
                aliases=MARKDUP_METRICS_ALIASES,
            )
            worst = [row for row in deviations if row[3] > 1e-9]
            verdict = "exact" if deviations and not worst else "differs"
            detail = {
                "mode": "metrics",
                "fields_compared": len(deviations),
                "worst": [list(row) for row in worst[:8]],
            }
        rows.append(make_accuracy_row(task, dataset, target, verdict, detail))
    return rows


def accuracy_wgs(
    task: str,
    dataset: str,
    ref_outputs: dict[str, str],
    targets: list[AccuracyTarget],
    repo: Path,
) -> list[dict[str, Any]]:
    ref_wgs = ref_outputs.get("wgs")
    if not ref_wgs or not Path(ref_wgs).exists():
        return []
    picard_path = Path(ref_wgs)
    picard = parse_picard_metrics(picard_path)
    rows: list[dict[str, Any]] = []
    for target in targets:
        if target.tool == PICARD:
            continue
        if target.tool == TURBO:
            turbo_wgs = target.outputs.get("wgs")
            if not turbo_wgs or not Path(turbo_wgs).exists():
                continue
            ok, msg = run_parity_compare(
                repo,
                "wgs-metrics",
                f"{dataset} {target.variant}",
                picard_path,
                Path(turbo_wgs),
            )
            verdict = "exact" if ok else "differs"
            detail: dict[str, Any] = {"comparator": msg[-1500:]}
        else:
            prefix = target.outputs.get("wgs-prefix")
            if not prefix:
                continue
            found = find_prefixed(prefix, "wgs-metrics.txt") or find_prefixed(prefix, ".txt")
            if found is None:
                continue
            deviations = numeric_deviation(picard, parse_tsv_first_row(found))
            worst = [row for row in deviations if row[3] > 1e-9]
            verdict = "exact" if deviations and not worst else "differs"
            detail = {"fields_compared": len(deviations), "worst": [list(row) for row in worst[:8]]}
        rows.append(make_accuracy_row(task, dataset, target, verdict, detail))
    return rows


def row_value(row: dict[str, str], *names: str) -> str | None:
    for name in names:
        if name in row:
            return row[name]
        lowered = name.lower()
        if lowered in row:
            return row[lowered]
    return None


def normalize_int_key(raw: str) -> str:
    try:
        return str(int(raw.strip()))
    except ValueError:
        return raw.strip()


def normalize_read_end(raw: str) -> str:
    cleaned = raw.strip().upper()
    if cleaned.startswith("R") and cleaned[1:].isdigit():
        return cleaned[1:]
    return normalize_int_key(cleaned)


def compare_keyed_tables(
    picard_rows: list[dict[str, str]],
    riker_rows: list[dict[str, str]],
    *,
    picard_key: Mapping[str, dict[str, str]] | None = None,
    riker_key: Mapping[str, dict[str, str]] | None = None,
    aliases: Mapping[str, Sequence[tuple[str, float]]] | None = None,
    skip_keys: frozenset[str] = frozenset(),
) -> list[tuple[str, float, float, float]]:
    if picard_key is not None and riker_key is not None:
        deviations: list[tuple[str, float, float, float]] = []
        for key, p_row in picard_key.items():
            r_row = riker_key.get(key)
            if r_row is None:
                continue
            for field_name, ref_val, other_val, rel in numeric_deviation(
                p_row, r_row, aliases=aliases, skip_keys=skip_keys
            ):
                deviations.append((f"{key}:{field_name}", ref_val, other_val, rel))
        return sorted(deviations, key=lambda row: -row[3])
    if not picard_rows or not riker_rows:
        return []
    return numeric_deviation(picard_rows[0], riker_rows[0], aliases=aliases, skip_keys=skip_keys)


def index_by_text(rows: list[dict[str, str]], *columns: str) -> dict[str, dict[str, str]]:
    indexed: dict[str, dict[str, str]] = {}
    for row in rows:
        val = row_value(row, *columns)
        if val is not None and val.strip():
            indexed.setdefault(val.strip().upper(), row)
    return indexed


def index_by_int(rows: list[dict[str, str]], *columns: str) -> dict[str, dict[str, str]]:
    indexed: dict[str, dict[str, str]] = {}
    for row in rows:
        val = row_value(row, *columns)
        if val is not None and val.strip():
            indexed.setdefault(normalize_int_key(val), row)
    return indexed


def index_base_dist_rows(
    picard_rows: list[dict[str, str]],
    riker_rows: list[dict[str, str]],
) -> tuple[dict[str, dict[str, str]], dict[str, dict[str, str]]]:
    p_indexed: dict[str, dict[str, str]] = {}
    p_r1_cycles: list[int] = []
    p_r2_cycles: list[int] = []
    for row in picard_rows:
        end_raw = row_value(row, "READ_END")
        cycle_raw = row_value(row, "CYCLE")
        if end_raw is None or cycle_raw is None:
            continue
        end = normalize_read_end(end_raw)
        cycle_key = normalize_int_key(cycle_raw)
        p_indexed.setdefault(f"{end}:{cycle_key}", row)
        try:
            cycle_num = int(cycle_key)
        except ValueError:
            continue
        if end == "1":
            p_r1_cycles.append(cycle_num)
        elif end == "2":
            p_r2_cycles.append(cycle_num)
    r_r2_cycles: list[int] = []
    for row in riker_rows:
        end_raw = row_value(row, "READ_END", "read_end")
        cycle_raw = row_value(row, "CYCLE", "cycle")
        if end_raw is None or cycle_raw is None:
            continue
        if normalize_read_end(end_raw) == "2":
            try:
                r_r2_cycles.append(int(cycle_raw.strip()))
            except ValueError:
                continue
    r1_max = max(p_r1_cycles, default=0)
    offset = (
        r1_max
        if (r1_max > 0 and p_r2_cycles and min(p_r2_cycles) > r1_max and r_r2_cycles and min(r_r2_cycles) <= r1_max)
        else 0
    )
    r_indexed: dict[str, dict[str, str]] = {}
    for row in riker_rows:
        end_raw = row_value(row, "READ_END", "read_end")
        cycle_raw = row_value(row, "CYCLE", "cycle")
        if end_raw is None or cycle_raw is None:
            continue
        end = normalize_read_end(end_raw)
        cycle_key = normalize_int_key(cycle_raw)
        if end == "2" and offset:
            with contextlib.suppress(ValueError):
                cycle_key = str(int(cycle_key) + offset)
        r_indexed.setdefault(f"{end}:{cycle_key}", row)
    return p_indexed, r_indexed


def index_mean_quality_rows(
    picard_rows: list[dict[str, str]],
    riker_rows: list[dict[str, str]],
) -> tuple[dict[str, dict[str, str]], dict[str, dict[str, str]]]:
    p_indexed = index_by_int(picard_rows, "CYCLE")
    has_read_end = any(row_value(row, "READ_END", "read_end") is not None for row in riker_rows)
    r_indexed: dict[str, dict[str, str]] = {}
    if has_read_end:
        r1_cycles: list[int] = []
        r2_cycles: list[int] = []
        for row in riker_rows:
            end_raw = row_value(row, "READ_END", "read_end")
            cycle_raw = row_value(row, "CYCLE", "cycle")
            if end_raw is None or cycle_raw is None:
                continue
            try:
                cycle_num = int(cycle_raw.strip())
            except ValueError:
                continue
            end = normalize_read_end(end_raw)
            if end == "1":
                r1_cycles.append(cycle_num)
            elif end == "2":
                r2_cycles.append(cycle_num)
        r1_max = max(r1_cycles, default=0)
        offset = r1_max if (r1_max > 0 and r2_cycles and min(r2_cycles) <= r1_max) else 0
        for row in riker_rows:
            end_raw = row_value(row, "READ_END", "read_end")
            cycle_raw = row_value(row, "CYCLE", "cycle")
            if cycle_raw is None:
                continue
            cycle_key = normalize_int_key(cycle_raw)
            if end_raw is not None and normalize_read_end(end_raw) == "2" and offset:
                with contextlib.suppress(ValueError):
                    cycle_key = str(int(cycle_key) + offset)
            r_indexed.setdefault(cycle_key, row)
        return p_indexed, r_indexed
    offset = 0
    prev_cycle = 0
    for row in riker_rows:
        cycle_raw = row_value(row, "CYCLE", "cycle")
        if cycle_raw is None:
            continue
        try:
            cycle_num = int(cycle_raw.strip())
        except ValueError:
            r_indexed.setdefault(cycle_raw.strip(), row)
            continue
        if prev_cycle > 0 and cycle_num <= prev_cycle:
            offset += prev_cycle
        r_indexed.setdefault(str(cycle_num + offset), row)
        prev_cycle = cycle_num
    return p_indexed, r_indexed


def compare_riker_multi(picard_prefix: str, riker_prefix: str) -> dict[str, Any] | None:
    tools_detail: dict[str, dict[str, Any]] = {}
    total_fields = 0
    all_worst: list[tuple[str, float, float, float]] = []

    def record_tool(name: str, deviations: list[tuple[str, float, float, float]]) -> None:
        nonlocal total_fields
        worst = [row for row in deviations if row[3] > 1e-9]
        tools_detail[name] = {"fields_compared": len(deviations), "worst": [list(row) for row in worst[:8]]}
        total_fields += len(deviations)
        for field_name, ref_val, other_val, rel in worst:
            all_worst.append((f"{name}:{field_name}", ref_val, other_val, rel))

    wgs_picard = Path(f"{picard_prefix}.wgs_metrics")
    wgs_riker = find_prefixed(riker_prefix, "wgs-metrics.txt")
    if wgs_picard.exists() and wgs_riker is not None:
        record_tool("wgs", numeric_deviation(parse_picard_metrics(wgs_picard), parse_tsv_first_row(wgs_riker)))

    align_picard = Path(f"{picard_prefix}.alignment_summary_metrics")
    align_riker = find_prefixed(riker_prefix, "alignment-metrics.txt")
    if align_picard.exists() and align_riker is not None:
        p_rows = parse_picard_table(align_picard)
        r_rows = parse_tsv_rows(align_riker)
        record_tool(
            "alignment",
            compare_keyed_tables(
                p_rows,
                r_rows,
                picard_key=index_by_text(p_rows, "CATEGORY"),
                riker_key=index_by_text(r_rows, "CATEGORY", "category"),
                skip_keys=frozenset({"CATEGORY"}),
            ),
        )

    isize_picard = Path(f"{picard_prefix}.insert_size_metrics")
    isize_riker = find_prefixed(riker_prefix, "isize-metrics.txt")
    if isize_picard.exists() and isize_riker is not None:
        p_rows = parse_picard_table(isize_picard)
        r_rows = parse_tsv_rows(isize_riker)
        p_key = index_by_text(p_rows, "PAIR_ORIENTATION")
        r_key = index_by_text(r_rows, "PAIR_ORIENTATION", "pair_orientation", "orientation")
        record_tool(
            "isize",
            compare_keyed_tables(
                p_rows,
                r_rows,
                picard_key=p_key if p_key and r_key else None,
                riker_key=r_key if p_key and r_key else None,
                skip_keys=frozenset({"PAIR_ORIENTATION"}),
            ),
        )

    gc_sum_picard = Path(f"{picard_prefix}.gc_bias.summary_metrics")
    gc_sum_riker = find_prefixed(riker_prefix, "gcbias-summary.txt")
    if gc_sum_picard.exists() and gc_sum_riker is not None:
        record_tool(
            "gcbias-summary",
            numeric_deviation(
                parse_picard_metrics(gc_sum_picard),
                parse_tsv_first_row(gc_sum_riker),
                aliases=GC_SUMMARY_ALIASES,
            ),
        )

    gc_det_picard = Path(f"{picard_prefix}.gc_bias.detail_metrics")
    gc_det_riker = find_prefixed(riker_prefix, "gcbias-detail.txt")
    if gc_det_picard.exists() and gc_det_riker is not None:
        p_rows = parse_picard_table(gc_det_picard)
        r_rows = parse_tsv_rows(gc_det_riker)
        record_tool(
            "gcbias-detail",
            compare_keyed_tables(
                p_rows,
                r_rows,
                picard_key=index_by_int(p_rows, "GC"),
                riker_key=index_by_int(r_rows, "GC", "gc"),
                aliases=GC_DETAIL_ALIASES,
                skip_keys=frozenset({"GC"}),
            ),
        )

    base_picard = Path(f"{picard_prefix}.base_distribution_by_cycle_metrics")
    base_riker = find_prefixed(riker_prefix, "base-distribution-by-cycle.txt")
    if base_picard.exists() and base_riker is not None:
        p_rows = parse_picard_table(base_picard)
        r_rows = parse_tsv_rows(base_riker)
        p_key, r_key = index_base_dist_rows(p_rows, r_rows)
        record_tool(
            "base-distribution-by-cycle",
            compare_keyed_tables(
                p_rows,
                r_rows,
                picard_key=p_key,
                riker_key=r_key,
                aliases=BASE_DIST_ALIASES,
                skip_keys=frozenset({"READ_END", "CYCLE"}),
            ),
        )

    qcycle_picard = Path(f"{picard_prefix}.quality_by_cycle_metrics")
    qcycle_riker = find_prefixed(riker_prefix, "mean-quality-by-cycle.txt")
    if qcycle_picard.exists() and qcycle_riker is not None:
        p_rows = parse_picard_table(qcycle_picard, section="## HISTOGRAM")
        r_rows = parse_tsv_rows(qcycle_riker)
        p_key, r_key = index_mean_quality_rows(p_rows, r_rows)
        record_tool(
            "mean-quality-by-cycle",
            compare_keyed_tables(
                p_rows,
                r_rows,
                picard_key=p_key,
                riker_key=r_key,
                aliases=MEAN_QUALITY_ALIASES,
                skip_keys=frozenset({"CYCLE"}),
            ),
        )

    qdist_picard = Path(f"{picard_prefix}.quality_distribution_metrics")
    qdist_riker = find_prefixed(riker_prefix, "quality-score-distribution.txt")
    if qdist_picard.exists() and qdist_riker is not None:
        p_rows = parse_picard_table(qdist_picard, section="## HISTOGRAM")
        r_rows = parse_tsv_rows(qdist_riker)
        total_q = 0.0
        for row in p_rows:
            raw_count = row.get("COUNT_OF_Q")
            if raw_count is not None:
                try:
                    total_q += float(raw_count)
                except ValueError:
                    continue
        q_aliases: list[tuple[str, float]] = [("count_of_q", 1.0), ("count", 1.0), ("bases", 1.0)]
        if total_q > 0.0:
            q_aliases.append(("frac_bases", total_q))
        record_tool(
            "quality-score-distribution",
            compare_keyed_tables(
                p_rows,
                r_rows,
                picard_key=index_by_int(p_rows, "QUALITY"),
                riker_key=index_by_int(r_rows, "QUALITY", "quality", "qual", "q"),
                aliases={"COUNT_OF_Q": tuple(q_aliases)},
                skip_keys=frozenset({"QUALITY"}),
            ),
        )

    if not tools_detail:
        return None
    all_worst.sort(key=lambda row: -row[3])
    return {
        "fields_compared": total_fields,
        "worst": [list(row) for row in all_worst[:8]],
        "tools": tools_detail,
    }


def accuracy_multi(
    task: str,
    dataset: str,
    ref_outputs: dict[str, str],
    targets: list[AccuracyTarget],
    repo: Path,
) -> list[dict[str, Any]]:
    picard_prefix = ref_outputs.get("bundle-prefix")
    if not picard_prefix:
        return []
    existing_picard = [
        (suffix, mode, Path(f"{picard_prefix}{suffix}"))
        for suffix, mode in MULTI_PICARD_CHECKS
        if Path(f"{picard_prefix}{suffix}").exists()
    ]
    if not existing_picard:
        return []
    rows: list[dict[str, Any]] = []
    for target in targets:
        if target.tool == PICARD:
            continue
        target_prefix = target.outputs.get("bundle-prefix")
        if not target_prefix:
            continue
        if target.tool == TURBO:
            files_compared = 0
            mismatches: dict[str, str] = {}
            for suffix, mode, picard_file in existing_picard:
                turbo_file = Path(f"{target_prefix}{suffix}")
                if not turbo_file.exists():
                    mismatches[suffix] = f"missing {turbo_file.name}"
                    continue
                files_compared += 1
                ok, msg = run_parity_compare(
                    repo,
                    mode,
                    f"{dataset} {target.variant} {suffix}",
                    picard_file,
                    turbo_file,
                )
                if not ok:
                    mismatches[suffix] = msg[-500:]
            verdict = "exact" if files_compared > 0 and not mismatches else "differs"
            detail: dict[str, Any] = {"files_compared": files_compared, "mismatches": mismatches}
            rows.append(make_accuracy_row(task, dataset, target, verdict, detail))
        else:
            riker_detail = compare_riker_multi(picard_prefix, target_prefix)
            if riker_detail is None:
                continue
            verdict = "exact" if riker_detail["fields_compared"] > 0 and not riker_detail["worst"] else "differs"
            rows.append(make_accuracy_row(task, dataset, target, verdict, riker_detail))
    return rows


def accuracy_for_targets(
    task: str,
    dataset: str,
    ref_outputs: dict[str, str],
    targets: list[AccuracyTarget],
    *,
    samtools: str,
    repo: Path,
) -> list[dict[str, Any]]:
    if task.startswith("markdup"):
        return accuracy_markdup(task, dataset, ref_outputs, targets, samtools=samtools, repo=repo)
    if task == "wgs":
        return accuracy_wgs(task, dataset, ref_outputs, targets, repo)
    if task == "multi":
        return accuracy_multi(task, dataset, ref_outputs, targets, repo)
    return []


def accuracy_for_group(
    trials: list[Trial],
    *,
    samtools: str,
    repo: Path,
    picard_refs: dict[tuple[str, str], dict[str, str]] | None = None,
) -> list[dict[str, Any]]:
    task, dataset = trials[0].task, trials[0].dataset
    ref_outputs: dict[str, str] = {}
    if picard_refs and (dataset, task) in picard_refs:
        ref_outputs.update(picard_refs[(dataset, task)])
    reference = next((t for t in trials if t.tool == PICARD), None)
    if reference is not None:
        ref_outputs.update(reference.outputs)
    if not ref_outputs:
        return []
    targets = [AccuracyTarget(t.tool, t.variant, t.outputs) for t in trials if t.tool != PICARD]
    return accuracy_for_targets(task, dataset, ref_outputs, targets, samtools=samtools, repo=repo)


def empty_scratch(out_dir: Path) -> None:
    scratch = out_dir / "scratch"
    if scratch.is_dir():
        shutil.rmtree(scratch, ignore_errors=True)
    scratch.mkdir(parents=True, exist_ok=True)


def drop_bulky_outputs(trials: list[Trial]) -> None:
    for trial in trials:
        for path in trial.outputs.values():
            out_dir = Path(path).parent
            for candidate in out_dir.glob("*"):
                if candidate.suffix in {".bam", ".bai", ".dupkeys"} and candidate.is_file():
                    candidate.unlink()
            empty_scratch(out_dir)


def load_records(paths: list[Path]) -> list[dict[str, Any]]:
    records = []
    for path in paths:
        if not path.exists():
            continue
        for number, line in enumerate(path.read_text().splitlines(), start=1):
            if not line.strip():
                continue
            record = json.loads(line)
            if record.get("schema") != SCHEMA or record.get("kind") not in ("timing", "accuracy", "profile"):
                raise ValueError(f"{path}:{number}: unknown record schema/kind")
            records.append(record)
    return records


@dataclass
class Entry:
    tool: str
    variant: str
    wall_s: float
    rss: int
    cpu_s: float
    threads: int
    failed: bool
    thread_cpu_s: dict[str, float]
    git_sha: str
    inherited_from: str = ""
    outputs: dict[str, str] = field(default_factory=dict)


def summarise(records: list[dict[str, Any]], run_id: str) -> dict[tuple[str, str, str], list[Entry]]:
    grouped: dict[tuple[str, str, str, str, str], list[dict[str, Any]]] = {}
    for record in records:
        if record["kind"] != "timing" or record["run_id"] != run_id or record["task"].startswith("_"):
            continue
        key = (host_class(record["host"]), record["task"], record["dataset"], record["tool"], record["variant"])
        grouped.setdefault(key, []).append(record)
    table: dict[tuple[str, str, str], list[Entry]] = {}
    for (host, task, dataset, tool, variant), rows in grouped.items():
        measured = [r for r in rows if r["repeat"] != "warmup"] or rows
        failed = any(r["exit_code"] != 0 for r in measured)
        ok = [r for r in measured if r["exit_code"] == 0] or measured
        median_row = sorted(ok, key=lambda r: r["wall_s"])[len(ok) // 2]
        table.setdefault((host, task, dataset), []).append(
            Entry(
                tool=tool,
                variant=variant,
                wall_s=statistics.median(r["wall_s"] for r in ok),
                rss=int(statistics.median(r["peak_tree_rss_bytes"] for r in ok)),
                cpu_s=statistics.median(r["user_s"] + r["sys_s"] for r in ok),
                threads=int(median_row["threads"]),
                failed=failed,
                thread_cpu_s=median_row.get("thread_cpu_s", {}),
                git_sha=median_row["git_sha"],
                outputs=dict(median_row.get("outputs", {})),
            )
        )
    return table


def summarise_with_carryover(records: list[dict[str, Any]], run_id: str) -> dict[tuple[str, str, str], list[Entry]]:
    table = summarise(records, run_id)
    run_hosts = {host for host, _, _ in table}
    earlier = sorted(
        {str(r["run_id"]) for r in records if r["kind"] == "timing" and str(r["run_id"]) < run_id}, reverse=True
    )
    for previous in earlier:
        for key, entries in summarise(records, previous).items():
            if run_hosts and key[0] not in run_hosts:
                continue
            if key not in table:
                table[key] = [
                    Entry(
                        tool=entry.tool,
                        variant=entry.variant,
                        wall_s=entry.wall_s,
                        rss=entry.rss,
                        cpu_s=entry.cpu_s,
                        threads=entry.threads,
                        failed=entry.failed,
                        thread_cpu_s=entry.thread_cpu_s,
                        git_sha=entry.git_sha,
                        inherited_from=previous,
                        outputs=dict(entry.outputs),
                    )
                    for entry in entries
                ]
                continue
            present = {e.tool for e in table[key]}
            for entry in entries:
                if entry.tool not in present and entry.tool != TURBO:
                    entry.inherited_from = previous
                    table[key].append(entry)
    return table


def best_per_tool(entries: list[Entry]) -> dict[str, Entry]:
    best: dict[str, Entry] = {}
    for entry in entries:
        if entry.failed:
            continue
        current = best.get(entry.tool)
        if current is None or entry.wall_s < current.wall_s:
            best[entry.tool] = entry
    return best


def diagnose(entry: Entry) -> str:
    if entry.wall_s <= 0:
        return "no timing"
    utilisation = entry.cpu_s / (entry.wall_s * max(entry.threads, 1))
    hottest = ", ".join(f"{name} {seconds:.0f}s" for name, seconds in list(entry.thread_cpu_s.items())[:3])
    shape = "under-parallel" if utilisation < UTILISATION_FLOOR else "cpu-saturated"
    return f"{shape}: {utilisation:.0%} of {entry.threads} cores busy; hottest threads {hottest or 'n/a'}"


def find_losses(table: dict[tuple[str, str, str], list[Entry]], accuracy: list[dict[str, Any]]) -> list[dict[str, Any]]:
    losses: list[dict[str, Any]] = []
    for (host, task, dataset), entries in table.items():
        turbo_rows = [e for e in entries if e.tool == TURBO]
        if turbo_rows and all(e.failed for e in turbo_rows):
            losses.append(
                {
                    "kind": "refused",
                    "severity": 100.0,
                    "host": host,
                    "task": task,
                    "dataset": dataset,
                    "summary": "turbo-picard failed or refused the native path; competitors ran",
                }
            )
            continue
        best = best_per_tool(entries)
        turbo = best.get(TURBO)
        rivals = {tool: e for tool, e in best.items() if tool not in (TURBO, PICARD)}
        if turbo is None or not rivals:
            continue
        fastest = min(rivals.values(), key=lambda e: e.wall_s)
        if fastest.wall_s < turbo.wall_s:
            ratio = turbo.wall_s / fastest.wall_s
            losses.append(
                {
                    "kind": "speed",
                    "severity": round(ratio, 3),
                    "host": host,
                    "task": task,
                    "dataset": dataset,
                    "summary": f"{fastest.tool} ({fastest.variant}) {fastest.wall_s:.1f}s beats turbo-picard"
                    f" ({turbo.variant}) {turbo.wall_s:.1f}s: {ratio:.2f}x slower",
                    "diagnosis": diagnose(turbo),
                }
            )
        leanest = min(rivals.values(), key=lambda e: e.rss)
        if leanest.rss < turbo.rss:
            ratio = turbo.rss / max(leanest.rss, 1)
            losses.append(
                {
                    "kind": "memory",
                    "severity": round(ratio, 3),
                    "host": host,
                    "task": task,
                    "dataset": dataset,
                    "summary": f"{leanest.tool} peak {leanest.rss / 2**20:.0f} MiB vs turbo-picard"
                    f" {turbo.rss / 2**20:.0f} MiB: {ratio:.2f}x more memory",
                }
            )
    for row in accuracy:
        if row["tool"] == TURBO and row["verdict"] != "exact":
            losses.append(
                {
                    "kind": "accuracy",
                    "severity": 1000.0,
                    "host": "any",
                    "task": row["task"],
                    "dataset": row["dataset"],
                    "summary": f"turbo-picard ({row['variant']}) differs from Picard",
                    "detail": row["detail"],
                }
            )
    return sorted(losses, key=lambda loss: -float(loss["severity"]))


def previous_turbo(records: list[dict[str, Any]], run_id: str, key: tuple[str, str, str]) -> float | None:
    earlier = [
        r
        for r in records
        if r["kind"] == "timing"
        and str(r["run_id"]) < run_id
        and r["tool"] == TURBO
        and r["exit_code"] == 0
        and r["repeat"] != "warmup"
        and (host_class(r["host"]), r["task"], r["dataset"]) == key
    ]
    if not earlier:
        return None
    last_run = max(str(r["run_id"]) for r in earlier)
    return min(
        float(statistics.median([r["wall_s"] for r in earlier if r["run_id"] == last_run and r["variant"] == v]))
        for v in {r["variant"] for r in earlier if r["run_id"] == last_run}
    )


def mib(value: int) -> str:
    return f"{value / 2**20:,.0f}"


def render_scoreboard(records: list[dict[str, Any]], run_id: str) -> tuple[str, list[dict[str, Any]]]:
    table = summarise_with_carryover(records, run_id)
    accuracy_by_key: dict[tuple[str, str, str, str, str], dict[str, Any]] = {
        (str(r["run_id"]), str(r["task"]), str(r["dataset"]), str(r["tool"]), str(r["variant"])): r
        for r in records
        if r["kind"] == "accuracy"
    }
    verdicts: dict[tuple[str, str, str, str], str] = {}
    effective_accuracy: list[dict[str, Any]] = []
    for (_host, task, dataset), entries in table.items():
        for entry in entries:
            source_run = entry.inherited_from or run_id
            acc = accuracy_by_key.get((source_run, task, dataset, entry.tool, entry.variant))
            if acc is not None:
                verdicts[(task, dataset, entry.tool, entry.variant)] = str(acc["verdict"])
                effective_accuracy.append(acc)
    losses = find_losses(table, effective_accuracy)
    profiles: dict[tuple[str, str, str, str], Any] = {
        (str(r["run_id"]), str(r["task"]), str(r["dataset"]), str(r["variant"])): r["hot"]
        for r in records
        if r["kind"] == "profile"
    }
    for loss in losses:
        matching_entries = [
            entry
            for (host, task, dataset), entries in table.items()
            if task == loss["task"] and dataset == loss["dataset"] and (loss["host"] == "any" or host == loss["host"])
            for entry in entries
            if entry.tool == TURBO
        ]
        hot = None
        for entry in matching_entries:
            source_run = entry.inherited_from or run_id
            hot = profiles.get((source_run, loss["task"], loss["dataset"], entry.variant))
            if hot:
                break
        if hot:
            loss["hot"] = [f"{row['pct']:.1f}% {clean_symbol(row['symbol'])}" for row in hot[:5]]
    sha = next((r["git_sha"] for r in records if r["run_id"] == run_id), "?")
    lines = [
        "# Duel scoreboard",
        "",
        f"Run `{run_id}`, turbo-picard `{sha[:12]}`. Generated by `tools/duel.py report`;"
        " do not edit by hand. Medians of measured repeats, warm page cache.",
        "",
        f"## Losses to fix ({len(losses)})",
        "",
    ]
    if not losses:
        lines.append("None. turbo-picard is fastest, leanest and Picard-exact on every measured case.")
    for loss in losses:
        extra = f" — {loss['diagnosis']}" if "diagnosis" in loss else ""
        lines.append(
            f"- **{loss['kind']}** · {loss['task']} · {loss['dataset']} · {loss['host']}: {loss['summary']}{extra}"
        )
        if loss.get("hot"):
            lines.append(f"  - hottest turbo-picard symbols: {'; '.join(loss['hot'])}")
    for (host, task, dataset), entries in sorted(table.items()):
        lines += [
            "",
            f"## {task} · {dataset} · {host}",
            "",
            "| Rank | Tool | Variant | Wall s | CPU s | Peak RSS MiB | vs Picard | Accuracy vs Picard |",
            "| ---: | :--- | :--- | ---: | ---: | ---: | ---: | :--- |",
        ]
        picard = next((e for e in entries if e.tool == PICARD and not e.failed), None)
        ranked = sorted(entries, key=lambda e: (e.failed, e.wall_s))
        for rank, entry in enumerate(ranked, start=1):
            speedup = f"{picard.wall_s / entry.wall_s:.1f}x" if picard and not entry.failed else ""
            verdict = (
                "reference"
                if entry.tool == PICARD
                else verdicts.get((task, dataset, entry.tool, entry.variant), "not compared")
            )
            wall = "FAILED" if entry.failed else f"{entry.wall_s:,.1f}"
            name = f"**{entry.tool}**" if entry.tool == TURBO else entry.tool
            if entry.inherited_from:
                name += f" (from {entry.inherited_from})"
            lines.append(
                f"| {rank if not entry.failed else '-'} | {name} | {entry.variant} | {wall} | {entry.cpu_s:,.1f} | {mib(entry.rss)} | {speedup} | {verdict} |"
            )
        now = best_per_tool(entries).get(TURBO)
        before = previous_turbo(records, now.inherited_from or run_id, (host, task, dataset)) if now else None
        if before and now:
            lines.append("")
            lines.append(
                f"turbo-picard trend on this host: {before:,.1f}s → {now.wall_s:,.1f}s ({before / now.wall_s:.2f}x)."
            )
    return "\n".join(lines) + "\n", losses


def latest_run_id(records: list[dict[str, Any]]) -> str:
    run_ids = [str(r["run_id"]) for r in records if r["kind"] == "timing"]
    if not run_ids:
        raise ValueError("no timing records")
    return max(run_ids)


def parse_picard_ref(spec: str) -> tuple[str, str, dict[str, str]]:
    fields: dict[str, str] = {}
    for part in spec.split(","):
        if "=" not in part:
            raise ValueError(f"invalid --picard-ref part {part!r}: expected key=value")
        key, value = part.split("=", 1)
        fields[key.strip()] = value.strip()
    dataset = fields.pop("dataset", "")
    task = fields.pop("task", "")
    if not dataset or not task:
        raise ValueError(f"invalid --picard-ref {spec!r}: dataset and task are required")
    if "path" in fields:
        shorthand = fields.pop("path")
        if task == "wgs":
            fields.setdefault("wgs", shorthand)
        elif task == "multi":
            fields.setdefault("bundle-prefix", shorthand)
        elif task.startswith("markdup"):
            if shorthand.endswith(".dupkeys"):
                fields.setdefault("dupkeys", shorthand)
            elif shorthand.endswith((".bam", ".cram", ".sam")):
                fields.setdefault("bam", shorthand)
            else:
                fields.setdefault("metrics", shorthand)
        else:
            raise ValueError(f"unsupported task {task!r} in --picard-ref")
    if not fields:
        raise ValueError(f"invalid --picard-ref {spec!r}: at least one output path is required")
    return dataset, task, fields


def parse_picard_refs(specs: list[str]) -> dict[tuple[str, str], dict[str, str]]:
    refs: dict[tuple[str, str], dict[str, str]] = {}
    for spec in specs:
        dataset, task, outputs = parse_picard_ref(spec)
        refs.setdefault((dataset, task), {}).update(outputs)
    return refs


def path_has_output(raw: str, key: str) -> bool:
    path = Path(raw)
    if key.endswith("prefix"):
        return path.exists() or (path.parent.exists() and any(path.parent.glob(path.name + "*")))
    return path.exists() or Path(raw + ".dupkeys").exists()


def remap_outputs(outputs: dict[str, str], *, workdir: Path | None, dataset: str, task: str) -> dict[str, str]:
    if workdir is None:
        return dict(outputs)
    remapped: dict[str, str] = {}
    for key, raw in outputs.items():
        if path_has_output(raw, key):
            remapped[key] = raw
        else:
            remapped[key] = str(workdir / dataset / task / Path(raw).name)
    return remapped


def evaluate_picard_refs(
    records: list[dict[str, Any]],
    run_id: str,
    picard_refs: dict[tuple[str, str], dict[str, str]],
    *,
    workdir: Path | None,
    samtools: str,
    repo: Path,
) -> list[dict[str, Any]]:
    table = summarise_with_carryover(records, run_id)
    new_records: list[dict[str, Any]] = []
    seen_targets: set[tuple[str, str, str, str, str]] = set()
    for (_host, task, dataset), entries in sorted(table.items()):
        ref_outputs = picard_refs.get((dataset, task))
        if not ref_outputs:
            continue
        targets: list[AccuracyTarget] = []
        for entry in entries:
            if entry.tool == PICARD or entry.failed or not entry.outputs:
                continue
            source_run = entry.inherited_from or run_id
            target_key = (source_run, task, dataset, entry.tool, entry.variant)
            if target_key in seen_targets:
                continue
            seen_targets.add(target_key)
            targets.append(
                AccuracyTarget(
                    tool=entry.tool,
                    variant=entry.variant,
                    outputs=remap_outputs(entry.outputs, workdir=workdir, dataset=dataset, task=task),
                    run_id=source_run,
                    git_sha=entry.git_sha,
                )
            )
        if not targets:
            continue
        for row in accuracy_for_targets(task, dataset, ref_outputs, targets, samtools=samtools, repo=repo):
            row_run_id = str(row.pop("run_id", run_id))
            row_git_sha = str(row.pop("git_sha", ""))
            new_records.append(
                {
                    "schema": SCHEMA,
                    "kind": "accuracy",
                    "run_id": row_run_id,
                    "git_sha": row_git_sha,
                    **row,
                }
            )
    return new_records


def command_report(args: argparse.Namespace) -> int:
    ledger = Path(args.ledger)
    if args.add:
        existing = ledger.read_text() if ledger.exists() else ""
        known = set(existing.splitlines())
        fresh = [line for line in Path(args.add).read_text().splitlines() if line.strip() and line not in known]
        load_records([Path(args.add)])
        with ledger.open("a") as sink:
            sink.writelines(line + "\n" for line in fresh)
    records = load_records([ledger])
    run_id = args.run_id or latest_run_id(records)
    if args.picard_ref:
        picard_refs = parse_picard_refs(args.picard_ref)
        workdir = Path(args.workdir) if args.workdir else None
        new_accuracy = evaluate_picard_refs(
            records,
            run_id,
            picard_refs,
            workdir=workdir,
            samtools=args.samtools,
            repo=Path(args.repo),
        )
        existing_lines = set(ledger.read_text().splitlines()) if ledger.exists() else set()
        fresh_acc: list[str] = []
        for record in new_accuracy:
            line = json.dumps(record)
            if line not in existing_lines:
                existing_lines.add(line)
                fresh_acc.append(line)
        if fresh_acc:
            with ledger.open("a") as sink:
                sink.writelines(line + "\n" for line in fresh_acc)
            records = load_records([ledger])
    markdown, losses = render_scoreboard(records, run_id)
    Path(args.scoreboard).write_text(markdown)
    Path(args.losses).write_text(json.dumps({"run_id": run_id, "losses": losses}, indent=2) + "\n")
    print(markdown)
    return 1 if any(loss["kind"] == "accuracy" for loss in losses) else 0


def parse_dataset(spec: str) -> Dataset:
    fields = dict(part.split("=", 1) for part in spec.split(","))
    return Dataset(
        name=fields["name"],
        coord_bam=fields["coord"],
        qgroup_bam=fields.get("qgroup"),
        picard_reference=fields.get("picard", "false") == "true",
        repeats=int(fields.get("repeats", "3")),
        warmup=fields.get("warmup", "true") == "true",
    )


def command_run(args: argparse.Namespace) -> int:
    tools = Tools(
        turbo=args.turbo,
        picard=args.picard,
        riker=args.riker,
        dupblaster=args.dupblaster,
        fastdup=args.fastdup,
        samtools=args.samtools,
    )
    picard_refs = parse_picard_refs(args.picard_ref)
    datasets = [parse_dataset(spec) for spec in args.dataset]
    plan = build_plan(datasets, Context(args.reference, tools, args.threads), args.workdir, args.tasks.split(","))
    if args.only_tools:
        keep = set(args.only_tools.split(","))
        plan = [t for t in plan if t.tool in keep]
    run_id = args.run_id or f"{time.strftime('%Y%m%dT%H%M%SZ', time.gmtime())}-{uuid.uuid4().hex[:6]}"
    results = Path(args.results)
    with results.open("a") as sink:
        sink.write(
            json.dumps(
                {
                    "schema": SCHEMA,
                    "kind": "timing",
                    "run_id": run_id,
                    "started": run_id,
                    "git_sha": args.git_sha,
                    "host": host_fingerprint(),
                    "threads": args.threads,
                    "task": "_start",
                    "dataset": "_",
                    "tool": "_",
                    "variant": "_",
                    "repeat": "warmup",
                    "wall_s": 0,
                    "user_s": 0,
                    "sys_s": 0,
                    "peak_tree_rss_bytes": 0,
                    "exit_code": 0,
                }
            )
            + "\n"
        )
    if args.dry_run:
        for trial in plan:
            print(json.dumps(asdict(trial)))
        return 0
    perf = args.perf or shutil.which("perf-real") or shutil.which("perf")
    run_plan(
        plan,
        results,
        git_sha=args.git_sha,
        threads=args.threads,
        run_id=run_id,
        perf=perf,
        samtools=args.samtools,
        repo=Path(args.repo),
        picard_refs=picard_refs,
    )
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Race turbo-picard against Picard and competitors and keep a ledger.")
    sub = parser.add_subparsers(dest="command", required=True)
    run = sub.add_parser("run")
    run.add_argument(
        "--dataset", action="append", required=True, help="name=..,coord=..,qgroup=..,picard=true,repeats=3"
    )
    run.add_argument("--reference", required=True)
    run.add_argument("--threads", type=int, required=True)
    run.add_argument("--workdir", required=True)
    run.add_argument("--results", required=True)
    run.add_argument("--tasks", default=",".join(TASKS))
    run.add_argument("--git-sha", required=True)
    run.add_argument("--run-id")
    run.add_argument("--repo", default=str(Path(__file__).resolve().parent.parent))
    run.add_argument("--dry-run", action="store_true")
    run.add_argument("--only-tools", help="rerun only these tools; the report carries rivals over from earlier runs")
    run.add_argument("--perf", help="perf binary for one extra profiled turbo-picard run per trial")
    run.add_argument("--picard-ref", action="append", default=[])
    for name in ("turbo", "picard", "riker", "dupblaster", "fastdup", "samtools"):
        run.add_argument(f"--{name}", default=name)
    report = sub.add_parser("report")
    report.add_argument("--ledger", default="benchmarks/duel/ledger.jsonl")
    report.add_argument("--add")
    report.add_argument("--run-id")
    report.add_argument("--scoreboard", default="benchmarks/duel/SCOREBOARD.md")
    report.add_argument("--losses", default="benchmarks/duel/losses.json")
    report.add_argument("--picard-ref", action="append", default=[])
    report.add_argument("--workdir")
    report.add_argument("--repo", default=str(Path(__file__).resolve().parent.parent))
    report.add_argument("--samtools", default="samtools")
    args = parser.parse_args(argv)
    return command_run(args) if args.command == "run" else command_report(args)


if __name__ == "__main__":
    raise SystemExit(main())
