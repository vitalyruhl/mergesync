#!/usr/bin/env bash
# Build a native .deb from a clean source tree, without modifying the host.
set -euo pipefail
umask 022
if (( EUID == 0 )) || ! { (( $# == 2 )) || [[ $# == 3 && $3 == --with-mcp ]]; }; then
    echo "Usage (as a regular user): bash build.sh SOURCE_DIRECTORY OUTPUT_DIRECTORY [--with-mcp]" >&2
    exit 2
fi

source_dir=$(realpath "$1")
mkdir -p "$2"
out=$(realpath "$2")
cd "$source_dir"
arch=$(dpkg --print-architecture)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export CARGO_TARGET_DIR="$work/target"
export RUSTFLAGS="--remap-path-prefix=$source_dir=/build/mergesync --remap-path-prefix=$work=/build/tmp --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/build/cargo"
args=(--bin mergesync --bin mergesync-approval)
if [[ ${3:-} == --with-mcp ]]; then
    args+=(--features mcp --bin mergesync-mcp)
fi
cargo build --locked --release "${args[@]}"
bin="$CARGO_TARGET_DIR/release"
version=$("$bin/mergesync" --version)
[[ $version =~ ^mergesync\ ([0-9]+\.[0-9]+\.[0-9]+)(-(dev|beta|rc)\.[0-9]+)?$ ]]
upstream=${version#mergesync }
# Debian sorts ~ before the release. Keep development builds before beta.
version=${upstream/-dev./~0dev.}
version="${version/-/\~}-1"
name="mergesync_${version}_${arch}.deb"
packages=("$name")
if [[ ${3:-} == --with-mcp ]]; then
    [[ $("$bin/mergesync-mcp" --version) == "mergesync-mcp $upstream" ]]
    packages+=("mergesync-mcp_${version}_${arch}.deb")
fi
for pkg in "${packages[@]}"; do
    if [[ -e "$out/$pkg" || -e "$out/$pkg.sha256" || -L "$out/$pkg" || -L "$out/$pkg.sha256" ]]; then
        echo "Use a fresh output directory for $pkg" >&2
        exit 1
    fi
done

root="$work/package"
doc="$root/usr/share/doc/mergesync"
install -Dm755 "$bin/mergesync" "$root/usr/bin/mergesync"
install -Dm755 "$bin/mergesync-approval" "$root/usr/lib/mergesync/mergesync-approval"
install -Dm644 LICENSE "$doc/copyright"
install -m644 README.md Versions.md contribution.md llms.txt "$doc/"
cp -r docs "$doc/"
install -Dm644 config/selection.json "$doc/config/selection.json"
install -Dm644 .github/CONTRIBUTING.md "$doc/.github/CONTRIBUTING.md"

# Include license texts for the dependencies in this target's build graph.
cargo tree --locked --edges normal,build --prefix none --format '{p}' > "$work/tree"
cargo metadata --locked --format-version 1 --filter-platform "$(rustc -vV | sed -n 's/^host: //p')" > "$work/metadata"
python3 - "$work" "$doc" <<'PY'
import json
import re
import shutil
import sys
from pathlib import Path

work, doc = map(Path, sys.argv[1:])
used = {tuple(line.split()[:2]) for line in (work / "tree").read_text().splitlines()}
for package in json.loads((work / "metadata").read_text())["packages"]:
    name, version = package["name"], package["version"]
    if not package["source"] or (name, f"v{version}") not in used:
        continue
    folder = Path(package["manifest_path"]).parent
    notices = [p for p in folder.iterdir() if p.is_file() and
               re.match(r"^(LICENSE|COPYING|NOTICE|COPYRIGHT|UNLICENSE)", p.name, re.I)]
    if not notices:
        sys.exit(f"Review missing license for {name} {version}")
    dest = doc / "licenses" / f"{name}-{version}"
    dest.mkdir(parents=True)
    for path in notices:
        shutil.copyfile(path, dest / path.name)
PY

# Resolve runtime libraries from both actual binaries on this distribution.
cd "$work"
mkdir debian "$root/DEBIAN"
printf 'Source: mergesync\n' > debian/control
libs=$(dpkg-shlibdeps -O "$root/usr/bin/mergesync" "$root/usr/lib/mergesync/mergesync-approval")
[[ $libs == shlibs:Depends=?* ]]
cat > "$root/DEBIAN/control" <<EOF
Package: mergesync
Version: $version
Architecture: $arch
Section: utils
Priority: optional
Maintainer: Vitaly Ruhl <66111567+vitalyruhl@users.noreply.github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: git, ${libs#shlibs:Depends=}
Suggests: sudo, acl
Homepage: https://github.com/vitalyruhl/mergesync
Description: Merge selected project files through a trusted shared folder
 MergeSync tracks revisions, combines independent edits and reports conflicts.
 Snapshots use signed or unsigned plaintext. Use only trusted storage.
EOF
dpkg-deb --root-owner-group --build "$root" "$out/$name"
if [[ ${3:-} == --with-mcp ]]; then
    server="$work/server"
    install -Dm755 "$bin/mergesync-mcp" "$server/usr/bin/mergesync-mcp"
    mkdir -p "$server/DEBIAN" "$server/usr/share/doc"
    ln -s mergesync "$server/usr/share/doc/mergesync-mcp"
    libs=$(dpkg-shlibdeps -O "$server/usr/bin/mergesync-mcp")
    [[ $libs == shlibs:Depends=?* ]]
    cat > "$server/DEBIAN/control" <<EOF
Package: mergesync-mcp
Version: $version
Architecture: $arch
Section: utils
Priority: optional
Maintainer: Vitaly Ruhl <66111567+vitalyruhl@users.noreply.github.com>
Installed-Size: $(du -sk "$server/usr" | cut -f1)
Depends: mergesync (= $version), ${libs#shlibs:Depends=}
Homepage: https://github.com/vitalyruhl/mergesync
Description: Optional MergeSync MCP stdio server
 Read status and changes for a configured project. Ordinary synchronization
 requires explicit authorization at launch. No service is registered.
EOF
    dpkg-deb --root-owner-group --build "$server" "$out/${packages[1]}"
fi
cd "$out"
for pkg in "${packages[@]}"; do
    sha256sum "$pkg" > "$pkg.sha256"
    sha256sum --check "$pkg.sha256"
done
