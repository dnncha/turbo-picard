---
title: 'turbo-picard: Picard-compatible command-line tools for faster sequencing workflow steps'
tags:
  - bioinformatics
  - genomics
  - sequencing
  - SAM
  - BAM
  - CRAM
  - VCF
  - Rust
authors:
  - name: Donncha O'Toole
    orcid: 0009-0003-5012-7229
    affiliation: 1
affiliations:
  - name: Independent researcher
    index: 1
date: 2 December 2026
bibliography: paper.bib
---

# Summary

`turbo-picard` is a Rust command-line toolkit that accelerates high-volume
Picard steps in high-throughput sequencing pipelines without altering invocation
syntax or output schemas. Sequencing workflows routinely invoke Picard inside
Snakemake [@snakemake], Nextflow [@nextflow], WDL, and shell pipelines to sort
alignments, mark PCR and optical duplicates, build indexes, convert between
FASTQ and SAM/BAM/CRAM, manipulate intervals and VCF files, and collect
quality-control metrics. `turbo-picard` reimplements core bottlenecks natively
in Rust while accepting Picard subcommand names, classic `KEY=VALUE` options,
and GATK4-style `--kebab-case` and bare boolean flags, allowing teams to
evaluate and adopt faster implementations one step at a time.

The toolkit defines an explicit boundary rather than claiming complete coverage
of Picard. As of `v0.1.23`, `turbo-picard` ships native or scoped-native
implementations for 35 Picard commands plus 7 discovery, diagnostic, and
verification utilities (`doctor`, `capabilities`, `explain`, `trial`, `verify`,
`mcp`, and `AccelerationStatus`). The remaining 86 Picard 3.4.0 commands, along
with unsupported flags on scoped-native commands, delegate to a configured
upstream Picard installation and exit with a clear error when no fallback
runtime is present. Every command's native scope, fallback scope, and parity
test script are declared in `docs/command-matrix.yml` and exposed through
machine-readable JSON subcommands and a Model Context Protocol (`mcp`) stdio
server published in the MCP Registry (`io.github.dnncha/turbo-picard`).

# Statement of need

Broad Institute's Picard toolkit [@picard] and GATK [@gatk] remain deeply
embedded in research and clinical sequencing pipelines. Their subcommand names,
flag conventions, optional alignment tags, and tabular metric formats appear
across shared workflow modules, laboratory operating procedures, and archived
analysis scripts. Replacing one of those steps poses both a performance problem
and a compatibility problem: a faster binary must accept existing pipeline
invocations, reproduce alignment records, sidecar files, and metric tables
consumed downstream by aggregators such as MultiQC [@multiqc], and report exact
boundaries where native support ends.

In day-to-day sequencing runs, wall-clock time and memory pressure accumulate
from Java Virtual Machine startup, Java heap expansion, single-threaded BGZF
compression, and repeated alignment passes during duplicate marking, coordinate
sorting, and quality-control collection. Short QC commands spend seconds per
sample initializing the JVM; genome-scale duplicate marking can consume tens of
gigabytes of memory and several hours per sample. `turbo-picard` addresses those
bottlenecks while keeping Picard's duplicate-selection tie-breaks, tag
semantics, header conventions, and metrics schemas intact.

Every documented speedup is paired with automated differential parity checks
against upstream Picard, with the reference version varying by benchmark (Picard
3.4.0 for the saved 32-command suite and 30x whole-genome comparisons; Picard
3.5.0 alongside 3.4.0 in CI parity gates, and Picard 3.5.0 on the 4x
whole-genome `CollectWgsMetrics` benchmark against Riker). In the saved
32-command small-fixture suite against Picard 3.4.0, all 32 commands pass parity
checks with speedups ranging from 22.88x (`SetNmMdAndUqTags`) to 272.12x
(`NormalizeFasta`), with a median of 99.51x and geometric mean of 84.52x driven
by both eliminated JVM startup and native throughput. On a public 30x GRCh38
whole-genome alignment (`HG02675`, `ERR3242389`, 740,367,510 records) against
Picard 3.4.0, `CollectWgsMetrics` cut wall time by 26x and peak memory by 11x
with exact metric and histogram parity, while `MarkDuplicates` cut wall time by
3.6x on Host A (43--59 minutes across two 8-vCPU hosts vs 3 hours 30 minutes)
and peak memory by 97x while matching metrics, duplicate flags, and SAM
columns 1--11 across the full genome (subsequent `DT`, `DS`, `DI`, and `PG` tag
parity was verified on chromosome 21; the full genome has not yet been rerun
after the `@PG` chaining fix).

