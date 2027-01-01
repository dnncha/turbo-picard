# Turbo Picard

[![CI](https://github.com/dnncha/turbo-picard/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/dnncha/turbo-picard/actions/workflows/ci.yml)
[![PyPI](https://img.shields.io/pypi/v/turbo-picard.svg)](https://pypi.org/project/turbo-picard/)
[![DOI](https://zenodo.org/badge/DOI/10.5281/zenodo.20541927.svg)](https://doi.org/10.5281/zenodo.20541927)

**Run 35 Picard commands in Rust with verified Picard 3.4.0 parity.** Keep your Picard `KEY=VALUE` or GATK4 `--kebab-case` flags. All **49 parity scripts** in [`tools/parity_gate.sh`](tools/parity_gate.sh) pass against Picard 3.4.0. `MarkDuplicates` is backed by **TLA+ and Z3 formal proofs** ([`formal/run-formal.sh`](formal/run-formal.sh)). Seven utilities help you inspect support and compare outputs; the other 86 Picard commands delegate to upstream Java Picard.

<a href="https://turbo-picard.readthedocs.io/en/latest/evidence/"><picture><source media="(max-width: 700px)" srcset="https://raw.githubusercontent.com/dnncha/turbo-picard/main/docs/site/assets/competitor-card-mobile.png"><img src="https://raw.githubusercontent.com/dnncha/turbo-picard/main/docs/site/assets/competitor-card.png" width="100%" alt="Turbo Picard MarkDuplicates and 4x GRCh38 WGS timings and memory against Picard, Riker, FastDup, and samtools." ></picture></a>

[Documentation](https://turbo-picard.readthedocs.io/en/latest/) · [Command coverage](https://turbo-picard.readthedocs.io/en/latest/commands/) · [Compare alternatives](https://turbo-picard.readthedocs.io/en/latest/compare/) · [Evaluate on your data](https://turbo-picard.readthedocs.io/en/latest/evaluate/) · [Duel scoreboard](benchmarks/duel/SCOREBOARD.md) · [Bunsen](https://bunsen.science)

## Quick Start

Install in a separate virtual environment so the bundled `picard` shim stays off your usual path. Run the built-in check on Linux or macOS without Java or sample data.

```bash
python3 -m venv .venv
. .venv/bin/activate
python3 -m pip install turbo-picard==0.1.25
turbo-picard verify --demo --report-dir first-check
```

Open **`first-check/report.html`**. The demo runs native `MarkDuplicates` on three synthetic reads and checks the alignment and metrics against saved Picard 3.4.0 output. Use a fresh report directory for each run.

### Compare files you already have

```bash
turbo-picard verify --files native.bam picard.bam \
  --files native.metrics.txt picard.metrics.txt --report-dir review
```

This check runs locally without Java or a pipeline rerun. It compares ordered alignment records, selected headers, metrics, and histograms at printed precision. Add `--bytewise` when every byte matters. See [comparison rules and limits](https://turbo-picard.readthedocs.io/en/latest/parity.html#verify-output-checks).

| Report | What to use it for |
| --- | --- |
| `report.html` | Read the outcome and scope of each check offline. |
| `summary.md` | Paste a redacted summary into a pull request. |
| `junit.xml` | Import pass, mismatch, and execution errors into CI. |
| `private.json` | Pinpoint the first differing record, field, line, or byte. Keep this file and stderr local. |

Exit codes are **0** for a pass, **1** for a difference or failed run, and **2** for an invalid comparison. Review counts, platform, and timings before sharing.

### Run both tools on one input

With Java on `PATH`, set `PICARD_JAR` to your upstream JAR. Pass `--expect-picard` to pin the release you want to compare. If the version mismatches or native execution would delegate, verification exits 2 before starting. Both tools write to separate temporary directories.

```bash
PICARD_JAR=/opt/picard/picard.jar turbo-picard verify --expect-picard 3.4.0 --report-dir trial \
  SortSam I=sample.bam O=sorted.bam SO=coordinate
```

Use a pinned container or local source build if you prefer:

```bash
docker run --rm ghcr.io/dnncha/turbo-picard:0.1.25 --version
cargo install --locked --path crates/turbo-picard-cli --bin turbo-picard --bin picard
```

---

## Parity & Formal Verification

Faster approximate tools already exist (`riker`, `FastDup`, `samtools`, `dupblaster`), but they change duplicate flags, tags, or metric definitions. Turbo Picard puts exact Picard parity first:

| Gate | Verified result | Source |
| :--- | :--- | :--- |
| Picard 3.4.0 parity suite | 49/49 scripts pass across 35 Picard commands, 7 utilities, and 7 CRAM/GATK workflows. | [`tools/parity_gate.sh`](tools/parity_gate.sh) |
| TLA+ / TLC model checking | `CompactMateCache` passes 171,735 states (deadlock-free, 5 invariants, 3/3 mutants caught, 4/4 escapes caught). | [`formal/run-formal.sh`](formal/run-formal.sh) |
| Z3 SMT proofs | 8/8 UNSAT `MarkDuplicates` codec and canonical pair-key symmetry theorems (plus 8/8 SAT mutants). | [`formal/verify_markdup_z3.py`](formal/verify_markdup_z3.py) |

---

## How Fast Is Turbo Picard?

Turbo Picard removes the JVM on native paths, streams directly through HTSlib and libdeflate, and uses bounded external spilling. **Bold** marks the #1 result in each benchmark group below.

### 1. Head-to-head GRCh38 WGS duel (`CollectWgsMetrics`, `CollectMultipleMetrics`, `MarkDuplicates`)

1000 Genomes `HG02675` GRCh38 BAMs · AMD EPYC 7B12 (8 vCPU, 51 GB RAM) · warm page cache, medians of 3 repeats ([`benchmarks/duel/SCOREBOARD.md`](benchmarks/duel/SCOREBOARD.md)):

| Task & depth | Tool | Wall time | Peak RSS | Comparison | Picard parity |
| :--- | :--- | ---: | ---: | :--- | :--- |
| **`CollectWgsMetrics` 4x** | **Turbo Picard** (8 vCPU) | **21.2 s** | **141 MiB** | **50.7x vs Picard · 1.48x faster & 3.5x less RAM vs riker** | Not compared* |
| `CollectWgsMetrics` 4x | `riker wgs` (8T) | 31.3 s | 490 MiB | 34.3x vs Picard | ✗ Differs (6 fields) |
| `CollectWgsMetrics` 4x | Picard 3.5.0 (1T) | 1,073.1 s | 2,325 MiB | 1.0x reference | ✓ Reference |
| **`CollectMultipleMetrics` 4x** | **Turbo Picard** (8 vCPU, 6 tools) | **83.8 s** | **1,082 MiB** | **#1 speed & RAM · 18.7x vs Picard · 1.25x faster & 11% less RAM vs riker** | Not compared* |
| `CollectMultipleMetrics` 4x | `riker multi` (8T) | 105.1 s | 1,215 MiB | 14.9x vs Picard · 12.3% more RAM | ✗ Differs (2,245 fields) |
| `CollectMultipleMetrics` 4x | Picard 3.5.0 (1T) | 1,570.1 s | 2,078 MiB | 1.0x reference | ✓ Reference |
| **`CollectWgsMetrics` 10x** | **Turbo Picard** (8 vCPU) | **44.9 s** | **168 MiB** | **36.5x vs Picard · 1.28x faster & 2.9x less RAM vs riker** | **✓ Exact** |
| `CollectWgsMetrics` 10x | `riker wgs` (8T) | 57.4 s | 490 MiB | 28.6x vs Picard | ✗ Differs |
| `CollectWgsMetrics` 10x | Picard 3.5.0 (1T) | 1,639.6 s | 2,863 MiB | 1.0x reference | ✓ Reference |
| `MarkDuplicates` 4x (coord) | FastDup (8T) | **133.2 s** | 2,760 MiB | 1.28x faster wall · 6.3x more RAM | Not compared |
| **`MarkDuplicates` 4x (coord)** | **Turbo Picard** (8 vCPU) | 170.3 s | **441 MiB** | **Lowest RAM · 2.43x vs dupblaster · 2.88x vs samtools** | Not compared* |
| `MarkDuplicates` 4x (coord) | `dupblaster` pipeline (8T) | 413.7 s | 9,616 MiB | 21.8x more RAM | Not compared |
| `MarkDuplicates` 4x (coord) | `samtools` pipeline (8T) | 490.6 s | 9,053 MiB | 20.5x more RAM | Not compared |

*In the 4x duel run (`65c01bde`), a runner cleanup bug (fixed in `90dd5a27`) deleted Turbo Picard outputs before grading. All 49 scripts in `tools/parity_gate.sh` passed on `65c01bde` against Picard 3.4.0, and direct whole-genome `CollectWgsMetrics` parity is verified on 4x (i7-8700), 10x (EPYC), and 30x (Colab).

In the 4x duel, `riker multi` diverged from Picard across **2,245 compared fields**. Examples include `MIN_INSERT_SIZE` (2.0 vs 1.0) and per-cycle `PCT_N` (0.0 vs non-zero). `riker wgs` differed across 6 fields (`SD_COVERAGE`, `MEAN_COVERAGE`, `FOLD_80_BASE_PENALTY`). The 4x `dupblaster` and `samtools` timers include collate, fixmate, and coordinate sorting. Open speed losses live in [`benchmarks/duel/losses.json`](benchmarks/duel/losses.json).

### 2. 30x whole-genome comparison vs Picard 3.4.0 (`MarkDuplicates` & `CollectWgsMetrics`)

1000 Genomes `HG02675` (`ERR3242389`, 740,367,510 records, ~36x GRCh38 BAM) · 8 vCPU / 50 GB RAM · single run per tool ([`benchmarks/wgs-30x-colab-2026-11-23/README.md`](benchmarks/wgs-30x-colab-2026-11-23/README.md)):

| Command | Tool & build | Wall time | Peak RSS | Peak temp disk | Comparison vs Picard | Picard parity |
| :--- | :--- | ---: | ---: | ---: | :--- | :--- |
| **`MarkDuplicates`** | **Turbo Picard** `9a15db96` (Host A) | **59m 01s** | **355 MB** | 99.2 GB | **3.6x faster · 97x less RAM** · 4.3x temp disk (#86) | Pre-#87 optical diff |
| **`MarkDuplicates`** | **Turbo Picard** `93216217` (#87, Host B) | **43m 07s** | **354 MB** | not sampled | Different CPU host (EPYC vs Xeon) | **✓ Exact metrics & cols 1–11 MD5** |
| `MarkDuplicates` | Picard 3.4.0 (`-Xmx32g`, Host A) | 3h 30m 07s | 34.4 GB | **23.3 GB** | 1.0x reference | ✓ Reference |
| **`CollectWgsMetrics`** | **Turbo Picard** `9a15db96` (Host A) | **5m 08s** | **352 MB** | n/a | **26x faster · 11x less RAM** | **✓ Exact** (all fields & histogram) |
| `CollectWgsMetrics` | Picard 3.4.0 (`-Xmx8g`, Host A) | 2h 13m 55s | 4.0 GB | n/a | 1.0x reference | ✓ Reference |

Build `9a15db96` matched duplicate-flagged counts (79,289,617) but differed on optical duplicates before #87. Build `93216217` (#87, Host B) matched Picard 3.4.0 exactly on metrics, duplicate count, and SAM cols 1–11 MD5 across all 740M records.

PR #88 added `@PG` chaining and matched `DT`, `DS`, `DI`, and `PG` tags on chr21 (11,405,002 records); both PR #88 and PR #114 (LZ4 spill compression) await a full 30x rerun. Turbo Picard also reads the `.crai`-indexed 30x CRAM directly on Host A where Picard 3.5.0 throws `CRAMException`. `CollectWgsMetrics` took 4m 53s (689 MB RSS), and `MarkDuplicates` took 41m 44s (1.06 GB RSS).

### 3. Cold-cache desktop WGS QC vs Riker (Intel i7-8700, 6 threads)

1000 Genomes `HG02675` GRCh38 · 16 GB RAM · cold page cache ([`benchmarks/wgs-coverage-2026-11-13/README.md`](benchmarks/wgs-coverage-2026-11-13/README.md)). No Picard reference ran on 15x or 30x on this host; Riker's simplified TSV schema and ERRATA differ from Picard by design.

| Depth | Tool | Wall time | Peak RSS | Advantage | Picard parity |
| :--- | :--- | ---: | ---: | :--- | :--- |
| **4x WGS** | **Turbo Picard** (6 workers) | **21.8–22.6 s** | **125 MB** | **~47x vs Picard · 1.3x faster & 4.0x less RAM vs Riker** | **✓ Exact** |
| 4x WGS | `riker wgs` 0.5.0 (6T) | 29.7 s | 504 MB | 35x vs Picard | ✗ Differs |
| 4x WGS | Picard 3.5.0 (1T) | 1,033.8 s | 1,468 MB | 1.0x reference | ✓ Reference |
| **15x WGS** | **Turbo Picard** (6 workers) | 65.4–82.6 s | **274 MB** | **Lowest RAM (~1.9x less than Riker)** | Not compared |
| 15x WGS | `riker wgs` 0.5.0 (6T) | 78.2–79.7 s | 518 MB | Competitive wall time | ✗ Schema differs |
| **30x WGS** | Turbo Picard *(pre-PR #76)* | 193.5 s | **412 MB** | **Lowest RAM (19% less than Riker)** | Not compared |
| 30x WGS | `riker wgs` 0.5.0 (6T) | **147.4 s** | 510 MB | Fastest pre-PR #76 | ✗ Schema differs |

On the 2.1 MB `gatk-na12878-mito` smoke shard ([`bench_qc_vs_riker.md`](benchmarks/riker-comparison/evidence/bench_qc_vs_riker.md)), Turbo Picard ran `wgs-only` in **0.012 s** (`riker wgs` 0.024 s, Picard 7.302 s). For `wgs-bundle`, Turbo Picard took **0.025 s** (`riker multi` 0.053 s, Picard 11.801 s).

### 4. Matched 1-CPU `MarkDuplicates` vs FastDup, `samtools`, and Picard

Linux x86_64 · **1 pinned CPU** · BAM compression level 5 ([`benchmarks/markduplicates-competitors/`](benchmarks/markduplicates-competitors/README.md)):

| Dataset | Tool | Wall time | Peak RSS | Speedup vs Picard | RAM vs Picard | Picard parity |
| :--- | :--- | ---: | ---: | ---: | ---: | :--- |
| **`paired-600k`** | **Turbo Picard** | **1.054 s** | **94.1 MiB** | **5.15x** | **11.2x less** | **✓ Exact** |
| `paired-600k` | FastDup | 1.131 s | 383.8 MiB | 4.79x | 2.7x less | ✗ Differs |
| `paired-600k` | `samtools markdup` | 1.982 s | 235.7 MiB | 2.74x | 4.5x less | ✗ Differs |
| `paired-600k` | Picard 3.4.0 | 5.423 s | 1,052.6 MiB | 1.00x | 1.0x | ✓ Reference |
| **`gatk-na12878-mito`** | **Turbo Picard** | **0.141 s** | **9.5 MiB** | **19.0x** | **75.9x less** | **✓ Exact** |
| `gatk-na12878-mito` | FastDup | 0.201 s | 356.7 MiB | 13.3x | 2.0x less | ✗ Differs |
| `gatk-na12878-mito` | Picard 3.4.0 | 2.678 s | 721.3 MiB | 1.00x | 1.0x | ✓ Reference |

The `samtools markdup` timer includes name-collation, `fixmate -m`, and coordinate sorting from a coordinate-sorted BAM. Only Turbo Picard matches Picard 3.4.0 across all flags, tags, metrics, and histograms.

### Comparing existing files and streaming checksums

On a sorted, uncompressed two-million-read BAM, `SortSam CREATE_MD5_FILE=true` used **7.5 MiB** RSS in [41c03c11](https://github.com/dnncha/turbo-picard/commit/41c03c11b1ce33fd360134b1697534c1a6f70d65), down from **569 MiB** in 0.1.23. Comparing two copies took **0.918 s** (5-run Colab medians; [inspect every run](https://github.com/dnncha/turbo-picard/tree/main/benchmarks/verification-io)).

---

## Automatic Upstream Picard Fallback

`turbo-picard` runs natively within its documented scope (35 Picard commands and 7 utilities). Unsupported commands (the remaining 86) or flags forward to upstream Picard when configured:

```bash
mamba create -n turbo-picard -c conda-forge -c bioconda \
  turbo-picard picard=3.4.0 openjdk
mamba activate turbo-picard
turbo-picard doctor
```

With a `pip` install, set `PICARD_JAR=/path/to/picard.jar` with Java on `PATH`. See [fallback behavior](https://turbo-picard.readthedocs.io/en/latest/fallback.html).

PyPI installs two binaries: `turbo-picard` (explicit binary for testing and targeted pipeline steps) and `picard` (optional shim for existing scripts). Test with `turbo-picard` first and enforce native execution once verified:

```bash
turbo-picard doctor
turbo-picard trial MarkDuplicates I=input.bam O=marked.bam M=metrics.txt
turbo-picard verify --shareable-report MarkDuplicates I=input.bam O=marked.bam M=metrics.txt
TURBO_PICARD_REQUIRE_NATIVE=1 turbo-picard MarkDuplicates \
  I=input.bam O=marked.bam M=metrics.txt
```

### Machine-readable discovery and MCP server

Inspect command support, generate trial contracts, or run isolated parity verification over MCP stdio (`capabilities`, `explain`, `trial`, `doctor`, `run`, `verify`):

```bash
turbo-picard capabilities --json --command MarkDuplicates
turbo-picard explain --json SortSam I=in.bam O=out.bam SORT_ORDER=coordinate
claude mcp add turbo-picard -- turbo-picard mcp
```

`mcp-name: io.github.dnncha/turbo-picard`. Integrations for Claude Code (`/plugin install turbo-picard --marketplace dnncha/turbo-picard`), Codex, and Cursor live in [`packaging/agents/`](packaging/agents/README.md). Both classic Picard `KEY=VALUE` flags and GATK4 `--kebab-case` flags work natively.

---

## When It Helps vs When To Keep Picard

**Good fit:**
- You run `MarkDuplicates`, `SortSam`, `MergeSamFiles`, `SamToFastq`, `FastqToSam`, `CollectWgsMetrics`, `CollectMultipleMetrics`, `CollectHsMetrics`, `CollectRnaSeqMetrics`, or VCF tools and want lower runtime and RAM without changing flags.
- You need exact Picard flags, tags, metrics text, histograms, indexes, and MD5 sidecars to stay intact.
- You want a step-by-step rollout backed by [`tools/compare_real_data.py`](https://turbo-picard.readthedocs.io/en/latest/real-data-evaluation.html) and automatic Picard fallback.

**Keep upstream Picard when:**
- You need a command or option outside native scope and cannot configure fallback.
- You depend on Picard's R-rendered chart PDFs instead of metrics tables (native QC collectors emit lightweight vector PDFs).
- You have not checked required flags, metrics, and downstream consumers on a representative shard.

## Documentation & Workflow Integration

Full docs live at [turbo-picard.readthedocs.io](https://turbo-picard.readthedocs.io/en/latest/).

| Section | Links |
| :--- | :--- |
| Start here | [Quickstart](https://turbo-picard.readthedocs.io/en/latest/quickstart.html) · [Command coverage](https://turbo-picard.readthedocs.io/en/latest/commands/) · [First command](https://turbo-picard.readthedocs.io/en/latest/first-command.html) · [Install](https://turbo-picard.readthedocs.io/en/latest/install/) |
| Solution guides | [MarkDuplicates slow / OOM](https://turbo-picard.readthedocs.io/en/latest/solutions/markduplicates-memory/) · [MarkDuplicates errors](https://turbo-picard.readthedocs.io/en/latest/picard-markduplicates-errors.html) · [Sequencing QC](https://turbo-picard.readthedocs.io/en/latest/solutions/sequencing-qc/) · [BAM sorting](https://turbo-picard.readthedocs.io/en/latest/solutions/bam-sorting/) · [BAM to FASTQ](https://turbo-picard.readthedocs.io/en/latest/solutions/bam-to-fastq/) |
| Compare & adopt | [Compare alternatives](https://turbo-picard.readthedocs.io/en/latest/compare/) · [Turbo Picard vs Riker](https://turbo-picard.readthedocs.io/en/latest/turbo-picard-vs-riker.html) · [Parity guide](https://turbo-picard.readthedocs.io/en/latest/parity.html) · [Pipeline adoption](https://turbo-picard.readthedocs.io/en/latest/adoption.html) · [Evaluation playbook](https://turbo-picard.readthedocs.io/en/latest/evaluation-playbook.html) |
| Reference | [Evidence & GRCh38 benchmarks](https://turbo-picard.readthedocs.io/en/latest/evidence/) · [Benchmarks guide](https://turbo-picard.readthedocs.io/en/latest/benchmarks.html) · [Performance](https://turbo-picard.readthedocs.io/en/latest/performance.html) · [Fallback](https://turbo-picard.readthedocs.io/en/latest/fallback.html) · [Packaging](https://turbo-picard.readthedocs.io/en/latest/packaging.html) · [Citation](https://turbo-picard.readthedocs.io/en/latest/citation.html) · [Troubleshooting](https://turbo-picard.readthedocs.io/en/latest/troubleshooting.html) |
| Pipeline starters | WDL, Nextflow, Snakemake, and shell templates in [`packaging/workflows/`](packaging/workflows/) ([`one-command-trial.md`](packaging/workflows/one-command-trial.md)) and nf-core in [`packaging/nf-core/`](packaging/nf-core/README.md) |

Run local comparisons with the [real-data evaluation guide](https://turbo-picard.readthedocs.io/en/latest/real-data-evaluation.html) and share redacted reports via the [trial report form](https://github.com/dnncha/turbo-picard/issues/new?template=trial-report.yml) or [thread #4](https://github.com/dnncha/turbo-picard/issues/4). See the [workflow validation protocol](https://turbo-picard.readthedocs.io/en/latest/production-readiness.html), [compatibility contract](https://turbo-picard.readthedocs.io/en/latest/compatibility-contract.html), and [production benchmark format](benchmarks/production/README.md).

---

## Saved 32-Command Small-Fixture Suite & Evidence Gates

Across the 32 parity-checked commands in the saved small-fixture suite, speedups span **22.88x** minimum to **272.12x** maximum against Picard 3.4.0. The geometric mean is **84.52x** and the median is **99.51x**. JVM startup drives much of these short-job ratios, so use the GRCh38 tables above for whole-genome sizing.

In the saved `MarkDuplicates` fixture (`reads=50000`), median wall times were **0.075464 seconds** for Turbo Picard vs **2.238986 seconds** for Picard. See the [benchmark guide](https://turbo-picard.readthedocs.io/en/latest/benchmarks.html) and [parity guide](https://turbo-picard.readthedocs.io/en/latest/parity.html). [Bunsen](https://bunsen.science/) publishes broader software investigations and corrections.

### Saved benchmark record

<details>
<summary>Expand all 32 small-fixture measurements, exemptions, provenance, and verification commands</summary>

The saved public benchmark suite compares native `turbo-picard` commands against Picard 3.4.0 and checks stable outputs before reporting speed. Current saved results report `32/32` parity checks passing, with `272.12x` top speedup: `NormalizeFasta`, `22.88x` floor speedup: `SetNmMdAndUqTags`, `99.51x` median speedup, and `84.52x` geometric mean speedup.

Summary: `32/32 PASS`; `272.12x` top speedup: `NormalizeFasta`; `22.88x` floor speedup: `SetNmMdAndUqTags`; `99.51x` median speedup; `84.52x` geometric mean speedup.

Benchmark details, scope notes, real-data evidence, and reproduction commands live in the [benchmark docs](https://turbo-picard.readthedocs.io/en/latest/benchmarks.html). The [parity guide](https://turbo-picard.readthedocs.io/en/latest/parity.html) explains what comparisons prove. For `CollectBaseDistributionByCycle`, `CollectGcBiasMetrics`, `CollectInsertSizeMetrics`, `MeanQualityByCycle`, and `QualityScoreDistribution`, metrics text is the parity target. Lightweight PDF charts differ from Picard's R plots, and `verify` checks only PDF start and end markers by default.

Saved benchmark run:

- Date: `2026-08-14`
- Command: `python3 tools/bench_suite.py --repeats 3 --skip-build`
- Raw log: `docs/site/assets/bench-suite-output.txt`
- benchmark exceptions: `AccelerationStatus`, `capabilities`, `doctor`, `explain`, `mcp`, `trial`, and `verify` are utility commands, not Picard workload comparisons. `CollectHsMetrics`, `CollectRnaSeqMetrics`, and `CollectSamErrorMetrics` have separate Picard parity coverage; suite-integrated small-fixture entries await representative capture, transcript, and error fixtures.

| Command | Speedup | Parity |
| --- | ---: | :--- |
| NormalizeFasta | 272.12x | PASS |
| BuildBamIndex | 243.53x | PASS |
| UpdateVcfSequenceDictionary | 207.52x | PASS |
| CollectGcBiasMetrics | 196.45x | PASS |
| CreateSequenceDictionary | 152.62x | PASS |
| GatherVcfs | 130.70x | PASS |
| LiftoverVcf | 127.28x | PASS |
| CollectMultipleMetrics | 122.66x | PASS |
| CollectInsertSizeMetrics | 117.34x | PASS |
| CleanSam | 115.42x | PASS |
| MergeVcfs | 112.13x | PASS |
| MeanQualityByCycle | 108.66x | PASS |
| CollectQualityYieldMetrics | 108.64x | PASS |
| QualityScoreDistribution | 107.17x | PASS |
| ReplaceSamHeader | 101.84x | PASS |
| ValidateSamFile | 99.56x | PASS |
| IntervalListTools | 99.46x | PASS |
| CollectBaseDistributionByCycle | 98.01x | PASS |
| SortVcf | 89.01x | PASS |
| CollectAlignmentSummaryMetrics | 83.49x | PASS |
| BedToIntervalList | 79.78x | PASS |
| ViewSam | 79.58x | PASS |
| AddOrReplaceReadGroups | 77.78x | PASS |
| SamToFastq | 77.74x | PASS |
| CollectWgsMetrics | 50.81x | PASS |
| MergeSamFiles | 35.49x | PASS |
| SortSam | 35.15x | PASS |
| FixMateInformation | 31.98x | PASS |
| FastqToSam | 31.29x | PASS |
| MarkDuplicates | 28.70x | PASS |
| RevertSam | 24.19x | PASS |
| SetNmMdAndUqTags | 22.88x | PASS |

Release evidence checks:

```bash
python3 tools/update_real_data_manifest.py
python3 tools/verify_benchmark_log_evidence.py
python3 tools/verify_benchmark_suite_coverage.py
python3 tools/verify_benchmark_thresholds.py
python3 tools/verify_real_data_evidence.py
python3 tools/verify_real_data_evidence.py --release-ready
```

Real-data evidence lives in `benchmarks/real-data/` with pinned input sources, command scopes, and input SHA-256 hashes. Current release-candidate dataset IDs are `gatk-na12878-mito`, `picard-snvq`, and `gatk-na12878-mito-cram`.

</details>

---

## Packaging Status & Citation

| Topic | Details |
| :--- | :--- |
| Release | Source release `0.1.25` on [GitHub Releases](https://github.com/dnncha/turbo-picard/releases/tag/v0.1.25) and [PyPI](https://pypi.org/project/turbo-picard/0.1.25/) (Linux x86_64/ARM64, macOS Intel/Apple Silicon wheels, sdist). See [`CHANGELOG.md`](CHANGELOG.md) and [`website/assets/distribution-status.json`](website/assets/distribution-status.json). |
| Bioconda | Accepted [initial recipes](https://github.com/bioconda/bioconda-recipes/pull/65922) on 4 October 2026 (`0.1.15` indexed on 25 October; update open in [#72127](https://github.com/bioconda/bioconda-recipes/pull/72127)). See [`turbo-picard-full`](packaging/bioconda/turbo-picard-full/README.md). |
| Citation | Cite the archived release you used via [`CITATION.cff`](CITATION.cff) (DOI `10.5281/zenodo.20541927`). Cite benchmark inputs separately with immutable URLs, commits, and SHA-256 hashes. JOSS notes live in [`docs/joss-submission.rst`](docs/joss-submission.rst). |

## Contributing

Bug reports, parity evidence, docs fixes, and command-coverage contributions are welcome. See [`CONTRIBUTING.md`](CONTRIBUTING.md), [development docs](https://turbo-picard.readthedocs.io/en/latest/development.html), [`SUPPORT.md`](SUPPORT.md), and [`SECURITY.md`](SECURITY.md).
