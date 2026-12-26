#!/bin/bash
set -euo pipefail

installer="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)/install-blob-tools.sh"
# Use a private fixture directory under a trusted parent such as HOME.
fixture_parent="$(cd "${TEST_TRUSTED_PARENT:-$HOME}" && pwd -P)"
scratch="$(mktemp -d "$fixture_parent/.test-blob-tools.XXXXXXXX")"
trap 'rm -rf "$scratch"' EXIT
cd "$scratch"

fail() {
    printf 'FAIL: %s\n' "$*" >&2
    exit 1
}

refuse() {
    if "$installer" "$@" >stdout 2>stderr; then
        fail "unexpected success: $*"
    fi
}

mkdir 'mjolnir output' 'ikey output' 'install root' mocked
for binary in mjolnir mjolnir-blob mjolnir-blob-authority mjolnir-blob-publish mjolnir-blob-managed; do
    printf '#!/bin/bash\nprintf "%%s\\n" %q\n' "$binary" > "mjolnir output/$binary"
    chmod 0755 "mjolnir output/$binary"
done
printf '#!/bin/bash\nprintf "ikey\\n"\n' > 'ikey output/ikey'
chmod 0755 'ikey output/ikey'

# Fixtures are scripts. Record the signing calls instead of invoking codesign.
cat > mocked/codesign <<'SIGN'
#!/bin/bash
set -euo pipefail
[[ $# == 4 && "$1" == --force && "$2" == --sign && "$3" == - && -x "$4" && ! -L "$4" ]]
printf '%s\n' "${4##*/}" >> "$SIGN_LOG"
[[ "${4##*/}" != "${FAIL_SIGNING:-}" ]]
SIGN
chmod +x mocked/codesign
export SIGN_LOG="$scratch/sign-log"
export PATH="$scratch/mocked:$PATH"

list_entries() (
    cd "$1"
    find . ! -name . -prune | cut -c 3- | LC_ALL=C sort
)

check_role() {
    local role="$1" binary
    shift
    local dest="install root/$role"
    local -a args=(--mjolnir-dir 'mjolnir output')
    if [[ "$role" == owner || "$role" == client ]]; then
        args+=(--ikey-dir 'ikey output')
    fi
    : > "$SIGN_LOG"
    "$installer" "$role" "./$dest" "${args[@]}"
    diff -u <(printf '%s\n' "$@" | LC_ALL=C sort) <(list_entries "$dest")
    for binary in "$@"; do
        if [[ "$binary" == mj ]]; then
            [[ "$(readlink "$dest/mj")" == mjolnir ]] || fail "wrong mj link"
            [[ "$("$dest/mj")" == mjolnir ]] || fail "mj did not start mjolnir"
        else
            [[ -f "$dest/$binary" && ! -L "$dest/$binary" ]] || fail "wrong file type: $binary"
            [[ "$("$dest/$binary")" == "$binary" ]] || fail "wrong executable: $binary"
        fi
    done

    if [[ "$(uname -s)" == Darwin ]]; then
        diff -u <(printf '%s\n' "$@" | awk '$0 != "mj"' | LC_ALL=C sort) <(LC_ALL=C sort "$SIGN_LOG")
    else
        [[ ! -s "$SIGN_LOG" ]] || fail "unexpected signing call"
    fi
    refuse "$role" "$dest" "${args[@]}"
    diff -u <(printf '%s\n' "$@" | LC_ALL=C sort) <(list_entries "$dest")
}

"$installer" --help >/dev/null
check_role owner ikey mjolnir-blob-authority
check_role client mjolnir mj ikey mjolnir-blob mjolnir-blob-publish
check_role ci mjolnir mj mjolnir-blob-publish
check_role host mjolnir mj mjolnir-blob-managed

args=(--mjolnir-dir 'mjolnir output')
mkdir outside writable
chmod 0777 writable
ln -s outside escape
ln -s absent dangling
refuse ci escape/new "${args[@]}"
refuse ci writable/new "${args[@]}"
refuse ci 'install root/../new' "${args[@]}"
refuse ci missing/new "${args[@]}"
refuse ci dangling "${args[@]}"
printf 'keep\n' > existing
refuse ci existing "${args[@]}"
[[ -L dangling && "$(cat existing)" == keep && -z "$(list_entries outside)" &&
   -z "$(list_entries writable)" && ! -e new ]] ||
    fail "refused installs changed the destination"

refuse owner missing-ikey "${args[@]}"
chmod 0644 'mjolnir output/mjolnir-blob-managed'
refuse host missing-executable "${args[@]}"
mv -f 'mjolnir output/mjolnir-blob-publish' 'mjolnir output/publisher'
ln -s publisher 'mjolnir output/mjolnir-blob-publish'
refuse ci symlink-source "${args[@]}"
[[ ! -e missing-ikey && ! -e missing-executable && ! -e symlink-source ]] ||
    fail "source validation left a destination"

if [[ "$(uname -s)" == Darwin ]]; then
    mkdir acl-parent
    chmod +a 'everyone allow add_subdirectory' acl-parent
    refuse ci acl-parent/new "${args[@]}"
    [[ "$(cat stderr)" == *"ancestor has an ACL allow entry"* ]] || fail "wrong ACL rejection"
    [[ ! -e acl-parent/new ]] || fail "installed under an ACL-writable parent"

    export FAIL_SIGNING=mjolnir-blob-authority
    refuse owner failed-signing "${args[@]}" --ikey-dir 'ikey output'
    [[ ! -e failed-signing ]] || fail "signing failure left a partial install"
fi
printf 'PASS: blob tools installer\n'