# State of the field

Standard sequence alignment and variant formats originated with the SAM
specification [@sam2009] and evolve alongside SAMtools, BCFtools [@samtools],
and the canonical HTSlib C library [@htslib]. Broad Institute's Picard remains
the Java reference implementation for alignment manipulation, duplicate
marking, interval arithmetic, and sequencing QC [@picard], orchestrated inside
portable workflow managers such as Snakemake [@snakemake] and Nextflow
[@nextflow], distributed through Bioconda [@bioconda], and summarized across
cohorts with MultiQC [@multiqc].

Several compiled tools speed up parts of this workload. `samtools markdup`
[@samtools], Sambamba [@sambamba], and `biobambam` [@biobambam] accelerate
sorting, indexing, and duplicate marking, while specialized programs such as
`FastDup`, `dupblaster`, and `riker` push duplicate-marking throughput further
by narrowing command scope or departing from Picard's tie-breaking rules, tag
conventions, and metric tables. `turbo-picard` occupies a complementary niche:
built in Rust [@rust] over HTSlib and libdeflate, it preserves Picard flags,
tags, headers, and metric formats across 35 commonly invoked commands so
workflow maintainers do not have to rewrite downstream parsers or re-validate
changed duplicate definitions. An opt-in `picard` compatibility shim is packaged
separately from the default `turbo-picard` binary, letting teams benchmark
commands side by side before swapping entrypoints.

# Software design

The codebase is organized as a three-crate Rust workspace (Rust 2024 edition,
MSRV 1.89) enforcing `#![forbid(unsafe_code)]` across workspace crates and
denying `unwrap`, `expect`, and `panic` through workspace Clippy lints.
`turbo-picard-cli` implements Picard and GATK4 argument parsing, command
dispatch, parallel contig and region execution for QC collectors, output
sidecars (`.bai` indexes, MD5 files, summary plots), upstream Picard fallback
delegation, JSON contracts (`capabilities`, `explain`, `trial`, `doctor`),
isolated differential parity checks (`verify`), and the `mcp` stdio server.
`turbo-picard-core` holds shared alignment utilities, BGZF threading policy, and
reference sequence loading, including `Weak`-cached contig sequences shared
across collectors and large-contig splitting in `CollectMultipleMetrics` so
parallel metrics runs avoid duplicating reference buffers across threads.
`turbo-picard-markdup` isolates duplicate marking behind compact read-end
metadata, bounded external merge-sorting, a coordinate-aware bounded mate cache,
optical-family detection, and bitset-backed pass-2 replay.

Version `0.1.23` adds two scaling improvements to `turbo-picard-markdup`. First,
external-sort spill runs write a pure-safe-Rust LZ4 block-compressed binary
format (`TPZ1`) and omit raw read names from sorted pair records, reducing spill
volume while `turbo-picard doctor` inspects temporary-directory capacity and
estimated spill requirements. Second, a bounded disk-backed two-pass native
plan handles query-grouped (`GO:query`) and queryname-sorted (`SO:queryname` or
`ASSUME_SORT_ORDER=queryname`) inputs without unbounded in-memory read grouping,
preserving upstream Picard duplicate decisions and output record order.

