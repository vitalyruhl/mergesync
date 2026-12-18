#!/usr/bin/env bash
# Run as an ordinary user against the installed package.
set -euo pipefail

if (( EUID == 0 )); then
    echo "Run the smoke test as a non-root user." >&2
    exit 1
fi

version=$(dpkg-query -W -f='${Version}' mergesync)
upstream=${version%-*}
upstream=${upstream/\~0dev./-dev.}
upstream=${upstream/\~/-}
[[ $(command -v mergesync) == /usr/bin/mergesync ]]
[[ $(mergesync --version) == "mergesync $upstream" ]]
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

if [[ -x /usr/bin/mergesync-mcp ]]; then
    [[ $(/usr/bin/mergesync-mcp --version) == "mergesync-mcp $upstream" ]]
    python3 - "$upstream" <<'PY'
import json
import subprocess
import sys

requests = [
    {"id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25", "capabilities": {},
        "clientInfo": {"name": "package-test", "version": "1"}}},
    {"method": "notifications/initialized"},
    {"id": 2, "method": "tools/list"},
    {"id": 3, "method": "tools/call", "params": {"name": "mergesync_status"}},
]
messages = "".join(json.dumps({"jsonrpc": "2.0", **r}) + "\n" for r in requests)
output = subprocess.check_output(["/usr/bin/mergesync-mcp"], input=messages, text=True, timeout=30)
hello, listing, status = [json.loads(line)["result"] for line in output.splitlines()]
if (hello["serverInfo"]["version"] != sys.argv[1]
        or {t["name"] for t in listing["tools"]} != {
            "mergesync_status", "mergesync_diff", "mergesync_history",
            "mergesync_revision", "mergesync_compare", "mergesync_saves"}
        or status["structuredContent"]["remote"] != "UP_TO_DATE"
        or status["structuredContent"]["revision"] != 2):
    sys.exit("Unexpected MCP response")
print("MCP version, read-only tools and status verified")
PY
fi
