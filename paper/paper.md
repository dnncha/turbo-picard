---
title: 'turbo-picard: Picard-compatible command-line tools for faster sequencing workflow steps'
tags:
  - bioinformatics
  - genomics
  - sequencing
  - SAM
  - BAM
  - VCF
  - Rust
authors:
  - name: Donncha O'Toole
    orcid: 0009-0003-5012-7229
    affiliation: 1
affiliations:
  - name: Independent researcher
    index: 1
date: 30 November 2026
bibliography: paper.bib
---

# Summary

`turbo-picard` is a command-line toolkit for accelerating selected Picard-style
steps in high-throughput sequencing workflows. Picard commands are widely wired
into Snakemake, Nextflow, WDL, and shell pipelines for sorting alignments,
marking duplicates, building indexes, converting FASTQ and SAM/BAM/CRAM files,
and collecting quality-control metrics. `turbo-picard` reimplements core
high-volume commands in Rust while preserving familiar Picard command names,
classic `KEY=VALUE` options, and GATK4-style `--kebab-case` and bare boolean
flags, so existing workflows can evaluate and adopt a faster implementation one
step at a time.

The project is deliberately not presented as a full replacement for all of
Picard. As of `v0.1.23`, `turbo-picard` provides native or scoped-native
implementations for 35 Picard commands plus 7 discovery and verification
utilities (`doctor`, `capabilities`, `explain`, `trial`, `verify`, `mcp`, and
`AccelerationStatus`), while transparently delegating the remaining 86 Picard
commands (or unsupported options) to an upstream Picard installation when
configured. Unsupported commands fail clearly when no fallback runtime is
configured. Each command's native scope, fallback scope, and parity test script
are declared explicitly in `docs/command-matrix.yml` and exposed in
machine-readable JSON and over Model Context Protocol (`mcp`) stdio.

# Statement of need

Picard is a foundational dependency in research and clinical sequencing
pipelines [@picard]. Its command-line conventions appear across workflow
templates, standard operating procedures, and archived analysis methods.
Replacing one of those steps is therefore both a performance problem and a
compatibility problem: the faster binary must accept the invocation a pipeline
already uses, reproduce the outputs and sidecars that downstream tools consume,
and document precisely where native behavior ends.

Repeated wall-clock time and memory overhead in sequencing workflows commonly
accumulate in JVM startup, Java heap expansion, single-threaded compression, and
repeated alignment passes during duplicate marking, coordinate sorting, and
quality-control metrics collection. `turbo-picard` addresses those bottlenecks
without forcing workflow authors to rewrite pipeline interfaces or abandon
Picard's duplicate-selection rules, tag semantics, and metrics schemas. Every
documented speed claim is tied directly to automated parity verification
against Picard 3.4.0 and 3.5.0. In the saved 32-command small-fixture suite, all
32 benchmarked commands pass parity checks; at production whole-genome scale on
a pinned 30x GRCh38 sample (`HG02675`, `ERR3242389`, 740,367,510 records),
`MarkDuplicates` and `CollectWgsMetrics` substantially reduce both wall time
and peak memory while maintaining exact record and metric parity.

# State of the field

The underlying alignment and variant file formats are mature and standardized.
SAM, BAM, and CRAM specifications are maintained through hts-specs [@sam-spec],
and HTSlib provides the canonical C library for reading, writing, and indexing
those formats [@htslib]. Broad Institute's Picard remains the Java reference
toolkit across alignment manipulation, duplicate marking, interval arithmetic,
and QC metrics [@picard], orchestrated within portable workflow managers such
as Snakemake and Nextflow [@snakemake; @nextflow].

