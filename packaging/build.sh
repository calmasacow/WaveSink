#!/usr/bin/env bash
# Build the deb, rpm and AppImage into target/release/bundle.
# Needs: cargo, dpkg-deb, rpmbuild, mksquashfs, patchelf, curl.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

version=$(sed -n '0,/^version = /s/^version = "\(.*\)"/\1/p' engine/Cargo.toml)
bundle=$PWD/target/release/bundle
root=$bundle/root
deb=$bundle/deb/wavesink_${version}_amd64.deb
appimage=$bundle/appimage/wavesink_${version}_amd64.AppImage
umask 022

cargo build --release
CARGO_PROFILE_RELEASE_STRIP=debuginfo \
  cargo build --locked --release --manifest-path gpui/Cargo.toml

rm -rf "$bundle"
mkdir -p "$bundle"/{deb,rpm,appimage}

# --- shared /usr tree ---
install -Dm755 target/release/wavesink "$root/usr/bin/wavesink"
install -Dm755 gpui/target/release/wavesink-gpui "$root/usr/bin/wavesink-gpui"
install -Dm644 -t "$root/usr/share/applications" packaging/linux/*.desktop
install -Dm644 -t "$root/usr/lib/udev/rules.d" packaging/linux/70-wavesink-elgato.rules
for icon in packaging/linux/icons/*.png; do
  size=$(basename "$icon" .png)
  install -Dm644 "$icon" "$root/usr/share/icons/hicolor/$size/apps/wavesink.png"
done
cp -a "$root" "$bundle/AppDir"

# --- deb ---
# GPUI loads Vulkan, GL and EGL with dlopen, so they are named by hand.
mkdir "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<EOF
Package: wavesink
Version: $version
Architecture: amd64
Installed-Size: $(du -ks "$root/usr" | cut -f1)
Maintainer: echo <calmasacow@users.noreply.github.com>
Section: sound
Priority: optional
Homepage: https://github.com/calmasacow/WaveSink
Depends: pipewire-pulse, wireplumber, libusb-1.0-0, libxkbcommon-x11-0, libvulkan1, libgl1, libegl1
Provides: sink
Conflicts: sink
Replaces: sink
Description: Linux-native audio routing and mixing for PipeWire
EOF
# The Fedora spec and the Arch package unpack this, so keep gzip.
dpkg-deb --root-owner-group -Zgzip --build "$root" "$deb"

# --- rpm: the Fedora spec repackages the deb ---
spec=$bundle/wavesink.spec
sed "s/^Version:.*/Version:        $version/" packaging/fedora/wavesink.spec > "$spec"
# --nodeps: BuildRequires cannot resolve against an empty rpm database on Ubuntu.
rpmbuild -bb --nodeps --target x86_64 \
  --define "_topdir $bundle/rpmbuild" \
  --define "_sourcedir $bundle/deb" \
  --define "_rpmdir $bundle/rpm" \
  --define "_rpmfilename %%{NAME}-%%{VERSION}-%%{RELEASE}.%%{ARCH}.rpm" \
  --define "dist %{nil}" \
  "$spec"

# --- AppImage ---
app=$bundle/AppDir
mkdir -p "$app/usr/lib"
# PipeWire stays on the host: its SPA plugin path is baked in at build time, so
# a bundled copy breaks on every other distro. AppRun explains a missing one.
for lib in libusb-1.0.so.0 libxkbcommon.so.0 libxkbcommon-x11.so.0 libxcb-xkb.so.1; do
  install -m755 "$(cc -print-file-name="$lib")" "$app/usr/lib/$lib"
done
# DT_RPATH also covers the libraries' own dependencies, and unlike
# LD_LIBRARY_PATH it does not leak into the programs WaveSink starts.
patchelf --force-rpath --set-rpath '$ORIGIN/../lib' "$app"/usr/bin/*
install -m755 packaging/appimage/AppRun "$app/AppRun"
cp "$app/usr/share/applications/wavesink.desktop" "$app/"
cp packaging/linux/icons/256x256@2.png "$app/wavesink.png"
ln -s wavesink.png "$app/.DirIcon"

runtime=$bundle/runtime
curl -sSfL --retry 3 -o "$runtime" \
  https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
echo "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d  $runtime" | sha256sum -c -
mksquashfs "$app" "$bundle/payload" -root-owned -noappend -quiet -comp zstd
cat "$runtime" "$bundle/payload" > "$appimage"
chmod +x "$appimage"

rm -rf "$root" "$app" "$bundle/rpmbuild" "$spec" "$runtime" "$bundle/payload"
ls -lh "$bundle"/{deb,rpm,appimage}/*
