#!/usr/bin/env bash
# Remove the prebuilt COSMIC Taskbar applet from the current user's directories.
# Pass --purge to also delete its settings (~/.config/cosmic/com.cosmicext.Taskbar).
set -euo pipefail

BIN_NAME="cosmic-ext-applet-taskbar"
DESKTOP="com.cosmicext.Taskbar.desktop"
BIN_DIR="${HOME}/.local/bin"
APP_DIR="${HOME}/.local/share/applications"
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/cosmic/com.cosmicext.Taskbar"

purge=false
case "${1:-}" in
    --purge) purge=true ;;
    "") ;;
    *) echo "Usage: $0 [--purge]" >&2; exit 2 ;;
esac

rm -fv "$BIN_DIR/$BIN_NAME" "$APP_DIR/$DESKTOP"

if $purge; then
    rm -rfv "$CONFIG_DIR"
else
    echo "Settings kept in $CONFIG_DIR (pass --purge to remove them)."
fi

command -v update-desktop-database >/dev/null 2>&1 &&
    update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true

# A running applet keeps the old binary in memory until the panel restarts.
if pgrep -x cosmic-panel >/dev/null 2>&1; then
    cat <<EOF

Restart the panel so it stops spawning the applet:
  kill "\$(pgrep -x cosmic-panel)"

Then remove it from your bar in Settings -> Desktop -> Panel/Dock -> Configure applets.
EOF
fi
