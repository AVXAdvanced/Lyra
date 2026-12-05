#!/bin/sh
# Builds, packs and signs a release of the version in Cargo.toml, ready to
# upload to GitHub:
#
#     scripts/release.sh normal|important|manual|hidden [--backup]
#
# 1. scripts/macos-dmg.sh: the universal app and the disk image.
# 2. examples/release.rs pack: the app as the .tar.gz Lyra updates itself from.
# 3. examples/release.rs sign: the manifest (version, level, file checksums),
#    signed with the main release key, or the backup key with --backup. This
#    asks for the key's passphrase.
#
# Everything to upload ends up in target/release-upload/<version>/. The keys
# are in ~/.lyra-release/ (made once with `cargo run --example release --
# keygen`) and are never read by anything but step 3.
set -eu

level=${1:-}
case "$level" in
    normal | important | manual | hidden) ;;
    *)
        echo "usage: scripts/release.sh normal|important|manual|hidden [--backup]" >&2
        exit 2
        ;;
esac
backup=${2:-}
if [ -n "$backup" ] && [ "$backup" != "--backup" ]; then
    echo "release: the second argument can only be --backup" >&2
    exit 2
fi

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
out="target/release-upload/$version"

if [ ! -f "$HOME/.lyra-release/main.key" ] && [ -z "$backup" ]; then
    echo "release: no release key in ~/.lyra-release; make them once with: cargo run --example release -- keygen" >&2
    exit 1
fi

rm -rf "$out"
mkdir -p "$out"
dmg=$(scripts/macos-dmg.sh | tail -n 1)
cp "$dmg" "$out/"
cargo run --quiet --example release -- pack
# shellcheck disable=SC2086
cargo run --quiet --example release -- sign "$level" $backup

echo
echo "Next: create the GitHub release tagged $version, upload every file in"
echo "$out, publish it, then check it with:"
echo "    cargo run --example release -- check"
