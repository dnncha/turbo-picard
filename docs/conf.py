from __future__ import annotations

import html
import importlib
import json
import re
import sys
from collections.abc import Callable
from pathlib import Path
from typing import TYPE_CHECKING, Protocol

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))

if TYPE_CHECKING:
    from tools.build_marketing_site import deploy_to_sphinx
else:
    from build_marketing_site import deploy_to_sphinx


class SphinxApplication(Protocol):
    def connect(self, event: str, callback: Callable[..., object]) -> int: ...


project = "turbo-picard"
author = "turbo-picard contributors"
copyright = "2026, turbo-picard contributors"

extensions = [
    "sphinx_copybutton",
    "sphinx_design",
]

source_suffix = ".rst"

templates_path = ["_templates"]
exclude_patterns = [
    "_build",
    "Thumbs.db",
    ".DS_Store",
    "site",
    "superpowers",
]

html_theme = "furo"
html_title = "Turbo Picard"
html_baseurl = "https://turbo-picard.readthedocs.io/en/latest/"
html_logo = None
html_favicon = "site/assets/favicon.svg"
html_copy_source = False
html_show_sourcelink = False

html_sidebars = {
    "**": [
        "sidebar/brand.html",
        "sidebar/search.html",
        "sidebar/scroll-start.html",
        "sidebar/site-links.html",
        "sidebar/navigation.html",
        "sidebar/ethical-ads.html",
        "sidebar/scroll-end.html",
        "sidebar/variant-selector.html",
    ]
}

SITE_LASTMOD = "2026-12-03"

CANONICAL_OVERRIDES: dict[str, str] = {
    "picard-alternatives": "https://turbo-picard.readthedocs.io/en/latest/compare/",
}

html_theme_options = {
    "sidebar_hide_name": False,
    "light_css_variables": {
        "color-brand-primary": "#0f766e",
        "color-brand-content": "#0f766e",
    },
    "dark_css_variables": {
        "color-brand-primary": "#5eead4",
        "color-brand-content": "#5eead4",
    },
}

PAGE_DESCRIPTIONS: dict[str, str] = {
    "adoption": "Swap one Picard step in a WDL, Nextflow, Snakemake or shell pipeline for Turbo Picard, compare outputs side by side, and keep Picard as fallback.",
    "agentic-coders": "Decision rules and machine-readable commands for coding agents choosing a fast Picard-compatible tool for BAM, CRAM, FASTQ, VCF and QC tasks.",
    "benchmarks": "Commands and release gates to reproduce Turbo Picard vs Picard benchmarks, verify threshold checks, and inspect pinned real-data inputs.",
    "citation": "How to cite Turbo Picard: Zenodo DOI, CITATION.cff and the parity evidence to report alongside the release you used.",
    "commands": "Picard CLI copy-paste examples (SAM, BAM, CRAM, VCF) and the complete command-matrix.yml specification for native vs Picard fallback execution.",
    "compatibility-contract": "What Turbo Picard guarantees for Picard command names, KEY=VALUE arguments, outputs, exit codes and fallback, and what it does not.",
    "development": "Build Turbo Picard from source, run the Rust tests and Picard parity scripts, and contribute new native commands.",
    "evaluation-playbook": "Step-by-step rollout playbook to evaluate Turbo Picard on one slow Picard task, compare downstream outputs, and pin a verified command.",
    "fallback": "How Turbo Picard delegates unsupported Picard commands and options to upstream Picard, and how to configure or disable fallback.",
    "faq": "Answers to common Turbo Picard questions: Picard compatibility, fallback, speed claims, memory, CRAM support and production use.",
    "first-command": "Choose the first Picard command to trial with Turbo Picard: MarkDuplicates, SortSam, SamToFastq, FastqToSam or repeated QC metrics.",
    "independent-evaluation": "Protocol and report checklist for independent Turbo Picard workflow evaluations on representative BAM, CRAM, or VCF inputs.",
    "index": "Rust command-line tools for selected Picard-compatible genomics workflows.",
    "is-this-for-you": "Check whether Turbo Picard fits your pipeline before evaluating it: good fits, poor fits and when to stay with Broad Picard.",
    "joss-submission": "Turbo Picard JOSS submission checklist: paper status, review requirements and remaining gates.",
    "packaging": "Turbo Picard packaging internals: maturin PyPI wheels, Linux ARM64 manylinux_2_28 builds, GHCR containers, Bioconda status, and the picard shim.",
    "parity": "What Picard parity means in Turbo Picard: which outputs are compared, how normalization works, and what a passing check does and does not prove.",
    "performance": "Why Turbo Picard is faster than Picard: no JVM startup, native Rust command paths and HTSlib I/O, plus where the speedup shrinks.",
    "picard-alternatives": "Legacy documentation note on Picard alternatives for duplicate marking and QC. See the Compare page for current 30x WGS and 1-CPU leaderboards.",
    "picard-markduplicates-errors": "Fix Picard MarkDuplicates errors: java heap space, GC overhead limit exceeded, exit 137, No space left on device and Too many open files.",
    "picard-markduplicates-slow-memory-alternatives": "Engineering analysis of where Picard MarkDuplicates spends time and memory (JVM, sorting, BGZF compression) and how to benchmark a Rust path.",
    "picard-vs-turbo-picard": "Picard vs Turbo Picard: what changes when an existing Picard task runs natively in Rust, what stays the same, and how to compare them.",
    "production-readiness": "Validation protocol and readiness tiers (experimental, candidate, production, delegated) before deploying Turbo Picard in clinical pipelines.",
    "quickstart": "Install Turbo Picard with pip and run your first Picard-compatible command, such as MarkDuplicates, in a few minutes.",
    "real-data-evaluation": "Real-data evaluation protocol: run Turbo Picard and Picard on your own BAM or CRAM and compare outputs, runtime and memory.",
    "troubleshooting": "Troubleshoot Turbo Picard: output differences, fallback surprises, the picard shim on PATH, CRAM references and temporary disk space.",
    "turbo-picard-vs-riker": "Turbo Picard vs riker for Picard-style sequencing QC: command overlap, output formats, speed evidence and which fits your workflow.",
    "use-cases": "Where Turbo Picard fits in WDL, Cromwell, Nextflow, nf-core, and Snakemake workflows across MarkDuplicates, SortSam, SamToFastq, and QC.",
}

