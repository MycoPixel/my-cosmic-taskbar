#!/usr/bin/env bash
# Build (when the source tree is present) and install the COSMIC Taskbar applet
# into the current user's directories. No root required.
#
#     ./install.sh
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")"

BIN_NAME="cosmic-ext-applet-taskbar"
DESKTOP="com.cosmicext.Taskbar.desktop"
BIN_DIR="${HOME}/.local/bin"
APP_DIR="${HOME}/.local/share/applications"
MIN_GLIBC="2.43"

if [ -f Cargo.toml ] && [ -f Cargo.lock ] && command -v cargo >/dev/null 2>&1; then
    echo ">> Building release binary (the first build compiles libcosmic and can take a while)..."
    cargo build --release --locked
    BIN_SRC="target/release/${BIN_NAME}"
    FROM_SOURCE=true
else
    BIN_SRC="${BIN_NAME}"
    FROM_SOURCE=false
fi

if [ ! -x "$BIN_SRC" ]; then
    echo "'$BIN_SRC' is missing (or lost its executable bit)." >&2
    if [ "$FROM_SOURCE" = false ] && [ -f Cargo.toml ]; then
        echo "Install Rust (https://rustup.rs) to build from source, or run from a release package with a prebuilt binary." >&2
    fi
    exit 1
fi

if [ "$FROM_SOURCE" = false ]; then
    if [ "$(uname -m)" != "x86_64" ]; then
        echo "This prebuilt binary is for x86-64, but this machine is $(uname -m)." >&2
        echo "Build it from source instead: see README.md." >&2
        exit 1
    fi

    glibc="$(ldd --version 2>/dev/null | head -n1 | grep -oE '[0-9]+\.[0-9]+$' || true)"
    if [ -n "$glibc" ] && awk -v have="$glibc" -v need="$MIN_GLIBC" 'BEGIN { exit !(have + 0 < need + 0) }'; then
        echo "glibc $glibc is too old; this prebuilt binary needs $MIN_GLIBC or newer." >&2
        echo "Build it from source instead: see README.md." >&2
        exit 1
    fi
fi

# The binary needs libxkbcommon.so.0 at runtime (present on any Wayland desktop).
if ! ldconfig -p 2>/dev/null | grep 'libxkbcommon\.so\.0' >/dev/null; then
    echo "Warning: libxkbcommon.so.0 was not found; the applet will not start without it." >&2
fi

if ! command -v cosmic-panel >/dev/null 2>&1 && [ ! -d "${XDG_CONFIG_HOME:-$HOME/.config}/cosmic" ]; then
    echo "Note: no COSMIC session was detected. The applet only works inside COSMIC." >&2
fi

mkdir -p "$BIN_DIR" "$APP_DIR"
install -m755 "$BIN_SRC" "$BIN_DIR/$BIN_NAME"
echo "Installed binary  -> $BIN_DIR/$BIN_NAME"

# The panel runs Exec from the desktop file in its own environment, so point it
# at an absolute path rather than relying on PATH.
DESKTOP_SRC="$DESKTOP"
[ -f "data/$DESKTOP" ] && DESKTOP_SRC="data/$DESKTOP"
sed "s|^Exec=${BIN_NAME}|Exec=${BIN_DIR}/${BIN_NAME}|" "$DESKTOP_SRC" > "$APP_DIR/$DESKTOP"
echo "Installed desktop -> $APP_DIR/$DESKTOP"

command -v update-desktop-database >/dev/null 2>&1 &&
    update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true

cat <<EOF

Done. Now add it to a bar (or restart the panel if it was already added):
  kill "\$(pgrep -x cosmic-panel)"      # COSMIC respawns it with the new binary

Then, if it is not on a bar yet:
  Settings -> Desktop -> Panel (or Dock) -> Configure applets -> + Add -> "Taskbar"
Right-click any taskbar button (or the empty placeholder) for "Taskbar settings".

To uninstall: ./uninstall.sh
EOF
