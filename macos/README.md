# Build the macOS Preview edition

The macOS app uses the existing BD2ModPreview renderer and resource browser. The build pins the Preview repository to v1.0.15 and applies `modpreview.patch` before packaging. The Windows Manager keeps its existing source and build.

Install Xcode Command Line Tools, Node.js, pnpm, and Rust, then run:

```sh
./macos/build.sh
```

For a universal build, install both Apple targets with `rustup target add aarch64-apple-darwin x86_64-apple-darwin`, then run `./macos/build.sh --target universal-apple-darwin`.

Find the DMG and app under `.build/macos/target`. Use `BD2_PREVIEW_SOURCE` to reuse a local Git checkout containing the pinned Preview revision. Set the Tauri Apple signing environment variables to build with a Developer ID identity.

The macOS edition has its own release tag and bundle identifier. Its GitHub prerelease includes the DMG and a signed macOS archive with an update manifest. Publish it from the production merge commit using the macOS version from `tauri.macos.conf.json`. The Preview edition is installed manually from its Releases page. The stable Windows updater continues to use the repository's latest stable Release.
