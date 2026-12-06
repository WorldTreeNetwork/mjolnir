#!/bin/bash
# Fixture-level publisher controls (mjolnir-rurh.9.10): no browser; stop after 10 s.
set -u
B=$HOME/c2-gate2/bin-910/complete_cross
cd $HOME/c2-gate2/src/openspec/changes/add-call-e2ee/spikes/rust
for mode in panic clean; do
  P=$(mktemp -d /tmp/mjC2-ctl-$mode.XXXXXX); RUN=$(head -c16 /dev/urandom | od -An -tx1 | tr -d ' \n')
  echo "== $mode P=$P run=$RUN start $(date -u +%FT%TZ)"
  if [ $mode = panic ]; then F=(env E2EE_INJECT_PUBLISHER_FAULT=panic); else F=(env); fi
  "${F[@]}" E2EE_PRIVATE=$P E2EE_RUN_ID=$RUN timeout 120 $B cross --ignored --nocapture > $P/cross.log 2>&1 & pid=$!
  for i in $(seq 1 240); do [ -s $P/admission.txt ] && break; sleep 0.25; done
  [ -s $P/admission.txt ] || echo "no admission"
  sleep 10; touch $P/stop
  wait $pid; rc=$?
  echo "-- cross rc=$rc"
  grep -v "^\s*$" $P/cross.log | grep -iE "native publish|PUBLISHER|panicked|test cross|test result|Reuse" 
  echo "-- publisher.json"; cat $P/publisher.json; echo
done
