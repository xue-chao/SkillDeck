#!/bin/bash
set -eu
cd "$(dirname "$0")/.."
app="dist/SkillDeck.app"
version=$(awk -F'"' '/^version = / { print $2; exit }' Cargo.toml)
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 target/release/skilldeck "$app/Contents/MacOS/SkillDeck"
install -m 644 scripts/skill_meter.py docs/skill-meter.md docs/skill-cases.example.csv "$app/Contents/Resources/"
install -m 644 assets/icons/SkillDeck-Cat.icns "$app/Contents/Resources/SkillDeck.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.github.xue-chao.skilldeck</string>
<key>CFBundleName</key><string>SkillDeck</string>
<key>CFBundleExecutable</key><string>SkillDeck</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleIconFile</key><string>SkillDeck.icns</string>
<key>CFBundleVersion</key><string>3</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force -s - "$app"
codesign --verify --strict "$app"
ditto --norsrc -c -k --keepParent "$app" dist/SkillDeck-macOS.zip
