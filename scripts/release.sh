#!/bin/sh
# Builds, packs and signs a release of the version in Cargo.toml:
#
#     scripts/release.sh win|lin|mac|all normal|important|manual|hidden [--backup | --unsigned] [unstable] [--force]
#     scripts/release.sh help
#
#     scripts/release.sh all normal       # everything, for a public release
#     scripts/release.sh win important    # only Windows
#     scripts/release.sh all normal unstable
#
# It runs on macOS, Linux and Windows (in Git Bash), and builds for all three
# from any of them:
#
#   win   Lyra.exe, for 64-bit Windows
#   lin   Lyra-<version>-linux-x64.tar.gz, for 64-bit Linux with glibc 2.28
#         or later (2018)
#   mac   Lyra-<version>.dmg and Lyra-<version>-macos.tar.gz, for Intel and
#         Apple Silicon. Away from a Mac there's no .dmg, as Finder lays it
#         out, and it needs SDKROOT (Apple's macOS SDK, which Apple licenses
#         for use on its own computers) and rcodesign.
#
# Everything ends up in target/release-upload/<version>/. Building one system
# keeps what's there for the others, as long as it was built from the same
# source, and signs it all together: a release has one manifest and one
# level, the last one given.
#
# Signing (examples/release.rs) asks for the passphrase of the release key in
# ~/.lyra-release/, or of the backup key with --backup. Without the key, or
# with --unsigned, the files are built but not signed, and Lyra won't offer
# them. `unstable` marks an unstable release, so Lyra shows it with the orange
# logo; it has to agree with flags.toml. The SHA-256 checksums of all the files
# are printed at the end.
#
# Before anything is built or deleted, it lists what was selected and asks for
# confirmation, twice if something isn't normal for a public release. With
# --force it still asks, but what a check finds is only a warning (`refuse`
# below).
set -eu

fail() {
    echo "release: $*" >&2
    exit 1
}

# For checks: like `fail`, but with --force it only says so and goes on.
force=""
refuse() {
    [ -n "$force" ] || fail "$*"
    echo "release: ignored because of --force: $*" >&2
}

help() {
    cat <<'END'
Lyra release script

Builds, packs and signs a release of the version in Cargo.toml.

Shows the selected options and flags, marked as normal or abnormal for a public
release, and asks for confirmation before it starts: twice if anything is
abnormal.

USAGE
  scripts/release.sh <system> <level> [option] [unstable] [--force]
  scripts/release.sh help

COMMANDS
  <system> <level>   Build the given system and sign the release at that level.
  help               Show this help. Also: -h, --help.

SYSTEMS
  win                Windows, 64-bit: Lyra.exe
  lin                Linux, 64-bit, glibc 2.28 or later:
                     Lyra-<version>-linux-x64.tar.gz
  mac                macOS, Intel and Apple Silicon: Lyra-<version>.dmg (only
                     when built on a Mac) and Lyra-<version>-macos.tar.gz
  all                All of the above.

LEVELS
  normal             Offered as usual and installed from inside Lyra.
  important          As normal, with a red banner and a reminder at each start.
  manual             Shown, but Lyra only opens the release page; the update is
                     installed by hand.
  hidden             Never offered.

UNSTABLE
  unstable           Mark the release as an unstable build. Lyra shows the update
                     with the orange logo instead of the blue one. Requires
                     `unstable = true` in flags.toml; without this word, the
                     flag must be false.

OPTIONS
  --backup           Sign with the backup key instead of the main key.
  --unsigned         Build without signing. Lyra does not offer unsigned
                     releases.
  --force            Skip all checks: each one that fails is printed as a
                     warning and the script goes on. Confirmation is still
                     required. A forced release may not install, or may be
                     refused by Lyra.

OUTPUT
  Files are written to target/release-upload/<version>/. Building one system
  keeps the files of the others if the source has not changed; otherwise the
  folder is emptied first. The script ends by listing every file in the folder
  with its SHA-256 checksum.

SIGNING
  The release keys are read from ~/.lyra-release/ (main.key or backup.key), and
  the passphrase is requested when signing. If the key is not there, the files
  are built but not signed.

REQUIREMENTS
  Runs on macOS, Linux and Windows (in Git Bash). Anything that is missing is
  reported before the build starts.

EXAMPLES
  scripts/release.sh all normal              Public release for all systems
  scripts/release.sh all normal unstable     The same, for an unstable build
  scripts/release.sh win important           Windows only, marked important
  scripts/release.sh all important --backup  Signed with the backup key
  scripts/release.sh lin normal --unsigned   Linux only, not signed
END
}

