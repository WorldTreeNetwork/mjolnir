#!/bin/bash
# Targeted controls for after the Framework slot is free. Does not start a
# full `just ci`. Refuses unless RUN_TARGETS=1. Not a login shell.
set -eu
if [[ "${RUN_TARGETS:-}" != 1 ]]; then
    echo "refusing: set RUN_TARGETS=1 only after the roster window releases Framework" >&2
    echo "laced_opus: nix develop --accept-flake-config --command bash -c 'cd rs && KIO_DENY_HOST_TIMERS=1 NEXTEST_PROFILE=ci bash ../sh/rs/nextest.sh cargo nextest run --locked --tests -p moq-mux -E test(=container::mkv::import_test::laced_opus_frames)'" >&2
    echo "Run that in /tmp/moq-ci-8365537e (7bdae500) and in /tmp/moq-base-d49-clone (d49d055e), separate target dirs, status captured immediately." >&2
    echo "modules.cer: do not rebuild the kernel. In each tree print the derivation path and compare. Port runs already failed building /nix/store/qy7jbf61jm4758zldy1297zn3lsvv7hf-linux-6.18.64-modules.drv (output ms6rscmzsqnir7klaldcx77av70gs5s6). Base has not been instantiated." >&2
    exit 2
fi
echo "RUN_TARGETS is set. This host script does not launch the container; the slot owner runs the two commands above." >&2
exit 2
