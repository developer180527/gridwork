#!/bin/zsh
# Builds the IronCalc-based engine (engine/) into Frameworks/GridworkEngine.xcframework
# for iPad/iPhone devices, the Apple-silicon simulator and Mac Catalyst.
# Needs: rustup targets aarch64-apple-ios, aarch64-apple-ios-sim, aarch64-apple-ios-macabi.
set -e
cd "$(dirname "$0")/.."
targets=(aarch64-apple-ios aarch64-apple-ios-sim aarch64-apple-ios-macabi)
export IPHONEOS_DEPLOYMENT_TARGET=18.0
for t in $targets; do
  cargo build --manifest-path engine/Cargo.toml --release --target $t
done
out=Frameworks/GridworkEngine.xcframework
rm -rf $out
args=()
for t in $targets; do
  args+=(-library engine/target/$t/release/libgridwork_engine.a -headers engine/include)
done
xcodebuild -create-xcframework $args -output $out
echo "Built $out"
