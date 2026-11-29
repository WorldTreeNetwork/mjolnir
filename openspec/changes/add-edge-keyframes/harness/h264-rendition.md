# H.264 rendition at pin 4a6f522 (2026-11-29)

NO-GO for a second track from two picture sizes on the WHIP line. No browser capture. No simulcast. No compile in this pass; the hook lane holds the local build slot.

## What the pin does

`hang::catalog::VideoConfig::same_identity` (`rs/hang/src/catalog/video/mod.rs`) is codec, description, container, display aspect, and interlaced. `coded_width` and `coded_height` are not identity.

`moq_mux::container::Producer::reconfigure` (`rs/moq-mux/src/container/producer.rs`) calls `set` when identity matches and mints a fresh name only when it does not. The pin test `reconfigure_keeps_floors_until_the_track_identity_changes` sets `avc3.42c01e` from 640×360 to 1280×720 and asserts the track name is unchanged.

The WHIP bridge opens one `.avc3` track (`native/vendor/moq-webrtc/src/codec/h264.rs`, `unique_track(".avc3")`). avc3 config comes from the inline SPS (`codec/h264/import.rs` `config_from_sps`). That config has no `description`. Profile, constraints, and level are the codec. Display aspect is set only for a non-square sample aspect, and `display_aspect` reduces it (`codec/video.rs`). Square pixels leave the aspect unset, so 320×180 and 1280×720 with the same profile, level, and square pixels are the same identity. The catalog width and height update on that one track.

## When a new track is supported

A new name is the supported case, and it is not "two sizes":

- avc1: a new avcC `description` (`a_new_avcc_drops_stale_hdr_metadata` publishes `video/1`). The WHIP bridge does not use avc1.
- avc3: a codec or scan change. In `a_declared_reorder_depth_holds_for_the_track`, `SPS_FIELD` against a progressive SPS mints `deep/1`. A colour-only SPS in `a_disabled_rendition_survives_a_new_sps` stays on `video`.
- A reduced display aspect that actually changes, or `interlaced` flipping.

A probe that waits for a new group on a new track after a size-only keyframe will not see one. That stimulus is discarded. It does not waive a scan or codec identity change.

## SPS_FIELD on the avc3 bridge (2026-11-29)

`codec::bitstream_test::field_sps_mints_a_rendition_and_the_join_watch_does_not_fire_on_attach` pushes pin `SPS_IPB` then `SPS_FIELD` (bytes copied from `moq-mux` `codec::h264::fixtures` at `4a6f52248`; those constants are `pub(crate)`) through `codec::h264::Bridge::opening` / `push`. Annex-B SPS+PPS+IDR, same access-unit shape as `a_declared_reorder_depth_holds_for_the_track`. No browser, no avc1, no simulcast.

Local `cargo test --offline --locked --lib` with `CARGO_BUILD_JOBS=1` on `native/vendor/moq-webrtc/target`. First passing run 0.02s. Captured rerun on the warm binary: `ok`, 0.00s. Log: `harness/logs/h264-field-sps.log`.

What it showed:

- The catalog name changes from the opening `.avc3` track to `{opening}/1`.
- The saved opening `VideoConfig` and the minted config fail `same_identity`. The minted codec stays inline H.264 (avc3) and its profile byte is `SPS_FIELD[1]` (`0xf4`).
- The minted track already has a group before the probe subscribes.
- The probe is `Producer::subscribe` on that track, held so `Demand::wanted` is `Some`. `JoinWatch::observe` on that sample returns false, and the same sample returns false again. The test does not call `Gate::note`.
- The live catalog snapshot after the second keyframe no longer contains the opening key. The new name is the rendition the snapshot serves.

`Bridge::push` does not read SDP. `session` enables H.264 with `enable_h264(true)` and does not pin `profile-level-id`. This fixture is the post-reassembly ingest line. It does not show an SDP offer rejecting a field SPS.

The probe above calls `JoinWatch` itself through test-only `Bridge::published`. It is not the session watcher and not an on-wire or browser proof.

## Production follow (not yet reviewed)

`Bridge::join_sample` and `Bridge::demand` read `Import`'s current producer. After `on_frame`, and again before a join is counted, a changed `Demand::name` aborts that line's watcher, takes the new sample as the `JoinWatch` baseline, and spawns the watcher on the new demand. Later demand on the opening producer does not wake that task.

`session::tests::demand_watch::a_field_sps_moves_the_join_watch_onto_the_new_track` pushes `SPS_IPB` then `SPS_FIELD` through `handle_event` and `Bridge::push`. Before this follow, the minted subscribe left `held == 0` (`harness/logs/h264-field-watch-red.log`). After it, that test is `ok` among `demand_watch` 10 passed (`harness/logs/h264-field-watch-green.log`): the new rendition's first sample holds 0, a subscribe on the retained opening producer stays 0, one later over-ratio subscribe on the minted producer holds 1 and names `join`, and a second drive stays 1. The parked writer, the attach baseline, and dropping the session stayed `ok`.

This is a runtime change. It is not adopted, and the gateway was not rebuilt. It needs a fresh independent code review. `.12.4` stays open. No SDP, simulcast, or protocol change.
