# turbo-picard Formal Verification Statechart & Proof Coverage

## Overview

`turbo-picard` verifies MarkDuplicates external mate caching, partial distant eviction, unpaired leftover forwarding, and binary/coordinate/optical-duplicate invariants via two layers invoked by `bash formal/run-formal.sh`:

1. **TLA+ / TLC (`formal/mate-cache/MateCache.tla`)** — Exhaustively checks `CompactMateCache` (`crates/turbo-picard-markdup/src/external_mates.rs`) without `-deadlock` / `CHECK_DEADLOCK FALSE`, proving `TypeOK`, `SpilledMay`, `PairsCanonical`, `FinishedComplete`, and `FinishedUnpairedComplete`, plus 3 real broken-transition TLA+ mutants (`MateCacheBroken`, `MateCacheUnmarkedEvict`, `MateCacheDropUnpaired`) and 4 isolated escape controls (`InvM1..InvM4`).
2. **Z3 SMT (`formal/verify_markdup_z3.py`)** — Proves 8 bit-exact / arithmetic theorems (`UNSAT`) across `QF_BV` and `QF_LIA` for `codec.rs`, `spill_codec.rs`, `bounded_plan.rs`, `external_mates.rs`, and `lib.rs`, paired with 8 negative-control mutants (`SAT`).

## CompactMateCache Statechart (`external_mates.rs`)

```mermaid
stateDiagram-v2
    [*] --> Streaming: Init (pending={}, spilled={}, may={})
    Streaming --> Streaming: Input(k,s) [k in may] -> spill pending[k] if present, spill o
    Streaming --> Streaming: Input(k,s) [k notin may, pending[k]!=None] -> emit pair {pending[k], o}
    Streaming --> Streaming: Input(k,s) [s > MaxBytes] -> mark spilled & spill o
    Streaming --> Streaming: Input(k,s) [cap/bytes hit] -> evict_distant_or_flush + recheck was_spilled(k)
    Streaming --> Streaming: Input(k,s) [fits] -> cache pending[k]=o
    Streaming --> Streaming: FalsePositive(k) -> may' = may U {k}
    Streaming --> Finished: Finish -> flush pending, ExactPairsOf(spillSeq), ExactUnpairedOf(spillSeq)
    Finished --> Finished: DoneStutter
```

## File-to-Spec Mapping

| Spec / Proof | Engine | Source Files & Functions | Properties & Negative Controls |
|---|---|---|---|
| `formal/mate-cache/MateCache.tla` + `.cfg` | TLC (deadlock-free) | `crates/turbo-picard-markdup/src/external_mates.rs` (`CompactMateCache::push_record`, `evict_distant_or_flush`, `flush`, `SpillFilter`, `finish_spilled_compact`) | `TypeOK`, `SpilledMay`, `PairsCanonical`, `FinishedComplete`, `FinishedUnpairedComplete`. |
| `formal/mate-cache/mutants/*.tla` | TLC (real broken transitions) | `MateCacheBroken` (drop `was_spilled`), `MateCacheUnmarkedEvict` (omit `mark_spilled` on evict), `MateCacheDropUnpaired` (drop odd leftover) | Must violate `PairsCanonical`, `PairsCanonical`, `FinishedUnpairedComplete`. |
| `formal/mate-cache/MateCacheEscapes.tla` | TLC (escape controls) | `InvM1..InvM4` | All 4 caught by TLC. |
| `formal/verify_markdup_z3.py` | Z3 (`QF_BV`, `QF_LIA`) | `codec.rs` (`compact_pair_key_into`, `decode_compact_pair_key_coords`), `spill_codec.rs` (`zigzag_encode_i64`, `zigzag_decode_i64`), `bounded_plan.rs` (`coordinate_key`), `external_mates.rs` (`push_compact_pair`, `evict_distant_or_flush`), `lib.rs` (`ReadLocation::is_within`, `java_short`) | 8 `UNSAT` theorems (`T1..T8`) + 8 `SAT` mutants (`M1..M8`). |
