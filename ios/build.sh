#!/usr/bin/env bash
# Builds Horizon for iPhone/iPad on a Mac, signs it with your Apple ID and installs it on the
# connected device.
#
#   ios/build.sh --team TEAMID [--bundle-id com.you.horizon] [--resources DIR] [--no-install]
#
#   --team        your Apple development team ID (Xcode > Settings > Accounts > your Apple ID;
#                 a free "Personal Team" works, apps then expire after 7 days)
#   --bundle-id   a unique app id (default: dev.playhorizon.local.<your user>.horizon)
#   --resources   the prepared 26.3 folder (.local/horizon-client/26.3) to put inside the app;
#                 without it, copy that folder as "resources" into the app's folder with the
#                 Files app (On My iPhone > Horizon) after installing
#   --no-install  build and sign only
#
# Needs: Xcode (opened once, licence accepted, Apple ID added), the iPhone plugged in, trusted and
# in Developer Mode, Rust (rustup), XcodeGen (brew install xcodegen).
set -euo pipefail
cd "$(dirname "$0")"

TEAM="" BUNDLE="dev.playhorizon.local.$(whoami | tr -cd 'a-zA-Z0-9').horizon" RES="" INSTALL=1
while [ $# -gt 0 ]; do
    case "$1" in
        --team) TEAM="$2"; shift 2 ;;
        --bundle-id) BUNDLE="$2"; shift 2 ;;
        --resources) RES="$(cd "$2" && pwd)"; shift 2 ;;
        --no-install) INSTALL=0; shift ;;
        *) echo "unknown option $1"; exit 2 ;;
    esac
done
[ -n "$TEAM" ] || { echo "--team TEAMID is needed (Xcode > Settings > Accounts)"; exit 2; }

export PATH="$HOME/.cargo/bin:$PATH"
command -v rustup >/dev/null || { echo "Install Rust: curl https://sh.rustup.rs -sSf | sh"; exit 1; }
command -v xcodegen >/dev/null || { echo "Install XcodeGen: brew install xcodegen"; exit 1; }
rustup target add aarch64-apple-ios

export HORIZON_TEAM="$TEAM" HORIZON_BUNDLE_ID="$BUNDLE" HORIZON_RESOURCES="$RES"
xcodegen generate --quiet
xcodebuild -project Horizon.xcodeproj -scheme Horizon -configuration Release \
    -destination 'generic/platform=iOS' -derivedDataPath build -allowProvisioningUpdates \
    DEVELOPMENT_TEAM="$TEAM" PRODUCT_BUNDLE_IDENTIFIER="$BUNDLE" build | tail -20
APP="build/Build/Products/Release-iphoneos/Horizon.app"
[ -d "$APP" ] || { echo "No app built"; exit 1; }
echo "Built $APP"

if [ "$INSTALL" = 1 ]; then
    LIST="$(mktemp)"
    xcrun devicectl list devices --json-output "$LIST" >/dev/null
    DEVICE=$(python3 -c 'import json,sys
for d in json.load(open(sys.argv[1]))["result"]["devices"]:
    if d.get("hardwareProperties",{}).get("platform")=="iOS" and d.get("connectionProperties",{}).get("tunnelState")!="unavailable":
        print(d["identifier"]); break' "$LIST")
    rm -f "$LIST"
    [ -n "$DEVICE" ] || { echo "No iPhone/iPad connected (xcrun devicectl list devices)"; exit 1; }
    xcrun devicectl device install app --device "$DEVICE" "$APP"
    echo "Installed. First time: Settings > General > VPN & Device Management > trust your Apple ID."
fi
