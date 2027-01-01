# Design Principles

The durable decision rules for Turbo Picard, in priority order. When two
principles conflict, the earlier one wins. Agents: load this file before
proposing options on any tradeoff. Humans approve changes to this file.

## P1 — Exact Picard Parity Over Raw Speed

**Rule:** When a performance optimization conflicts with exact Picard flags, tags, representative selection, or printed-precision metrics, we choose exact Picard parity and reject the speedup until parity is proved.
**Because:** Genomics pipelines treat drop-in replacements as silent corruption hazards; comparator slack hid real 4x WGS drift in v0.1.18, and faster approximate tools (`FastDup`, `riker`) already exist without Picard equivalence.
**Example:** `MarkDuplicates` preserves Picard's `java_short` tile-coordinate wrap, FR/RF optical split, and `@PG` chaining on 30x GRCh38 (`#87`, `#88`) rather than taking an approximate shortcut, and `tools/parity_compare.py` enforces exact printed-precision equality via `same_printed_value`.

## P2 — Fail-Closed Coverage and Explicit Delegation

**Rule:** When broad command coverage conflicts with a verified native contract, we choose fail-closed scope and explicit Java Picard fallback over silently approximating or swallowing unsupported flags.
**Because:** An unverified `native` claim or silent delegation corrupts scientific evaluations and obscures which binary actually produced an output.
**Example:** `tools/verify_command_matrix.py` rejects any `native` or `partial-native` command in `docs/command-matrix.yml` that lacks a parity script run by `tools/parity_gate.sh`, and `turbo-picard verify --expect-picard` exits `2` before launching if the upstream Picard version mismatches or native execution would silently delegate.

## P3 — Evidence-Backed Claims Only

**Rule:** When sharper marketing or benchmark headlines conflict with checked-in reproducible measurements, we choose reproducible artifacts and publish losses alongside wins.
**Because:** Hand-typed numbers or stale benchmarks erode trust with bioinformaticians deciding whether to trust Turbo Picard in production pipelines.
**Example:** `tools/render_competitor_card.py` generates all four `docs/site/assets/competitor-card*` files directly from committed JSON evidence (`landscape-*.json`, `results.json`, `progress.json`), and `benchmarks/duel/losses.json` publishes every rival speed, memory, and refusal loss openly.

## P4 — Bounded Memory and Streaming I/O Over In-Memory Speed

**Rule:** When single-pass in-memory speed conflicts with bounded RAM at 30x whole-genome scale, we choose bounded external spilling and streaming I/O.
**Because:** Real 30x GRCh38 BAM/CRAM workloads exceed laptop and container memory limits; unbounded accumulation OOMed `markdup-qgroup` at `49,818 MiB` on 15x WGS and spiked `SortSam CREATE_MD5_FILE=true` to `569 MiB`.
**Example:** `CompactMateCache` (`crates/turbo-picard-markdup/src/external_mates.rs`), compressed external-sort spills (`#114`), bounded query-grouped sorting (`#115`), and streaming MD5 checksums (`41c03c11`, `7.5 MiB` peak RSS) keep 30x WGS `MarkDuplicates` around `354 MiB` vs Picard's `34.4 GB`.

## P5 — Isolate Inputs and Redact Shareable Reports

**Rule:** When execution convenience conflicts with input immutability or workspace privacy, we choose read-only inputs, isolated output directories, and strict schema redaction on shareable reports.
**Because:** Genomic files and directory paths can contain patient identifiers or irreplaceable workflow outputs; implicit sidecars or raw stderr leaks violate clinical and lab hygiene.
**Example:** `agent_contract` preflight expands implicit `.bai`, `.md5`, metrics, VCF, and FASTQ sidecars to refuse in-place or colliding writes before spawning, while shareable `report.html`, `summary.md`, and `junit.xml` render only a restricted view verified by `public_formats_never_render_untrusted_strings` (confining paths, record diffs, and stderr to `private.json`).

## P6 — Encode Escapes as Structural, Formal, or Fast Automated Guards

**Rule:** When patching a bug quickly conflicts with preventing its entire failure class, we choose a structural check, formal proof, or fast regression test that reproduces red before the fix.
**Because:** Full-genome parity and duel runs take hours and spend Colab compute; pushing invariants into TLA+, Z3, Rust tests, and Python verifiers catches regressions in seconds.
**Example:** `formal/mate-cache/MateCache.tla` (deadlock-free TLC plus 3 broken-transition mutants) and `formal/verify_markdup_z3.py` (8 UNSAT theorems plus 8 SAT negative-control mutants in `131 ms`) lock down `CompactMateCache` and bit-level `MarkDuplicates` codecs against silent regressions.

## Changelog

- 2027-01-01 — Initial principles mined from `AGENTS.md`, `NET.md`, `formal/STATECHART.md`, `README.md`, and recent commit history.
