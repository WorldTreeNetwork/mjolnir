#!/usr/bin/env bash
# Counted runs. Variants and browsers alternate join by join, so a drift over time touches all four alike.
set -u
cd "$(dirname "$0")/.."
: "${PW:?directory of playwright-core 1.61.1}"; export PW
date -u +%FT%TZ
for i in 1 2 3 4 5 6 7 8 9 10; do
  for b in brave firefox; do for v in before after; do IDX=$i node src/drive.mjs $b $v steady 0 1 natural-$b-$v; done; done
done
for i in 1 2 3; do
  for b in brave firefox; do for v in before after; do IDX=$i node src/drive.mjs $b $v steady 1 1 held-$b-$v; done; done
done
for i in 1 2; do
  for b in brave firefox; do for v in before after; do IDX=$i WINDOW=8000 node src/drive.mjs $b $v quiet 0 1 quiet-$b-$v; done; done
done
# Run by hand after the batch, on the unchanged build only: the reader takes three groups live before the silence.
#   for b in firefox brave; do IDX=1 WINDOW=8000 node src/drive.mjs $b before quiet2 0 1 quiet2-$b-before; done
date -u +%FT%TZ
echo BATCH DONE
