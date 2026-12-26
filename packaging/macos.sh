#!/bin/bash
set -eu
target="$1"
app=target/KeyPls.app
mkdir -p "$app/Contents/MacOS" dist
cp packaging/Info.plist "$app/Contents/"
plutil -lint "$app/Contents/Info.plist"
install -m 755 "target/$target/release/keypls" "$app/Contents/MacOS/keypls"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
ditto -c -k --keepParent "$app" "dist/keypls-$target.zip"
