# Cleanup for this pass

`driver.txt` reached `NATIVE_8_DONE rc=0`. The script's EXIT trap was `pkill -P` on each owned pid, then `kill` of that pid. Relay, edge, and the page server were started under `nohup`.

After the script exited, relay `4038914` and the page server `4038917` were gone. Edge `4038915` had been reparented to init and was still listening on `127.0.0.1:18481`. A later `kill 4038915` (SIGTERM only, that pid) stopped it. The port closed. No other `mjolnir-edge` or `mjolnir-relay` process was signaled. Shared Brave was not killed.

That remedial kill is not what the old trap recorded. `run-framework.sh` now writes each owned pid to `evidence/owned.pids`, signals that pid and its direct children (`pgrep -P` only), waits, then sends SIGKILL to that same pid if it is still alive, and appends the result to `evidence/cleanup.txt`. `huponexit` is set and `nohup` is no longer used, so only this shell's jobs receive SIGHUP when the shell exits. The new trap did not run for this pass.