PAGE_TITLES: dict[str, str] = {
    "adoption": "Adopt Turbo Picard Step by Step in Existing Pipelines",
    "agentic-coders": "Turbo Picard for Coding Agents & MCP Workflows",
    "benchmarks": "How to Reproduce Turbo Picard Benchmarks & Parity Gates",
    "citation": "How to Cite Turbo Picard (Zenodo DOI & CITATION.cff)",
    "commands": "Picard CLI Examples & Command Matrix YAML | Turbo Picard",
    "compatibility-contract": "Picard Compatibility Contract & Guarantees | Turbo Picard",
    "development": "Build & Contribute to Turbo Picard (Rust & Parity Tests)",
    "evaluation-playbook": "Pipeline Rollout Playbook for Picard Tasks | Turbo Picard",
    "fallback": "Upstream Picard Fallback Configuration | Turbo Picard",
    "faq": "Turbo Picard FAQ: Compatibility, Memory & CRAM",
    "first-command": "Choose Your First Picard Command to Trial | Turbo Picard",
    "independent-evaluation": "Independent Workflow Evaluations | Turbo Picard",
    "is-this-for-you": "When Turbo Picard Fits (and When to Keep Picard)",
    "joss-submission": "JOSS Paper & Submission Checklist | Turbo Picard",
    "packaging": "Turbo Picard Packaging, Source Builds & Picard Shim",
    "parity": "What Picard Parity Means in Turbo Picard",
    "performance": "Why Turbo Picard Is Faster: Native Rust & HTSlib I/O",
    "picard-alternatives": "Picard Alternatives Guide (See Compare) | Turbo Picard",
    "picard-markduplicates-errors": "Fix Picard MarkDuplicates Heap Space, GC & Disk Errors",
    "picard-markduplicates-slow-memory-alternatives": "Why Picard MarkDuplicates Gets Slow: Engineering Analysis",
    "picard-vs-turbo-picard": "Picard vs Turbo Picard: Speed, Memory & Parity",
    "production-readiness": "Turbo Picard Validation Protocol for Clinical Pipelines",
    "quickstart": "Turbo Picard Quickstart: Install & Run MarkDuplicates",
    "real-data-evaluation": "Real-Data BAM & CRAM Evaluation Protocol | Turbo Picard",
    "troubleshooting": "Troubleshoot Turbo Picard: Parity, Shim, CRAM & Disk",
    "turbo-picard-vs-riker": "Turbo Picard vs Riker: Sequencing QC & WGS Benchmarks",
    "use-cases": "Nextflow, WDL & Snakemake Picard Use Cases | Turbo Picard",
}

FAQ_ENTRIES: list[tuple[str, str]] = [
    (
        "Is this trying to replace all of Picard?",
        "No. The intended path is one command at a time, with side-by-side checks on representative data before any wider switch.",
    ),
    (
        "How do we know where to start?",
        "Start with the command that hurts most and is easy to compare. In practice that usually means MarkDuplicates, SortSam, SamToFastq, FastqToSam, FixMateInformation, or BuildBamIndex.",
    ),
    (
        "What if our workflow still needs upstream Picard?",
        "That is normal. The project already treats fallback as part of the practical adoption path while coverage is mixed.",
    ),
    (
        "What if the benchmark numbers do not match our workflow?",
        "That is exactly why the repo keeps command-level trials and real-data comparison tooling. The public benchmark suite is useful context, not a reason to skip checking your own representative shard.",
    ),
    (
        "What if we depend on exact Picard-rendered plots?",
        "Stay with upstream Picard for that step. The project does not claim that every Picard chart PDF is reproduced byte-for-byte.",
    ),
    (
        "What is the smallest honest evaluation?",
        "Pick one representative shard, run upstream Picard and turbo-picard on the same command, compare the exact downstream-consumed outputs, and keep the command lines and timings together.",
    ),
    (
        "When should we stay with upstream Picard for now?",
        "Stay with upstream Picard when the command or option you need is outside the documented native scope, the workflow depends on exact Picard-rendered chart PDFs, you cannot run side-by-side checks on representative data, or Picard is not actually the bottleneck.",
    ),
]

