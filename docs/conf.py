from __future__ import annotations

import html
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
    "benchmarks": "Reproducible Turbo Picard vs Picard benchmarks: parity-checked timings, peak memory, inputs and logs for MarkDuplicates, SortSam and QC commands.",
    "citation": "How to cite Turbo Picard: Zenodo DOI, CITATION.cff and the parity evidence to report alongside the release you used.",
    "commands": "Full Picard command coverage matrix for Turbo Picard: which commands and options run natively in Rust and which fall back to upstream Picard.",
    "compatibility-contract": "What Turbo Picard guarantees for Picard command names, KEY=VALUE arguments, outputs, exit codes and fallback, and what it does not.",
    "development": "Build Turbo Picard from source, run the Rust tests and Picard parity scripts, and contribute new native commands.",
    "evaluation-playbook": "Shortest path to evaluating Turbo Picard for a real workflow: pick a command, run it beside Picard, compare outputs and record the result.",
    "fallback": "How Turbo Picard delegates unsupported Picard commands and options to upstream Picard, and how to configure or disable fallback.",
    "faq": "Answers to common Turbo Picard questions: Picard compatibility, fallback, speed claims, memory, CRAM support and production use.",
    "first-command": "Choose the first Picard command to trial with Turbo Picard: MarkDuplicates, SortSam, SamToFastq, FastqToSam or repeated QC metrics.",
    "independent-evaluation": "Protocol and report checklist for independent Turbo Picard workflow evaluations on representative BAM, CRAM, or VCF inputs.",
    "index": "Rust command-line tools for selected Picard-compatible genomics workflows.",
    "is-this-for-you": "Check whether Turbo Picard fits your pipeline before evaluating it: good fits, poor fits and when to stay with Broad Picard.",
    "joss-submission": "Turbo Picard JOSS submission checklist: paper status, review requirements and remaining gates.",
    "packaging": "Install Turbo Picard from PyPI, Docker or Bioconda, and use the optional picard shim without shadowing upstream Picard by accident.",
    "parity": "What Picard parity means in Turbo Picard: which outputs are compared, how normalization works, and what a passing check does and does not prove.",
    "performance": "Why Turbo Picard is faster than Picard: no JVM startup, native Rust command paths and HTSlib I/O, plus where the speedup shrinks.",
    "picard-alternatives": "Compare Picard alternatives for duplicate marking, sorting and QC: Turbo Picard, samtools, Sambamba, SAMBLASTER, dupblaster, FastDup and riker.",
    "picard-markduplicates-errors": "Fix Picard MarkDuplicates errors: java heap space, GC overhead limit exceeded, exit 137, No space left on device and Too many open files.",
    "picard-markduplicates-slow-memory-alternatives": "Why Picard MarkDuplicates is slow or runs out of memory (java heap space, GC overhead, TMP_DIR full) and how to test a faster replacement safely.",
    "picard-vs-turbo-picard": "Picard vs Turbo Picard: what changes when an existing Picard task runs natively in Rust, what stays the same, and how to compare them.",
    "production-readiness": "Validation protocol for using Turbo Picard in research or clinical pipelines: required evidence, parity checks and sign-off steps.",
    "quickstart": "Install Turbo Picard with pip and run your first Picard-compatible command, such as MarkDuplicates, in a few minutes.",
    "real-data-evaluation": "Real-data evaluation protocol: run Turbo Picard and Picard on your own BAM or CRAM and compare outputs, runtime and memory.",
    "troubleshooting": "Troubleshoot Turbo Picard: output differences, fallback surprises, the picard shim on PATH, CRAM references and temporary disk space.",
    "turbo-picard-vs-riker": "Turbo Picard vs riker for Picard-style sequencing QC: command overlap, output formats, speed evidence and which fits your workflow.",
    "use-cases": "Where Turbo Picard pays off in real Picard workflows: duplicate marking, BAM sorting, FASTQ conversion and repeated QC metrics.",
}

