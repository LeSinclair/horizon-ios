#!/usr/bin/env bash
# An unsigned .ipa for sideloading stores and tools (AltStore, SideStore, Sideloadly, ...): they sign
# it with each player's own Apple ID. It carries no Minecraft game files (players copy their own
# prepared files into Files › On My iPhone › Horizon › resources) and no signature.
#
#   ios/make_ipa.sh [--queue native-mods.json] [--out DIR] [--version 0.2.0]
#
#   --queue    native mods to build in (a native-mods.json, as the app's launcher writes it);
#              without it, the mods queued on a plugged-in phone, else none
#   --out      where the .ipa, the credits and the source archive go (default: ios/release)
#   --stage DIR --mods-credits FILE
#              build a source native_mods.py already made elsewhere (its HORIZON_NATIVE_CREDITS
#              JSON in FILE), instead of running it here
#
# Makes: Horizon-<version>.ipa, credits/ (also inside the app), horizon-ios-source.tar.gz (the
# complete source of the build: Horizon, the port, every built-in mod as compiled; the GPL and
# LGPL mods ask for it), and altstore-source.json for an AltStore/SideStore source.
set -euo pipefail
cd "$(dirname "$0")"

QUEUE="" OUT="$PWD/release" VERSION="0.3.0" PRESTAGE="" PRECREDITS=""
BUNDLE="dev.playhorizon.ios.unofficial.horizon"
while [ $# -gt 0 ]; do
    case "$1" in
        --queue) QUEUE="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"; shift 2 ;;
        --out) mkdir -p "$2"; OUT="$(cd "$2" && pwd)"; shift 2 ;;
        --version) VERSION="$2"; shift 2 ;;
        --stage) PRESTAGE="$(cd "$2" && pwd)"; shift 2 ;;
        --mods-credits) PRECREDITS="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"; shift 2 ;;
        *) echo "unknown option $1"; exit 2 ;;
    esac
done
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
command -v xcodegen >/dev/null || { echo "Install XcodeGen: brew install xcodegen"; exit 1; }
rustup target add aarch64-apple-ios >/dev/null
mkdir -p "$OUT"

if [ -n "$PRESTAGE" ]; then
    export HORIZON_SOURCE="$PRESTAGE"
    export HORIZON_NATIVE_CREDITS="$(cat "$PRECREDITS")"
    export HORIZON_NATIVE_MODS="$(python3 -c "import json,sys; print(','.join(m['id']+'@'+m['version'] for m in json.load(open(sys.argv[1]))))" "$PRECREDITS")"
else
    NATIVE_OUT="$(python3 ./native_mods.py --source .. --work "$HOME/horizon-native" ${QUEUE:+--queue "$QUEUE"})"
    export HORIZON_SOURCE="$(sed -n 's/^HORIZON_SOURCE=//p' <<<"$NATIVE_OUT")"
    export HORIZON_NATIVE_MODS="$(sed -n 's/^HORIZON_NATIVE_MODS=//p' <<<"$NATIVE_OUT")"
    export HORIZON_NATIVE_CREDITS="$(sed -n 's/^HORIZON_NATIVE_CREDITS=//p' <<<"$NATIVE_OUT")"
fi
SRC="${HORIZON_SOURCE:-$(cd .. && pwd)}"

# Credits and licenses: in the app (Files › Horizon › Credits) and beside the .ipa.
export HORIZON_CREDITS_DIR="$OUT/credits"
rm -rf "$HORIZON_CREDITS_DIR"
python3 ./credits.py --source "$SRC" --out "$HORIZON_CREDITS_DIR" --mods "${HORIZON_NATIVE_CREDITS:-[]}"

# No game files inside, no signature: the store signs it for each player.
export HORIZON_RESOURCES=""
# The bundle id goes in at generation: an xcodebuild override would give the widget the app's id.
export HORIZON_BUNDLE_ID="$BUNDLE"
xcodegen generate --quiet
rm -rf build/Build/Products/Release-iphoneos/Horizon.app
xcodebuild -project Horizon.xcodeproj -scheme Horizon -configuration Release \
    -destination "generic/platform=iOS" -derivedDataPath build \
    CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO CODE_SIGN_IDENTITY="" build | tail -5
