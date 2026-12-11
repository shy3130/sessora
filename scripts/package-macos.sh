#!/bin/sh
set -eu

# Package Sessora.app and a drag-to-Applications .dmg on macOS.
# Usage:
#   ./scripts/package-macos.sh
#   ./scripts/package-macos.sh --binary PATH --version TAG --out-dmg PATH [--out-app PATH]

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
binary="$root/dist/sessora"
version=""
out_app="$root/dist/Sessora.app"
out_dmg=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --binary) binary=$2; shift 2 ;;
    --version) version=$2; shift 2 ;;
    --out-app) out_app=$2; shift 2 ;;
    --out-dmg) out_dmg=$2; shift 2 ;;
    *) echo "Unknown option: $1" >&2; exit 2 ;;
  esac
done

if [ "$(uname -s)" != "Darwin" ]; then
  echo "package-macos.sh requires macOS (Darwin)." >&2
  exit 1
fi

if [ ! -x "$binary" ]; then
  echo "Binary not found or not executable: $binary" >&2
  echo "Build first with ./scripts/build.sh or pass --binary." >&2
  exit 1
fi

if [ -z "$version" ]; then
  version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$root/native/Cargo.toml" | head -n 1)
  version=${version:-0.0.1}
fi
short_version=$(printf '%s' "$version" | sed 's/^[vV]//')
tag_label="v${short_version}"

if [ -z "$out_dmg" ]; then
  arch=$(uname -m)
  out_dmg="$root/dist/Sessora-${tag_label}-macos-${arch}.dmg"
fi

work=$(mktemp -d "${TMPDIR:-/tmp}/sessora-macos-pkg.XXXXXX")
trap 'rm -rf "$work"' EXIT

icon_svg="$root/native/sessora-ui/assets/sessora-icon.svg"
icon_png="$work/icon-1024.png"
iconset="$work/Sessora.iconset"
icns="$work/Sessora.icns"

render_icon_png() {
  if command -v rsvg-convert >/dev/null 2>&1; then
    if rsvg-convert -w 1024 -h 1024 "$icon_svg" -o "$icon_png" 2>/dev/null && [ -s "$icon_png" ]; then
      return 0
    fi
  fi
  if command -v qlmanage >/dev/null 2>&1; then
    ql_dir="$work/ql"
    mkdir -p "$ql_dir"
    if qlmanage -t -s 1024 -o "$ql_dir" "$icon_svg" >/dev/null 2>&1; then
      rendered=$(find "$ql_dir" -maxdepth 1 -name '*.png' | head -n 1 || true)
      if [ -n "$rendered" ] && [ -s "$rendered" ]; then
        cp "$rendered" "$icon_png"
        return 0
      fi
    fi
  fi
  # Headless CoreGraphics fallback matching native/sessora-ui/assets/sessora-icon.svg
  swift - "$icon_png" <<'SWIFT'
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let outPath = CommandLine.arguments[1]
let size = 1024
let cs = CGColorSpaceCreateDeviceRGB()
guard let ctx = CGContext(
    data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0,
    space: cs, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
) else { exit(1) }

ctx.setAllowsAntialiasing(true)
ctx.setShouldAntialias(true)
let scale = CGFloat(size) / 64.0
ctx.translateBy(x: 0, y: CGFloat(size))
ctx.scaleBy(x: scale, y: -scale)

// White rounded background
let bg = CGPath(roundedRect: CGRect(x: 0, y: 0, width: 64, height: 64), cornerWidth: 14, cornerHeight: 14, transform: nil)
ctx.setFillColor(red: 1, green: 1, blue: 1, alpha: 1)
ctx.addPath(bg)
ctx.fillPath()

func ribbonPath() -> CGPath {
    let p = CGMutablePath()
    p.move(to: CGPoint(x: 57, y: 8))
    p.addLine(to: CGPoint(x: 25, y: 8))
    p.addCurve(to: CGPoint(x: 7, y: 25), control1: CGPoint(x: 14, y: 8), control2: CGPoint(x: 7, y: 15))
    p.addCurve(to: CGPoint(x: 21, y: 38), control1: CGPoint(x: 7, y: 33), control2: CGPoint(x: 13, y: 38))
    p.addLine(to: CGPoint(x: 23, y: 38))
    p.addLine(to: CGPoint(x: 33, y: 28))
    p.addLine(to: CGPoint(x: 24, y: 28))
    p.addCurve(to: CGPoint(x: 18, y: 23.5), control1: CGPoint(x: 20, y: 28), control2: CGPoint(x: 18, y: 26))
    p.addCurve(to: CGPoint(x: 25, y: 18), control1: CGPoint(x: 20.5, y: 18), control2: CGPoint(x: 20.5, y: 18))
    p.addLine(to: CGPoint(x: 47, y: 18))
    p.closeSubpath()
    return p
}

ctx.translateBy(x: 32, y: 32)
ctx.scaleBy(x: 0.82, y: 0.82)
ctx.translateBy(x: -32, y: -32)

let ribbon = ribbonPath()
ctx.setFillColor(red: 0x20 / 255.0, green: 0x3c / 255.0, blue: 0x32 / 255.0, alpha: 1)
ctx.addPath(ribbon)
ctx.fillPath()

ctx.translateBy(x: 32, y: 32)
ctx.rotate(by: .pi)
ctx.translateBy(x: -32, y: -32)
ctx.setFillColor(red: 0x58 / 255.0, green: 0x74 / 255.0, blue: 0x4a / 255.0, alpha: 1)
ctx.addPath(ribbon)
ctx.fillPath()

guard let img = ctx.makeImage(),
      let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: outPath) as CFURL, UTType.png.identifier as CFString, 1, nil)
