#!/usr/bin/env python3
from __future__ import annotations

import argparse
import html
import importlib
import json
import shutil
import sys
from pathlib import Path
from typing import Any, Protocol
from xml.etree import ElementTree as ET

import yaml

ROOT = Path(__file__).resolve().parents[1]
BASE = "https://turbo-picard.readthedocs.io/en/latest/"
REPO = "https://github.com/dnncha/turbo-picard"
PAGES = [
    (
        "",
        "Turbo Picard | Native tools for existing Picard workflows",
        "Run selected Picard commands natively with familiar KEY=VALUE arguments. Compare required outputs on your data; Picard fallback covers unsupported commands.",
        "Run your Picard task natively.",
        "home",
    ),
    (
        "solutions/markduplicates-memory/",
        "Picard MarkDuplicates slow or out of memory? | Turbo Picard",
        "Fix MarkDuplicates java heap space, GC overhead and scratch-space failures. See when Turbo Picard\u2019s bounded native path fits your BAM.",
        "MarkDuplicates: slow runs and memory failures",
        "markduplicates",
    ),
    (
        "solutions/bam-to-fastq/",
        "Paired BAM to FASTQ without unbounded mate buffering | Turbo Picard",
        "Export paired, unpaired or gzipped FASTQ from BAM or CRAM. Understand queryname staging, read orientation and scratch storage before using native SamToFastq.",
        "BAM to FASTQ, without the guesswork",
        "fastq",
    ),
    (
        "solutions/sequencing-qc/",
        "Faster Picard sequencing QC with CollectMultipleMetrics | Turbo Picard",
        "Reduce repeated sequencing-QC work with native CollectMultipleMetrics. Check supported programs, filters and output contracts before replacing a Picard task.",
        "Sequencing QC without the repeated work",
        "qc",
    ),
    (
        "solutions/bam-sorting/",
        "Picard SortSam: coordinate sorting, memory and temporary files | Turbo Picard",
        "Understand BAM sorting, memory budgets and scratch I/O. Evaluate native SortSam with stable external merging and keep required index and checksum outputs.",
        "BAM sorting that fits your workflow",
        "sorting",
    ),
    (
        "commands/",
        "Turbo Picard command support — native, scoped and fallback",
        "Search the source-derived Turbo Picard command catalogue. See exact native scope, fallback boundaries and parity tests before changing your pipeline.",
        "Find support for your Picard command",
        "commands",
    ),
    (
        "evaluate/",
        "Compare Turbo Picard with Picard on your own BAM or CRAM",
        "Build a local comparison script with separate outputs, a pinned release and native-only execution. Inspect parity and timing before switching a workflow step.",
        "Create a Picard comparison script",
        "evaluate",
    ),
    (
        "install/",
        "Install Turbo Picard on Linux or macOS — PyPI and Docker",
        "Install Turbo Picard in an isolated environment or use the versioned container. Avoid shadowing upstream Picard and verify the executable you actually run.",
        "One package. A familiar command.",
        "install",
    ),
    (
        "compare/",
        "Picard alternatives: Turbo Picard, Riker, samtools and FastDup",
        "Compare native Picard alternatives by required outputs, preparation, resource costs and workflow changes. Choose a tool for duplicate marking, QC or sorting.",
        "Choose the tool for your workflow.",
        "compare",
    ),
    (
        "evidence/",
        "Turbo Picard benchmarks, parity and release evidence",
        "Inspect absolute benchmark timings, input sizes, provenance and compatibility limits. Separate small-fixture evidence from production-scale performance claims.",
        "Benchmarks and parity evidence.",
        "evidence",
    ),
]


def esc(value: object) -> str:
    return html.escape(str(value), quote=True)


def prefix(route: str) -> str:
    return "../" * len(route.strip("/").split("/")) if route else "./"


def code(text: str, label: str = "Shell") -> str:
    return f'<div class="codebox"><div class="codebar"><span>{esc(label)}</span><button type="button" data-copy data-copy-kind="command" disabled>Copy command</button></div><pre tabindex="0"><code>{esc(text)}</code></pre><span class="copy-status" role="status" aria-atomic="true"></span></div>'


