#!/usr/bin/env bash
# Run as an ordinary user against the installed package.
set -euo pipefail

if (( EUID == 0 )); then
    echo "Run the smoke test as a non-root user." >&2
    exit 1
fi

version=$(dpkg-query -W -f='${Version}' mergesync)
[[ $(command -v mergesync) == /usr/bin/mergesync ]]
[[ $(mergesync --version) == "mergesync ${version%-*}" ]]
[[ -x /usr/lib/mergesync/mergesync-approval ]]
if dpkg-query -L mergesync | grep -Ex '/usr/bin/(ms|mergesync-approval)|/usr/local(/.*)?'; then
    echo "Unexpected command or administrator-managed path in the package." >&2
    exit 1
fi

lab=$(mktemp -d)
trap 'rm -rf -- "$lab"' EXIT
export HOME="$lab/home" MERGESYNC_HOME="$lab/profiles" GIT_CONFIG_NOSYSTEM=1
mkdir -p "$HOME" "$lab/exchange" "$lab/A/notes" "$lab/B/notes"
for client in A B; do
    cd "$lab/$client"
    printf '*.tmp\n' > .syncignore
    mergesync init --id deb-smoke
    mergesync add notes
    if [[ $client == A ]]; then
        printf 'first\n' > notes/plan.md
        printf 'private\n' > notes/local.tmp
        mergesync remote add origin "$lab/exchange" --init
        mergesync push
    else
        mergesync remote add origin "$lab/exchange"
        mergesync pull
        cmp "$lab/A/notes/plan.md" notes/plan.md
        [[ ! -e notes/local.tmp ]]
        printf 'second\n' > notes/antwort.md
        mergesync sync
    fi
done
cd "$lab/A/notes"
mergesync pull
cmp "$lab/B/notes/antwort.md" antwort.md
[[ $(cat local.tmp) == private ]]
mergesync status
