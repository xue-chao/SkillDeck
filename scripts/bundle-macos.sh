#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
output=${1:-dist}
app="$output/SkillDeck.app"
build=$((6 + ${GITHUB_RUN_NUMBER:-0}))
version=$(awk -F'"' '/^version = / { print $2; exit }' Cargo.toml)
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 "${3:-target/release/skilldeck}" "$app/Contents/MacOS/SkillDeck"
install -m 644 scripts/skill_meter.py docs/skill-meter.md docs/skill-cases.example.csv "$app/Contents/Resources/"
install -m 644 assets/icons/SkillDeck-Cat.icns "$app/Contents/Resources/SkillDeck.icns"
if [[ -n "${2:-}" ]]; then
    install -m 644 "$2/Third-Party-Notices.txt" "$2/Rust-COPYRIGHT.html" "$app/Contents/Resources/"
fi
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.github.xue-chao.skilldeck</string>
<key>CFBundleName</key><string>SkillDeck</string>
<key>CFBundleExecutable</key><string>SkillDeck</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleIconFile</key><string>SkillDeck.icns</string>
<key>CFBundleVersion</key><string>$build</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force -s - "$app"
codesign --verify --strict "$app"
ditto --norsrc -c -k --keepParent "$app" "$output/SkillDeck-macOS.zip"
