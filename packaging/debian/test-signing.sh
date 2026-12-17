#!/usr/bin/env bash
# Offline integration test. Create fresh lab credentials, never read operator keys.
set -euo pipefail
umask 077
here=$(cd "$(dirname "$0")" && pwd)
archive=""
if (( $# )); then archive=$(realpath "$1"); fi
work=$(mktemp -d)
export GNUPGHOME="$work/lab"
mkdir "$GNUPGHOME"
trap 'gpgconf --kill gpg-agent || true; rm -rf -- "$work"' EXIT
cd "$work"
password=$(openssl rand -hex 24)
lab() {
    gpg --batch --pinentry-mode loopback --passphrase-fd 0 "$@" <<<"$password"
}
lab --quick-generate-key 'Disposable signing rehearsal' rsa3072 cert 1d
primary=$(gpg --with-colons -K | awk -F: '$1=="fpr" {print $10; exit}')
lab --quick-add-key "$primary" rsa3072 sign 1d
signing=$(gpg --with-colons -K | awk -F: '$1=="fpr" {key=$10} END {print key}')
only=$(lab --armor --export-secret-subkeys "$signing!")
full=$(lab --armor --export-secret-keys "$primary")
gpg --export "$primary" > lab.gpg
if [[ -n $archive ]]; then
    cp "$archive/Release" Release
else
    printf 'Origin: Test\n' > Release
fi
attempt() {
    APT_PRIMARY="$primary" APT_SIGNER="$1" APT_SIGNING_KEY="$2" APT_PASSPHRASE="$3" \
        bash "$here/sign-release.sh"
}
[[ -f "$here/sign-release.sh" ]] || { echo "Missing isolated signer" >&2; exit 1; }
for failure in primary mismatch password; do
    case $failure in
        primary) args=("$signing" "$full" "$password") ;;
        mismatch) args=("$primary" "$only" "$password") ;;
        password) args=("$signing" "$only" wrong) ;;
    esac
    if attempt "${args[@]}"; then echo "Accepted $failure" >&2; exit 1; fi
    [[ ! -e signatures ]]
done
attempt "$signing" "$only" "$password"
gpgv --keyring "$work/lab.gpg" --output verified signatures/InRelease
cmp Release verified
gpgv --keyring "$work/lab.gpg" signatures/Release.gpg Release
if [[ -n $archive ]]; then
    mkdir -p repo lists/partial cache/archives/partial empty
    cp -r "$archive/pool" "$archive/Packages" "$archive/Packages.gz" signatures/* Release repo/
    # Keep system sources, configuration hooks and package lists out of the test.
    cat > apt.conf <<EOF
Dir::Etc::parts "$work/empty";
Dir::Etc::main "/dev/null";
Dir::Etc::sourcelist "$work/test.list";
Dir::Etc::sourceparts "$work/empty";
Dir::State::lists "$work/lists";
Dir::Cache "$work/cache";
EOF
    export APT_CONFIG="$work/apt.conf"
    echo "deb [signed-by=$work/lab.gpg] file:$work/repo ./" > test.list
    apt-get --error-on=any update
    for package in mergesync mergesync-mcp; do
        apt-cache show "$package" | grep -Fx "Filename: pool/$(basename repo/pool/"${package}"_*.deb)"
    done
fi
echo tamper >> Release
if gpgv --keyring "$work/lab.gpg" signatures/Release.gpg Release; then exit 1; fi
echo "Signing and tamper checks passed"
