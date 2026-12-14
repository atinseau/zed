---
title: Building Zed for iOS
description: "Guide to checking that Zed compiles for iOS, and how Zed adapts to iOS."
---

# Building Zed for iOS

The `zed` crate compiles for iOS devices (`aarch64-apple-ios`) and the iOS simulator (`aarch64-apple-ios-sim`).
GPUI runs on iOS through `gpui_platform_ios`, which `gpui_platform::current_platform` selects when `target_os = "ios"`.
There is no script to bundle the app for iOS yet. This page covers compilation only.

## Dependencies

iOS builds require macOS.

- Install [rustup](https://www.rust-lang.org/tools/install)

- Install [Xcode](https://apps.apple.com/us/app/xcode/id497799835?mt=12) with the iOS platform and the iOS simulator, then select it as described in [Building Zed for macOS](./macos.md).

- Add the iOS targets to your Rust toolchain:

  ```sh
  rustup target add aarch64-apple-ios aarch64-apple-ios-sim
  ```

- Install `cmake`, which `wasmtime-c-api-impl` needs for the WebAssembly support of Tree-sitter:

  ```sh
  brew install cmake
  ```

## Checking the iOS build

```sh
script/check-ios
```

The script runs `cargo check --package zed` for both iOS targets and passes any extra arguments to Cargo, for example `script/check-ios --keep-going`.
It sets `IPHONEOS_DEPLOYMENT_TARGET` to `17.0` unless the variable is already set.

## How Zed adapts to iOS

An iOS app runs in a sandbox. It cannot spawn processes, write outside its container, or replace its own bundle, and the App Store installs its updates.
Zed handles these differences with `#[cfg(target_os = "ios")]` next to the existing macOS, Linux and Windows code.
When a feature cannot work on iOS, it is absent from the interface or it fails with an explicit error where Zed already reports failures.

| Location | Behavior on iOS | iOS constraint |
| --- | --- | --- |
| `crates/zed` (`main.rs`, `zed.rs`, `reliability.rs`) | The `crashes` crate is not a dependency. Zed installs no crash handler and uploads no minidumps, neither its own nor those of a remote server. | `minidump-writer` and `crash-handler` have no iOS backend. iOS reports crashes through MetricKit. |
| `crates/zed/src/main.rs` | The single instance check always succeeds. | iOS runs at most one instance of an app. |
| `crates/zed` (`zed.rs`, `app_menus.rs`) | The `install_cli` crate is not a dependency. The "Install CLI" menu item and the `cli: install cli binary` and `cli: register zed scheme` actions are absent. | An app cannot write to `/usr/local/bin`, and it declares its URL schemes in `Info.plist`. |
| `crates/auto_update`, `crates/zed/src/zed/app_menus.rs` | Zed does not poll for updates, and the "Check for Updates" menu item and action are absent. The updater still downloads `remote_server` binaries for remote projects. | An app cannot replace its own bundle. TestFlight and the App Store update it. |
| `crates/zed/src/zed.rs` | The file watcher is not probed at startup, as on macOS. | Native file watching uses kqueue, which every iOS app can use. |
| `crates/project/src/lsp_store.rs` | Starting a language server for a local worktree fails with "Language servers run on the remote host on iOS", shown as a failed language server. | An app cannot spawn processes. Language servers run on the remote host. |
| `crates/language`, `crates/languages` | `LspInstaller` download methods fail with the same error by default, and the rust-analyzer, ty, Ruff and Pyrefly adapters leave out their download code. | No language server binary can run on iOS, so none is downloaded. |
| `crates/sandbox` | `Sandbox::can_create` and `Sandbox::wrap` return `SandboxError::UnsupportedPlatform`. | An app cannot spawn processes, so there is no command to sandbox. |
| `crates/fs` | The `trash` crate is not a dependency. Moving a file to the trash fails with an explicit error, and "Delete" still removes it. File paths and exclusive renames use the same Darwin calls as macOS. | An iOS app has no system trash, and `trash` has no iOS backend. |
| `crates/settings/src/vscode_import.rs` | Terminal settings are not imported from VS Code. | VS Code has no iOS terminal settings, and an iOS app has no local shell. |
| `crates/screen_capture`, `crates/livekit_client` | No screen can be shared. `screen_capture::sources` fails with an explicit error, and the frame type has no values. Remote video tracks still play. | Zed has no iOS screen capture backend. |
| `crates/client/src/telemetry.rs` | Telemetry reports the OS as "iOS" with the version from `NSProcessInfo`, as on macOS. | iOS is a separate operating system with its own versions. |

The `cli` crate stays in the iOS build for its request types. On iOS, no other process can hand a command line request to Zed, so the iOS `Info.plist` must not declare the `zed-cli` URL scheme.
