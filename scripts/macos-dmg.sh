#!/bin/sh
# Builds a disk image for installing Lyra on macOS: Lyra.app next to a
# shortcut to Applications, on a background that says to drag one onto the
# other.
#
#     scripts/macos-dmg.sh        # -> target/release/Lyra-<version>.dmg
#
# With --force, what its checks find is only a warning.
#
# Builds the release app first, as a universal binary that runs natively on
# both Intel and Apple Silicon Macs. That needs both Rust targets, once:
#
#     rustup target add x86_64-apple-darwin aarch64-apple-darwin
#
# Needs Finder to lay out the window: the first time, macOS asks whether your
# terminal may control Finder.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
dmg="target/release/Lyra-$version.dmg"
volume="Lyra"
force=${1:-}

refuse() {
    if [ "$force" != --force ]; then
        echo "macos-dmg: $*" >&2
        exit 1
    fi
    echo "macos-dmg: ignored because of --force: $*" >&2
}

# Finder finds the disk by name to lay it out, so another disk called Lyra
# (an earlier image, still open) would get the layout instead.
if [ -e "/Volumes/$volume" ]; then
    refuse "a disk named $volume is open; eject it first (hdiutil detach \"/Volumes/$volume\")"
fi

# one build per architecture, joined into one binary
targets="x86_64-apple-darwin aarch64-apple-darwin"
installed=$(rustup target list --installed)
for target in $targets; do
    if ! printf '%s\n' "$installed" | grep -qx "$target"; then
        refuse "the Rust target $target is missing; run: rustup target add $target"
    fi
done
# The compiler writes source paths into the binary (for panic messages), and
# they'd include this checkout's location and your home folder, so your user
# name. Rewrite them to neutral ones: ~/.cargo/registry/… becomes
# cargo/registry/…, and this checkout ".".
RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$root=. --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo --remap-path-prefix=$HOME=~"
export RUSTFLAGS
slices=""
for target in $targets; do
    cargo build --release --target "$target"
    slices="$slices target/$target/release/lyra"
done
mkdir -p target/release/universal
# shellcheck disable=SC2086
lipo -create $slices -output target/release/universal/lyra
app=$(scripts/macos-bundle.sh target/release/universal/lyra)

work=$(mktemp -d)
trap 'hdiutil detach "$work/mnt" -quiet -force 2>/dev/null || true; rm -rf "$work"' EXIT

# contents: the app, a shortcut to Applications and the hidden background
stage="$work/stage"
mkdir -p "$stage/.background"
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
# The background is drawn by scripts/dmg-background.swift into assets/; run
# it again after changing that script.
bg=assets/dmg_background.png
bg2=assets/dmg_background@2x.png
if [ ! -f "$bg" ] || [ ! -f "$bg2" ]; then
    swift scripts/dmg-background.swift
elif [ scripts/dmg-background.swift -nt "$bg" ]; then
    echo "macos-dmg: scripts/dmg-background.swift is newer than $bg; run it again to update the background" >&2
fi
# one TIFF holding both sizes, so Retina screens get the sharp one
tiffutil -cathidpicheck "$bg" "$bg2" -out "$stage/.background/background.tiff" >/dev/null 2>&1
# the disk's own icon in Finder's sidebar and on the desktop
icns="$app/Contents/Resources/Lyra.icns"
if [ -f "$icns" ]; then
    cp "$icns" "$stage/.VolumeIcon.icns"
fi

# a writable image to arrange, converted to a compressed read-only one at the end
hdiutil create -quiet -srcfolder "$stage" -volname "$volume" -fs HFS+ -format UDRW -ov "$work/rw.dmg"
mkdir "$work/mnt"
hdiutil attach -quiet -readwrite -noverify -noautoopen -mountpoint "$work/mnt" "$work/rw.dmg"
if [ -f "$work/mnt/.VolumeIcon.icns" ]; then
    SetFile -a C "$work/mnt" 2>/dev/null || true
fi

# Finder saves the window's look in the image: size, icon view without
# toolbars, background, and where the two icons sit (these positions match
# scripts/dmg-background.swift).
osascript <<EOF
tell application "Finder"
    set d to POSIX file "$work/mnt" as alias
    open d
    set w to container window of d
    set current view of w to icon view
    set toolbar visible of w to false
    set statusbar visible of w to false
    set sidebar width of w to 0
    set bounds of w to {200, 120, 860, 548}
    set o to icon view options of w
    set arrangement of o to not arranged
    set icon size of o to 112
    set text size of o to 13
    set background picture of o to file ".background:background.tiff" of d
    set position of item "Lyra.app" of d to {170, 190}
    set position of item "Applications" of d to {490, 190}
    update d without registering applications
    delay 1
    close w
end tell
EOF

sync
hdiutil detach -quiet "$work/mnt"
rm -f "$dmg"
hdiutil convert -quiet "$work/rw.dmg" -format UDZO -imagekey zlib-level=9 -o "$dmg"
echo "$dmg"
