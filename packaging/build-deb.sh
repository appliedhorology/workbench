#!/bin/sh
set -eu

project=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
cd "$project"
version=$(awk -F '"' '/^version = / { print $2; exit }' Cargo.toml)
version=${version%.0}   # 1.1.0 in Cargo.toml is released as 1.1
architecture=$(dpkg --print-architecture)
package=applied-horology-workbench
output="$project/target/packages/${package}_${version}_${architecture}.deb"
desktop=com.appliedhorology.WorkbenchBuilds

cargo build --release --locked "$@"
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
root="$staging/package"

install -D -m 0755 target/release/ah-workbench "$root/usr/bin/ah-workbench"
install -D -m 0644 "packaging/$desktop.desktop" "$root/usr/share/applications/$desktop.desktop"
install -D -m 0644 assets/workbench.svg "$root/usr/share/icons/hicolor/scalable/apps/$desktop.svg"
install -D -m 0644 LICENSE "$root/usr/share/doc/$package/copyright"

mkdir -p "$staging/debian" "$root/DEBIAN" "$(dirname -- "$output")"
cat > "$staging/debian/control" <<CONTROL
Source: $package
Section: misc
Priority: optional
Maintainer: Applied Horology <noreply@appliedhorology.com>

Package: $package
Architecture: any
Description: Plan watch builds and track their costs
CONTROL

dependencies=$(cd "$staging" && dpkg-shlibdeps -O -e"$root/usr/bin/ah-workbench")
dependencies=${dependencies#shlibs:Depends=}
test -n "$dependencies"
cat > "$root/DEBIAN/control" <<CONTROL
Package: $package
Version: $version
Architecture: $architecture
Section: misc
Priority: optional
Maintainer: Applied Horology <noreply@appliedhorology.com>
Homepage: https://github.com/appliedhorology/workbench
Depends: $dependencies, librsvg2-common
Installed-Size: $(du -sk "$root/usr" | cut -f 1)
Description: Plan watch builds and track their costs
 Workbench is an offline desktop app for independent watchmakers and microbrands.
 Organize parts and listing prices, record build costs, and back up your work.
CONTROL

dpkg-deb --root-owner-group --build "$root" "$output"
