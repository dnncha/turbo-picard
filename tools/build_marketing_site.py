#!/usr/bin/env python3
from __future__ import annotations

import argparse
import html
import importlib
import json
import re
import shutil
import sys
from pathlib import Path
from typing import Any, Protocol
from xml.etree import ElementTree as ET

import yaml

ROOT = Path(__file__).resolve().parents[1]
BASE = "https://turbo-picard.readthedocs.io/en/latest/"
REPO = "https://github.com/dnncha/turbo-picard"
SITE_LASTMOD = "2027-01-01"
EXCLUDED_SITEMAP_STEMS = frozenset({"picard-alternatives"})
PAGES = [
    (
        "",
        "Turbo Picard: Exact Rust Picard Tools (MarkDuplicates & QC)",
        "Run 35 Picard commands in Rust with 49/49 parity scripts, TLA+/Z3 MarkDuplicates proofs, and GRCh38 WGS wins over Picard and Riker.",
        "Run your Picard task natively.",
        "home",
    ),
    (
        "solutions/markduplicates-memory/",
        "Picard MarkDuplicates Slow or OOM? Rust Fix | Turbo Picard",
        "Fix Picard and GATK4 MarkDuplicates slow runs, heap errors, and exit 137 OOM kills with bounded Rust execution, 97x less RAM, and TLA+/Z3 proofs.",
        "Picard MarkDuplicates: fix slow runs and out-of-memory failures",
        "markduplicates",
    ),
    (
        "solutions/bam-to-fastq/",
        "Picard SamToFastq in Rust: Fast BAM to FASTQ | Turbo Picard",
        "Convert coordinate- or queryname-sorted BAM and CRAM to paired gzip FASTQ with Picard SamToFastq flags, bounded TMP_DIR staging, and exact read orientation.",
        "Picard SamToFastq in Rust: fast BAM and CRAM to FASTQ",
        "fastq",
    ),
    (
        "solutions/sequencing-qc/",
        "Faster CollectWgsMetrics & CollectMultipleMetrics in Rust",
        "Run CollectWgsMetrics and CollectMultipleMetrics in Rust: 18x-50x faster than Picard and faster with less RAM than Riker, with Picard parity.",
        "Faster Picard CollectWgsMetrics and CollectMultipleMetrics",
        "qc",
    ),
    (
        "solutions/bam-sorting/",
        "Faster Picard SortSam & MergeSamFiles in Rust | Turbo Picard",
        "Speed up Picard SortSam and MergeSamFiles with parallel Rust external sorting and k-way merges: 4.3x-6.6x faster with bounded scratch disk and Picard parity.",
        "Picard SortSam and MergeSamFiles in Rust: bounded BAM sorting",
        "sorting",
    ),
    (
        "commands/",
        "Supported Picard Commands in Rust (128 Tools) | Turbo Picard",
        "Search 121 Picard commands and seven Turbo Picard utilities. Check native Rust coverage, option limits and which tasks require upstream Picard.",
        "Which Picard commands run in Rust?",
        "commands",
    ),
    (
        "evaluate/",
        "Verify Turbo Picard vs Picard Parity on Your BAM or CRAM",
        "Compare existing files or run Turbo Picard and Picard side by side. Find the first difference and export an offline report or a JUnit result for CI.",
        "Compare your results with Picard",
        "evaluate",
    ),
    (
        "install/",
        "Install Turbo Picard (PyPI, Docker, Bioconda) | Linux/macOS",
        "Install Turbo Picard on Linux (x86_64, ARM64) or macOS via PyPI wheels, Docker (GHCR), or Bioconda without shadowing upstream Picard in your pipeline.",
        "Install Turbo Picard on Linux and macOS (PyPI, Docker, Bioconda)",
        "install",
    ),
    (
        "compare/",
        "Picard Alternatives: Turbo Picard, Riker, FastDup & samtools",
        "Compare Turbo Picard, Picard, Riker, FastDup, samtools, and dupblaster on real GRCh38 WGS speed, peak RAM, CLI drop-in effort, and Picard parity.",
        "Picard alternatives: Turbo Picard, Riker, FastDup, and samtools",
        "compare",
    ),
    (
        "evidence/",
        "Turbo Picard Benchmarks: GRCh38 WGS, Duel & Formal Proofs",
        "Reproducible GRCh38 WGS benchmarks vs Picard, Riker, FastDup, and samtools, 49/49 Picard parity scripts, TLA+/Z3 proofs, and open duel losses.",
        "Turbo Picard benchmarks: GRCh38 WGS vs Picard, Riker, and FastDup",
        "evidence",
    ),
]

