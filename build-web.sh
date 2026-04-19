#!/usr/bin/env bash
# LD59 · WASM 构建 + itch.io 打包
# 用法：
#   ./build-web.sh           # 只构建
#   ./build-web.sh --zip     # 构建 + 打 zip（ld59-web.zip）
#   ./build-web.sh --serve   # 本地起服务 http://127.0.0.1:8080

set -euo pipefail
cd "$(dirname "$0")"

case "${1:-}" in
    --serve)
        echo ">> trunk serve (Ctrl+C 停止)"
        trunk serve
        ;;
    --zip)
        echo ">> 构建 release + 打包 itch.io zip"
        trunk build --release
        cd dist
        rm -f ../ld59-web.zip
        zip -r ../ld59-web.zip ./*
        cd ..
        echo ">> 产物：$(pwd)/ld59-web.zip ($(du -h ld59-web.zip | cut -f1))"
        echo ">> 上传到 itch.io 时选 'This file will be played in the browser'，viewport 设 1280x720"
        ;;
    *)
        echo ">> trunk build --release"
        trunk build --release
        echo ">> 完成。产物在 dist/，预览用 ./build-web.sh --serve"
        ;;
esac