Specialized high-speed tools such as `samtools markdup`, `FastDup`,
`dupblaster`, and `riker` achieve strong throughput by narrowing scope or
simplifying output schemas and duplicate-selection tie-breaks. `turbo-picard`
fills a complementary niche: it sits beside existing tools in Rust [@rust] using
HTSlib/libdeflate bindings and bounded external sorting, prioritizing exact
Picard flag, tag, and metric compatibility for the commands teams already invoke.
An opt-in `picard` shim package is shipped separately from the default
`turbo-picard` executable so pipelines can evaluate commands side by side
before swapping defaults.

# Software design

The repository is structured as a three-crate Rust workspace.
`turbo-picard-cli` implements Picard- and GATK4-compatible argument parsing,
command dispatch, parallel contig/region execution for QC collectors, output
sidecar generation (`.bai` indexes, MD5 files, summary PDFs), upstream Picard
fallback delegation, JSON contracts (`capabilities`, `explain`, `trial`,
`doctor`), and the `mcp` server (`capabilities`, `explain`, `trial`, `doctor`,
`run`, and isolated `verify`). Shared record utilities, reference caching, and
BGZF threading policy live in `turbo-picard-core`. `turbo-picard-markdup`
isolates duplicate marking, including compact read-end metadata, bounded
external merge-sorting, a coordinate-aware bounded mate cache, optical-family
detection, and bitset-backed pass-2 replay.

Testing at genome scale uncovered upstream Picard implementation details that
small synthetic fixtures do not trigger. Matching Picard 3.4.0 across all
740,367,510 records of 30x `HG02675` required replicating Picard's 16-bit Java
`short` overflow behavior on tile coordinates exceeding `32,767`, splitting
duplicate sets into `FR` and `RF` orientations before optical duplicate
detection, and chaining `@PG` header IDs when inputs already carry a
`MarkDuplicates` program group. On the same 8-vCPU host setup, `MarkDuplicates`
ran in 43--59 minutes at 354--355 MB peak RSS versus Picard's 3 hours 30 minutes
at 34.4 GB (with an open follow-up to reduce temporary disk usage from 99.2 GB
to match or beat Picard's 23.3 GB), and `CollectWgsMetrics` ran in 5 minutes 8
seconds at 352 MB RSS versus 2 hours 13 minutes 55 seconds at 4.0 GB with exact
metric and histogram parity. These whole-genome measurements reflect a single
public sample across two cloud hosts rather than a multi-cohort validation.

Distribution targets Linux (`x86_64` and `aarch64`) and macOS (`x86_64` and
`arm64`) via PyPI wheels, Bioconda (`turbo-picard` and `turbo-picard-picard-shim`),
versioned container images on GHCR, and source builds via Cargo.

# Research impact statement

`turbo-picard` gives bioinformatics engineers and core-facility maintainers a
low-risk path to cut compute time and memory pressure on slow Picard steps
without losing auditability. Rather than betting an entire pipeline on a new
executable, a workflow owner can run `turbo-picard` beside upstream Picard on
representative BAM, CRAM, or VCF inputs, verify exact parity of downstream
records, tags, indexes, and metrics, and retain a reproducible trial record
with input SHA-256 digests and tool versions.

The project is early in community adoption and does not yet claim broad
third-party cohort validation or published downstream biological discoveries.
Its immediate practical contribution is an open, parity-guarded Rust toolkit
with ready-to-use Nextflow, WDL, and Snakemake starters and an archived,
citable software release via the Zenodo archive for version 0.1.23
[@turbo-picard-zenodo].

# AI usage disclosure

Generative AI assistance (OpenAI Codex and Anthropic Claude) was used during
repository development and preparation of this manuscript, including Rust
implementation, test scaffolding, documentation editing, and copy-editing. The
author made all architectural and scientific decisions, reviewed and validated
AI-assisted changes, executed the parity and benchmark suites described in the
documentation, and kept all claims constrained to checked repository evidence.

# Acknowledgements

No external funding supported this work. The project builds on the public work
of the Picard, HTSlib, SAM/BAM/CRAM/VCF specification, Rust, Bioconda, PyPI,
and bioinformatics workflow communities.

# References