Genome-scale differential testing uncovered upstream Picard 3.4.0 details that
small synthetic fixtures never exercise. Matching Picard's duplicate flags,
metrics, and SAM columns 1--11 across all 740,367,510 records of 30x `HG02675`
required reproducing 16-bit Java `short` overflow on tile coordinates exceeding
`32,767`, splitting duplicate sets into `FR` and `RF` orientations before
optical-duplicate clustering, and chaining `@PG` header IDs when inputs already
carry a `MarkDuplicates` program group. On 8-vCPU cloud hosts with BAM input,
`MarkDuplicates` ran in 43--59 minutes at 354--355 MB peak RSS versus Picard's
3 hours 30 minutes at 34.4 GB peak RSS, matching all 79,289,617 duplicates,
metric columns, and alignment columns 1--11 MD5 (with chromosome 21 validation
across 11,405,002 records confirming exact `DT`, `DS`, `DI`, and `PG` tags; the
full genome has not yet been rerun after the `@PG` fix). `CollectWgsMetrics` finished in 5 minutes 8 seconds at
352 MB RSS versus 2 hours 13 minutes 55 seconds at 4.0 GB RSS with exact metric
and histogram parity. On CRAM input for the same sample, where Picard 3.5.0
failed on unmapped `.crai` slice handling, `turbo-picard` completed
`CollectWgsMetrics` in 4 minutes 53 seconds (689 MB RSS) and `MarkDuplicates` in
41 minutes 44 seconds (1.06 GB RSS). These whole-genome measurements reflect a
single public genome across two cloud hosts rather than a multi-cohort study.
The 99.2 GB temporary-disk footprint measured during the 23 November 2026 30x
BAM run (versus Picard's 23.3 GB) also predates the `TPZ1` LZ4 spill compression
and compact pair encoding landed in `v0.1.23`; those changes are verified by
unit and parity tests and await a fresh 30x whole-genome rerun.

Continuous integration verifies generated metrics from all 12 Picard-compatible
collectors against MultiQC 1.35 [@multiqc], confirming that each Picard
submodule parses non-empty data and that `ValidateSamFile` reports a passing
status. Prebuilt binaries target Linux (`x86_64`, `aarch64`) and macOS
(`x86_64`, `arm64`) via PyPI wheels and source distribution, versioned GHCR
containers (`ghcr.io/dnncha/turbo-picard:0.1.23`), Bioconda (`turbo-picard` and
`turbo-picard-picard-shim`, with `0.1.15` published on the channel and `0.1.23`
under upstream review) [@bioconda], and Cargo source builds.

# Research impact statement

`turbo-picard` gives bioinformatics engineers and core-facility maintainers a
low-risk path to reduce wall time and memory pressure on slow Picard steps
without losing auditability. Rather than switching a pipeline all at once, a
workflow maintainer can run `turbo-picard verify` or `turbo-picard trial` beside
upstream Picard on representative BAM, CRAM, or VCF inputs, confirm exact parity
of records, tags, indexes, and metrics, and retain a reproducible trial record
with input SHA-256 digests and tool versions.

Ready-to-use starters for Nextflow, WDL, and Snakemake, plus an nf-core
container profile, support incremental adoption. The project is early in
community uptake and makes no claims of multi-site clinical validation or
published downstream biological discoveries. Its current contribution is an open,
MIT-licensed, parity-verified Rust toolkit preserved in the
Zenodo archive for version 0.1.23 [@turbo-picard-zenodo].

# AI usage disclosure

Generative AI tools (OpenAI Codex, Anthropic Claude, and Google Gemini) assisted
with repository development and manuscript preparation, including Rust
implementation, test scaffolding, documentation updates, and copy-editing. The
author directed all architectural and scientific decisions, reviewed and ran the
automated parity, MultiQC, and benchmark suites, and verified every quantitative
claim against checked-in repository evidence.

# Acknowledgements

No external funding supported this work. `turbo-picard` builds on the open
specifications, libraries, and packaging infrastructure maintained by the
Picard, GATK, HTSlib, SAMtools, MultiQC, Rust, Bioconda, PyPI, and
bioinformatics workflow communities.

# References
