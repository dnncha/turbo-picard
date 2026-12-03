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
        "Picard SamToFastq: Bounded BAM to FASTQ | Turbo Picard",
        "Export paired, unpaired or gzipped FASTQ from BAM or CRAM. Understand queryname staging, read orientation and scratch storage before using native SamToFastq.",
        "BAM to FASTQ, without the guesswork",
        "fastq",
    ),
    (
        "solutions/sequencing-qc/",
        "Faster Picard CollectMultipleMetrics QC | Turbo Picard",
        "Reduce repeated sequencing-QC work with native CollectMultipleMetrics. Check supported programs, filters and output contracts before replacing a Picard task.",
        "Sequencing QC without the repeated work",
        "qc",
    ),
    (
        "solutions/bam-sorting/",
        "Picard SortSam: Memory & Scratch Space | Turbo Picard",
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
        "Picard Alternatives: Turbo Picard, Riker & FastDup",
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
    utility = {"AccelerationStatus", "capabilities", "doctor", "explain", "mcp", "trial", "verify"}
    native_or_scoped = [c for c in commands if c.get("status") != "fallback-only"]
    utility_count = sum(1 for c in native_or_scoped if c.get("name") in utility)
    picard_native_count = len(native_or_scoped) - utility_count
    fallback_count = len(commands) - len(native_or_scoped)
    picard_ref = matrix["picard_reference"]
    lines = [
        f"# Turbo Picard {version}",
        "",
        (
            f"> Native Rust implementations of {picard_native_count} Picard {picard_ref} commands "
            f"plus {utility_count} diagnostic and verification utilities, with transparent fallback "
            f"to upstream Picard for the remaining {fallback_count} commands."
        ),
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
            f"- [Picard alternatives]({BASE}picard-alternatives.html): Workflow comparison with samtools, Sambamba, SAMBLASTER, dupblaster, FastDup, and Riker.",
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


def render_all(root: Path = ROOT) -> dict[str, bytes]:
    version = workspace_version(root)
    same_as = citation_same_as(root)
    matrix = yaml.safe_load((root / "docs/command-matrix.yml").read_text())
    data = json.loads((root / "docs/site/assets/benchmark-data.json").read_text())
    if data["summary"]["command_count"] != len(data["benchmarks"]):
        raise ValueError("benchmark count does not match evidence")
    manifest = json.loads((root / "benchmarks/real-data/manifest.json").read_text())
    chrome = (root / "website/layout.html").read_text()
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
            "inLanguage": "en",
            "isPartOf": {"@id": BASE + "#website"},
            "primaryImageOfPage": {"@id": BASE + "#primaryimage"},
        }
        graph: list[dict[str, Any]] = [webpage]
        if not route:
            graph += [
                {
                    "@type": "WebSite",
                    "@id": BASE + "#website",
                    "name": "Turbo Picard",
                    "alternateName": "turbo-picard",
                    "url": BASE,
                    "inLanguage": "en",
                },
                {
                    "@type": "ImageObject",
                    "@id": BASE + "#primaryimage",
                    "url": BASE + "assets/competitor-card.png",
                    "width": 2560,
                    "height": 1280,
                },
                {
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
                    "author": {
                        "@type": "Person",
                        "name": "Donncha O'Toole",
                        "url": "https://orcid.org/0009-0003-5012-7229",
                        "sameAs": "https://orcid.org/0009-0003-5012-7229",
                    },
                    "sameAs": same_as,
                    "description": "Picard-compatible Rust implementations of MarkDuplicates, SortSam, SamToFastq and sequencing-QC commands, with fallback to upstream Picard.",
                },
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
        schema_doc: dict[str, Any] = {"@context": "https://schema.org", "@graph": graph}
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
            "CANONICAL": page_url,
            "OG_TYPE": "website" if not route else "article",
            "HEADING": esc(heading),
            "SCHEMA": json.dumps(schema_doc, ensure_ascii=False).replace("<", "\\u003c"),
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
    ET.indent(xml, space="  ")
    files["sitemap.xml"] = ET.tostring(xml, encoding="utf-8", xml_declaration=True) + b"\n"
    files["robots.txt"] = ("User-agent: *\nAllow: /\nSitemap: " + BASE + "sitemap.xml\n").encode()
    files["llms.txt"] = render_llms_txt(version, matrix)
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