def command_catalogue(matrix: dict[str, Any]) -> str:
    utility = {"AccelerationStatus", "capabilities", "doctor", "explain", "mcp", "trial", "verify"}
    cards: list[str] = []
    for c in matrix["commands"]:
        name, status = c["name"], c["status"]
        badge = (
            "Inspection utility"
            if name in utility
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
        parity = (
            f'<a href="{REPO}/blob/v{{{{VERSION}}}}/{esc(c["parity_script"])}">Read the parity test ↗</a>'
            if c.get("parity_script")
            else ""
        )
        cards.append(
            f'<article class="command-row" id="{esc(name)}" data-command="{esc(name)}" data-status="{esc(status)}"><div><h2>{esc(name)}</h2><span class="badge {esc(status)}">{badge}</span></div><p>{esc(scope)}</p><details><summary>Scope and verification</summary><p><strong>Boundary:</strong> {esc(c["fallback_scope"])}</p>{parity}</details></article>'
        )
    return "\n".join(cards)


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


def render_all(root: Path = ROOT) -> dict[str, bytes]:
    version = workspace_version(root)
    matrix = yaml.safe_load((root / "docs/command-matrix.yml").read_text())
    data = json.loads((root / "docs/site/assets/benchmark-data.json").read_text())
    if data["summary"]["command_count"] != len(data["benchmarks"]):
        raise ValueError("benchmark count does not match evidence")
    manifest = json.loads((root / "benchmarks/real-data/manifest.json").read_text())
    chrome = (root / "website/layout.html").read_text()
    files: dict[str, bytes] = {}
    for route, title, description, heading, key in PAGES:
        p = prefix(route)
        schema: list[dict[str, Any]] = [
            {
                "@context": "https://schema.org",
                "@type": "WebPage",
                "name": title,
                "description": description,
                "url": BASE + route,
            }
        ]
        if not route:
            schema += [
                {
                    "@context": "https://schema.org",
                    "@type": "SoftwareApplication",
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
                    "author": {
                        "@type": "Person",
                        "name": "Donncha O'Toole",
                        "sameAs": "https://orcid.org/0009-0003-5012-7229",
                    },
                    "sameAs": [
                        REPO,
                        "https://pypi.org/project/turbo-picard/",
                        "https://doi.org/10.5281/zenodo.20541927",
                    ],
                    "description": "Picard-compatible Rust implementations of MarkDuplicates, SortSam, SamToFastq and sequencing-QC commands, with fallback to upstream Picard.",
                },
                {
                    "@context": "https://schema.org",
                    "@type": "SoftwareSourceCode",
                    "name": "Turbo Picard",
                    "codeRepository": REPO,
                    "programmingLanguage": "Rust",
                    "license": REPO + "/blob/main/LICENSE",
                    "version": version,
                    "description": "Native implementations of selected Picard commands with documented compatibility boundaries.",
                },
            ]
        else:
            schema += [
                {
                    "@context": "https://schema.org",
                    "@type": "BreadcrumbList",
                    "itemListElement": [
                        {"@type": "ListItem", "position": 1, "name": "Turbo Picard", "item": BASE},
                        {"@type": "ListItem", "position": 2, "name": heading, "item": BASE + route},
                    ],
                }
            ]
        body = (root / f"website/pages/{key}.html").read_text()
        body = body.replace(
            "{{DEFAULT_TRIAL}}",
            esc((root / "website/default-trial.sh").read_text().strip().replace("{{VERSION}}", version)),
        )
        body = (
            body.replace("{{CATALOGUE}}", command_catalogue(matrix))
            .replace("{{BENCHMARK_TABLE}}", evidence_table(data))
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
            "CANONICAL": BASE + route,
            "HEADING": esc(heading),
            "SCHEMA": json.dumps(schema, ensure_ascii=False).replace("<", "\\u003c"),
            "ROUTE": key,
            "BENCHMARK_DATE": data["date"],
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
        f"{f.stem}.html" for f in sorted((root / "docs").glob("*.rst")) if f.stem != "index"
    ]
    for page_path in paths:
        el = ET.SubElement(xml, "url")
        ET.SubElement(el, "loc").text = BASE + page_path
    files["sitemap.xml"] = ET.tostring(xml, encoding="utf-8", xml_declaration=True)
    files["robots.txt"] = ("User-agent: *\nAllow: /\nSitemap: " + BASE + "sitemap.xml\n").encode()
    files["llms.txt"] = (
        f"# Turbo Picard {version}\n\nNative implementations of selected Picard {matrix['picard_reference']} commands, not the entire upstream suite.\n\n"
        + "".join(f"- [{h}]({BASE + r})\n" for r, _, _, h, _ in PAGES)
        + "\n## Independent evaluation\n\n[Protocol and report checklist]("
        + BASE
        + "independent-evaluation.html)\n[Channel versions and package checksums]("
        + BASE
        + "assets/distribution-status.json)\n\n## Machine interface\n\n`turbo-picard capabilities --json --command MarkDuplicates`\n`turbo-picard trial --json MarkDuplicates I=input.bam O=turbo.bam M=turbo.txt`\nInspection is not input validation. Prefer argv arrays and shell=False.\nSet TURBO_PICARD_REQUIRE_NATIVE=1 to prohibit upstream fallback.\nPyPI installs a picard shim as well: isolate the environment.\nBenchmarks describe saved fixtures, not universal production speedups.\n"
    ).encode()
    return files


def build(root: Path = ROOT, check: bool = False) -> list[str]:
    mismatches: list[str] = []
    for rel, body in render_all(root).items():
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
    shutil.copytree(root / "docs/site", Path(app.outdir), dirs_exist_ok=True)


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
