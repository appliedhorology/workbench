#!/bin/bash
# Builds target/packages/Workbench-<version>-x86_64.AppImage.
# Needs linuxdeploy, linuxdeploy-plugin-gtk.sh and linuxdeploy-plugin-appimage.AppImage
# in $LINUXDEPLOY_DIR.
set -euo pipefail

cd "$(dirname "$0")/.."
tools=${LINUXDEPLOY_DIR:?set LINUXDEPLOY_DIR to the folder holding linuxdeploy and its plugins}
version=$(awk -F '"' '/^version = / { print $2; exit }' Cargo.toml)
version=${version%.0}   # 1.1.0 in Cargo.toml is released as 1.1
desktop=com.appliedhorology.WorkbenchBuilds
appdir=$PWD/target/appimage/Workbench.AppDir

cargo build --release --locked

rm -rf "$appdir"
mkdir -p target/packages "$appdir"

export APPIMAGE_EXTRACT_AND_RUN=1 NO_STRIP=1 ARCH=x86_64 DEPLOY_GTK_VERSION=3
export PATH="$tools:$PATH"

"$tools/linuxdeploy-x86_64.AppImage" --appdir "$appdir" \
  --executable target/release/ah-workbench \
  --desktop-file "packaging/$desktop.desktop" \
  --icon-file assets/workbench.svg --icon-filename "$desktop" \
  --plugin gtk

# The GTK plugin forces one theme, which would break the app's Light mode switch.
sed -i '/^export GTK_THEME=/d' "$appdir/apprun-hooks/linuxdeploy-plugin-gtk.sh"
install -D -m 0644 LICENSE "$appdir/usr/share/doc/applied-horology-workbench/copyright"

LDAI_OUTPUT="$PWD/target/packages/Workbench-$version-x86_64.AppImage" \
  "$tools/linuxdeploy-plugin-appimage.AppImage" --appdir "$appdir"
