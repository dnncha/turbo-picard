#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

echo "Checking sync commit..."
bash "$DIR/mate-cache/check-sync.sh"

echo "Checking hardened CompactMateCache model (MateCache.tla, deadlock check enabled)..."
bash "$DIR/mate-cache/run-tlc.sh" | grep -E "Model checking completed|states generated"

echo "Checking negative-control TLA+ mutants..."
bash "$DIR/mate-cache/run-mutant.sh"

echo "Checking isolated escape controls (MateCacheEscapes.tla)..."
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
cp "$DIR/mate-cache/MateCacheEscapes.tla" "$TMP/MateCacheEscapes.tla"
cat > "$TMP/MateCacheEscapes.cfg" <<'EOF'
SPECIFICATION Spec
INVARIANT InvM1
INVARIANT InvM2
INVARIANT InvM3
INVARIANT InvM4
EOF

JAR="${TLA2TOOLS_JAR:-$HOME/.local/share/tlaplus/1.7.4/tla2tools.jar}"
JAVA=""
for candidate in \
  "${JAVA_BIN:-}" \
  "$HOME/tools/jdk-21.0.13+9/Contents/Home/bin/java" \
  "/opt/homebrew/opt/openjdk@25/bin/java" \
  "/opt/homebrew/opt/openjdk@21/bin/java" \
  "/opt/homebrew/opt/openjdk@17/bin/java" \
  "/opt/homebrew/opt/openjdk/bin/java" \
  "$(command -v java 2>/dev/null || true)"; do
  if [ -n "$candidate" ] && [ -x "$candidate" ] && "$candidate" -version >/dev/null 2>&1; then
    JAVA="$candidate"
    break
  fi
done

(cd "$TMP" && "$JAVA" -Xms16m -Xmx128m -cp "$JAR" tlc2.TLC -nowarning -deadlock -continue -workers 1 \
  -checkpoint 0 -metadir "$TMP/meta-esc" -config "MateCacheEscapes.cfg" "MateCacheEscapes.tla") > "$TMP/esc.out" 2>&1 || true

for inv in InvM1 InvM2 InvM3 InvM4; do
  if ! grep -q "Invariant ${inv} is violated" "$TMP/esc.out"; then
    echo "FAIL: Escape control ${inv} was not caught in MateCacheEscapes.tla" >&2
    cat "$TMP/esc.out"
    exit 1
  fi
  echo "PASS  Escape control ${inv} caught by TLC"
done

python3 -B "$DIR/verify_markdup_z3.py"
echo "turbo-picard formal verification complete: CompactMateCache deadlock-free + 3/3 TLA+ mutants + 4/4 escapes, Z3 8/8 UNSAT + 8/8 SAT mutants."
