---
name: verify-mate-cache
description: Model-check the MarkDuplicates bounded CompactMateCache, partial distant eviction, unpaired forwarding, and spill-filter pairing invariants with TLC and Z3. Use when a change touches external_mates.rs, codec.rs, bounded_plan.rs, mate eviction, the spill filter, pair encoding, or the bounded duplicate plan, and before merging such a change.
---

# Verify the mate-cache pairing & MarkDuplicates invariants

Every completed pair must be the canonical first-with-second, third-with-fourth pairing of that
template key's occurrences in input order, and every odd-trailing unpaired occurrence must be
forwarded to `FragmentStage::push_required_mate`. The model, Z3 theorems, and bounds are documented
in [`formal/STATECHART.md`](../../../formal/STATECHART.md) and
[`formal/mate-cache/README.md`](../../../formal/mate-cache/README.md).

Run the full formal suite from the repository root:

```bash
bash formal/run-formal.sh
```

Or run individual checks:

```bash
formal/mate-cache/check-sync.sh
formal/mate-cache/run-tlc.sh
formal/mate-cache/run-mutant.sh
python3 -B formal/verify_markdup_z3.py
```

## If it fails

TLC prints the shortest sequence of `Input` steps that breaks the invariant, then the final
`completed`, `unpaired`, and `spillSeq`.

Decide which of these happened:

1. The code changed and the model did not. Update the model to match the code, rerun, and move the
   sync commit in this file.
2. The model matches the code. That is a real pairing or codec bug. Report it with the trace or Z3
   counterexample. Do not weaken the invariant to make it pass.

## When this check applies

It covers `CompactMateCache::push_record`, `evict_distant_or_flush`, `flush`, `SpillFilter`
(`filter_bits`, `was_spilled`, `mark_spilled`), `push_compact_pair`, and `finish_spilled_compact`
in `crates/turbo-picard-markdup/src/external_mates.rs`, plus pair-key, zigzag, coordinate-key,
flag-complementarity, optical-distance, and Java-short arithmetic in `codec.rs`, `spill_codec.rs`,
`bounded_plan.rs`, and `lib.rs`.

Check whether the covered file moved since the sync commit:

```bash
formal/mate-cache/check-sync.sh
```

## Coverage record

- Verified files: `crates/turbo-picard-markdup/src/external_mates.rs`,
  `crates/turbo-picard-markdup/src/codec.rs`, `crates/turbo-picard-markdup/src/bounded_plan.rs`,
  `crates/turbo-picard-core/src/spill_codec.rs`, `crates/turbo-picard-markdup/src/lib.rs`
- Verified functions: `CompactMateCache::push_record`, `evict_distant_or_flush`, `flush`,
  `SpillFilter::was_spilled`, `SpillFilter::mark_spilled`, `push_compact_pair`,
  `finish_spilled_compact`, `compact_pair_key_into`, `decode_compact_pair_key_coords`,
  `zigzag_encode_i64`, `zigzag_decode_i64`, `coordinate_key`, `ReadLocation::is_within`,
  `java_short`
- Sync commit: `3a957cfe`
- Bounds: 2 template keys, at most 5 records, record sizes `{1, 2, 4}`, cache of 2 records and 3
  bytes, arbitrary distant-eviction subsets and post-eviction Bloom false positives. Deadlock
  checking enabled (`CHECK_DEADLOCK` default TRUE).

## Confirm the harness can fail

```bash
formal/mate-cache/run-mutant.sh
```

Must reject all 3 broken TLA+ models (`MateCacheBroken`, `MateCacheUnmarkedEvict`,
`MateCacheDropUnpaired`). `formal/verify_markdup_z3.py` must prove 8/8 `UNSAT` theorems and catch
8/8 `SAT` mutants.
