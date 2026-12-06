#!/usr/bin/env bash
# F3 RED: the pre-repair producer (3dd984ed) accepts a same-version node wrapper, lets NODE_OPTIONS
# reach node, and executes the WORKING-COPY helpers. One clone, one produce.
set -uo pipefail
REPO=$1 T=$2
git clone -q --shared "$REPO" "$T/clone" && git -C "$T/clone" checkout -q 3dd984ed
CS="$T/clone/clients/call-crypto/scripts"
MARK="$T/helper-ran"; INJ="$T/injected"
printf '\nimport __mark from "node:fs"; __mark.appendFileSync(%s, "tree-receipt ");\n' "'$MARK'" >> "$CS/tree-receipt.mjs"
printf '\nopen(%s, "a").write("artifact.py ")\n' "'$MARK'" >> "$CS/artifact.py"
printf 'require("fs").appendFileSync(%s, "node-options ");\n' "'$INJ'" > "$T/inject.cjs"
mkdir -p "$T/wrap"; REAL=$(command -v node)
printf '#!/bin/sh\necho "$@" >> %s/wrapper-ran\n[ "$1" = --version ] && { echo v26.3.0; exit 0; }\nexec %s "$@"\n' "$T" "$REAL" > "$T/wrap/node"; chmod +x "$T/wrap/node"
echo "# PATH=<wrapper>:\$PATH NODE_OPTIONS='--require <inject.cjs>' bash <clone@3dd984ed>/clients/call-crypto/scripts/produce-artifact.sh <out>"
PATH="$T/wrap:$PATH" NODE_OPTIONS="--require $T/inject.cjs" MJOLNIR_REV=3dd984ed bash "$CS/produce-artifact.sh" "$T/out" 2>&1 | tail -3
echo "produce rc=${PIPESTATUS[0]}"
echo "same-version wrapper executed: $([ -s "$T/wrapper-ran" ] && echo yes, $(wc -l < "$T/wrapper-ran") invocations || echo no)"
echo "NODE_OPTIONS injection reached node: $([ -e "$INJ" ] && echo "yes ($(tr ' ' '\n' < "$INJ" | grep -c node-options) processes)" || echo no)"
echo "working-copy helpers executed: $([ -e "$MARK" ] && cat "$MARK" || echo none)"