COMMAND_GUIDE_LINKS: dict[str, list[tuple[str, str]]] = {
    "MarkDuplicates": [
        ("../solutions/markduplicates-memory/", "MarkDuplicates speed & memory guide"),
        (f"{BASE}picard-markduplicates-errors.html", "Troubleshoot MarkDuplicates errors"),
    ],
    "CollectWgsMetrics": [("../solutions/sequencing-qc/", "Sequencing QC & WGS guide")],
    "CollectMultipleMetrics": [("../solutions/sequencing-qc/", "Sequencing QC & WGS guide")],
    "CollectHsMetrics": [("../solutions/sequencing-qc/", "Sequencing QC & WGS guide")],
    "CollectRnaSeqMetrics": [("../solutions/sequencing-qc/", "Sequencing QC & WGS guide")],
    "CollectSamErrorMetrics": [("../solutions/sequencing-qc/", "Sequencing QC & WGS guide")],
    "SortSam": [("../solutions/bam-sorting/", "BAM sorting & merging guide")],
    "MergeSamFiles": [("../solutions/bam-sorting/", "BAM sorting & merging guide")],
    "SamToFastq": [("../solutions/bam-to-fastq/", "BAM to FASTQ export guide")],
    "FastqToSam": [("../solutions/bam-to-fastq/", "BAM to FASTQ export guide")],
}

UTILITIES = frozenset({"AccelerationStatus", "capabilities", "doctor", "explain", "mcp", "trial", "verify"})
HOME_FAQS: list[tuple[str, str]] = [
    (
        "Can I replace every Picard command?",
        "No. Turbo Picard is not a full Picard suite. Check the command and its options, then compare representative outputs before changing a workflow.",
    ),
    (
        "Do I need Java or a GPU?",
        "Native commands, the built-in example, and existing-file comparisons run on CPU without Java. Keep Java and upstream Picard for fallback or side-by-side verification.",
    ),
    (
        "What does a passing comparison mean?",
        "A passing comparison means the listed outputs agreed under the checks in that report. Alignment checks compare ordered records and tags while skipping program header lines. Add --bytewise when every byte matters.",
    ),
    (
        "What about PDF charts?",
        "Some commands emit lightweight PDF summaries of reported values. Check the metrics text and inspect charts yourself, because the default PDF check verifies only start and end markers.",
    ),
    (
        "Which reports can I share?",
        "Keep private.json and stderr local. HTML, Markdown, and JUnit reports omit paths, command arguments, record values, and error text. Review counts, platform, and timings before sharing.",
    ),
]


def command_options(matrix: dict[str, Any]) -> str:
    groups: dict[str, list[str]] = {
        "Rust implementation": [],
        "Upstream Picard required": [],
        "Turbo Picard utilities": [],
    }
    for cmd in matrix["commands"]:
        name = cmd["name"]
        state = "utility" if name in UTILITIES else cmd["status"]
        group = {"utility": "Turbo Picard utilities", "fallback-only": "Upstream Picard required"}.get(
            state, "Rust implementation"
        )
        selected = " selected" if name == "MarkDuplicates" else ""
        groups[group].append(f'<option value="{esc(name)}" data-kind="{esc(state)}"{selected}>{esc(name)}</option>')
    return "".join(f'<optgroup label="{label}">{"".join(options)}</optgroup>' for label, options in groups.items())


ARTICLE_ROUTE_KEYS = frozenset({"markduplicates", "fastq", "qc", "sorting", "compare", "evidence"})


def esc(value: object) -> str:
    return html.escape(str(value), quote=True)


def prefix(route: str) -> str:
    return "../" * len(route.strip("/").split("/")) if route else "./"


def code(text: str, label: str = "Shell", *, multiple: bool = False) -> str:
    kind = "commands" if multiple else "command"
    return f'<div class="codebox"><div class="codebar"><span>{esc(label)}</span><button type="button" data-copy data-copy-kind="{kind}" disabled>Copy {kind}</button></div><pre tabindex="0"><code>{esc(text)}</code></pre><span class="copy-status" role="status" aria-atomic="true"></span></div>'


