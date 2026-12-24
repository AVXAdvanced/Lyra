#!/bin/sh
# Installs Lyra for the current user, with an entry in the applications menu.
# No administrator rights needed. Part of the Linux download; run it from the
# unpacked folder:
#
#     ./install.sh               # installs, or replaces an older version
#     ./install.sh --uninstall   # removes it again; your settings stay
#
# Lyra also runs without this, from wherever it was unpacked. Either way it
# updates itself in place, so its folder has to stay writable for you.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
data=${XDG_DATA_HOME:-$HOME/.local/share}
id=io.github.avxadvanced.lyra
program="$HOME/.local/bin/lyra"
entry="$data/applications/$id.desktop"
icon="$data/icons/hicolor/scalable/apps/$id.svg"

refresh() {
    update-desktop-database "$data/applications" >/dev/null 2>&1 || true
    gtk-update-icon-cache -q -t "$data/icons/hicolor" >/dev/null 2>&1 || true
}

case "${1:-}" in
    "") ;;
    --uninstall)
        rm -f "$program" "$entry" "$icon"
        refresh
        echo "Lyra was removed."
        exit 0
        ;;
    *)
        echo "usage: ./install.sh [--uninstall]" >&2
        exit 2
        ;;
esac

mkdir -p "$(dirname "$program")" "$(dirname "$entry")" "$(dirname "$icon")"
# next to it first, then renamed: a Lyra that's running keeps its own file
cp "$here/lyra" "$program.new"
chmod 755 "$program.new"
mv -f "$program.new" "$program"
cp "$here/lyra.svg" "$icon"
# menus don't always look in ~/.local/bin, so the entry has the full path;
# quoted, as it may have spaces in it
quoted=$(printf '%s' "$program" | sed 's/[\\"`$]/\\&/g; s/%/%%/g')
while IFS= read -r line; do
    case "$line" in
        Exec=*) printf 'Exec="%s"\n' "$quoted" ;;
        *) printf '%s\n' "$line" ;;
    esac
done <"$here/lyra.desktop" >"$entry"
refresh
echo "Lyra was installed as $program and is in the applications menu."
