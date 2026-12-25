# Mate-cache pairing model

## What it verifies

Every completed pair is the canonical first-with-second, third-with-fourth pairing of that template
key's occurrences in input order, and every odd-trailing unpaired occurrence is forwarded to
`FragmentStage::push_required_mate`, under every partial distant eviction, full flush, and
spill-filter false-positive schedule.

The model is `MateCache.tla`, checked by TLC without `-deadlock`. It mirrors `CompactMateCache`
and `finish_spilled_compact` in `crates/turbo-picard-markdup/src/external_mates.rs` at commit
`3a957cfe`.

## Model to code

| model action or branch | code (`crates/turbo-picard-markdup/src/external_mates.rs`) |
| --- | --- |
| `Input`, filter branch | `CompactMateCache::push_record`, `self.spilled.was_spilled` branch |
| `Input`, cached occurrence | `CompactMateCache::push_record`, `pending.remove_entry` then `push_compact_pair` |
| `Input`, oversized record | `CompactMateCache::push_record`, `bytes > self.max_buffer_bytes` |
| `Input`, partial distant eviction / fallback flush + re-check | `CompactMateCache::evict_distant_or_flush` + post-eviction `was_spilled` check |
| `Input`, insert | `CompactMateCache::push_record`, final insert |
| `FalsePositive` | Bloom false positive in `SpillFilter::was_spilled` |
| `Finish`, flush + exact join + unpaired forwarding | `CompactMateCache::flush` + `finish_spilled_compact` |
| `DoneStutter` | Terminal stuttering state ensuring deadlock freedom |

## Bounds

`MateCache.cfg` checks every input sequence of at most 5 records over 2 template keys, every record
size in `{1, 2, 4}` with a 3-byte cache budget and a 2-record cache, every subset choice of distant
entries during `evict_distant_or_flush`, every post-eviction Bloom false positive, and every flush
point.

## Run

```bash
bash formal/run-formal.sh
formal/mate-cache/run-tlc.sh
formal/mate-cache/run-mutant.sh
formal/mate-cache/check-sync.sh
```
