#!/bin/zsh
# 构建 译阅 TransRead.app —— 标准 Xcode 工程（xcodegen 生成 TransRead.xcodeproj + xcodebuild）
set -e
cd "$(dirname "$0")"

CONFIG="${1:-Release}"
case "${CONFIG:l}" in
  release) CONFIG="Release" ;;
  debug)   CONFIG="Debug" ;;
esac

# 1. 从 project.yml 生成 Xcode 工程（project 变更后需重新生成）
xcodegen generate

# 2. xcodebuild 构建 .app（ad-hoc 签名，本机直接运行）
BUILD_DIR=".build/xcode"
xcodebuild \
  -project TransRead.xcodeproj \
  -scheme TransRead \
  -configuration "$CONFIG" \
  -derivedDataPath "$BUILD_DIR" \
  -quiet \
  build

APP="译阅 TransRead.app"
rm -rf "$APP"
cp -R "$BUILD_DIR/Build/Products/$CONFIG/TransRead.app" "$APP"

# 3. 兜底 ad-hoc 签名（保证拖到任何机器都能直接开）
#    图标走标准 Assets.xcassets/AppIcon.appiconset，Xcode 直接 Run 与脚本打包都生效
codesign --force --deep -s - "$APP" 2>/dev/null || true

echo "OK: $APP"
du -sh "$APP" | awk '{print $1"\t"$2}'
