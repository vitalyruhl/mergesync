#!/usr/bin/env bash
# Only run on a fresh signer with reviewed Release metadata.
set -euo pipefail
umask 077
key=${APT_SIGNING_KEY:?}
password=${APT_PASSPHRASE:?}
unset APT_SIGNING_KEY APT_PASSPHRASE
[[ $APT_PRIMARY =~ ^[A-F0-9]{40}$ && $APT_SIGNER =~ ^[A-F0-9]{40}$ ]]
[[ -s Release && ! -L Release && ! -e signatures ]]
GNUPGHOME=$(mktemp -d)
export GNUPGHOME
cleanup() {
    gpgconf --kill gpg-agent || true
    rm -rf -- "$GNUPGHOME"
}
trap cleanup EXIT

protected() {
    gpg --no-options --batch --pinentry-mode loopback --passphrase-fd 3 "$@" 3<<<"$password"
}
protected --import <<<"$key"
unset key
# A subkey export has a primary stub (#) and exactly one usable signing secret (+).
inventory=$(gpg --batch --with-colons --list-secret-keys | awk -F: '
    $1=="sec" || $1=="ssb" {role=$1; state=$15; usage=$12; next}
    $1=="fpr" {print role, state, $10, (role=="ssb" ? usage : "-")}
')
expected=$(printf 'sec # %s -\nssb + %s s' "$APT_PRIMARY" "$APT_SIGNER")
if [[ $inventory != "$expected" ]]; then
    echo "Expected only the pinned signing subkey" >&2
    exit 1
fi
gpg --batch --export "$APT_PRIMARY" > "$GNUPGHOME/public.gpg"
protected -u "$APT_SIGNER!" --digest-algo SHA256 --output "$GNUPGHOME/InRelease" --clearsign Release
protected -u "$APT_SIGNER!" --digest-algo SHA256 --output "$GNUPGHOME/Release.gpg" --armor --detach-sign Release
unset password
gpgv --keyring "$GNUPGHOME/public.gpg" "$GNUPGHOME/InRelease"
gpgv --keyring "$GNUPGHOME/public.gpg" "$GNUPGHOME/Release.gpg" Release
mkdir signatures
install -m644 "$GNUPGHOME/InRelease" "$GNUPGHOME/Release.gpg" signatures/