copybutton_prompt_text = r"^\$ "
copybutton_prompt_is_regexp = True

nitpicky = True


def _software_version() -> str:
    tomllib = importlib.import_module("tomllib")
    cargo = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    version: str = str(cargo["workspace"]["package"]["version"])
    return version


def setup(app: SphinxApplication) -> dict[str, bool]:
    app.connect("build-finished", deploy_to_sphinx)
    app.connect("html-page-context", _page_description)
    return {"parallel_read_safe": True, "parallel_write_safe": True}


def _page_description(
    _app: object, pagename: str, _templatename: str, context: dict[str, object], _doctree: object
) -> None:
    metatags = context.get("metatags")
    if isinstance(metatags, str):
        context["metatags"] = re.sub(
            r'<meta\s+name="viewport"[^>]*>\s*',
            "",
            metatags,
            flags=re.IGNORECASE,
        )

    description = PAGE_DESCRIPTIONS.get(pagename, "")
    seo_title = PAGE_TITLES.get(pagename, "")
    canonical_url = CANONICAL_OVERRIDES.get(pagename, f"{html_baseurl}{pagename}.html")
    if pagename in CANONICAL_OVERRIDES:
        context["pageurl"] = canonical_url
    context["tp_description"] = description
    context["tp_title"] = seo_title
    context["tp_canonical_url"] = canonical_url

    if pagename in ("index", "search", "genindex") or not description:
        context["tp_schema_json"] = ""
        return

    raw_title = context.get("title", "")
    plain_title = html.unescape(re.sub(r"<[^>]+>", "", str(raw_title))).strip() if raw_title else ""
    headline = seo_title or plain_title or pagename
    author_person: dict[str, object] = {
        "@type": "Person",
        "name": "Donncha O'Toole",
        "url": "https://orcid.org/0009-0003-5012-7229",
        "sameAs": "https://orcid.org/0009-0003-5012-7229",
    }

    graph: list[dict[str, object]] = [
        {
            "@type": "WebSite",
            "@id": f"{html_baseurl}#website",
            "name": "Turbo Picard",
            "alternateName": "turbo-picard",
            "url": html_baseurl,
            "inLanguage": "en",
        },
        {
            "@type": "ImageObject",
            "@id": f"{html_baseurl}#primaryimage",
            "url": f"{html_baseurl}assets/competitor-card.png",
            "width": 2560,
            "height": 1280,
        },
        {
            "@type": "SoftwareApplication",
            "@id": f"{html_baseurl}#software",
            "name": "Turbo Picard",
            "alternateName": "turbo-picard",
            "applicationCategory": "DeveloperApplication",
            "applicationSubCategory": "Bioinformatics",
            "operatingSystem": "Linux, macOS",
            "softwareVersion": _software_version(),
            "url": html_baseurl,
            "downloadUrl": "https://pypi.org/project/turbo-picard/",
            "installUrl": f"{html_baseurl}install/",
            "license": "https://spdx.org/licenses/MIT.html",
            "offers": {"@type": "Offer", "price": "0", "priceCurrency": "USD"},
        },
        {
            "@type": "TechArticle",
            "@id": f"{canonical_url}#article",
            "headline": headline,
            "description": description,
            "url": canonical_url,
            "mainEntityOfPage": canonical_url,
            "dateModified": SITE_LASTMOD,
            "inLanguage": "en",
            "isPartOf": {"@id": f"{html_baseurl}#website"},
            "about": {"@id": f"{html_baseurl}#software"},
            "image": {"@id": f"{html_baseurl}#primaryimage"},
            "author": author_person,
            "publisher": author_person,
        },
        {
            "@type": "BreadcrumbList",
            "@id": f"{canonical_url}#breadcrumb",
            "itemListElement": [
                {
                    "@type": "ListItem",
                    "position": 1,
                    "name": "Turbo Picard",
                    "item": html_baseurl,
                },
                {
                    "@type": "ListItem",
                    "position": 2,
                    "name": plain_title or headline,
                    "item": canonical_url,
                },
            ],
        },
    ]

    if pagename == "faq":
        graph.append(
            {
                "@type": "FAQPage",
                "@id": f"{canonical_url}#faq",
                "mainEntity": [
                    {
                        "@type": "Question",
                        "name": question,
                        "acceptedAnswer": {"@type": "Answer", "text": answer},
                    }
                    for question, answer in FAQ_ENTRIES
                ],
            }
        )

    schema: dict[str, object] = {
        "@context": "https://schema.org",
        "@graph": graph,
    }
    context["tp_schema_json"] = json.dumps(schema, ensure_ascii=False).replace("<", "\\u003c")
