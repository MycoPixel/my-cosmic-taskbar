# COSMIC Taskbar Applet

A **Windows-style taskbar** applet for the [COSMIC desktop](https://system76.com/cosmic).
Instead of grouping windows by application like the stock app list, it shows
**one labeled button per open window** — icon + title — so you can see and reach
every window at a glance.

> A taskbar with three open windows looks like:
> `[🖥 Fix taskbar wi…] [🦊 #19250 - Prot…] [💬 Karere]`
> — each an icon + ellipsized title; hover for the full title.

This is a fork of [DRStranglove/cosmic-ext-applet-taskbar](https://github.com/DRStranglove/cosmic-ext-applet-taskbar)
with user-configurable options (see [Settings](#settings)).

## Features

- **One button per window**, not one per app — no hidden windows behind a grouped
  icon (grouping is available as an option).
- **Icon + title label**, Windows 7+ style. Empty-title windows (e.g. RustDesk)
  fall back to the application name so every button is labeled.
- **Flexible clicks**: single click to focus/minimize, optional double-click
  maximize/restore or close, middle-click new window/close/minimize, and scroll
  wheel to cycle windows (Shift+scroll reorders buttons).
- **Pinned apps / launchers**: pin an app from its right-click menu or drag a
  `.desktop` file onto the taskbar. Pinned apps show a running indicator and
  absorb their open windows; clicking an idle pinned app launches it. Many
  pinned-app layout controls are available in settings.
- **Window previews**: the right-click menu shows a live thumbnail of the
  window, optional hover previews appear after a short delay, and grouped/pinned
  apps with several windows open a preview list.
- **Rich context menu**: new window/run, window list, minimize, maximize/restore,
  fullscreen, sticky, move to next workspace, minimize all, close all, close
  window, pin/unpin and Taskbar settings.
- **Configurable look**: label width/truncation/case/monospace, indicator styles,
  button shape, spacing and icon size, plus automatic icon-only fallback when
  labels would get too narrow.
- **Flexible ordering and grouping**: sort by creation, app name, window title or
  recent focus, keep the focused window first, group all apps or pinned apps
  only, and choose grouped-click behavior.
- **Uniform, elastic buttons** with adjustable ellipsis (`Long window titl…`):
  every button is the same width, and they shrink together as more windows open
  instead of the bar growing ragged.
- **Hover tooltip** shows the full, untruncated window title (or app name).
- **Overflow handling**: buttons shrink first, and once titles would get too short
  to read, the extra windows fold into a popup behind a chevron (`⌃`) button —
  nothing is ever dropped or pushed off the end of the panel.
- Right-click any button (or the placeholder icon when nothing is open) for its
  context menu, and for **Taskbar settings**.
  Works on any panel edge (labels on horizontal panels, icon-only on vertical).

## Settings

Open **Taskbar settings** from the bottom of any button's right-click menu (or by
right-clicking the placeholder icon when no windows are open). Options apply
immediately and are remembered across sessions:

**Appearance**

| Option | Choices | Default |
|---|---|---|
| Show labels | on / off | on |
| Hide labels automatically when space is tight | on / off | off |
| Label text | window title / app name / title + app | window title |
| Label width | compact / normal / wide | normal |
| Label truncation | end / start / middle | end |
| Tooltip shows app name | on / off | off |
| Uppercase labels | on / off | off |
| Monospace labels | on / off | off |
| Show running indicator | on / off | on |
| Indicator style | dot / underline / pill / off | dot |
| Neutral indicator color | on / off | off |
| Highlight focused window | on / off | on |
| Show window previews | on / off | on |
| Show previews on hover | on / off | off |
| Minimized windows | show / dim / hide | show |
| Icon size | small / normal / large | normal |
| Button shape | panel / square / rounded / pill | panel |
| Button spacing | compact / normal / spacious | normal |

**Behavior**

| Option | Choices | Default |
|---|---|---|
| Group windows by app | one button per app (all its windows behind it) | off (one button per window) |
| Group only pinned apps | on / off | off |
| Clicking a group | open window list / activate last window / cycle windows | open window list |
| Clicking the focused window | minimize / do nothing / cycle windows | minimize |
| Double click | maximize-restore / close window / disabled | disabled |
| Middle click | new window / close window / minimize | new window |
| Window order | opened order / app name / window title / recently focused | opened order |
| Move focused window to front | on / off | off |
| Scroll wheel cycles windows | on / off | on |
| Show windows from | everywhere / this workspace / this screen | everywhere |

Shift + scroll wheel over a running window reorders its button. Each window's
right-click menu also exposes fullscreen, sticky (all workspaces), move to next
workspace, minimize all, close all, minimize, maximize/restore and close window.

**Pinned apps**

Pin/unpin from any button's right-click menu, drag a `.desktop` file onto the
pinned area, or unpin a running pinned app to move its windows back to the
normal list. Pinned apps stay icon-only while idle and show their window (or
`App (n)` when grouped) once running.

| Option | Choices | Default |
|---|---|---|
| Show pinned apps | on / off | on |
| Pinned apps position | before windows / after windows | before windows |
| Pinned apps always icon-only | on / off | off |
| Reserve label space for pinned apps | on / off | on |
| Unpin an app when its last window closes | on / off | off |
| Only pinned apps and current workspace | on / off | off |
| Show pinned separator | on / off | on |

**Reset to defaults** restores every option above while keeping your pinned app
list.

Settings are stored as one RON file per field under
`~/.config/cosmic/com.cosmicext.Taskbar/v2/`, so they can also be edited by hand.
A configuration left behind by the unmodified applet (v1) is migrated on first run.

With labels switched off, buttons are icon-only and take as little room as they
do on vertical panels.

## Requirements

- COSMIC desktop (Pop!_OS 24.04 or another COSMIC distribution).
- A Rust toolchain (**1.93 or newer**) and build dependencies. The only native
  library needed is `libxkbcommon`, plus a C compiler and `pkg-config`:

  ```sh
  # Fedora / Ultramarine (rust is 1.98 or newer there, so no rustup is needed)
  sudo dnf install git gcc pkgconf-pkg-config rust cargo libxkbcommon-devel
  # Debian / Pop!_OS / Ubuntu
  sudo apt install git gcc pkg-config libxkbcommon-dev
  # Rust, if you don't have a new enough version
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```

## Build & install

### Prebuilt packages

Download the latest packages from
[GitHub Releases](https://github.com/MycoPixel/my-cosmic-taskbar/releases):

- **Pop!_OS / Ubuntu / Debian**
  ```sh
  sudo apt install ./cosmic-ext-applet-taskbar_1.3.1_amd64.deb
  ```
- **Fedora COSMIC Spin / RPM distributions**
  ```sh
  sudo dnf install ./cosmic-ext-applet-taskbar-1.3.1-1.x86_64.rpm
  ```
- **Any COSMIC distribution, user-local (no root)**
  ```sh
  tar xzf cosmic-ext-applet-taskbar-1.3.1-x86_64-linux.tar.gz
  cd cosmic-ext-applet-taskbar-1.3.1-x86_64-linux
  ./install.sh
  ```

The prebuilt binary is built on Ubuntu 24.04 (glibc 2.39) so it works on
Pop!_OS 24.04 and on newer-glibc distributions such as Fedora COSMIC Spin.

### From source

```sh
git clone https://github.com/MycoPixel/my-cosmic-taskbar.git
cd my-cosmic-taskbar
./install.sh
```

`install.sh` builds in release mode when the source tree and Cargo are present
(or installs the bundled prebuilt binary otherwise) and installs to your user
directories (no root needed):

- binary  → `~/.local/bin/cosmic-ext-applet-taskbar`
- desktop → `~/.local/share/applications/com.cosmicext.Taskbar.desktop`

The first build compiles libcosmic from source and takes ~10–15 minutes.

**Upgrading?** The panel keeps running the old binary until it is restarted:

```sh
kill "$(pgrep -x cosmic-panel)"   # cosmic-session respawns it immediately
```

## Add it to your panel

1. **Settings → Desktop → Panel** (or **Dock**) → **Configure applets**.
2. **＋ Add applet → Taskbar**.
3. Drag it where you want, and **remove the stock "App Tray"** from the same bar
   so you don't see grouped icons *and* per-window buttons at once.

If "Taskbar" doesn't appear in the picker right away, close and reopen Settings.

## Uninstall

```sh
./uninstall.sh
```

Then remove it from the bar in Settings. To drop the settings as well, delete
`~/.config/cosmic/com.cosmicext.Taskbar/`.

## Notes & caveats

- **libcosmic's API is unstable.** The dependency revisions in `Cargo.toml` are
  pinned to what this was built against. A future COSMIC update may require
  bumping those revs and fixing minor fallout — PRs welcome.
- Applets can't run standalone; launching the binary directly just prints a
  Wayland "Bad file descriptor" error. That's expected — it must be hosted by the
  COSMIC panel.
- System-tray icons (RustDesk, chat apps, etc.) are separate from the taskbar and
  live in the panel's status area; this applet doesn't manage them.
- Grouped buttons are labelled `Application (n)`; clicking one with several
  windows opens their list, and middle-click (set to close) closes the focused
  one.

## Changes from the original applet

- **1.3.0**: configurable click/double-click/middle-click/scroll actions, hover
  previews, window sorting and move-to-front, minimized-window display modes,
  indicator styles, button shape/spacing/icon scale, auto icon-only fallback,
  label ellipsis/case/monospace/tooltip options, pinned-app controls, extra
  window actions (fullscreen, sticky, move workspace, minimize/close all), and
  grouped-click behavior.
- **1.2.0**: expanded settings popup (appearance, behavior, pinned apps),
  pinned apps that absorb their windows and act as launchers, window previews in
  the context menu, minimize/maximize/restore/close-window actions, config
  migrations that keep existing settings when new fields are added.
- **1.1.0**: settings popup with labels/content/grouping/middle-click/filter
  options (config version 2, migrated from v1).
- "Quit" in the context menu now closes *that button's* window. Previously it
  matched by application, so quitting the second window of an app closed the
  first. "Quit All" closes every window of the application.
- Labels can be hidden; icon-only buttons then use the panel space that labels
  would have taken (on vertical panels too).

## Credits & license

This is a fork of [DRStranglove/cosmic-ext-applet-taskbar](https://github.com/DRStranglove/cosmic-ext-applet-taskbar),
itself a fork of the **App List** applet from
[pop-os/cosmic-applets](https://github.com/pop-os/cosmic-applets), reworked to
render per-window buttons. Huge thanks to System76 and the COSMIC contributors.

Licensed under **GPL-3.0-only**, same as the upstream applet. See [LICENSE](LICENSE).
