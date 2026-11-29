# ce5ec678 over-cap, 2e2a729e fixture, not a close

One run. Publisher exit 101. No second run. `.13.4` stays open.

The edge closed one WHIP session. The log does not say which broadcast that was. The control receiver never attached, so there is no receiver sequence before or after the cap. DELETE status `0` is a missing session id, not a tombstone.

## Runtime

- Fixture source sha256 `4fb2a592db4f7562d432bddd4c5c420357a060425cef8dfcbc5d60c85ba12f21`, same bytes as `2e2a729e:openspec/changes/add-edge-keyframes/harness/overcap/src/main.rs`.
- Publisher binary sha256 `d5d91aa633d4aee142d706619798615b97b89cd767a3be180e2ba6f60fa05af9`.
- Edge binary sha256 `ce5ec678f24f8eacd9264401f348e8c82812d4ce65baca11c61ca57612d49ddf`, re-hashed before the run and again after the process was killed. Unchanged. Build was not repeated.
- Mint: both tokens `kind=open`, room `cam`, participants `hog` and `control`, `root_len=55`, `exp=1795970168`. At `t_ms=0` (`unix=1795969568`) each had 600s left. Deadline 40s. Cap log is at `t_ms=28860`, still hundreds of seconds before exp.
- Ports: admission `127.0.0.1:18482`, relay `https://mj134-once.test:19482`, media `127.0.0.1:24712`. Hosts line removed by the driver trap. Tokens stayed on the machine and are not in this directory.

## What the edge recorded

Both publishes were accepted in the same millisecond, with distinct instance ids:

- `16:26:08.827138Z` `broadcast=control/cam` `instance=778556bb12fb99218201a93cd87d427c` `cap=2500000`
- `16:26:08.827138Z` `broadcast=hog/cam` `instance=b9140741a0c12a9757b7951bddfe7152` `cap=2500000`

One close, with no broadcast, instance, or span:

- `16:26:37.592531Z` `ingest exceeded its cap plus burst; closing cap=2500000`
- `16:26:37.595506Z` `session ended err=media exceeded the 2500000 bps cap plus burst role="whip server"`
- `16:26:37.608198Z` `session finished sessions=1`

`sessions=1` means one of the two accepted sessions was still in the pool. It does not name which instance left.

## What the clients recorded

Proxy saw `201 Created` for `/whip/cam/control/cam` and `/whip/cam/hog/cam` at `t_ms=55`, and `location=absent` on both. The fixture only keeps a `Location` that starts with `/session/`. With no id, every DELETE status is `0`. Those zeros are not a 204 tombstone and are not attribution.

WHEP `GET /whep/cam/control/cam` returned `409 Conflict` at `t_ms=5049`. `RECEIVER` is empty. `seq_at_cap=0`, `fresh=None`. No control payload was read before or after the cap.

At `t_ms=42479` the hog publish task was still running (`hog_client_finished=false`). The assert `hog publish had not ended` fired. The control task was also still running. A task that has not returned is not delivery and is not proof that the hog leg was the one removed from the pool.

No ingress byte counter is in the log. This record does not state an overshoot.
