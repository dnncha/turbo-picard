---
name: verify-formal
description: Run and maintain the turbo-picard formal verification suite (deadlock-free TLA+/TLC CompactMateCache model, 3 broken TLA+ mutants, 4 TLC escape controls, and Z3 QF_BV/QF_LIA MarkDuplicates codec & arithmetic proofs).
---

# turbo-picard Formal Verification Suite

Runs the unified TLA+ / TLC + Z3 SMT formal verification suite for `turbo-picard-markdup` and `turbo-picard-core`.

## Quick Run

```bash
bash formal/run-formal.sh
```

See `formal/STATECHART.md` and `.opencode/skills/verify-mate-cache/SKILL.md` for statecharts, file-to-spec mappings, bounds, and sync-commit rules.
