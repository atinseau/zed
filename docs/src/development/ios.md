---
title: Building Zed for iOS
description: "Guide to building, signing and running Zed on iOS, and how Zed adapts to iOS."
---

# Building Zed for iOS

The `zed` crate compiles for iOS devices (`aarch64-apple-ios`) and the iOS simulator (`aarch64-apple-ios-sim`).
GPUI runs on iOS through `gpui_platform_ios`, which `gpui_platform::current_platform` selects when `target_os = "ios"`.
`script/bundle-ios` builds `Zed.app` for the simulator or for devices.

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

## Bundling the app

```sh
script/bundle-ios                        # simulator, dev profile
script/bundle-ios -t device -p release   # device, release profile
```

`-t` selects `simulator` (the default) or `device`, and `-p` selects the Cargo profile: `dev` (the default), `release-fast` or `release`.
The script generates the licenses like `script/bundle-mac`, runs `cargo build --package zed --bin zed` for the target, and writes the bundle to `target/<target>/<profile directory>/bundle/ios/Zed.app`.
Dev builds enable `util/debug-embed`, because the app cannot read the assets from the checkout. Every build embeds the assets in the binary, so the bundle holds no other resources.
Builds of the dev channel also contain the remote server for SSH hosts, see [Remote projects](#remote-projects).

The bundle takes its name, bundle identifier and icon from the `[package.metadata.bundle-<channel>]` section of `crates/zed/Cargo.toml`, like the macOS bundle, for the channel in `crates/zed/RELEASE_CHANNEL`.
`crates/zed/resources/ios/Info.plist` declares the scene delegate of GPUI, the `zed` URL scheme, file sharing with the Files app and the supported orientations.
It also sets `CADisableMinimumFrameDurationOnPhone`, without which iOS limits the frame rate of an iPhone app to 60 Hz, so that Zed draws at the 120 Hz of ProMotion displays, like on the desktop.
The script adds the version, the minimum iOS version, the supported platform, the device family and the SDK and Xcode versions.
`script/ios/app-icon.swift` crops the opaque tile out of the macOS icon, and `actool` compiles it into the asset catalog of the bundle.

## Running in the simulator

```sh
script/bundle-ios -i booted
```

`-i` installs the bundle on a booted simulator, given by UDID or `booted`, and launches it. The equivalent commands are:

```sh
xcrun simctl install booted target/aarch64-apple-ios-sim/debug/bundle/ios/Zed.app
xcrun simctl launch --console-pty booted dev.zed.Zed-Dev
```

With `--console-pty`, Zed logs to the terminal. Otherwise it writes `Library/Logs/Zed/Zed.log` in the data container of the app, which `xcrun simctl get_app_container booted dev.zed.Zed-Dev data` prints.
Arguments after the bundle identifier reach Zed like command line arguments, for example a folder and a file of the app container to open.

### Touch and keyboard input in the simulator

Since Xcode 27, simulators run in Device Hub, which has no I/O menu. A hardware keyboard is connected to the simulator, so iOS shows no software keyboard, and the "Capture Keyboard" toolbar button sends the keys of the Mac to the simulator while Device Hub is the active app. Holding Escape stops the capture.
A click on the simulated screen is a tap. GPUI delivers a tap as a mouse down followed by a mouse up when the finger lifts, so buttons work with taps. The keys that Device Hub captures reach Zed as those of a hardware keyboard, so key bindings such as ⌘⇧P run. Device Hub sends the position of each key, so the keyboard layout of the simulator decides its character.

## Signing for devices

Device bundles are signed with the identity in `ZED_IOS_SIGNING_IDENTITY` and the provisioning profile in `ZED_IOS_PROVISIONING_PROFILE`:

```sh
security find-identity -v -p codesigning
ZED_IOS_SIGNING_IDENTITY="Apple Development: Jane Doe" \
ZED_IOS_PROVISIONING_PROFILE=~/Library/Developer/Xcode/UserData/Provisioning\ Profiles/<UUID>.mobileprovision \
  script/bundle-ios -t device
```

The script checks that the profile is an iOS profile, that it has not expired, that it allows the bundle identifier and that it contains the certificate of the identity.
It expands the variables of `crates/zed/resources/ios/zed.entitlements` with the team of the profile, takes `get-task-allow` from the profile, and embeds the profile in the bundle.
Without these variables, the device bundle is signed ad hoc and cannot be installed on a device. Simulator bundles are always signed ad hoc.
The script never installs anything on a device.

## Local projects

An iOS app reads and writes files in its own container only. The `Documents` folder of the container appears in the Files app under the name of the app, thanks to `UIFileSharingEnabled` and `LSSupportsOpeningDocumentsInPlace`, so local projects live there.
When Zed has no workspace to restore at launch, it opens that folder as a project instead of an empty window.
Otherwise Zed restores the last session, and opens the paths and `zed://` URLs it receives, as on the desktop.

GPUI has no iOS file picker yet: `prompt_for_paths` and `prompt_for_new_path` fail. Zed then shows the error and falls back to its own path prompt, as it does when the system prompt fails on Linux.

iOS moves the data container of an app to a new directory each time it installs or updates the app, and keeps its contents.
Zed therefore stores the paths inside the container relative to its root, which is the home directory of the app, and resolves them against the current root when it reads them back, so the session, the recent projects and the open items survive an update.
`path::app_container` does the conversion, `sqlez` applies it to every `Path` and `PathBuf` value of the databases and `PathList` to the lists of workspace paths. The few text columns that copy a path apply it too.
Paths outside the container, like those of remote projects, are stored unchanged. Paths that an earlier build stored as absolute paths keep pointing to the container of that build, which Zed cannot map to the new container without guessing its location, so Zed leaves those workspaces out of its recent projects and deletes them after seven days, like any workspace whose folders no longer exist.

## Remote projects

Zed opens SSH projects on iOS like on the desktop, from the `ssh_connections` settings, the remote projects modal or an `ssh://` URL.
It installs `remote_server` on the host, starts its proxy and talks to it with the same protocol, so language servers, Git, search and project symbols run on the host.
The difference is the SSH client. An iOS app cannot start the `ssh` binary, so `remote::transport::russh` connects to the host inside Zed with the [russh](https://crates.io/crates/russh) crate.
It runs the commands of `remote::transport::ssh` on SSH channels, uploads files with SFTP and shares the code that detects the platform of the host and installs the remote server.

The connection reads the same options as `ssh`:

| Option | Source |
| --- | --- |
| Host, port, user | The connection, then the first `-p`, `-l`, `-o Port=`, `-o User=` or `-o HostName=` of its `args`. The default port is 22. Without a user, Zed takes `USER` or `LOGNAME` from its environment, and fails with an error that asks for one when neither is set. |
| Identity files | Each `-i` and `-o IdentityFile=` of `args`. Without them, `~/.ssh/id_rsa`, `~/.ssh/id_ecdsa` and `~/.ssh/id_ed25519`. Relative paths and `~` are relative to the home directory of the app, which is its data container on iOS. |
| Known hosts | `~/Library/Application Support/Zed/ssh/known_hosts` in the data container, or the file of `-o UserKnownHostsFile=`. |
| Port forwards | `port_forwards`, `-L` and `-o LocalForward=`. Zed listens on the local ports and forwards the connections through the session. |
| Timeout | `connection_timeout` or `-o ConnectTimeout=`, 17 seconds by default, like the wait of the `ssh` transport for a connection that opens no prompt. |

Zed tries the identity files, then keyboard-interactive and password authentication, and asks for passphrases and passwords with the prompts of `ssh`.
For a host key that the known hosts file does not list, it asks the question of `ssh` and adds the key once the user answers `yes` or the fingerprint. It refuses a key that differs from the known one, with the warning of `ssh`.
`-J`, `ProxyJump` and `ProxyCommand` fail with an explicit error, because they need another SSH connection or a local process. Other options are logged and ignored.
Zed does not read `~/.ssh/config` and has no SSH agent. No interface imports keys yet: on the simulator, copy a key to `.ssh` in the data container that `xcrun simctl get_app_container booted dev.zed.Zed-Dev data` prints.

Terminals and tasks of SSH projects run on the host, as on the desktop. Zed stages their command on the remote server, then `RemoteConnection::start_staged_pty` runs its launcher in the pseudo-terminal of an SSH channel, where the desktop runs `ssh -t` in a local pseudo-terminal.
The terminal parses the output of the channel and writes its input through a `terminal::ExternalPty`, and sends its size as window changes. Closing it sends `SIGHUP` to the command, as closing the terminal of `ssh -t` does, and the host closes the channel once the command exits.

Desktop dev builds build `remote_server` from the checkout when they connect to a host, as `ZED_BUILD_REMOTE_SERVER` controls, or upload the binary of `ZED_COPY_REMOTE_SERVER`. An iOS app cannot run Cargo, so `script/bundle-ios` builds `remote_server` with the profile of the app for each Rust target of `ZED_IOS_REMOTE_SERVER_TARGETS` (`aarch64-apple-darwin` by default) in bundles of the dev channel, and stores it compressed as `remote_server/zed-remote-server-<os>-<arch>.gz`, the name of the release assets.
Optimized bundles of the dev channel, such as `script/bundle-ios -t device -p release-fast`, enable the `build-remote-server-binary` feature of the `remote` crate so that they look for this binary too, as optimized desktop builds do with the same feature.
An iOS dev build uploads this binary instead of building one, and honors `ZED_COPY_REMOTE_SERVER` and `ZED_BUILD_REMOTE_SERVER` like the desktop. `script/bundle-ios` stores the SHA-256 digest of the uncompressed binary next to it, and Zed skips the upload when the server on the host has the same digest. It fails with an explicit error for a host whose platform the bundle lacks. Building for Linux requires a C toolchain for the Linux target, for example with `cargo zigbuild` on the desktop.
Other release channels download the remote server of their version, like the desktop.

Run `cargo test --package remote --features russh` to test the transport on the desktop. On macOS, the tests connect to the `sshd` of the system, run as the current user on a free port.

## How Zed adapts to iOS

An iOS app runs in a sandbox. It cannot spawn processes, write outside its container, or replace its own bundle, and the App Store installs its updates.
Zed handles these differences with `#[cfg(target_os = "ios")]` next to the existing macOS, Linux and Windows code.
When a feature cannot work on iOS, it is absent from the interface or it fails with an explicit error where Zed already reports failures.

| Location | Behavior on iOS | iOS constraint |
| --- | --- | --- |
| `crates/zed` (`main.rs`, `zed.rs`, `reliability.rs`) | The `crashes` crate is not a dependency. Zed installs no crash handler and uploads no minidumps, neither its own nor those of a remote server. | `minidump-writer` and `crash-handler` have no iOS backend. iOS reports crashes through MetricKit. |
| `crates/zed/src/main.rs` | The single instance check always succeeds. | iOS runs at most one instance of an app. |
| `crates/zed/src/main.rs` | Zed loads no login shell environment at launch, and opens the `Documents` folder of the app when it has no workspace to restore. | An app cannot spawn a shell, and its local files live in its container. |
| `crates/zed/src/main.rs`, `crates/workspace` (`retain_front_window`, `window_for_new_workspace`), `crates/recent_projects`, `crates/git_ui_core`, `crates/sidebar` | When Zed restores the last session, it opens only the window that was in front when the session ended, with all of its workspaces. A workspace that would open in a new window, such as with `workspace: new window`, a recent or remote project opened in a new window, or a worktree, opens in the window in front instead, as when the user opens a project in the current window: the window keeps its other workspaces in the threads sidebar, or asks to save the one it replaces when the multi-workspace is disabled. "Open Project in New Window" is absent. Desktop platforms show several windows, so nothing changes there. | `gpui_platform_ios` reports that it can't show several windows at once (`App::can_show_multiple_windows`): the windows of an app share its single scene, where the window in front hides the others. |
| `crates/remote` | SSH connections use `remote::transport::russh`, and dev builds take the remote server from the app bundle, see [Remote projects](#remote-projects). The `russh` feature builds the transport on other platforms for its tests. | An app cannot start the `ssh` binary or run Cargo. |
| `crates/remote`, `crates/terminal` (`ExternalPty`), `crates/project` (`terminals.rs`) | Terminals and tasks of SSH projects run in the pseudo-terminal of an SSH channel, see [Remote projects](#remote-projects). Debug adapters, ACP agents and context servers of SSH projects fail with "Zed connects to this SSH host without an ssh process, and cannot run this command on the host through one". Desktop connections run all of them through a local `ssh` process, so nothing changes there. | The desktop runs them through a local `ssh` process. |
| `crates/zed/build.rs` | The binary links with `-ObjC`, as on macOS, and without the macOS frameworks. | WebRTC adds methods to UIKit classes in Objective-C categories, which the linker drops otherwise. iOS has no ScreenCaptureKit. |
| `crates/paths` | Data, logs and caches use `~/Library/Application Support/Zed`, `~/Library/Logs/Zed` and `~/Library/Caches/Zed` as on macOS. The configuration lives in `~/Library/Application Support/Zed/config`. `paths::documents_dir` returns the `Documents` folder. | An app can only write to its container, where `~/.config` and `~/.cache` are not writable on a device. |
| `crates/settings`, `crates/ui` | The default keymap is `default-macos.json`, with the macOS base keymaps and overrides, and Option is named "option". | Hardware keyboards for iOS have the Apple layout with Command and Option. |
| `crates/editor`, `crates/workspace`, `crates/project_panel`, `crates/terminal` | Option copies a dragged selection, tab or file, and Option types characters in the terminal unless `option_as_meta` is set, as on macOS. | Same Apple keyboard conventions. |
| `crates/project/src/environment.rs` | A local directory has an empty shell environment. | An app cannot spawn a shell. |
| `crates/path`, `crates/sqlez`, `crates/util` (`PathList`), `crates/workspace`, `crates/editor`, `crates/terminal_view`, `crates/git_ui` | Paths inside the app container are stored relative to its root and resolved against the current root. | iOS moves the data container of the app at each installation or update. |
| `crates/project_panel` | The "Trash" menu item is absent for local projects. | An iOS app has no trash for its files. |
| `crates/project_panel`, `crates/editor`, `crates/image_viewer`, `crates/outline_panel`, `crates/workspace` (tab menu, file that cannot be opened), `crates/snippets_ui`, `crates/zed` | "Reveal in File Manager", "Open in Default App", `snippets: open folder` and `workspace: reveal log in file manager` are absent from menus, buttons and the command palette, and their key bindings do nothing. | `reveal_path` and `open_with_system` of `gpui_platform_ios` do nothing, see below. |
| `crates/workspace` | The error about a database changed by a newer version of Zed offers "Dismiss" instead of "Check for Updates". | The App Store updates the app. |
| `crates/workspace/src/workspace.rs` (`client_side_decorations`) | The window content stays inside the safe area that GPUI reports, and the reserved areas show the title bar background. Desktop windows report no safe area, so nothing changes there. | The status bar, the camera housing and the home indicator cover parts of the screen. |
| `crates/zed/src/zed/ios/layout.rs`, `crates/workspace` (`Workspace::set_min_center_size`, `Workspace::set_min_pane_size`) | Docks and the thread sidebar leave at least 60 columns and 8 lines of the buffer font to the center, and the center shows the active pane alone while the panes of a split do not all get 40 columns and 8 lines. The docks and the thread sidebar that would leave less show over the center instead of beside it, the most recently opened ones first, except that the thread sidebar takes its place before the dock of its edge, so that no panel covers another one. The center dims under them, and they take their place beside it again when the window grows. See [Window layout](#window-layout). Desktop workspaces set no minimum, so their docks always show beside the center. | The window changes size when the device rotates and when an iPhone Duo folds or unfolds, and the project panel alone takes half of a folded iPhone Duo. |
| `crates/workspace/src/modal_layer.rs`, `crates/picker/src/shape.rs` | Modals stay inside the window content, which excludes the safe area and client-side decorations, with a margin of half a rem on each side. Wider modals, such as the Restricted Mode prompt, shrink to that width. Pickers, such as the command palette and the file finder, open at 34 rems, or at the width of the modal layer when the window is narrower, and keep their size wherever they fit. This applies on every platform. | A folded iPhone Duo is 466 points wide, less than the Restricted Mode prompt (40 rems) and the pickers. |
| `crates/ui/src/traits/styled_ext.rs` (`elevation_3`), `crates/remote_connection` | Modal surfaces have a minimum width of zero, so the modal layer narrows any modal of a fixed width, such as the remote connection modal (34 rems), and its labels truncate or wrap. Without it, a modal could not become narrower than its longest line of text, because GPUI measures text without wrapping when it computes the minimum width of its content. This applies on every platform. | Same width of a folded iPhone Duo. |
| `crates/editor/src/input.rs` (`EntityInputHandler for Editor`) | Editors report the length of their document in UTF-16 code units. A line break that an editor receives alone as text input is the return key: it runs the action bound to enter, such as `menu::Confirm` in pickers, in the project search and in the SSH prompts, `editor::ConfirmRename`, `editor::ConfirmCompletion` or `editor::Newline`, and the editor inserts it as text only when no binding handles it. This applies on every platform, where desktop keyboards deliver enter as a key event. | The text input view of `gpui_platform_ios` takes the keyboard only for a focused input handler whose selection lies within a document of known length. iOS keyboards deliver their return key as text. |
| `crates/editor/src/element/mouse.rs` | A long press on the text or the gutter of an editor opens its context menu, like a right click, with Go to Definition and Rename Symbol. This applies on every platform with a touch screen. Elsewhere, a long press clicks the secondary button where it starts, see [Touch](#touch), and buttons that appear on hover, such as the close buttons of tabs with the default `tabs.show_close_button`, cannot be tapped. | Touch screens have no right click and no hover. GPUI reports a long press as a `LongPressEvent`. |
| `crates/zed/src/zed.rs` (`init_app_appearance`) | The status bar shows light content with a dark theme and dark content with a light theme, through `gpui_platform_ios::ios::set_status_bar_style`. It follows theme changes, including those that follow the system appearance. | The status bar is drawn over the title bar background of Zed, and `App::set_window_appearance` does nothing on iOS. |
| `crates/zed` (`zed.rs`, `app_menus.rs`) | The `install_cli` crate is not a dependency. The "Install CLI" menu item and the `cli: install cli binary` and `cli: register zed scheme` actions are absent. | An app cannot write to `/usr/local/bin`, and it declares its URL schemes in `Info.plist`. |
| `crates/auto_update`, `crates/zed/src/zed/app_menus.rs` | Zed does not poll for updates, and the "Check for Updates" menu item and action are absent. The updater still downloads `remote_server` binaries for remote projects. | An app cannot replace its own bundle. TestFlight and the App Store update it. |
| `crates/zed/src/zed.rs` | The file watcher is not probed at startup, as on macOS. | Native file watching uses kqueue, which every iOS app can use. |
| `crates/project/src/manifest_tree/server_tree.rs` | A local project has no language server, as when `enable_language_server` is off, so the status bar reports no failure. Remote projects keep the language servers of the host. | An app cannot spawn processes. Language servers run on the remote host. |
| `crates/project/src/lsp_store.rs` | Any other attempt to start a language server for a local worktree fails with "Language servers run on the remote host on iOS". | Same constraint. |
| `crates/project/src/prettier_store.rs` | A local project never installs or starts Prettier, so the log reports no installation failure. Formatting with Prettier, chosen explicitly or by the `auto` formatter, changes nothing, as on the desktop when Prettier is unavailable, and the other formatters of the list still run. Remote projects run Prettier on the host. | Prettier runs on Node.js in a child process, which an app cannot start. |
| `crates/language`, `crates/languages` | `LspInstaller` download methods fail with the same error by default, and the rust-analyzer, ty, Ruff and Pyrefly adapters leave out their download code. | No language server binary can run on iOS, so none is downloaded. |
| `crates/language`, `crates/extension_host`, `Cargo.toml` | Wasmtime compiles WebAssembly grammars and extensions to Pulley bytecode and interprets it, and reserves less address space for their memories. See [Extensions](#extensions). | iOS does not let apps create executable memory, so Cranelift cannot run its machine code. iOS also limits the address space of an app. |
| `crates/extensions_ui` | The "Install Dev Extension" button is absent, and the `zed: install dev extension` and `zed: rebuild dev extension` actions are not registered. | Cargo, rustup and the Clang of the WASI SDK compile dev extensions, and an app cannot spawn processes. |
| `crates/sandbox` | `Sandbox::can_create` and `Sandbox::wrap` return `SandboxError::UnsupportedPlatform`. | An app cannot spawn processes, so there is no command to sandbox. |
| `crates/fs` | The `trash` crate is not a dependency. Moving a file to the trash fails with an explicit error, and "Delete" still removes it. File paths and exclusive renames use the same Darwin calls as macOS. | An iOS app has no system trash, and `trash` has no iOS backend. |
| `crates/project` (`Project::supports_terminal`), `crates/terminal_view`, `crates/project_panel`, `crates/editor`, `crates/workspace` (tab menu) | Local projects have no terminal. The terminal panel of a local project explains that terminals run on the host of a remote project and opens the list of remote projects, restores no terminal of an earlier session, and "Open in Terminal" is absent from the menus of local files. Remote projects keep their terminals. | An app cannot spawn processes. |
| `crates/settings/src/vscode_import.rs` | Terminal settings are not imported from VS Code. | VS Code has no iOS terminal settings, and an iOS app has no local shell. |
| `crates/screen_capture`, `crates/livekit_client` | No screen can be shared. `screen_capture::sources` fails with an explicit error, and the frame type has no values. Remote video tracks still play. | Zed has no iOS screen capture backend. |
| `crates/client/src/telemetry.rs` | Telemetry reports the OS as "iOS" with the version from `NSProcessInfo`, as on macOS. | iOS is a separate operating system with its own versions. |

The `cli` crate stays in the iOS build for its request types. On iOS, no other process can hand a command line request to Zed, so the iOS `Info.plist` must not declare the `zed-cli` URL scheme.

## Window layout

An iOS window changes size while Zed runs. An iPhone Duo window is 466 × 678 points folded in portrait, 678 × 466 points folded in landscape, and 669 × 951 or 951 × 669 points unfolded.
Docks keep the sizes that the user gives them, so `crates/zed/src/zed/ios/layout.rs` gives each workspace a minimum center size with `Workspace::set_min_center_size`.
The minimum is 60 columns of the buffer font, gutter included, and 8 lines, so it follows the buffer font family, `buffer_font_size` and `buffer_line_height`. With the default font settings, it is about 540 × 195 points.

The workspace keeps this minimum with the following rules.

- Along each axis, the open docks take their place beside the center in the order in which they opened, as long as the center keeps the minimum. The others show over the center, at their edge and with their own size, with a shadow, and the center dims under them. Opening a dock therefore never moves or hides the docks already open, and every open dock shows.
- The workspace places the panels before the window lays them out, from the room that they share with the center. Opening or closing a panel does not change that room, so the first frame that shows a panel shows it in its place.
- When the workspace changes size, for example when the device rotates or folds, the docks take their places again with the same rule. No dock closes.
- A dock that shows over the center closes when the user touches the center, as the sidebars of iPadOS do. Like a zoomed panel, it also closes when a pane of the center gets the focus and when another dock opens.
- Docks keep their sizes. Over the center, a dock takes the size that it would take beside the center as the only open panel, so its size does not change with the other panels. A zoomed panel covers the center, so it takes no place beside it.

With the default settings, this table shows where the project panel (240 points wide) and a bottom dock of 320 points fit beside the minimum center.

| Posture | Project panel | Bottom dock |
| --- | --- | --- |
| Folded, portrait | Does not fit, so it shows over the editor | Fits |
| Folded, landscape | Shows over the editor | Shows over the editor |
| Unfolded, portrait | Shows over the editor | Fits |
| Unfolded, landscape | Fits | Fits |

A dock that shows over the center is open, so its panel button, the back button and the saved session treat it as any open dock.

The thread sidebar follows the same rules as the side docks, in the order in which it opened among them, with one exception: it shows against the edge of the window, and the dock of its edge between it and the center, so it takes its place before that dock whatever order they opened in. When both do not fit, the dock shows over the center beside the sidebar, and a panel never covers another one. With the agent panel open, opening the thread sidebar on an unfolded iPhone Duo therefore shows the sidebar beside the workspace and the agent panel over the editor beside it.
When the sidebar would leave the center narrower than the minimum, it shows over the workspace, at the edge of its side, and touching the workspace closes it. Opening the sidebar closes the docks that show over the center, except the dock of its edge when the sidebar takes its place beside the workspace.

The panes of a split have their own minimum, 40 columns of the buffer font and 8 lines, set with `Workspace::set_min_pane_size`. While the center beside the open docks cannot give it to every pane, the center shows the active pane alone, as when it is maximized. The panes stay split, so the session keeps them, and they show again once they fit. With the default settings, two panes side by side show on an unfolded iPhone Duo in landscape when no side dock is open, and the active pane shows alone in the other postures.

### The vertical bar

From iOS 27.1, an iPhone Duo shows the status bar and the navigation bar of a window in a vertical bar on its side, which the safe area of the window reserves. Without a vertical bar, as on an unfolded Duo in portrait or on other iPhones, iOS shows the same navigation bar at the top of the window, in the row of the status bar when it fits, and the safe area includes it. Zed puts the following in the navigation bar.

- The back button, the leading item of the navigation bar, from `crates/zed/src/zed/ios/back_button.rs`.
- In workspace windows, buttons for the command palette, the file finder and the tab switcher, from `crates/zed/src/zed/ios/navigation_bar.rs`.
- In workspace windows, the button of the threads sidebar and the panel buttons, in a group of their own after the commands. The button of the threads sidebar shows speech bubbles, so that it does not pass for the project panel. The panels follow in the order of their activation priority, which orders the buttons of each dock in the status bar, rather than dock after dock, so that the project panel comes before the Git, collaboration, outline and debug panels. The button of the open panel shows as selected and closes its dock. `navigation_bar.rs` gives them through `workspace::PlatformPanelButtons`, so the workspace leaves them out of its rail and its status bar, with a vertical bar or at the top of the window.
- A long press on one of these buttons shows the menu that a right click on its button in the status bar shows on the desktop, from `PanelButton::menu` and `SidebarButton::menu`: the dock of the panel (Dock Left, Right or Bottom), its flexible or fixed width and hiding its button, or the side of the threads sidebar (Left or Right). `gpui_platform_ios` shows it as the menu of the native item (`NavigationBarItem::menu`).
- In every window, the overflow menu of the navigation bar, which iOS shows as a "More" button at its end. It holds the items that have no room in the bar, such as panel buttons in a folded Duo, then the application menus of `crates/zed/src/zed/app_menus.rs`, so every menu command can be reached by touch.

The controls at the bottom of the window, those of the status bar and of the bottom bar of the threads sidebar, sit above the home indicator, as the toolbars of iOS apps do, while their background reaches the bottom edge. `workspace::bottom_controls_inset` gives that space. Touches near the home indicator wait for its system gesture, and the rounded corners of the display cut into that band.

The items of the navigation bar follow the theme of Zed. `App::set_window_appearance` sets the light or dark style of UIKit on each window, so the native controls of a dark theme are dark even when iOS is light.

### Touch

GPUI reports whether the primary pointer of a window is coarse, like the CSS media query `(pointer: coarse)`. It is coarse on iOS. Shared crates adapt to touch through `Window::primary_pointer_is_coarse` rather than the target platform, so desktop windows, whose pointer is fine, do not change.

- Buttons take touches up to 44 × 44 points around them without growing, through `InteractiveElement::min_touch_target`. A touch only reaches that area when it lands on no other element that has one, so neighbors keep their own touches.
- List items show what they reveal on hover, such as the close button of every row of the tab switcher.
- Buttons that a hover would reveal stay visible, such as the buttons of the project headers of the thread sidebar.
- Panes keep their new, split and zoom buttons when they lose the focus, and the tab bar and the rail show a scrollbar when their contents overflow.
- A long press that no element claims clicks the secondary button where it started, as on iPadOS, so every context menu that opens with a right click opens with a long press, such as those of tabs and of the project, Git, outline and terminal panels. A tooltip shows on a long press only when no listener stops the propagation of that click, which context menus do.
- A long press on a tab opens its menu. Moving the finger then closes the menu and drags the tab, which lifting the finger drops, as for any element with `on_drag`.
- The dividers of panes, docks and the threads sidebar are drag handles, through `InteractiveElement::drag_handle` and `Window::insert_drag_handle`. A finger drags them from its first contact, without a long press, and they take touches up to 24 points around them.
- The `ios` block of the default settings frames the active pane of a split, and the tab switcher previews no tab before the user picks one.

### Text size and contrast

Zed follows the text size of the iOS settings, in Display & Brightness or in Accessibility, Display & Text Size. `Window::text_scale_factor` reports it, and `theme_settings` multiplies the font sizes of the interface, the editor and the other panels by it, after the user's settings and font size adjustments. The settings file keeps the sizes that the user chose.

With Increase Contrast on, a dynamic `theme` setting uses its `light_high_contrast` and `dark_high_contrast` themes, see [Themes](../themes.md#increased-contrast). Without them, and with the default settings, the themes do not change.

### VoiceOver

`gpui_platform_ios` exposes the AccessKit tree of each window to VoiceOver, so VoiceOver reads and activates the elements that Zed labels, such as the panel buttons and the items of the status bar. Zed always enables accessibility on iOS, where the desktop needs `ZED_EXPERIMENTAL_A11Y=1`. GPUI builds the tree of a window only once VoiceOver or another assistive technology asks for its elements, so the tree costs nothing while they are off. Icon buttons without a label, such as those of the tab bar, read as unnamed buttons.

## Extensions

Zed installs extensions from the extension store as on the desktop, with the `auto_install_extensions` setting, the Extensions page and `zed://extension/<id>` links. It installs, upgrades, downgrades and uninstalls themes, icon themes, languages, grammars and snippets in `~/Library/Application Support/Zed/extensions` inside the app container.

### WebAssembly

Grammars and extensions are WebAssembly modules that Wasmtime runs. Zed creates two kinds of Wasmtime engines:

- `language` creates the engine of Tree-sitter. Each parser of Zed gets a `WasmStore` of this engine, which Tree-sitter passes to Wasmtime through `wasmtime-c-api`, and every WebAssembly grammar is loaded into it.
- `extension_host` creates the engine of extensions, with the component model, epoch interruption and the incremental compilation cache.

Both start from `language::wasmtime_config`, which takes a `language::WasmCodegen`. `WasmCodegen::current_platform` returns `Native` on the desktop, where Cranelift compiles WebAssembly to machine code, and `Pulley` on iOS, where Cranelift compiles it to the bytecode of Pulley, the interpreter of Wasmtime. Pulley runs without executable memory. `language` and `extension_host` enable the `pulley` feature of Wasmtime on iOS only.

The Pulley configuration also reserves 10 MiB of address space for each linear memory, plus 1 MiB to grow into when a memory moves, which are the defaults of Wasmtime on 32-bit hosts. The default reservation of 64-bit hosts is 4 GiB, which only spares bounds checks with native code and copies when a memory grows. Zed creates a memory for each parser and each extension, and iOS limits the address space of an app.

The `dev` profile compiles `pulley-interpreter` with `opt-level = 3`, like Wasmtime and Cranelift. Without it, Tree-sitter parses 30 to 50 times more slowly with Pulley than with native code in debug builds.

Measured on an Apple M3 Max with the `dev` profile, Pulley costs this much compared to native code:

| Work | Native | Pulley |
| --- | --- | --- |
| Compiling the `extension.wasm` of the HTML extension (302 KiB) | 129 ms | 109 ms |
| Compiling the test extension (706 KiB) | 354 ms | 275 ms |
| Loading the Gleam grammar | 95 ms | 116 ms |
| Parsing 263 KiB of Gleam | 114 ms | 242 ms |
| Loading the HTML grammar | 12 ms | 14 ms |
| Parsing 378 KiB of HTML | 247 ms | 1403 ms |

Compiling to Pulley is a little faster than compiling to ARM64. Parsing is 2 to 6 times slower, and grammars whose external scanner does most of the work, like HTML, pay the most. Zed parses in the background and reparses only the edited ranges.

The tests run both configurations on the Mac, where the dev-dependencies enable the `pulley` feature. `test_wasmtime_config_creates_parser_stores` in `language` creates a parser store with each. `test_extension_store_with_test_extension` in `extension_host` installs `extensions/test-extension` with the extensions of each configuration, then parses Gleam with its grammar loaded in an engine of that configuration and compares the tree with the one of the language registry. The `extension_compilation_benchmark` benchmark loads the test extension with both.

### Language servers and processes

On iOS, local projects have no language servers, so Zed never asks an extension for the command of its language server there. In a remote project, the `remote_server` of the host installs the same extensions with `HeadlessExtensionStore` and starts their language servers on the host.

The extension API calls that need a process or a desktop platform fail with an error that the extension receives, as when they fail on the desktop. On a device, `process:exec` capabilities cannot spawn their command. The Node.js functions fail because Zed has no Node.js for iOS, and `zed::current_platform` fails with "unsupported os". Extensions call them while preparing a language server, a debug adapter or a context server.

## Gaps in GPUI

These iOS behaviors depend on GPUI, which Zed takes from `zed-industries/gpui`:

- `prompt_for_paths` and `prompt_for_new_path` of `gpui_platform_ios` fail with "not yet implemented", so Zed uses its own path prompt.
- `reveal_path` and `open_with_system` of `gpui_platform_ios` do nothing, so Zed leaves out the actions that depend on them, listed above.
- `gpui_platform_ios` connects one window scene with one window.
- iOS does not give apps the Key Repeat settings of the user, so held keys that Zed handles repeat with their default delay and interval.
- `set_menus` of `gpui_platform_ios` shows the application menus only in the overflow menu of the navigation bar.
- Zed sets the status bar style through `gpui_platform_ios::ios::set_status_bar_style`, which `gpui_platform` does not re-export.
- Text elements report their unwrapped width as their minimum content width, unlike CSS, where the minimum is the longest word. A flexible element with text therefore cannot become narrower than its longest line unless its minimum width is zero or it clips its overflow.
