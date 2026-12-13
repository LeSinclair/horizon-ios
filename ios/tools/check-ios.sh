#!/bin/bash
# cargo check for aarch64-apple-ios on Linux (no Apple SDK): C dependencies get empty objects.
# Usage: ios/tools/check-ios.sh [-p CRATE ...]   (default: horizon-client with the features the app is built with)
set -e
here="$(cd "$(dirname "$0")" && pwd)"
sdk="${TMPDIR:-/tmp}/horizon-empty-ios-sdk"; mkdir -p "$sdk"
export PATH="$HOME/.cargo/bin:$PATH" SDKROOT="$sdk"
export CC_aarch64_apple_ios="$here/fake-ios-cc" CXX_aarch64_apple_ios="$here/fake-ios-cc" AR_aarch64_apple_ios=llvm-ar
[ $# -eq 0 ] && set -- -p horizon-client --no-default-features --features audio,friends --bin horizon-client  # as ios/project.yml builds it
cd "$here/../.." && exec cargo check -q --target aarch64-apple-ios "$@"
