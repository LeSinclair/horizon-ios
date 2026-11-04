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

TEAM="" BUNDLE="dev.playhorizon.local.$(whoami | tr -cd 'a-zA-Z0-9').horizon" RES="" INSTALL=1 QUEUE=""
while [ $# -gt 0 ]; do
    case "$1" in
        --team) TEAM="$2"; shift 2 ;;
        --bundle-id) BUNDLE="$2"; shift 2 ;;
        --resources) RES="$(cd "$2" && pwd)"; shift 2 ;;
        --no-install) INSTALL=0; shift ;;
        # A native-mod queue file to build with, instead of reading it from the phone.
        --queue) QUEUE="$2"; shift 2 ;;
        *) echo "unknown option $1"; exit 2 ;;
    esac
done
[ -n "$TEAM" ] || { echo "--team TEAMID is needed (Xcode > Settings > Accounts)"; exit 2; }

export PATH="$HOME/.cargo/bin:$PATH"
command -v rustup >/dev/null || { echo "Install Rust: curl https://sh.rustup.rs -sSf | sh"; exit 1; }
command -v xcodegen >/dev/null || { echo "Install XcodeGen: brew install xcodegen"; exit 1; }
rustup target add aarch64-apple-ios

export HORIZON_TEAM="$TEAM" HORIZON_BUNDLE_ID="$BUNDLE" HORIZON_RESOURCES="$RES"

# The plugged-in iPhone/iPad (not a simulator). Building for it (not "any iOS device") lets Xcode
# register it with the team, which a free Personal Team needs before it can make a profile.
LIST="$(mktemp)"
xcrun devicectl list devices --json-output "$LIST" >/dev/null 2>&1 || true
read -r DEVICE UDID < <(python3 -c 'import json,sys
try:
    devs = json.load(open(sys.argv[1]))["result"]["devices"]
except Exception:
    devs = []
for d in devs:
    hw = d.get("hardwareProperties", {})
    if hw.get("platform") == "iOS" and hw.get("reality") == "physical" \
            and d.get("connectionProperties", {}).get("tunnelState") != "unavailable":
        print(d["identifier"], hw.get("udid", "")); break' "$LIST") || true
rm -f "$LIST"
if [ -n "${UDID:-}" ]; then DEST="id=$UDID"; else DEST="generic/platform=iOS"; fi
if [ "$INSTALL" = 1 ] && [ -z "${DEVICE:-}" ]; then
    echo "No iPhone/iPad connected (xcrun devicectl list devices)"; exit 1
fi

# Native mods queued in the app's launcher (Native mods tab): applied to a copy of the source, which
# Xcode's cargo step then builds (ios/native_mods.py; HORIZON_NATIVE_MODS tells the app which).
# A source with mods already applied (~/horizon-native/prebuilt: source/, mod-credits.json,
# credits/), made on another computer: built as it is, unless a queue file is given.
PREBUILT="$HOME/horizon-native/prebuilt"
if [ -z "$QUEUE" ] && [ -d "$PREBUILT/source" ] && [ -f "$PREBUILT/mod-credits.json" ]; then
    echo "Building the prepared source with its mods ($PREBUILT)"
    export HORIZON_SOURCE="$PREBUILT/source"
    export HORIZON_NATIVE_CREDITS="$(cat "$PREBUILT/mod-credits.json")"
    export HORIZON_NATIVE_MODS="$(python3 -c "import json,sys; print(','.join(m['id']+'@'+m['version'] for m in json.load(open(sys.argv[1]))))" "$PREBUILT/mod-credits.json")"
    [ -d "$PREBUILT/credits" ] && export HORIZON_CREDITS_DIR="$PREBUILT/credits"
else
    NATIVE_OUT="$(python3 ./native_mods.py --source .. --work "$HOME/horizon-native" \
        ${DEVICE:+--device "$DEVICE"} --bundle "$BUNDLE" ${QUEUE:+--queue "$QUEUE"})" || NATIVE_OUT=""
    export HORIZON_SOURCE="$(sed -n 's/^HORIZON_SOURCE=//p' <<<"$NATIVE_OUT")"
    export HORIZON_NATIVE_MODS="$(sed -n 's/^HORIZON_NATIVE_MODS=//p' <<<"$NATIVE_OUT")"
    export HORIZON_NATIVE_CREDITS="$(sed -n 's/^HORIZON_NATIVE_CREDITS=//p' <<<"$NATIVE_OUT")"
fi

xcodegen generate --quiet
# A fresh app every time: the scripts swap the Rust binary in after Xcode decided what to
# sign, so a leftover app from an earlier build would keep its old signature step "up to
# date" and end up unsigned ("No code signature found" when installing).
rm -rf build/Build/Products/Release-iphoneos/Horizon.app
xcodebuild -project Horizon.xcodeproj -scheme Horizon -configuration Release \
    -destination "$DEST" -derivedDataPath build -allowProvisioningUpdates -allowProvisioningDeviceRegistration \
    DEVELOPMENT_TEAM="$TEAM" PRODUCT_BUNDLE_IDENTIFIER="$BUNDLE" build | tail -20
APP="build/Build/Products/Release-iphoneos/Horizon.app"
[ -d "$APP" ] || { echo "No app built"; exit 1; }
echo "Built $APP"

if [ "$INSTALL" = 1 ]; then
    xcrun devicectl device install app --device "$DEVICE" "$APP"
    echo "Installed. First time: Settings > General > VPN & Device Management > trust your Apple ID."
fi
