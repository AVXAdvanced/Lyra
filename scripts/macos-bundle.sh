#!/bin/sh
# Wraps a built Lyra binary in a macOS app bundle, next to the binary:
#
#     cargo build --release
#     scripts/macos-bundle.sh target/release/lyra    # -> target/release/Lyra.app
#
# The code is the same on every platform; the bundle only gives macOS the
# app's name ("Lyra" instead of the binary's "lyra"), version and icon.
#
# The icon is assets/lyra_mac.png, rendered from assets/lyra_mac.svg. After
# changing the SVG, render it again:
#
#     cargo run --example render_icon -- assets/lyra_mac.svg assets/lyra_mac.png
#
# and copy the Lyra.icns this makes from it, in Contents/Resources, to
# assets/lyra_mac.icns: only a Mac can make one, so other systems use that.
# With `unstable = true` in flags.toml it's lyra_mac_unstable instead, in the same way.
#
# With `hardened = true` in flags.toml the app is signed with macOS's hardened
# runtime, which keeps other programs from loading code into Lyra or debugging
# it. Turn it off to attach a debugger to the app.
#
# Prints the path of the bundle.
set -eu

binary=${1:?usage: macos-bundle.sh path/to/lyra}
root=$(cd "$(dirname "$0")/.." && pwd)
app="$(dirname "$binary")/Lyra.app"
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml" | head -n 1)

mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
# a copy, not a link: cargo replaces the binary on every build
cp -p "$binary" "$app/Contents/MacOS/lyra"

icon_entry=""
icon=lyra_mac
if grep -q '^unstable = true' "$root/flags.toml"; then
    icon=lyra_mac_unstable
fi
png="$root/assets/$icon.png"
svg="$root/assets/$icon.svg"
if [ -f "$svg" ] && [ "$svg" -nt "$png" ]; then
    echo "macos-bundle: assets/$icon.svg is newer than its PNG; render it again (see the top of this script)" >&2
fi
icns="$app/Contents/Resources/Lyra.icns"
if [ -f "$png" ] && ! command -v iconutil >/dev/null 2>&1; then
    # not on a Mac (scripts/release.sh): the copy made on one, see below
    cp "$root/assets/$icon.icns" "$icns"
    icon_entry="<key>CFBundleIconFile</key><string>Lyra</string>"
elif [ -f "$png" ]; then
    # only remade when the PNG changes, or it was made from the other one
    made_from="$(dirname "$binary")/.lyra-icon"
    if [ ! -f "$icns" ] || [ "$png" -nt "$icns" ] || [ "$(cat "$made_from" 2>/dev/null)" != "$icon" ]; then
        set_dir=$(mktemp -d)/Lyra.iconset
        mkdir -p "$set_dir"
        for size in 16 32 128 256 512; do
            sips -z $size $size "$png" --out "$set_dir/icon_${size}x${size}.png" >/dev/null
            sips -z $((size * 2)) $((size * 2)) "$png" --out "$set_dir/icon_${size}x${size}@2x.png" >/dev/null
        done
        iconutil -c icns "$set_dir" -o "$icns"
        rm -rf "$(dirname "$set_dir")"
        printf '%s\n' "$icon" >"$made_from"
        icon_changed=1
    fi
    icon_entry="<key>CFBundleIconFile</key><string>Lyra</string>"
else
    rm -f "$icns"
fi

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Lyra</string>
    <key>CFBundleDisplayName</key><string>Lyra</string>
    <key>CFBundleExecutable</key><string>lyra</string>
    <key>CFBundleIdentifier</key><string>io.github.avxadvanced.lyra</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
    $icon_entry
</dict>
</plist>
EOF

# Seal the bundle with an ad-hoc signature so macOS sees one consistent app.
if grep -q '^hardened = true' "$root/flags.toml"; then
    if command -v codesign >/dev/null 2>&1; then
        codesign --force --options runtime --sign - "$app" >&2
    else
        rcodesign sign --code-signature-flags runtime "$app" >&2
    fi || {
        echo "macos-bundle: couldn't sign $app with the hardened runtime" >&2
        exit 1
    }
elif command -v codesign >/dev/null 2>&1; then
    codesign --force --sign - "$app" >/dev/null 2>&1 || true
else
    rcodesign sign "$app" >/dev/null 2>&1 || {
        echo "macos-bundle: rcodesign couldn't sign $app; Apple Silicon Macs won't run it" >&2
        exit 1
    }
fi

# macOS caches app icons and doesn't notice a new one in place: mark the
# bundle as changed and register it again, so Finder and the Dock reload it.
if [ "${icon_changed:-0}" = 1 ]; then
    touch "$app"
    /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app" >/dev/null 2>&1 || true
fi

echo "$app"