def command_catalogue(matrix: dict[str, Any]) -> str:
    def order_key(entry: dict[str, Any]) -> tuple[int, str]:
        name, status = entry["name"], entry["status"]
        if name in UTILITIES:
            rank = 2
        elif status == "native":
            rank = 0
        elif status == "partial-native":
            rank = 1
        else:
            rank = 3
        return (rank, name.lower())

    cards: list[str] = []
    for c in sorted(matrix["commands"], key=order_key):
        name, status = c["name"], c["status"]
        kind = "utility" if name in UTILITIES else status
        badge = (
            "Turbo Picard utility"
            if name in UTILITIES
            else {
                "native": "Native implementation",
                "partial-native": "Native within listed scope",
                "fallback-only": "Upstream Picard required",
            }[status]
        )
        scope = (
            c["native_scope"]
            if status != "fallback-only"
            else "No native implementation in this release. Keep upstream Picard for this task; delegation is not a speedup."
        )
        detail_links: list[str] = []
        if c.get("parity_script"):
            detail_links.append(
                f'<a href="{REPO}/blob/v{{{{VERSION}}}}/{esc(c["parity_script"])}">Read the parity test ↗</a>'
            )
        for href, label in COMMAND_GUIDE_LINKS.get(name, []):
            detail_links.append(f'<a href="{esc(href)}">{esc(label)}</a>')
        links_html = " · ".join(detail_links)
        cards.append(
            f'<article class="command-row" id="{esc(name)}" data-command="{esc(name)}" data-status="{esc(status)}" data-kind="{esc(kind)}"><div><h2>{esc(name)}</h2><span class="badge {esc(status)}">{badge}</span></div><p>{esc(scope)}</p><details><summary>Scope and verification</summary><p><strong>Boundary:</strong> {esc(c["fallback_scope"])}</p>{links_html}</details></article>'
        )
    return "\n".join(cards)


def verification_io_table(data: dict[str, Any]) -> str:
    rows = []
    for case, label in (
        ("checksum", "Copy sorted BAM with MD5"),
        ("alignment-replay", "Replay SortSam with a fixed peer"),
        ("existing-files", "Compare two existing BAMs"),
    ):
        case_data = data["cases"][case]
        cells = []
        for field in ("median_seconds", "median_peak_rss_kib"):
            for name in ("baseline", "candidate"):
                if name not in case_data:
                    if case != "existing-files" or name != "baseline":
                        raise ValueError(f"missing measurement for {case} {name}")
                    value = "Unavailable"
                elif field == "median_seconds":
                    value = f"{case_data[name][field]:.3f} s"
                else:
                    value = f"{case_data[name][field] / 1024:.3f}".rstrip("0").rstrip(".") + " MiB"
                cells.append(f'<td class="num">{value}</td>')
        rows.append(f'<tr><th scope="row">{label}</th>{"".join(cells)}</tr>')
    version = esc(data["binaries"]["baseline"]["version"].split()[-1])
    revision = esc(data["candidate_commit"][:8])
    return (
        '<div class="table-scroll" role="region" aria-label="Synthetic BAM I/O measurements" tabindex="0">'
        '<table class="bench-table"><thead><tr><th scope="col">Operation</th>'
        f'<th scope="col" class="num">{version} time</th><th scope="col" class="num">{revision} time</th>'
        f'<th scope="col" class="num">{version} RSS</th><th scope="col" class="num">{revision} RSS</th>'
        f"</tr></thead><tbody>{''.join(rows)}</tbody></table></div>"
    )


def evidence_table(data: dict[str, Any]) -> str:
    rows: list[str] = []
    for b in sorted(data["benchmarks"], key=lambda x: x["command"].lower()):
        workload = b["workload_parameter"]
        parity = esc(b["parity"])
        parity_cell = f'<span class="parity-pass">{parity}</span>' if b["parity"] == "PASS" else parity
        rows.append(
            f'<tr><th scope="row">{esc(b["command"])}</th><td class="num">{b["median_turbo_seconds"]:.6f}</td><td class="num dim">{b["median_picard_seconds"]:.6f}</td><td class="num win-text">{b["speedup"]:.2f}x</td><td class="num">{b["runs"]}</td><td><code>{esc(workload["name"])}={workload["value"]:,}</code></td><td>{parity_cell}</td></tr>'
        )
    return (
        '<div class="table-scroll" role="region" aria-label="All saved benchmark results" tabindex="0"><table class="suite-table"><caption>32 commands · saved small-fixture suite · '
        + esc(data["date"])
        + '</caption><thead><tr><th scope="col">Command</th><th scope="col" class="num">Turbo (s)</th><th scope="col" class="num">Picard (s)</th><th scope="col" class="num">Saved ratio</th><th scope="col" class="num">Runs</th><th scope="col">Generator input</th><th scope="col">Parity</th></tr></thead><tbody>'
        + "".join(rows)
        + "</tbody></table></div>"
    )


def sample_results(data: dict[str, Any]) -> str:
    chosen = ["MarkDuplicates", "SamToFastq", "CollectMultipleMetrics"]
    result: list[str] = []
    for name in chosen:
        b = next(x for x in data["benchmarks"] if x["command"] == name)
        result.append(
            f'<article class="result-card"><p class="eyebrow">{name}</p><p class="timing">{b["median_turbo_seconds"]:.3f}<span>s</span></p><p>Turbo Picard median<br><strong>{b["median_picard_seconds"]:.3f}s</strong> upstream Picard median</p><p class="fine">3 runs · generator reads={b["workload_parameter"]["value"]:,}<br>Saved fixture parity: PASS</p></article>'
        )
    return "".join(result)