usage() {
    echo "usage: scripts/release.sh win|lin|mac|all normal|important|manual|hidden [--backup | --unsigned] [unstable] [--force]" >&2
    echo "       scripts/release.sh help" >&2
    exit 2
}

case "${1:-}" in
    help | -h | --help)
        help
        exit 0
        ;;
esac
[ $# -ge 2 ] && [ $# -le 5 ] || usage
requested=$1
case "$1" in
    win | lin | mac) systems=$1 ;;
    all) systems="win lin mac" ;;
    *) usage ;;
esac
level=$2
case "$level" in
    normal | important | manual | hidden) ;;
    *) usage ;;
esac
shift 2
key=main
no_key=""
option=""
unstable=""
for word in "$@"; do
    case "$word" in
        unstable)
            [ -z "$unstable" ] || usage
            unstable=unstable
            ;;
        --backup | --unsigned)
            [ -z "$option" ] || usage
            option=$word
            ;;
        --force)
            [ -z "$force" ] || usage
            force=--force
            ;;
        *) usage ;;
    esac
done
case "$option" in
    --backup) key=backup ;;
    --unsigned) key="" ;;
esac

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
out="target/release-upload/$version"
win_target=x86_64-pc-windows-gnu
lin_target=x86_64-unknown-linux-gnu
glibc=2.28

# The builds take their logo and icons from flags.toml, and the update is shown
# in the colour given here: they have to be the same.
if grep -q '^unstable = true' flags.toml; then
    [ -n "$unstable" ] || refuse "flags.toml has \`unstable = true\`: add \"unstable\" to the end of this command, or set the flag to false"
else
    [ -z "$unstable" ] || refuse "flags.toml has \`unstable = false\`: set it to true, or leave \"unstable\" out of this command"
fi

on_mac=""
[ "$(uname -s)" = Darwin ] && on_mac=1

# ---- what's needed, before anything is built ----

missing=""
need() { # command, how to get it
    command -v "$1" >/dev/null 2>&1 || missing="$missing
  $1: $2"
}
need_target() {
    printf '%s\n' "$installed" | grep -qx "$1" || missing="$missing
  the Rust target $1: rustup target add $1"
}
need_zig() {
    need "${CARGO_ZIGBUILD_ZIG_PATH:-zig}" "https://ziglang.org/download/"
    need cargo-zigbuild "cargo install --locked cargo-zigbuild"
}
command -v rustup >/dev/null 2>&1 || refuse "rustup is missing: https://rustup.rs"
installed=$(rustup target list --installed | tr -d '\r')
for system in $systems; do
    case "$system" in
        win)
            need_zig
            need_target "$win_target"
            ;;
        lin)
            need_zig
            need_target "$lin_target"
            ;;
        mac)
            need_target x86_64-apple-darwin
            need_target aarch64-apple-darwin
            if [ -z "$on_mac" ]; then
                need_zig
                need rcodesign "cargo install --locked apple-codesign"
                [ -d "${SDKROOT:-}/System/Library/Frameworks" ] || missing="$missing
  SDKROOT: set it to a macOS SDK (MacOSX.sdk). Apple licenses it for use on Apple computers, so mac is best built on one"
            fi
            ;;
    esac
done
# Linux and Git Bash have sha256sum, macOS has shasum
if command -v sha256sum >/dev/null 2>&1; then
    sha256=sha256sum
else
    sha256="shasum -a 256"
    need shasum "it comes with Perl; or install sha256sum, from GNU coreutils"
fi
[ -z "$missing" ] || refuse "to build this ($requested), first install:$(printf '%s\n' "$missing" | awk '!seen[$0]++')"

if [ -n "$key" ] && [ ! -f "$HOME/.lyra-release/$key.key" ]; then
    no_key=$key
    key=""
fi

# What the source looked like: the commit, and any changes since. Files built
# from something else can't be part of the same release.
source_id() {
    set -- src ui lang assets scripts build.rs flags.toml Cargo.toml Cargo.lock
    git rev-parse HEAD
    git diff --no-ext-diff --no-color --binary HEAD -- "$@" | git hash-object --stdin
    git ls-files --others --exclude-standard -- "$@" | git hash-object --stdin-paths
}
source=$(source_id)
stamp="target/release-upload/.$version.source"

