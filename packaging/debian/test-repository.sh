#!/usr/bin/env bash
# Produce a single-use flat APT repository. Never use this key for releases.
set -euo pipefail
umask 022
if (( EUID == 0 || $# < 2 )); then
    echo "Usage (as a regular user): bash test-repository.sh NEW_DIRECTORY PACKAGE.deb [...]" >&2
    exit 2
fi
repo=$1
shift
mkdir -- "$repo"
mkdir -- "$repo/pool"
for file in "$@"; do
    [[ -f $file && ! -L $file && $file == *.deb ]]
    name=$(dpkg-deb -f "$file" Package)
    [[ $name == mergesync || $name == mergesync-mcp ]]
    dest="$repo/pool/$(basename -- "$file")"
    [[ ! -e $dest ]]
    install -m644 -- "$file" "$dest"
done

cd "$repo"
work=$(mktemp -d)
export GNUPGHOME="$work"
cleanup() {
    gpgconf --kill gpg-agent || true
    rm -rf -- "$work"
}
trap cleanup EXIT
apt-ftparchive packages pool > Packages
gzip -n -c Packages > Packages.gz
apt-ftparchive -o APT::FTPArchive::Release::Origin=MergeSync-Test release . > "$work/Release"
cp "$work/Release" Release
gpg --batch --pinentry-mode loopback --passphrase '' --quick-generate-key \
    'MergeSync disposable lab <lab@example.invalid>' rsa3072 sign 1d
gpg --batch --export > signing.gpg
gpg --batch --clearsign --output InRelease Release
gpg --batch --detach-sign --output Release.gpg Release
gpgv --keyring "$PWD/signing.gpg" InRelease
gpgv --keyring "$PWD/signing.gpg" Release.gpg Release
sha256sum signing.gpg pool/*.deb