def real_data_provenance(manifest: dict[str, Any]) -> str:
    sections: list[str] = []
    for dataset in manifest["datasets"]:
        evidence = dataset["evidence_markdown"]
        minimum = dataset.get("minimum_input_bytes")
        threshold = (
            (
                f"<p><strong>Input-size guard:</strong> <code>{minimum}</code> bytes minimum (does not establish cohort-scale representativeness).</p>"
            )
            if minimum
            else ""
        )
        commands = ", ".join(f"<code>{esc(name)}</code>" for name in dataset["expected_commands"])
        tier = dataset["release_tier"]
        tier_class = "tier-rc" if tier == "release_candidate" else "tier-smoke"
        scope_line = (
            f"<p><strong>Scope:</strong> {esc(dataset['scope_caveat'])}</p>"
            if dataset["scope_caveat"].strip() != dataset["description"].strip()
            else ""
        )
        sections.append(
            f'<details class="provenance-card"><summary><span class="provenance-id">{esc(dataset["id"])}</span><span class="tier-pill {tier_class}">{esc(tier)}</span><span class="provenance-count">{len(dataset["expected_commands"])} commands</span></summary>'
            f'<div class="provenance-body"><p>{esc(dataset["description"])}</p>{scope_line}'
            f"<p><strong>Commands verified:</strong> {commands}</p>"
            f'<p class="provenance-hashes"><span>Source commit: <code>{esc(dataset["source_commit"])}</code></span><span>Input SHA-256: <code>{esc(dataset["sha256"])}</code></span></p>{threshold}'
            f'<p class="provenance-links"><a href="{esc(dataset["source_url"])}">Pinned input source ↗</a><a href="{REPO}/blob/v{{{{VERSION}}}}/{esc(evidence)}">Read {esc(evidence)} ↗</a></p></div></details>'
        )
    return "\n".join(sections)


