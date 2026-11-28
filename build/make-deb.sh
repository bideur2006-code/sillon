#!/usr/bin/env bash
# Paquet .deb (Debian, Ubuntu, Mint…) construit à partir de release/linux-unpacked.
# N'a besoin que de « ar » et « tar » : il peut être fabriqué sur Fedora.
# À lancer après « npm run dist:linux ».
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD
VERSION=$(node -p "require('./package.json').version")
[ -d release/linux-unpacked ] || { echo "Lance d'abord : npm run dist:linux"; exit 1; }
umask 022
TOP=$(mktemp -d)
D="$TOP/data"
mkdir -p "$D/opt/sillon" "$D/usr/bin" "$D/usr/share/applications" "$D/usr/share/doc/sillon" \
  "$D/usr/share/icons/hicolor/512x512/apps" "$TOP/control"
cp -r release/linux-unpacked/. "$D/opt/sillon/"
ln -s /opt/sillon/sillon "$D/usr/bin/sillon"
cp build/icon.png "$D/usr/share/icons/hicolor/512x512/apps/sillon.png"
cp LICENSE "$D/usr/share/doc/sillon/copyright"
cat > "$D/usr/share/applications/sillon.desktop" <<DESK
[Desktop Entry]
Name=Sillon
Comment=Découpe de vinyles et tags audio
Keywords=vinyle;vinyl;platine;mp3;découpe;tags;flac;
Exec=/opt/sillon/sillon %U
Icon=sillon
Terminal=false
Type=Application
Categories=AudioVideo;Audio;
StartupWMClass=sillon
DESK
chmod -R u+rwX,go+rX,go-w "$D"
# bac à sable de Chromium : doit appartenir à root avec le bit « setuid »
chmod 4755 "$D/opt/sillon/chrome-sandbox"

cat > "$TOP/control/control" <<CONTROL
Package: sillon
Version: $VERSION-1
Architecture: amd64
Maintainer: Sillon <https://github.com/bideur2006-code/sillon>
Installed-Size: $(du -sk "$D" | cut -f1)
Depends: libgtk-3-0t64 | libgtk-3-0, libnss3, libasound2t64 | libasound2, libgbm1, libxss1, libxtst6, libnotify4, libatspi2.0-0t64 | libatspi2.0-0, libsecret-1-0, xdg-utils
Section: sound
Priority: optional
Homepage: https://github.com/bideur2006-code/sillon
Description: Découpe de vinyles et métadonnées audio (ancienne version Electron)
 Découpe l'enregistrement MP3 d'un vinyle en pistes nommées et remet les bonnes
 métadonnées dans les fichiers audio. Réalisé en vibe coding avec Claude Code.
CONTROL

tarball() { tar --owner=0 --group=0 --numeric-owner --sort=name -C "$1" -cJf "$2" .; }
tarball "$TOP/control" "$TOP/control.tar.xz"
tarball "$D" "$TOP/data.tar.xz"
echo 2.0 > "$TOP/debian-binary"
OUT="$ROOT/release/sillon_${VERSION}-1_amd64.deb"
[ ! -e "$OUT" ] || mv "$OUT" "$TOP/ancien.deb"
# l'ordre des trois éléments est imposé par le format .deb
(cd "$TOP" && ar rc "$OUT" debian-binary control.tar.xz data.tar.xz)
ls -la "$OUT"
echo "Dossier de travail temporaire laissé dans $TOP"
