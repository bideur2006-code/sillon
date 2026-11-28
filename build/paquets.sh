#!/usr/bin/env bash
# Fabrique les paquets dans paquets/ : Debian (.deb), Fedora (.rpm) et Windows (.exe).
# Tout se passe dans le conteneur de compilation ; seul podman est nécessaire.
#   podman build -t sillon-build -f build/Containerfile build
#   build/paquets.sh
set -euo pipefail
cd "$(dirname "$0")/.."
if [ "${1:-}" != "--dans-le-conteneur" ]; then
  exec podman run --rm --security-opt label=disable -v "$PWD":/src -w /src \
    -v sillon-cargo:/usr/local/cargo/registry sillon-build build/paquets.sh --dans-le-conteneur
fi

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cargo build --release --locked
cargo build --release --locked --target x86_64-pc-windows-gnu

mkdir -p paquets
rm -f -- paquets/sillon* paquets/Sillon* paquets/SHA256SUMS.txt
TOP=$(mktemp -d)
D="$TOP/data"
install -Dm755 target/release/sillon "$D/usr/bin/sillon"
install -Dm644 assets/logo.png "$D/usr/share/icons/hicolor/512x512/apps/sillon.png"
install -Dm644 assets/logo.svg "$D/usr/share/icons/hicolor/scalable/apps/sillon.svg"
install -Dm644 LICENSE "$D/usr/share/doc/sillon/copyright"
install -Dm644 LICENCES-TIERCES.md "$D/usr/share/doc/sillon/LICENCES-TIERCES.md"
mkdir -p "$D/usr/share/applications"
cat > "$D/usr/share/applications/sillon.desktop" <<DESK
[Desktop Entry]
Name=Sillon
Comment=Découpe de vinyles et tags audio
Keywords=vinyle;vinyl;platine;mp3;découpe;tags;flac;
Exec=sillon %F
Icon=sillon
Terminal=false
Type=Application
Categories=AudioVideo;Audio;
StartupWMClass=sillon
DESK

# ---------- Debian, Ubuntu, Mint ----------
mkdir "$TOP/control"
cat > "$TOP/control/control" <<CONTROL
Package: sillon
Version: $VERSION-1
Architecture: amd64
Maintainer: Sillon <https://github.com/bideur2006-code/sillon>
Installed-Size: $(du -sk "$D" | cut -f1)
Depends: libc6 (>= 2.36), libasound2t64 | libasound2, libxkbcommon0, libxkbcommon-x11-0, libegl1, libgl1, libwayland-client0, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxrandr2, xdg-utils
Recommends: xdg-desktop-portal, xdg-desktop-portal-gtk | xdg-desktop-portal-kde
Section: sound
Priority: optional
Homepage: https://github.com/bideur2006-code/sillon
Description: Découpe de vinyles et métadonnées audio
 Découpe l'enregistrement MP3 d'un vinyle en pistes nommées et remet les bonnes
 métadonnées dans les fichiers audio. Réalisé en vibe coding avec Claude Code.
CONTROL
tarball() { tar --owner=0 --group=0 --numeric-owner --sort=name -C "$1" -cJf "$2" .; }
tarball "$TOP/control" "$TOP/control.tar.xz"
tarball "$D" "$TOP/data.tar.xz"
echo 2.0 > "$TOP/debian-binary"
# l'ordre des trois éléments est imposé par le format .deb
(cd "$TOP" && ar rc "/src/paquets/sillon_${VERSION}-1_amd64.deb" debian-binary control.tar.xz data.tar.xz)

# ---------- Fedora ----------
mkdir -p "$TOP/rpm"
cat > "$TOP/sillon.spec" <<SPEC
Name:           sillon
Version:        $VERSION
Release:        1
Summary:        Découpe de vinyles et métadonnées audio
License:        MIT
URL:            https://github.com/bideur2006-code/sillon
AutoReqProv:    no
Requires:       alsa-lib, libxkbcommon, libxkbcommon-x11, libglvnd-egl, libglvnd-glx, libwayland-client, libX11, libXcursor, libXi, libXrandr, xdg-utils
Recommends:     xdg-desktop-portal

%description
Découpe l'enregistrement MP3 d'un vinyle en pistes nommées et remet les bonnes
métadonnées dans les fichiers audio. Réalisé en vibe coding avec Claude Code.

%install
cp -a $D/. %{buildroot}/

%files
/usr/bin/sillon
/usr/share/applications/sillon.desktop
/usr/share/icons/hicolor/512x512/apps/sillon.png
/usr/share/icons/hicolor/scalable/apps/sillon.svg
/usr/share/doc/sillon
SPEC
rpmbuild --define "_topdir $TOP/rpm" --define "__os_install_post %{nil}" --define "debug_package %{nil}" \
  --target x86_64 -bb "$TOP/sillon.spec" > "$TOP/rpm.log" 2>&1 || { tail -30 "$TOP/rpm.log"; exit 1; }
cp "$TOP"/rpm/RPMS/x86_64/*.rpm paquets/

# ---------- Windows ----------
cp target/x86_64-pc-windows-gnu/release/sillon.exe "paquets/Sillon-$VERSION-windows-x64.exe"

(cd paquets && sha256sum -- *.deb *.rpm *.exe > SHA256SUMS.txt)
ls -l paquets