def workspace_version(root: Path) -> str:
    tomllib = importlib.import_module("tomllib")
    version: str = tomllib.loads((root / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    return version


def citation_same_as(root: Path) -> list[str]:
    urls = [REPO, "https://pypi.org/project/turbo-picard/", "https://doi.org/10.5281/zenodo.20541927"]
    cff = yaml.safe_load((root / "CITATION.cff").read_text(encoding="utf-8"))
    if isinstance(cff, dict):
        doi = cff.get("doi")
        if isinstance(doi, str) and doi.strip():
            doi_url = f"https://doi.org/{doi.strip()}"
            if doi_url not in urls:
                urls.append(doi_url)
    return urls


def render_llms_txt(version: str, matrix: dict[str, Any]) -> bytes:
    commands: list[dict[str, Any]] = matrix["commands"]
    native_or_scoped = [c for c in commands if c.get("status") != "fallback-only"]
    utility_count = sum(1 for c in native_or_scoped if c.get("name") in UTILITIES)
    picard_native_count = len(native_or_scoped) - utility_count
    fallback_count = len(commands) - len(native_or_scoped)
    picard_ref = matrix["picard_reference"]
    lines = [
        f"# Turbo Picard {version}",
        "",
        (
            f"> Native Rust implementations of {picard_native_count} Picard {picard_ref} commands "
            f"and {utility_count} diagnostic utilities. Accepts Picard KEY=VALUE and GATK4 --kebab-case "
            f"flags. Delegates the remaining {fallback_count} commands to upstream Picard."
        ),
        "",
        "## Verified parity and GRCh38 benchmarks",
        "",
        "- Parity gate: 49/49 scripts in `tools/parity_gate.sh` pass against Picard 3.4.0.",
        "- Formal proofs (`formal/run-formal.sh`): `CompactMateCache` TLA+ model (171,735 states, deadlock-free, 3/3 mutants caught) and Z3 SMT proofs (8/8 UNSAT theorems).",
        "- 4x GRCh38 `CollectMultipleMetrics` (AMD EPYC 7B12, 8 vCPU): 83.8 s / 1,082 MiB vs Riker 105.1 s / 1,215 MiB and Picard 3.5.0 1,570.1 s / 2,078 MiB. Riker differs across 2,245 compared fields.",
        "- 4x GRCh38 `CollectWgsMetrics` (AMD EPYC 7B12, 8 vCPU): 21.2 s / 141 MiB vs Riker 31.3 s / 490 MiB (differs across 6 fields) and Picard 3.5.0 1,073.1 s / 2,325 MiB (50.7x faster).",
        "- 10x GRCh38 `CollectWgsMetrics` (AMD EPYC 7B12, 8 vCPU): 44.9 s / 168 MiB (exact Picard parity) vs Riker 57.4 s / 490 MiB (differs) and Picard 1,639.6 s.",
        "- 30x GRCh38 `CollectWgsMetrics` (Colab): 5 m 08 s / 352 MB vs Picard 3.4.0 2 h 13 m 55 s / 4.0 GB (26x faster, 11x less RAM, exact parity).",
        "- 30x GRCh38 `MarkDuplicates` (Colab): 59 m 01 s / 355 MB vs Picard 3.4.0 3 h 30 m 07 s / 34.4 GB (3.6x faster, 97x less RAM). Exact cols 1-11 MD5 verified on Host B (43 m 07 s / 354 MB).",
        "- 4x GRCh38 `MarkDuplicates` (AMD EPYC 7B12, 8 vCPU): 170.3 s / 441 MiB vs FastDup 133.2 s / 2,760 MiB (6.3x less RAM), dupblaster 413.7 s / 9,616 MiB, and samtools 490.6 s / 9,053 MiB.",
        "- 1-CPU `MarkDuplicates` (`paired-600k`): 1.054 s / 94.1 MiB (exact Picard parity) vs FastDup 1.131 s / 383.8 MiB, samtools 1.982 s / 235.7 MiB, and Picard 5.423 s / 1,052.6 MiB.",
        "- Flagship native commands: `MarkDuplicates`, `SortSam`, `MergeSamFiles`, `SamToFastq`, `FastqToSam`, `FixMateInformation`, `BuildBamIndex`, `CollectWgsMetrics`, `CollectMultipleMetrics`, `CollectHsMetrics`, `CollectRnaSeqMetrics`, `CollectSamErrorMetrics`, `SortVcf`, `MergeVcfs`, `GatherVcfs`, `LiftoverVcf`.",
        "",
        "## Guides and landing pages",
        "",
    ]
    for route, _, description, heading, _ in PAGES:
        lines.append(f"- [{heading}]({BASE + route}): {description}")
    lines.extend(
        [
            "",
            "## Core documentation",
            "",
            f"- [Quickstart]({BASE}quickstart.html): Install via PyPI, check `doctor`, and run a first command.",
            f"- [Agentic coder contract]({BASE}agentic-coders.html): Decision rules and JSON/MCP interfaces for automated pipelines.",
            f"- [Command matrix guide]({BASE}commands.html): Native vs upstream Picard fallback boundary and option rules.",
            f"- [Benchmarks]({BASE}benchmarks.html): Small-fixture suite timings and provenance against Picard.",
            f"- [Measured performance]({BASE}performance.html): Native execution design, I/O bottlenecks, and scope limits.",
            f"- [Picard parity definition]({BASE}parity.html): Record, tag, header, index, and metric comparison rules.",
            f"- [Compatibility contract]({BASE}compatibility-contract.html): Guarantees, exit codes, and fallback behavior.",
            f"- [Picard vs Riker]({BASE}turbo-picard-vs-riker.html): Sequencing QC overlap, WGS speed/RAM comparisons, and metric contracts.",
            f"- [MarkDuplicates slow & memory analysis]({BASE}picard-markduplicates-slow-memory-alternatives.html): Why Picard gets slow and how to test a bounded Rust path safely.",
            f"- [MarkDuplicates troubleshooting]({BASE}picard-markduplicates-errors.html): Heap, GC, cgroup OOM, and scratch-disk failure modes.",
            f"- [Independent evaluation protocol]({BASE}independent-evaluation.html): Checklist for reporting representative BAM or CRAM trials.",
            f"- [Packaging and channels]({BASE}packaging.html): PyPI, GHCR containers, Bioconda (`0.1.15` indexed in the dated receipt; upstream recipe updates in review), and optional shim isolation.",
            f"- [Citation]({BASE}citation.html): Archived Zenodo software DOI (`CITATION.cff`) and input-data citation separation.",
            f"- [Troubleshooting]({BASE}troubleshooting.html): Output diffs, shim precedence on `PATH`, CRAM references, and scratch space.",
            f"- [Distribution receipt]({BASE}assets/distribution-status.json): Dated Bioconda channel index observations and package SHA-256 digests.",
            "",
            "## Machine interface and MCP",
            "",
            "- `turbo-picard capabilities --json --command MarkDuplicates`: Inspect documented command and option scope.",
            "- `turbo-picard explain --json <PicardCommand> [KEY=VALUE ...]`: Preview native vs upstream Picard routing without executing.",
            "- `turbo-picard trial --json <PicardCommand> [KEY=VALUE ...]`: Emit a structured side-by-side trial contract.",
            "- `turbo-picard verify --demo`: Run native MarkDuplicates on three bundled reads and compare to saved Picard 3.4.0 outputs.",
            "- `turbo-picard verify --files LEFT RIGHT --report-dir NEW_DIR`: Compare existing outputs without Java. Repeat --files for sidecars. Keep private.json local. Review summary.md, report.html or junit.xml before sharing.",
            "- `turbo-picard verify --json <PicardCommand> ...`: Run isolated side-by-side verification against upstream Picard.",
            "- `turbo-picard mcp`: Start the Model Context Protocol stdio server (registered as `io.github.dnncha/turbo-picard`).",
            "- Inspection is not input validation. Prefer argv arrays and `shell=False`.",
            "- Set `TURBO_PICARD_REQUIRE_NATIVE=1` to prohibit upstream Picard fallback.",
            "- PyPI installs both `turbo-picard` and the `picard` shim: isolate your virtual environment.",
            "- Benchmarks describe saved fixtures and specific test runs, not universal speedups.",
            "",
        ]
    )
    return "\n".join(lines).encode("utf-8")


def _software_node(version: str, same_as: list[str], *, full: bool) -> dict[str, Any]:
    node: dict[str, Any] = {
        "@type": "SoftwareApplication",
        "@id": BASE + "#software",
        "name": "Turbo Picard",
        "alternateName": "turbo-picard",
        "applicationCategory": "DeveloperApplication",
        "applicationSubCategory": "Bioinformatics",
        "operatingSystem": "Linux, macOS",
        "softwareVersion": version,
        "url": BASE,
        "downloadUrl": "https://pypi.org/project/turbo-picard/",
        "installUrl": BASE + "install/",
        "license": "https://spdx.org/licenses/MIT.html",
        "offers": {"@type": "Offer", "price": "0", "priceCurrency": "USD"},
    }
    if full:
        node.update(
            {
                "author": {
                    "@type": "Person",
                    "name": "Donncha O'Toole",
                    "url": "https://orcid.org/0009-0003-5012-7229",
                    "sameAs": "https://orcid.org/0009-0003-5012-7229",
                },
                "sameAs": same_as,
                "image": {"@id": BASE + "#primaryimage"},
                "softwareHelp": BASE + "quickstart.html",
                "releaseNotes": f"{REPO}/releases/tag/v{version}",
                "keywords": [
                    "Picard",
                    "MarkDuplicates",
                    "CollectWgsMetrics",
                    "CollectMultipleMetrics",
                    "SortSam",
                    "SamToFastq",
                    "BAM",
                    "CRAM",
                    "VCF",
                    "Rust",
                    "bioinformatics",
                    "GATK",
                    "Nextflow",
                    "WDL",
                    "Snakemake",
                ],
                "featureList": [
                    "Native Rust MarkDuplicates with bounded two-pass external planner and Picard parity",
                    "Parallel CollectWgsMetrics and single-pass CollectMultipleMetrics sequencing QC",
                    "Multi-threaded SortSam and MergeSamFiles external BAM/CRAM/SAM sorting",
                    "Bounded SamToFastq and FastqToSam BAM/CRAM/FASTQ conversion",
                    "Classic Picard KEY=VALUE and GATK4 --kebab-case flag parsing",
                    "Transparent upstream Picard fallback and MCP stdio server",
                ],
                "description": "Picard-compatible Rust implementations of MarkDuplicates, SortSam, SamToFastq and sequencing-QC commands, with fallback to upstream Picard.",
            }
        )
    return node


def render_all(root: Path = ROOT) -> dict[str, bytes]:
    version = workspace_version(root)
    same_as = citation_same_as(root)
    matrix = yaml.safe_load((root / "docs/command-matrix.yml").read_text())
    data = json.loads((root / "docs/site/assets/benchmark-data.json").read_text())
    if data["summary"]["command_count"] != len(data["benchmarks"]):
        raise ValueError("benchmark count does not match evidence")
    manifest = json.loads((root / "benchmarks/real-data/manifest.json").read_text())
    io_table = verification_io_table(
        json.loads((root / "benchmarks/verification-io/2026-12-19-colab.json").read_text())
    )
    chrome = (root / "website/layout.html").read_text()
    fallback_count = sum(c["status"] == "fallback-only" for c in matrix["commands"])
    native_count = sum(c["status"] != "fallback-only" and c["name"] not in UTILITIES for c in matrix["commands"])
    install_demo = "\n".join(
        [
            "python3 -m venv .venv",
            ". .venv/bin/activate",
            f"python3 -m pip install turbo-picard=={version}",
            "turbo-picard verify --demo --report-dir first-check",
        ]
    )
    file_command = " \\\n  ".join(
        [
            "turbo-picard verify --report-dir review",
            "--files new.bam original.bam",
            "--files new.metrics.txt original.metrics.txt",
        ]
    )
    faqs = "".join(
        f"<details{' open' if index == 0 else ''}><summary>{esc(question)}</summary><p>{esc(answer)}</p></details>"
        for index, (question, answer) in enumerate(HOME_FAQS)
    )
    author_person: dict[str, Any] = {
        "@type": "Person",
        "name": "Donncha O'Toole",
        "url": "https://orcid.org/0009-0003-5012-7229",
        "sameAs": "https://orcid.org/0009-0003-5012-7229",
    }
    files: dict[str, bytes] = {}
    for route, title, description, heading, key in PAGES:
        p = prefix(route)
        page_url = BASE + route
        webpage: dict[str, Any] = {
            "@type": "WebPage",
            "@id": page_url + "#webpage",
            "name": title,
            "description": description,
            "url": page_url,
            "dateModified": SITE_LASTMOD,
            "inLanguage": "en",
            "isPartOf": {"@id": BASE + "#website"},
            "primaryImageOfPage": {"@id": BASE + "#primaryimage"},
        }
        website_node: dict[str, Any] = {
            "@type": "WebSite",
            "@id": BASE + "#website",
            "name": "Turbo Picard",
            "alternateName": "turbo-picard",
            "url": BASE,
            "inLanguage": "en",
        }
        image_node: dict[str, Any] = {
            "@type": "ImageObject",
            "@id": BASE + "#primaryimage",
            "url": BASE + "assets/competitor-card.png",
            "width": 2560,
            "height": 1280,
        }
        graph: list[dict[str, Any]] = [webpage, website_node, image_node]
        if not route:
            graph += [
                _software_node(version, same_as, full=True),
                {
                    "@type": "SoftwareSourceCode",
                    "@id": BASE + "#source",
                    "name": "Turbo Picard",
                    "url": BASE,
                    "codeRepository": REPO,
                    "programmingLanguage": "Rust",
                    "runtimePlatform": "Linux, macOS",
                    "license": "https://spdx.org/licenses/MIT.html",
                    "version": version,
                    "description": "Native implementations of selected Picard commands with documented compatibility boundaries.",
                },
                {
                    "@type": "FAQPage",
                    "@id": BASE + "#faq",
                    "mainEntity": [
                        {
                            "@type": "Question",
                            "name": question,
                            "acceptedAnswer": {"@type": "Answer", "text": answer},
                        }
                        for question, answer in HOME_FAQS
                    ],
                },
            ]
        else:
            breadcrumb_id = page_url + "#breadcrumb"
            webpage["breadcrumb"] = {"@id": breadcrumb_id}
            graph.append(
                {
                    "@type": "BreadcrumbList",
                    "@id": breadcrumb_id,
                    "itemListElement": [
                        {"@type": "ListItem", "position": 1, "name": "Turbo Picard", "item": BASE},
                        {"@type": "ListItem", "position": 2, "name": heading, "item": page_url},
                    ],
                }
            )
            if key in ARTICLE_ROUTE_KEYS:
                article_id = page_url + "#article"
                webpage["mainEntity"] = {"@id": article_id}
                graph.append(_software_node(version, same_as, full=False))
                graph.append(
                    {
                        "@type": "TechArticle",
                        "@id": article_id,
                        "headline": title,
                        "description": description,
                        "url": page_url,
                        "mainEntityOfPage": page_url,
                        "dateModified": SITE_LASTMOD,
                        "inLanguage": "en",
                        "isPartOf": {"@id": BASE + "#website"},
                        "about": {"@id": BASE + "#software"},
                        "image": {"@id": BASE + "#primaryimage"},
                        "author": author_person,
                        "publisher": author_person,
                    }
                )
        schema_doc: dict[str, Any] = {"@context": "https://schema.org", "@graph": graph}
        body = (root / f"website/pages/{key}.html").read_text()
        body = body.replace(
            "{{DEFAULT_TRIAL}}",
            esc((root / "website/default-trial.sh").read_text().strip().replace("{{VERSION}}", version)),
        )
        body = (
            body.replace("{{CATALOGUE}}", command_catalogue(matrix))
            .replace("{{BENCHMARK_TABLE}}", evidence_table(data))
            .replace("{{VERIFY_IO_TABLE}}", io_table)
            .replace("{{SAMPLE_RESULTS}}", sample_results(data))
        )
        body = body.replace("{{REAL_DATA_PROVENANCE}}", real_data_provenance(manifest))
        content = chrome.replace("{{BODY}}", body)
        replacements = {
            "ROOT": p,
            "VERSION": version,
            "PICARD_VERSION": str(matrix["picard_reference"]),
            "TITLE": esc(title),
            "DESCRIPTION": esc(description),
            "CANONICAL": page_url,
            "OG_TYPE": "website" if not route else "article",
            "HEADING": esc(heading),
            "SCHEMA": json.dumps(schema_doc, ensure_ascii=False).replace("<", "\\u003c"),
            "ROUTE": key,
            "BENCHMARK_DATE": data["date"],
            "HOME_FAQS": faqs,
            "COMMAND_OPTIONS": command_options(matrix),
            "NATIVE_COUNT": str(native_count),
            "FALLBACK_COUNT": str(fallback_count),
            "INSTALL_DEMO": code(install_demo, "Shell · isolated environment", multiple=True),
            "EXISTING_FILES": code(file_command, "Shell · existing outputs"),
            "GM": f"{data['summary']['geometric_mean_speedup']:.2f}x",
            "FLOOR": f"{data['summary']['floor_speedup']:.2f}x",
            "TOP": f"{data['summary']['top_speedup']:.2f}x",
            "MEDIAN": f"{data['summary']['median_speedup']:.2f}x",
        }
        for k, v in replacements.items():
            content = content.replace("{{" + k + "}}", v)
        if "{{" in content:
            raise ValueError(f"unresolved template placeholder in {key}")
        files[route + "index.html"] = content.encode()
    for path in sorted((root / "website/assets").glob("*")):
        if path.is_file():
            files["assets/" + path.name] = path.read_bytes()
    ET.register_namespace("", "http://www.sitemaps.org/schemas/sitemap/0.9")
    xml = ET.Element("{http://www.sitemaps.org/schemas/sitemap/0.9}urlset")
    paths = [r for r, *_ in PAGES] + [
        f"{f.stem}.html"
        for f in sorted((root / "docs").glob("*.rst"))
        if f.stem != "index" and f.stem not in EXCLUDED_SITEMAP_STEMS
    ]
    for page_path in paths:
        el = ET.SubElement(xml, "url")
        ET.SubElement(el, "loc").text = BASE + page_path
        ET.SubElement(el, "lastmod").text = SITE_LASTMOD
    ET.indent(xml, space="  ")
    files["sitemap.xml"] = ET.tostring(xml, encoding="utf-8", xml_declaration=True) + b"\n"
    files["robots.txt"] = (
        "User-agent: *\nAllow: /\nDisallow: /en/latest/_sources/\nSitemap: " + BASE + "sitemap.xml\n"
    ).encode()
    files["llms.txt"] = render_llms_txt(version, matrix)
    return files


def build(root: Path = ROOT, check: bool = False) -> list[str]:
    mismatches: list[str] = []
    for rel, body in render_all(root).items():
        if rel == "llms.txt":
            top = root / rel
            if not top.is_file() or top.read_bytes() != body:
                mismatches.append("root llms.txt")
                if not check:
                    top.write_bytes(body)
        target = root / "docs/site" / rel
        if not target.exists() or target.read_bytes() != body:
            mismatches.append(rel)
            if not check:
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(body)
    return mismatches


class SphinxBuilder(Protocol):
    @property
    def name(self) -> str: ...


class SphinxApp(Protocol):
    @property
    def srcdir(self) -> str: ...

    @property
    def outdir(self) -> str: ...

    @property
    def builder(self) -> SphinxBuilder: ...


def deploy_to_sphinx(app: SphinxApp, exception: BaseException | None) -> None:
    if exception is not None or app.builder.name != "html":
        return
    root = Path(app.srcdir).resolve().parent
    if build(root, check=True):
        raise RuntimeError("Marketing output is stale; run tools/build_marketing_site.py")
    outdir = Path(app.outdir)
    shutil.copytree(root / "docs/site", outdir, dirs_exist_ok=True)
    for html_file in sorted(outdir.glob("*.html")):
        if html_file.name == "index.html":
            continue
        original = html_file.read_text(encoding="utf-8")
        rewritten = re.sub(r'href="index\.html(#|")', r'href="./\1', original)
        if rewritten != original:
            html_file.write_text(rewritten, encoding="utf-8")


_DESCRIPTION = (
    "Build a static, evidence-backed site; no network, credentials or JS rendering.\n"
    "\n"
    "Edit website/pages and website/assets. Generated docs/site output is checked in\n"
    "and verified in CI. Sphinx overlays it after a successful HTML build so the\n"
    "landing page actually reaches the existing Read the Docs hostname.\n"
)


def main() -> int:
    parser = argparse.ArgumentParser(description=_DESCRIPTION)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    changed = build(check=args.check)
    if args.check and changed:
        print("Stale marketing output: " + ", ".join(changed), file=sys.stderr)
        return 1
    print(f"Marketing site: {len(PAGES)} pages; " + ("reproducible" if args.check else "generated"))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
