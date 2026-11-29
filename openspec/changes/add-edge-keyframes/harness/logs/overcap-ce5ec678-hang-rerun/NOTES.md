# ce5ec678 Hang+hog rerun after the painted-readiness gate

One run of `fe52db48` plus the slot runner. `RUN=1`, `HOG_WAIT_MS=70000`, `DEADLINE_SECS=110`, outer `timeout --foreground 220`. Script exit 0. Edge not rebuilt. Parent closed `.13.4` on these logs: two WHIP legs to one runner, control video still moving after the close. The cap line still names no broadcast, and there is no ingress byte counter. Those limits are not further blockers. Isolation is the two-leg setup (control video, hog audio only), not the unnamed line and not `DELETE` `204`. No further over-cap run.

## Runtime

- Edge sha256 `ce5ec678f24f8eacd9264401f348e8c82812d4ce65baca11c61ca57612d49ddf`.
- Hog binary sha256 `e51a323ca7981470d43d17a7ee541ca8c230b11ea409c125b9b76b17595ceb78` (unchanged Hang-control publisher).
- `hang-overcap.mjs` sha256 `966eaecef9772a4c484e19f7e0ae00053fcbe698afaae8cdcef2019983e6229f`.
- Mint `2026-11-29T21:00:09Z`. Three open tokens, room `cam`, `exp=1795986609`. At hog start `unix=1795986016` both measured TTLs were 593s. Deadline 110000 ms. Finished `t_ms=29173`.
- Outer 220s was not hit. Slot `released 2026-11-29T21:00:47Z hang-overcap`. Hosts line gone. Ports 18486, 19486, 18125, 18126, 24716 not listening.

## Samples

Readiness, rolling pair, both stamps set:

```
{"step":"publish","location":"present","error":null,"connectMs":291}
{"step":"ready","ready":true,"frames":[70,116],"stamps":[4229136,5762021],"toneHz":[null,439.453125]}
```

Post-cap, sampled when the cap count became 1, then 2s later:

```
{"step":"postcap","capLines":1,"frames":[931,991],"stamps":[32962316,34962630],"moved":true}
```

## Sessions

- Control WHIP `7d11ed5e-c129-4637-8f77-c3d4943f0898`. Edge accept `broadcast=alice/cam instance=4f29c800cb132bbf80747ae3632921d4 cap=2500000` at `21:00:10.549990Z`.
- Hog WHIP `201` `location=/session/bdad0b61-2f2a-4f89-a1f0-c7faa9a89594` at `t_ms=45`. Edge accept `broadcast=hog/cam instance=3ad677c847dfff60b46fd80f6dc76607 cap=2500000` at `21:00:16.847216Z`.
- Relay: `5e8c8c14065f91b5e5dbcdfa2013f3dd` publish `alice/**`, `77168ee45c847cff8c7a4f9478497cf9` publish `watch/**`, `7d59c8af42e4c4e0cf575fa6e7f47b5b` publish `hog/**`. Same open root.

## Cap and ownership

One line at `21:00:43.808325Z`: `ingest exceeded its cap plus burst; closing cap=2500000`. Next line: `session ended err=media exceeded the 2500000 bps cap plus burst role="whip server"`. Then `session finished sessions=1`. A later keyframe `period` at `21:00:45.540982Z` is after that close. The warn does not name a broadcast.

Publisher line: `cap_at_ms=27017 cap_lines=1 postcap=ok hog_whip=bdad0b61-2f2a-4f89-a1f0-c7faa9a89594 control_whip=7d11ed5e-c129-4637-8f77-c3d4943f0898 delete_hog_as_control=403 delete_hog_as_hog=204 delete_control_as_control=204 delete_control_as_hog=403 hog_client_finished=false edge_alive=true`.

`204` still matches a live session or a tombstone. The hog client task had not finished. No byte-count overshoot is claimed.