# ---- what was selected, and whether that's right ----

# Values are marked as what a public release normally has, or not, where there
# is such a thing.
mark() { # value, the normal one, what to show if that's not the value itself
    if [ "$1" = "$2" ]; then echo "${3:-$1} (normal)"; else echo "${3:-$1} (abnormal)"; fi
}
names=""
for system in $systems; do
    case "$system" in
        win) name=Windows ;;
        lin) name=Linux ;;
        mac) name=macOS ;;
    esac
    names="$names${names:+, }$name"
done
case "$level" in
    normal) about="offered as usual" ;;
    important) about="red banner and a reminder at each start" ;;
    manual) about="installed by hand from the release page" ;;
    hidden) about="never offered" ;;
esac
about=$(mark "$level" normal "$level, $about")
flag() { # name; whether it's on
    grep -q "^$1 = true" flags.toml
}
if flag unstable; then type=unstable; else type=stable; fi
# only with --force
[ "$type" = "${unstable:-stable}" ] || type="$type, but released as ${unstable:-stable}"
type=$(mark "$type" stable)
if [ -n "$no_key" ]; then
    signing="not signed, as there is no $no_key key in ~/.lyra-release"
elif [ -z "$key" ]; then
    signing="not signed, --unsigned"
else
    signing="$key key"
fi
signing=$(mark "$signing" "main key")
if [ -n "$force" ]; then checks="warnings only, --force"; else checks=enforced; fi
checks=$(mark "$checks" enforced)
head=$(git rev-parse --short HEAD)
commit=$head
[ "$(source_id)" = "$(git rev-parse HEAD; git hash-object --stdin </dev/null; git hash-object --stdin-paths </dev/null)" ] ||
    commit="$head, with uncommitted changes"
commit=$(mark "$commit" "$head")
# as build.rs does it, with the same list
dirty=$(git status --porcelain -- src ui lang assets build.rs flags.toml Cargo.toml Cargo.lock)
if [ "$(cat "$stamp" 2>/dev/null)" = "$source" ]; then
    folder="kept; the selected systems are replaced"
elif [ -n "$(ls -A "$out" 2>/dev/null)" ]; then
    folder="emptied first, as the source has changed"
else
    folder="new folder"
fi

summary=$(
    echo "Lyra $version release"
    echo
    printf '  %-12s %s\n' \
        "Systems" "$names" \
        "Level" "$about" \
        "Build type" "$type" \
        "Signing" "$signing" \
        "Checks" "$checks" \
        "Commit" "$commit" \
        "Output" "$out" \
        "" "$folder"
    echo
    echo "Flags (flags.toml)"
    echo
    tr -d '\r' <flags.toml | awk -F ' *= *' '
        BEGIN { normal["updates"] = "true"; normal["auto_updates"] = "true"; normal["allow_prerelease"] = "true"; normal["unstable"] = "false"; normal["dev_options"] = "false"; normal["disable_dirty"] = "false"; normal["hardened"] = "true" }
        { sub(/ *#.*/, "") }
        !/^\[/ && NF {
            note = !($1 in normal) ? " (unknown) (abnormal)" : $2 == normal[$1] ? " (normal)" : " (abnormal)"
            printf "  %-16s %s%s\n", $1, $2, note
        }'
)
# a new flag needs a normal value above, or nobody would notice a wrong one
unknown=$(printf '%s\n' "$summary" | awk '/ \(unknown\) \(abnormal\)$/ { printf "%s%s", sep, $1; sep = ", " }')
[ -z "$unknown" ] || refuse "no normal value in scripts/release.sh for these flags in flags.toml: $unknown"
printf '\n%s\n\n' "$summary" >&2
if [ -n "$dirty" ]; then
    if flag disable_dirty; then
        echo "WARNING: The source has uncommitted changes, but this build will only say" >&2
        echo "$head, because of disable_dirty in flags.toml." >&2
    else
        echo "WARNING: The source has uncommitted changes. This build will be marked" >&2
        echo "$head-dirty. Commit the changes first to avoid this." >&2
    fi
    echo >&2
fi

confirm() { # question; returns only on yes
    while :; do
        printf '%s (y/n) ' "$1" >&2
        # from the terminal if stdin is something else that has nothing to say
        if ! read -r answer && ! { read -r answer </dev/tty; } 2>/dev/null; then
            echo >&2
            fail "not confirmed: there is no terminal to ask on; nothing was built"
        fi
        case "$answer" in
            y | Y | yes | Yes | YES) return ;;
            n | N | no | No | NO)
                echo "release: cancelled; nothing was built" >&2
                exit 1
                ;;
            *) echo "Please answer y or n." >&2 ;;
        esac
    done
}
confirm "Proceed with this release?"
abnormal=$(printf '%s\n' "$summary" | grep -c '(abnormal)$' || true)
if [ "$abnormal" -gt 0 ]; then
    if [ "$abnormal" = 1 ]; then what="1 value is"; else what="$abnormal values are"; fi
    confirm "$what abnormal for a public release. Are you sure?"
