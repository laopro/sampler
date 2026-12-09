#!/bin/sh
# Genera Sampler-x86_64.AppImage
set -e
cd "$(dirname "$0")"
cargo build --profile dist
D=target/AppDir
rm -rf "$D" && mkdir -p "$D/usr/bin"
cp target/dist/sampler "$D/usr/bin/"
cp assets/sampler.png "$D/sampler.png"
cat > "$D/sampler.desktop" <<'DESK'
[Desktop Entry]
Type=Application
Name=Sampler
Comment=Mezclas y memes con audio
Exec=sampler %f
Icon=sampler
Categories=AudioVideo;Audio;
StartupWMClass=sampler
DESK
cat > "$D/AppRun" <<'RUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/sampler" "$@"
RUN
chmod +x "$D/AppRun"
ARCH=x86_64 "${APPIMAGETOOL:-$HOME/.local/bin/appimagetool}" --no-appstream "$D" Sampler-x86_64.AppImage
