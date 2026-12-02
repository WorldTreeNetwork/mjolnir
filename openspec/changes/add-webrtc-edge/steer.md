# steer add-webrtc-edge

**When.** 2026-12-02
**Depth.** standard

## Decided
- Initial gateway relay target: the existing production relay, after compatibility checks (user).
  Why: use the existing relay service rather than introduce a second relay for rollout.
- This selects architecture only. A concrete release approval remains required before deployment.

## Feeds change
Use the currently installed relay as the proposed target. Verify the chosen gateway release's protocol, authentication, media, expiry and isolation compatibility before presenting the release/configuration for deployment approval. Do not replace or restart the production relay under this direction.
