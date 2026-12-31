#!/bin/bash
# Builds dist/Terminaltor.app. With --install it also copies the app to /Applications.
# SIGN_AS is the name of a Developer ID certificate. Without it, the signature is only good
# for the Mac that built the app.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release --locked
target=$(cargo metadata --format-version 1 --no-deps --locked |
    /usr/bin/plutil -extract target_directory raw -o - -)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

app=dist/Terminaltor.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target/release/terminaltor" "$app/Contents/MacOS/"
cp assets/AppIcon.icns assets/Licenses.txt "$app/Contents/Resources/"
sed "s/__VERSION__/$version/" assets/Info.plist > "$app/Contents/Info.plist"
if [[ -n "${SIGN_AS:-}" ]]; then
    codesign --force --options runtime --timestamp \
        --entitlements assets/Terminaltor.entitlements --sign "$SIGN_AS" "$app"
else
    codesign --force --sign - "$app"
fi
echo "Built $app ($version)"

if [[ "${1:-}" == "--install" ]]; then
    rm -rf /Applications/Terminaltor.app
    cp -R "$app" /Applications/
    echo "Installed /Applications/Terminaltor.app"
    echo "If Terminaltor is running, quit it (cmd+q) and open it again."
fi
