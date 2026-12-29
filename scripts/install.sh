#!/bin/sh
# Installs an rpsh release binary into ${PREFIX:-$HOME/.local}/bin.
# Usage: sh install.sh [TAG]    (default: the newest release)
set -eu

repo=hjosugi/rpsh
version=${1:-}

case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
    Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-gnu ;;
    Darwin-arm64) target=aarch64-apple-darwin ;;
    *)
        echo "no release binary for $(uname -s) $(uname -m); build from source" >&2
        exit 1
        ;;
esac

# Alpha releases are prereleases, which /releases/latest leaves out, and the
# list is not in publication order, so pick the latest publication date.
if [ -z "$version" ]; then
    version=$(curl -fsSL "https://api.github.com/repos/$repo/releases?per_page=100" |
        tr ',' '\n' |
        awk -F'"' '$2 == "tag_name" { tag = $4 } $2 == "published_at" { print $4, tag }' |
        sort | tail -n 1 | cut -d' ' -f2)
fi
[ -n "$version" ] || { echo "could not find a release" >&2; exit 1; }

name="rpsh-$version-$target"
url="https://github.com/$repo/releases/download/$version/$name.tar.gz"
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT

curl -fsSL -o "$dir/$name.tar.gz" "$url"
curl -fsSL -o "$dir/$name.tar.gz.sha256" "$url.sha256"
(
    cd "$dir"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum -c "$name.tar.gz.sha256"
    else
        shasum -a 256 -c "$name.tar.gz.sha256"
    fi
)
tar -xzf "$dir/$name.tar.gz" -C "$dir"

bin="${PREFIX:-$HOME/.local}/bin"
mkdir -p "$bin"
install -m 755 "$dir/$name/rpsh" "$bin/rpsh"
echo "installed $version to $bin/rpsh"