fi
echo >&2
[ "$(source_id)" = "$source" ] || refuse "the source changed after the options were shown; run this again"

# ---- the upload folder ----

mkdir -p "$out"
if [ "$(cat "$stamp" 2>/dev/null)" != "$source" ]; then
    rm -rf "$out"
    mkdir -p "$out"
    printf '%s\n' "$source" >"$stamp"
fi
# neither covers what's about to be built
rm -f "$out/lyra-update.json" "$out/lyra-update.json.sig"

# ---- building ----

# The compiler writes source paths into the binary (for panic messages), and
# they'd include this checkout's location and your home folder, so your user
# name. Rewrite them, as scripts/macos-dmg.sh does. Windows programs see
# other paths than Git Bash.
native() {
    if command -v cygpath >/dev/null 2>&1; then cygpath -w "$1"; else printf '%s' "$1"; fi
}
# separated by a character that can't be in a path, so spaces can
sep=$(printf '\037')
neutral="--remap-path-prefix=$(native "$HOME")=~"
neutral="$neutral$sep--remap-path-prefix=$(native "${CARGO_HOME:-$HOME/.cargo}")=cargo"
neutral="$neutral$sep--remap-path-prefix=$(native "$root")=."

cross_build() { # target, then more arguments
    CARGO_ENCODED_RUSTFLAGS="$neutral" cargo zigbuild --release --bin lyra --target "$@"
}

# The build's program is always at target/<target>/release/.
pack() {
    cargo run --quiet --example release -- pack "$@" $force >/dev/null
}

build_win() {
    cross_build "$win_target"
    pack win "target/$win_target/release/lyra.exe"
}

build_lin() {
    cross_build "$lin_target.$glibc"
    pack lin "target/$lin_target/release/lyra"
}

build_mac() {
    if [ -n "$on_mac" ]; then
        dmg=$(scripts/macos-dmg.sh $force | tail -n 1)
        cp "$dmg" "$out/"
        pack mac target/release/universal/Lyra.app
    else
        cross_build universal2-apple-darwin
        app=$(scripts/macos-bundle.sh target/universal2-apple-darwin/release/lyra)
        pack mac "$app"
    fi
}

for system in $systems; do
    echo "release: building Lyra $version ($system)" >&2
    "build_$system"
done
[ "$(source_id)" = "$source" ] || refuse "the source changed during the build; run this again"

# ---- signing, and what came of it ----

if [ -n "$key" ]; then
    option=""
    [ "$key" = backup ] && option=--backup
    # shellcheck disable=SC2086
    result=$(cargo run --quiet --example release -- sign "$level" $unstable $option $force)
else
    result="Not signed."
fi

echo
echo "$root/$out"
for file in "$out"/*; do
    size=$(wc -c <"$file")
    printf '  %-36s %s\n' "$(basename "$file")" "$(awk -v n="$size" 'BEGIN { if (n < 1048576) printf "%.1f KB", n / 1024; else printf "%.1f MB", n / 1048576 }')"
done
echo "$result"

# Laid out like sha256sum's own output, so it can be checked with -c. The files
# are read from stdin, as Git Bash would otherwise mark their names with a *.
echo
echo "SHA-256 checksums:"
for file in "$out"/*; do
    sum=$($sha256 <"$file")
    printf '%s  %s\n' "${sum%% *}" "$(basename "$file")"
done
