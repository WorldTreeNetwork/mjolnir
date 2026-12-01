# NOTICE draft for the constructed moq tree

This file is a draft. It does not replace the repository `NOTICE`. Product wiring is the commit that may cite it.

The constructed tree is public git object `4a6f522483168ace392718d68b58a402533c897d` (`https://github.com/moq-dev/moq`, rev `4a6f52248`) plus `runtime.patch` SHA-256 `0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070`. There is no fork URL.

Carried moq files stay MIT OR Apache-2.0. Copyright 2023 Luke Curley and the moq authors, as already recorded for the vendored WebRTC ingest tree in `NOTICE` and `native/vendor/moq-webrtc/VENDOR.md`.

`native/vendor/moq-webrtc` is the only WebRTC path. `runtime.patch` does not edit `rs/moq-webrtc`. Mjolnir host code that calls these crates stays AGPL-3.0-or-later.