APP="build/Build/Products/Release-iphoneos/Horizon.app"
[ -f "$APP/horizon-client" ] || { echo "No app built"; exit 1; }
[ ! -d "$APP/GameFiles" ] || { echo "The app carries game files: refusing to package it"; exit 1; }
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $VERSION" -c "Set :CFBundleVersion $VERSION" "$APP/Info.plist"
WIDGET="$APP/PlugIns/HorizonWidget.appex"
[ -d "$WIDGET" ] || { echo "No widget built"; exit 1; }
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $VERSION" -c "Set :CFBundleVersion $VERSION" "$WIDGET/Info.plist"
# An ad-hoc signature carrying the entitlements (the App Group): stores re-sign with each
# player's Apple ID and take the entitlements from it; unsigned, the widget's group was lost.
ENT="$(mktemp -d)"
for f in Horizon.entitlements Widget/Widget.entitlements; do
    sed "s/\$(HORIZON_APP_GROUP)/group.$BUNDLE/" "$f" > "$ENT/$(basename "$f")"
done
codesign --force --sign - --entitlements "$ENT/Widget.entitlements" "$WIDGET"
codesign --force --sign - --entitlements "$ENT/Horizon.entitlements" "$APP"
rm -rf "$ENT"

STAGE="$(mktemp -d)"
mkdir -p "$STAGE/Payload"
cp -R "$APP" "$STAGE/Payload/"
IPA="$OUT/Horizon-$VERSION.ipa"
rm -f "$IPA"
(cd "$STAGE" && zip -qry "$IPA" Payload)
rm -rf "$STAGE"
echo "Made $IPA ($(du -h "$IPA" | cut -f1))"

# The complete source of what was compiled (GPL/LGPL mods ask for it; MIT and Apache ones allow it).
tar czf "$OUT/horizon-ios-source.tar.gz" -C "$(dirname "$SRC")" \
    --exclude "$(basename "$SRC")/target" --exclude "$(basename "$SRC")/ios/build" \
    --exclude "$(basename "$SRC")/.git" "$(basename "$SRC")"
echo "Made $OUT/horizon-ios-source.tar.gz"

cp Assets.xcassets/AppIcon.appiconset/AppIcon-1024.png "$OUT/icon.png"

# An AltStore / SideStore source: upload the .ipa and icon.png, then fill in their addresses
# (DOWNLOAD_URL, iconURL).
python3 - "$OUT" "$VERSION" "$IPA" <<'PY'
import json, os, sys, datetime
out, version, ipa = sys.argv[1], sys.argv[2], sys.argv[3]
mods = json.loads(os.environ.get("HORIZON_NATIVE_CREDITS") or "[]")
names = ", ".join(m["name"] for m in mods)
source = {
    "name": "Horizon for iPhone",
    "identifier": "dev.playhorizon.ios.unofficial",
    "subtitle": "Minecraft: Java Edition 26.3 rewritten in Rust, on iPhone and iPad",
    "website": "https://github.com/horizon-rust/horizon",
    "apps": [{
        "name": "Horizon",
        "bundleIdentifier": "dev.playhorizon.ios.unofficial.horizon",
        "developerName": "Horizon contributors (iOS port: LeSinclair)",
        "subtitle": "Unofficial iPhone/iPad port of Horizon",
        "localizedDescription": (
            "An unofficial iPhone and iPad port of Horizon, Minecraft: Java Edition 26.3 rewritten in Rust "
            "by Ludovic Marie and the Horizon contributors (MIT). Touch controls, an in-app launcher with "
            "instances and Horizon's mod list.\n\nNeeds your own Minecraft: Java Edition. Sign in with your "
            "Microsoft account in the launcher's Setup tab: once it owns the game, textures, sounds and "
            "languages download straight from Mojang. The files only Minecraft's Java code can make come "
            "from a computer with the Horizon launcher (Setup explains how). This app contains no "
            "Minecraft files.\n\n"
            + (f"Built-in mods ({len(mods)}), each by its own authors and under its own license: {names}. "
               "Full credits and licenses: Files › Horizon › Credits.\n\n" if mods else "")
            + "Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft."),
        "iconURL": "",
        "tintColor": "9a86ff",
        "category": "games",
        "versions": [{
            "version": version,
            "date": datetime.date.today().isoformat(),
            "localizedDescription": f"Horizon {version} for iPhone and iPad.",
            "downloadURL": "DOWNLOAD_URL",
            "size": os.path.getsize(ipa),
            "minOSVersion": "16.0",
        }],
        "appPermissions": {
            "entitlements": [],
            "privacy": {"NSLocalNetworkUsageDescription": "Horizon finds and joins games on your local network."},
        },
    }],
    "news": [],
}
json.dump(source, open(os.path.join(out, "altstore-source.json"), "w"), indent=2, ensure_ascii=False)
print("Made " + os.path.join(out, "altstore-source.json"))
PY
