#!/bin/bash
# mjolnir-fi5z: commit.gpgsign is set only when the signing key is readable.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

export HOME="$tmp/home"
mkdir -p "$HOME/.ssh"
cat > "$tmp/git" << 'EOF'
#!/bin/bash
printf '%s\n' "$*" >> "$GIT_LOG"
exit 0
EOF
chmod +x "$tmp/git"
export PATH="$tmp:$PATH"
export GIT_LOG="$tmp/git.log"
export HOSTED_BEING_BOOTSTRAP_LIB=1
# shellcheck source=hosted-being-bootstrap.sh
source "$ROOT/hosted-being-bootstrap.sh"

: > "$GIT_LOG"
configure_git_signing "$tmp/missing-key"
if [[ -s "$GIT_LOG" ]]; then
  echo "git config ran without a readable key" >&2
  exit 1
fi

key="$tmp/key"
echo 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITest' > "$key"
configure_git_signing "$key"
grep -qx 'config --global commit.gpgsign true' "$GIT_LOG"
grep -qx "config --global user.signingkey $key" "$GIT_LOG"
grep -qx 'config --global gpg.format ssh' "$GIT_LOG"
grep -q "config --global core.sshCommand ssh -i $key " "$GIT_LOG"
echo "hosted-being-bootstrap_test ok"
