#!/usr/bin/env bash
# Run only on a disposable Linux CI runner with Docker and CIFS support.
set -euo pipefail
umask 077
scratch=$(mktemp -d)
name="ms-$(openssl rand -hex 8)"
server="$name-smb"
a="$name-a"
b="$name-b"
cleanup() {
    set +e
    docker rm -f "$a" "$b" "$server" >/dev/null 2>&1
    for side in a b; do
        if mountpoint -q "$scratch/$side"; then
            sudo umount "$scratch/$side" || sudo umount -l "$scratch/$side"
        fi
    done
    docker network rm "$name" >/dev/null 2>&1
    docker image rm "$name" >/dev/null 2>&1
    # Never recurse into an attached share, even if unmount failed.
    if ! mountpoint -q "$scratch/a" && ! mountpoint -q "$scratch/b"; then
        rm -rf -- "$scratch"
    fi
}
trap cleanup EXIT
mkdir "$scratch"/{a,b,build}
cp tests/storage/{Dockerfile,smb.conf,flow.py} target/release/{mergesync,mergesync-mcp,mergesync-approval} "$scratch/build/"
docker build -q -t "$name" "$scratch/build"
docker network create --internal "$name" >/dev/null
password=$(openssl rand -hex 24)
printf 'username=lab\npassword=%s\n' "$password" >"$scratch/credentials"
printf '%s\n%s\n' "$password" "$password" >"$scratch/password"
unset password
docker run -d --name "$server" --network "$name" -v "$scratch/password:/password:ro" \
    "$name" sh -ec 'smbpasswd -s -a lab < /password; exec smbd -F --no-process-group' >/dev/null
ip=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$server")
test -n "$ip"
ready() {
    for _ in {1..60}; do
        if (echo >/dev/tcp/"$ip"/445) 2>/dev/null; then return; fi
        sleep 0.5
    done
    echo "Samba did not start" >&2
    return 1
}
ready
for side in a b; do
    sudo mount -t cifs "//$ip/lab" "$scratch/$side" \
        -o "credentials=$scratch/credentials,vers=3.1.1,nosharesock,cache=none,actimeo=0,serverino,soft,echo_interval=2,nosuid,nodev,noexec,noperm"
    test "$(findmnt -n -o FSTYPE --target "$scratch/$side")" = cifs
    docker run -d --name "$name-$side" --network none --user lab -w /lab \
        -v "$scratch/$side:/share" "$name" sleep infinity >/dev/null
    docker exec "$name-$side" findmnt -n -o SOURCE,FSTYPE -T /share
    test "$(docker exec "$name-$side" findmnt -n -o FSTYPE -T /share)" = cifs
done
test "$(stat -c %d "$scratch/a")" != "$(stat -c %d "$scratch/b")"
phase() { docker exec "$1" python3 -IB /flow.py --container "$2"; }
phase "$a" publish
phase "$b" receive
phase "$a" move &
writer=$!
barrier() {
    for _ in {1..100}; do
        kill -0 "$writer" || { wait "$writer"; return 1; }
        if docker exec "$a" test -e "/lab/$1"; then return; fi
        sleep 0.3
    done
    echo "No $1 signal from client A" >&2
    return 1
}
barrier ready
docker stop -t 3 "$server" >/dev/null
if (echo >/dev/tcp/"$ip"/445) 2>/dev/null; then exit 1; fi
docker exec "$a" touch /lab/offline
barrier stopped
docker start "$server" >/dev/null
ready
docker exec "$a" touch /lab/online
wait "$writer"
phase "$b" switch
phase "$a" advance
phase "$b" conflict
phase "$a" recover
phase "$b" verify
docker exec "$a" cat hashes.json >"$scratch/expected"
docker exec "$b" cat hashes.json | cmp "$scratch/expected" -
echo "Verified independent restore over two SMB connections"
