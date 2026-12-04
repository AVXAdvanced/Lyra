#!/bin/sh
# Cargo's runner on macOS (see .cargo/config.toml): `cargo run`, and with it
# RustRover's Run button, starts Lyra from inside target/<profile>/Lyra.app,
# so macOS shows it as "Lyra" with its icon. Nothing is installed; the bundle
# is rebuilt next to the binary on every run.
#
# Cargo uses the runner for test binaries too; those run as they are.
set -eu

binary=$1
shift
if [ "$(basename "$binary")" != "lyra" ]; then
    exec "$binary" "$@"
fi
app=$("$(dirname "$0")/macos-bundle.sh" "$binary")
exec "$app/Contents/MacOS/lyra" "$@"
