#!/bin/sh
# Builds Llamp and installs it for you alone, without needing root.
#   ./install.sh              install or update
#   ./install.sh --uninstall  remove it again
set -eu
cd "$(dirname "$0")"

data="${XDG_DATA_HOME:-$HOME/.local/share}"
program="$HOME/.local/bin/llamp"
entry="$data/applications/llamp.desktop"
icon="$data/icons/hicolor/scalable/apps/llamp.svg"

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$program" "$entry" "$icon"
    echo "Llamp is removed. Your playlist and settings are still in"
    echo "${XDG_STATE_HOME:-$HOME/.local/state}/llamp"
    echo "and your play counts, ratings and smart playlists in"
    echo "$data/llamp"
    exit
fi

cargo build --release --locked
built="${CARGO_TARGET_DIR:-target}/release/llamp"
mkdir -p "$(dirname "$program")" "$(dirname "$entry")" "$(dirname "$icon")"
# "install" replaces the file, so this works while Llamp is running.
install -m 755 "$built" "$program"
install -m 644 desktop/llamp.svg "$icon"
# With the full path, the menu entry works whatever your PATH is.
sed "s|^Exec=llamp|Exec=\"$program\"|" desktop/llamp.desktop > "$entry"

echo "Installed. Start Llamp from your application menu, or with: llamp"
case ":$PATH:" in
    *":$HOME/.local/bin:"*) ;;
    *) echo "Note: $HOME/.local/bin is not in your PATH, so use $program" ;;
esac
