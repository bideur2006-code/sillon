#!/usr/bin/env bash
# Paquet .rpm (Fedora) construit avec rpmbuild à partir de release/linux-unpacked.
# À lancer après « npm run dist:linux ».
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION=$(node -p "require('./package.json').version")
[ -d release/linux-unpacked ] || { echo "Lance d'abord : npm run dist:linux"; exit 1; }
TOP=$(mktemp -d)
mkdir -p "$TOP"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
cp -r release/linux-unpacked "$TOP/SOURCES/app"
cp build/icon.png "$TOP/SOURCES/icon.png"
cat > "$TOP/SPECS/sillon.spec" <<SPEC
Name:           sillon
Version:        $VERSION
Release:        1
Summary:        Découpe de vinyles et métadonnées audio
License:        MIT
BuildArch:      x86_64
AutoReqProv:    no
Requires:       gtk3, nss, alsa-lib, libXScrnSaver
# remplace l'ancienne version installée sous le nom de travail
Obsoletes:      vyncutterrecord <= 1.0.0

%description
Découpe l'enregistrement MP3 d'un vinyle en pistes nommées et remet les bonnes métadonnées
dans les fichiers audio (Discogs, MusicBrainz). Réalisé en vibe coding avec Claude Code.

%install
mkdir -p %{buildroot}/opt/sillon %{buildroot}/usr/bin %{buildroot}/usr/share/applications %{buildroot}/usr/share/icons/hicolor/512x512/apps
cp -r %{_sourcedir}/app/. %{buildroot}/opt/sillon/
ln -s /opt/sillon/sillon %{buildroot}/usr/bin/sillon
cp %{_sourcedir}/icon.png %{buildroot}/usr/share/icons/hicolor/512x512/apps/sillon.png
cat > %{buildroot}/usr/share/applications/sillon.desktop <<DESK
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

%files
/opt/sillon
%attr(4755, root, root) /opt/sillon/chrome-sandbox
/usr/bin/sillon
/usr/share/applications/sillon.desktop
/usr/share/icons/hicolor/512x512/apps/sillon.png
SPEC
rpmbuild --define "_topdir $TOP" --define "__os_install_post %{nil}" --define "debug_package %{nil}" -bb "$TOP/SPECS/sillon.spec" > "$TOP/build.log" 2>&1 || { tail -30 "$TOP/build.log"; exit 1; }
cp "$TOP"/RPMS/x86_64/*.rpm release/
rm -rf "$TOP"
ls -la release/*.rpm
