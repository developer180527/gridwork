#!/bin/zsh
# Runs the UI test suite on the iPad simulator and as a Mac Catalyst app.
# Usage: scripts/test.sh [ipad|mac|all]   (default: all)
set -e
cd "$(dirname "$0")/.."
xcodegen generate -q
target=${1:-all}
ipad_sim=${IPAD_SIMULATOR:-"iPad Pro 13-inch (M5)"}

if [[ $target == ipad || $target == all ]]; then
  echo "== iPad simulator: $ipad_sim"
  xcodebuild -project Gridwork.xcodeproj -scheme Gridwork \
    -destination "platform=iOS Simulator,name=$ipad_sim" \
    -derivedDataPath build/sim test | grep -E "error:|Test Case.*(passed|failed)|TEST (SUCCEEDED|FAILED)"
fi
if [[ $target == mac || $target == all ]]; then
  echo "== Mac Catalyst"
  xcodebuild -project Gridwork.xcodeproj -scheme Gridwork \
    -destination "platform=macOS,variant=Mac Catalyst" -allowProvisioningUpdates \
    -derivedDataPath build/mac test | grep -E "error:|Test Case.*(passed|failed)|TEST (SUCCEEDED|FAILED)"
fi