else { exit(1) }
CGImageDestinationAddImage(dest, img, nil)
if !CGImageDestinationFinalize(dest) { exit(1) }
SWIFT
}

render_icon_png
mkdir -p "$iconset"
for px in 16 32 128 256 512; do
  sips -z "$px" "$px" "$icon_png" --out "$iconset/icon_${px}x${px}.png" >/dev/null
  px2=$((px * 2))
  sips -z "$px2" "$px2" "$icon_png" --out "$iconset/icon_${px}x${px}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$icns"

staged_app="$work/Sessora.app"
mkdir -p "$staged_app/Contents/MacOS" "$staged_app/Contents/Resources/integrations"
cp "$binary" "$staged_app/Contents/MacOS/sessora"
chmod 755 "$staged_app/Contents/MacOS/sessora"
cp "$icns" "$staged_app/Contents/Resources/Sessora.icns"
cp "$root/integrations/dsh.mjs" "$root/integrations/daemon-request.mjs" "$staged_app/Contents/Resources/integrations/"

cat > "$staged_app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>zh_CN</string>
  <key>CFBundleDisplayName</key>
  <string>Sessora</string>
  <key>CFBundleExecutable</key>
  <string>sessora</string>
  <key>CFBundleIconFile</key>
  <string>Sessora.icns</string>
  <key>CFBundleIdentifier</key>
  <string>io.github.shy3130.sessora</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Sessora</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${short_version}</string>
  <key>CFBundleVersion</key>
  <string>${short_version}</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>LSUIElement</key>
  <true/>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
PLIST

# Ad-hoc sign so Apple Silicon accepts the Mach-O signature after Gatekeeper allowance.
codesign --force --deep --sign - "$staged_app"

mkdir -p "$(dirname "$out_app")" "$(dirname "$out_dmg")"
rm -rf "$out_app"
cp -R "$staged_app" "$out_app"

dmg_stage="$work/dmg"
mkdir -p "$dmg_stage"
cp -R "$staged_app" "$dmg_stage/Sessora.app"
ln -s /Applications "$dmg_stage/Applications"
rm -f "$out_dmg"
hdiutil create -volname "Sessora" -srcfolder "$dmg_stage" -ov -format UDZO "$out_dmg" >/dev/null

echo "Created app: $out_app"
echo "Created dmg: $out_dmg"
