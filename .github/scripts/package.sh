#!/usr/bin/env bash
# Build the release tarball, .deb, .rpm and SHA256SUMS from target/release.
# Run on Ubuntu 24.04 (glibc 2.39) so the resulting binary also runs on
# Pop!_OS 24.04 and on newer-glibc distributions such as Fedora COSMIC.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

VERSION="${VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)}"
BIN_NAME="cosmic-ext-applet-taskbar"
ARCH="x86_64"
BINARY="$ROOT/target/release/$BIN_NAME"
DIST="$ROOT/dist"

if [[ ! -x "$BINARY" ]]; then
    echo "Missing release binary: $BINARY" >&2
    exit 1
fi

rm -rf "$DIST"
mkdir -p "$DIST"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# ---- Generic tarball -------------------------------------------------------
TAR_DIR="$WORK/${BIN_NAME}-${VERSION}-x86_64-linux"
mkdir -p "$TAR_DIR"
install -m755 "$BINARY" "$TAR_DIR/$BIN_NAME"
install -m644 "$ROOT/com.cosmicext.Taskbar.desktop" "$TAR_DIR/"
install -m755 "$ROOT/install.sh" "$ROOT/uninstall.sh" "$TAR_DIR/"
install -m644 "$ROOT/README.md" "$ROOT/LICENSE" "$TAR_DIR/"
tar --sort=name --owner=0 --group=0 --numeric-owner \
    -czf "$DIST/${BIN_NAME}-${VERSION}-x86_64-linux.tar.gz" \
    -C "$WORK" "$(basename "$TAR_DIR")"

# ---- Debian package --------------------------------------------------------
DEB_ROOT="$WORK/deb-root"
mkdir -p \
    "$DEB_ROOT/DEBIAN" \
    "$DEB_ROOT/usr/bin" \
    "$DEB_ROOT/usr/share/applications" \
    "$DEB_ROOT/usr/share/icons/hicolor/scalable/apps" \
    "$DEB_ROOT/usr/share/doc/${BIN_NAME}"
install -m755 "$BINARY" "$DEB_ROOT/usr/bin/$BIN_NAME"
install -m644 "$ROOT/com.cosmicext.Taskbar.desktop" \
    "$DEB_ROOT/usr/share/applications/com.cosmicext.Taskbar.desktop"
install -m644 "$ROOT/data/icons/scalable/apps/com.system76.CosmicAppList.svg" \
    "$DEB_ROOT/usr/share/icons/hicolor/scalable/apps/com.system76.CosmicAppList.svg"
install -m644 "$ROOT/README.md" "$ROOT/LICENSE" \
    "$DEB_ROOT/usr/share/doc/${BIN_NAME}/"
cp "$ROOT/LICENSE" "$DEB_ROOT/usr/share/doc/${BIN_NAME}/copyright"
cat > "$DEB_ROOT/DEBIAN/control" <<CONTROL
Package: ${BIN_NAME}
Version: ${VERSION}
Architecture: amd64
Maintainer: MycoPixel <lobitoo@gmail.com>
Installed-Size: $(du -sk "$DEB_ROOT/usr" | cut -f1)
Depends: libc6 (>= 2.39), libgcc-s1, libxkbcommon0
Recommends: cosmic-panel
Section: utils
Priority: optional
Description: Windows-style taskbar applet for the COSMIC desktop
 Shows one labeled button per open window with configurable click actions,
 hover previews, pinned apps, ordering, indicators, and appearance options.
CONTROL
dpkg-deb --build --root-owner-group "$DEB_ROOT" \
    "$DIST/${BIN_NAME}_${VERSION}_amd64.deb" >/dev/null

# ---- RPM package -----------------------------------------------------------
RPM_TOP="$WORK/rpmbuild"
mkdir -p "$RPM_TOP"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}
SPEC="$RPM_TOP/SPECS/${BIN_NAME}.spec"
cat > "$SPEC" <<SPECFILE
%global debug_package %{nil}
%global __brp_check_rpaths %{nil}
%global __os_install_post %{nil}

Name:           ${BIN_NAME}
Version:        ${VERSION}
Release:        1
Summary:        Windows-style taskbar applet for the COSMIC desktop
License:        GPL-3.0-only
URL:            https://github.com/MycoPixel/my-cosmic-taskbar
BuildArch:      ${ARCH}
Requires:       glibc >= 2.39, libgcc, libxkbcommon
AutoReqProv:    no

%description
Shows one labeled button per open window with configurable click actions,
hover previews, pinned apps, ordering, indicators, and appearance options.

%install
install -Dm755 "${BINARY}" "%{buildroot}%{_bindir}/${BIN_NAME}"
install -Dm644 "${ROOT}/com.cosmicext.Taskbar.desktop" "%{buildroot}%{_datadir}/applications/com.cosmicext.Taskbar.desktop"
install -Dm644 "${ROOT}/data/icons/scalable/apps/com.system76.CosmicAppList.svg" "%{buildroot}%{_datadir}/icons/hicolor/scalable/apps/com.system76.CosmicAppList.svg"
install -Dm644 "${ROOT}/README.md" "%{buildroot}%{_docdir}/${BIN_NAME}/README.md"
install -Dm644 "${ROOT}/LICENSE" "%{buildroot}%{_docdir}/${BIN_NAME}/LICENSE"

%files
%{_bindir}/${BIN_NAME}
%{_datadir}/applications/com.cosmicext.Taskbar.desktop
%{_datadir}/icons/hicolor/scalable/apps/com.system76.CosmicAppList.svg
%{_docdir}/${BIN_NAME}/README.md
%{_docdir}/${BIN_NAME}/LICENSE
SPECFILE
rpmbuild -bb --define "_topdir $RPM_TOP" "$SPEC" >/dev/null
install -m644 "$RPM_TOP/RPMS/${ARCH}/${BIN_NAME}-${VERSION}-1.${ARCH}.rpm" "$DIST/"

# ---- Checksums -------------------------------------------------------------
(
    cd "$DIST"
    sha256sum "${BIN_NAME}-${VERSION}-x86_64-linux.tar.gz" \
        "${BIN_NAME}_${VERSION}_amd64.deb" \
        "${BIN_NAME}-${VERSION}-1.${ARCH}.rpm" > SHA256SUMS
)
ls -lh "$DIST"
cat "$DIST/SHA256SUMS"
