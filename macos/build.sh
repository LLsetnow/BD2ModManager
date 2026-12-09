#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
preview_commit=d92cef79c6b32a479b3327eb7657b8d21039e3af
build_root="${BD2_MACOS_BUILD_DIR:-$root/.build/macos}"
source_checkout="${BD2_PREVIEW_SOURCE:-$build_root/upstream}"
mkdir -p "$build_root"
build_root="$(cd "$build_root" && pwd)"
app_source="$build_root/source"

if [[ ! -e "$source_checkout/.git" ]]; then
  git clone --depth 1 --branch v1.0.15 https://github.com/LLsetnow/BD2ModPreview.git "$source_checkout"
fi
if [[ "$(git -C "$source_checkout" rev-parse v1.0.15^{commit} 2>/dev/null || git -C "$source_checkout" rev-parse HEAD)" != "$preview_commit" ]]; then
  echo "BD2ModPreview v1.0.15 must resolve to $preview_commit." >&2
  exit 1
fi

mkdir -p "$app_source"
git -C "$source_checkout" archive "$preview_commit" \
  LICENSE index.html package.json pnpm-lock.yaml pnpm-workspace.yaml \
  tsconfig.json tsconfig.node.json vite.config.ts public src src-tauri \
  | tar -xf - -C "$app_source"
(
  cd "$app_source"
  git init --quiet
  git apply --check "$root/macos/modpreview.patch"
  git apply "$root/macos/modpreview.patch"
  cp "$root/macos/local_mods.rs" src-tauri/src/local_mods.rs
  cp "$root/macos/tauri.macos.conf.json" src-tauri/tauri.macos.conf.json

  pnpm install --frozen-lockfile
  export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$build_root/target}"
  pnpm tauri build --ci --bundles app,dmg "$@" -- --locked
)
