#!/bin/bash
set -eu
cd "$(dirname "$0")/.."
app="dist/SkillDeck.app"
icons="target/SkillDeck.iconset"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$icons"
install -m 755 target/release/skilldeck "$app/Contents/MacOS/SkillDeck"
install -m 644 scripts/skill_meter.py docs/skill-meter.md docs/skill-cases.example.csv "$app/Contents/Resources/"
swift -module-cache-path "$PWD/target/SwiftCache" scripts/icon.swift "$icons"
iconutil -c icns "$icons" -o "$app/Contents/Resources/SkillDeck.icns"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.github.xue-chao.skilldeck</string>
<key>CFBundleName</key><string>SkillDeck</string>
<key>CFBundleExecutable</key><string>SkillDeck</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleIconFile</key><string>SkillDeck.icns</string>
<key>CFBundleVersion</key><string>2</string>
<key>CFBundleShortVersionString</key><string>0.2.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force -s - "$app"
codesign --verify --strict "$app"
ditto -c -k --keepParent "$app" dist/SkillDeck-macOS.zip
