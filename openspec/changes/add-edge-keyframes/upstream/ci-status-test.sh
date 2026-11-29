#!/bin/bash
# Local proof that a failing command is recorded and does not abort the report.
set -eu
here=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
# shellcheck disable=SC1091
. "$here/ci-status.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
log=$tmp/out
(
    set -eu
    run_status GOOD true
    run_status BAD false
    run_status MISSING "$tmp/no-such-command"
    echo REACHED
) >"$log" 2>"$tmp/err"
grep -qx 'GOOD_STATUS=0' "$log"
grep -qx 'BAD_STATUS=1' "$log"
grep -qx 'MISSING_STATUS=127' "$log"
grep -qx REACHED "$log"
# A login shell would drop a prepended PATH. The helper keeps /usr/bin.
case ":$PATH:" in
    *:/usr/bin:*) ;;
    *) echo "PATH lost /usr/bin: $PATH" >&2; exit 1 ;;
esac
if ! command -v git >/dev/null 2>&1 && [[ ! -x /usr/bin/git ]]; then
    echo "no git to compare; helper still names $GIT" >&2
fi
echo "ci-status-test ok"