PAGE_TITLES: dict[str, str] = {
    "adoption": "Adopt Turbo Picard Step by Step in Existing Pipelines",
    "agentic-coders": "Turbo Picard for Coding Agents & MCP Workflows",
    "benchmarks": "Turbo Picard vs Picard Benchmarks & Parity Data",
    "citation": "How to Cite Turbo Picard (Zenodo DOI & CITATION.cff)",
    "commands": "Picard Command Coverage Matrix | Turbo Picard",
    "compatibility-contract": "Picard Compatibility Contract & Guarantees | Turbo Picard",
    "development": "Build & Contribute to Turbo Picard (Rust & Parity Tests)",
    "evaluation-playbook": "Turbo Picard Evaluation Playbook for Real Pipelines",
    "fallback": "Upstream Picard Fallback Configuration | Turbo Picard",
    "faq": "Turbo Picard FAQ: Compatibility, Memory & CRAM",
    "first-command": "Choose Your First Picard Command to Trial | Turbo Picard",
    "independent-evaluation": "Independent Workflow Evaluations | Turbo Picard",
    "is-this-for-you": "When Turbo Picard Fits (and When to Keep Picard)",
    "joss-submission": "JOSS Paper & Submission Checklist | Turbo Picard",
    "packaging": "Install Turbo Picard: PyPI, Docker, Bioconda & Shim",
    "parity": "What Picard Parity Means in Turbo Picard",
    "performance": "Why Turbo Picard Is Faster: Native Rust & HTSlib I/O",
    "picard-alternatives": "Picard Alternatives for Bioinformatics | Turbo Picard",
    "picard-markduplicates-errors": "Fix Picard MarkDuplicates Heap, GC & Disk Errors",
    "picard-markduplicates-slow-memory-alternatives": "Why Picard MarkDuplicates Is Slow & How to Test Safely",
    "picard-vs-turbo-picard": "Picard vs Turbo Picard: Speed, Memory & Parity",
    "production-readiness": "Validation Protocol for Research & Clinical Pipelines",
    "quickstart": "Turbo Picard Quickstart: Install & Run MarkDuplicates",
    "real-data-evaluation": "Real-Data BAM & CRAM Evaluation Protocol | Turbo Picard",
    "troubleshooting": "Troubleshoot Turbo Picard: Parity, Shim, CRAM & Disk",
    "turbo-picard-vs-riker": "Turbo Picard vs Riker: Sequencing QC & WGS Benchmarks",
    "use-cases": "Sequencing Workflow Use Cases | Turbo Picard",
}

copybutton_prompt_text = r"^\$ "
copybutton_prompt_is_regexp = True

nitpicky = True


def setup(app: SphinxApplication) -> dict[str, bool]:
    app.connect("build-finished", deploy_to_sphinx)
    app.connect("html-page-context", _page_description)
    return {"parallel_read_safe": True, "parallel_write_safe": True}


def _page_description(
    _app: object, pagename: str, _templatename: str, context: dict[str, object], _doctree: object
) -> None:
    description = PAGE_DESCRIPTIONS.get(pagename, "")
    seo_title = PAGE_TITLES.get(pagename, "")
    context["tp_description"] = description
    context["tp_title"] = seo_title

    if pagename in ("index", "search", "genindex") or not description:
        context["tp_schema_json"] = ""
        return

    page_url = f"{html_baseurl}{pagename}.html"
    raw_title = context.get("title", "")
    plain_title = html.unescape(re.sub(r"<[^>]+>", "", str(raw_title))).strip() if raw_title else ""
    headline = seo_title or plain_title or pagename

    schema: dict[str, object] = {
        "@context": "https://schema.org",
        "@graph": [
            {
                "@type": "TechArticle",
                "@id": f"{page_url}#article",
                "headline": headline,
                "description": description,
                "url": page_url,
                "inLanguage": "en",
                "isPartOf": {"@id": f"{html_baseurl}#website"},
                "about": {"@id": f"{html_baseurl}#software"},
                "image": f"{html_baseurl}assets/competitor-card.png",
                "author": {
                    "@type": "Person",
                    "name": "Donncha O'Toole",
                    "url": "https://orcid.org/0009-0003-5012-7229",
                    "sameAs": "https://orcid.org/0009-0003-5012-7229",
                },
            },
            {
                "@type": "BreadcrumbList",
                "@id": f"{page_url}#breadcrumb",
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
                        "item": page_url,
                    },
                ],
            },
        ],
    }
    context["tp_schema_json"] = json.dumps(schema, ensure_ascii=False).replace("<", "\\u003c")
