#!/bin/sh
# Run in an MSYS2 UCRT64 shell.
set -eu

cd "$(dirname -- "$0")/.."
version=$(awk -F '"' '/^version = / { print $2; exit }' Cargo.toml)
version=${version%.0}   # 1.1.0 in Cargo.toml is released as 1.1
prefix=/ucrt64
root=target/windows

cargo build --release --locked

rm -rf "$root"
mkdir -p "$root/bin" "$root/lib" "$root/share/glib-2.0/schemas" "$root/share/icons" "$root/licenses"
cp target/release/ah-workbench.exe "$prefix/bin/gdbus.exe" "$root/bin/"
cp -r "$prefix/lib/gdk-pixbuf-2.0" "$root/lib/"
find "$root/lib" -name '*.a' -delete
cp "$prefix/share/glib-2.0/schemas/gschemas.compiled" "$root/share/glib-2.0/schemas/"
cp -r "$prefix/share/icons/Adwaita" "$prefix/share/icons/hicolor" "$root/share/icons/"

dlls=$(find "$root/bin" "$root/lib" -name '*.exe' -o -name '*.dll' |
    xargs -n 1 ldd | awk -v p="$prefix/bin/" 'index($3, p) == 1 { print $3 }' | sort -u)
for dll in $dlls; do
    cp "$dll" "$root/bin/"
done

# Licenses of the libraries shipped with the app.
for package in $(pacman -Qqo $dlls | sort -u); do
    name=${package#mingw-w64-ucrt-x86_64-}
    if [ -d "$prefix/share/licenses/$name" ]; then
        cp -r "$prefix/share/licenses/$name" "$root/licenses/"
    fi
done
cp LICENSE "$root/licenses/Workbench.txt"

iscc=${ISCC:-$(ls "/c/Program Files"*/"Inno Setup "*/ISCC.exe | tail -n 1)}
MSYS2_ARG_CONV_EXCL='/D' "$iscc" "/DVersion=$version" "$(cygpath -w packaging/windows.iss)"
