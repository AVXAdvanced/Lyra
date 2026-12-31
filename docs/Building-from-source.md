You need [Rust](https://rustup.rs). The project uses the 2024 edition and requires Rust 1.95 or later. The latest stable release is recommended.

```bash
git clone https://github.com/AVXAdvanced/Lyra.git
```

```bash
cd Lyra
```

```bash
cargo run --release
```

On Linux, you may also need Slint's [build dependencies](https://docs.slint.dev/latest/docs/slint/guide/platforms/desktop/).

## macOS app and disk image

On macOS, `cargo run` starts Lyra from an app bundle at `target/<profile>/Lyra.app`, so it shows as "Lyra" in the menu bar and Dock (see `.cargo/config.toml`). The bundle is rebuilt on every run and is never installed anywhere. To make a bundle you can keep or share:

```bash
cargo build --release && scripts/macos-bundle.sh target/release/lyra
```

This creates `target/release/Lyra.app`. To make a disk image for installing it, with Lyra next to a shortcut to Applications on a background that says to drag one onto the other:

```bash
scripts/macos-dmg.sh
```

This builds the release app as a universal binary, which runs natively on both Intel and Apple Silicon Macs, and creates `target/release/Lyra-<version>.dmg`. Building for both needs the two Rust targets, installed once with `rustup target add x86_64-apple-darwin aarch64-apple-darwin`. It uses Finder to lay out the window, so the first time macOS asks whether your terminal may control Finder. The window's background is `assets/dmg_background.png`, with `assets/dmg_background@2x.png` for Retina screens. Both are drawn in Lyra's colours and fonts by `scripts/dmg-background.swift`; after changing that script, run `swift scripts/dmg-background.swift` to update them.

The app is signed only with a local (ad-hoc) signature, not an Apple Developer ID, so on another Mac Gatekeeper says it can't verify the developer. [Installing](Installing.md#macos) says how to open it anyway.

## Good to know

On Linux, History needs a Secret Service provider running (GNOME Keyring and KWallet both work). Without one, History is unavailable but everything else works. Lyra connects to it once, so if you start one while Lyra is open, restart Lyra.

Dependencies are built with full optimisation even in debug builds, because scrypt and ChaCha20 are very slow without it. This also keeps `cargo run` performance close to a release build.

## Build flags

`flags.toml` sets what kind of Lyra is built. The flags are compiled in, so nothing in the finished app can change them, and changing one takes a new build:

- `hardened`: with `true`, the macOS app is signed with the hardened runtime, which keeps other programs from loading code into Lyra or attaching a debugger. This applies to `cargo run` as well as releases, so set it to `false` to debug the app. It has no effect on Windows and Linux.
- `unstable`: for betas and internal test versions. With `true`, Lyra has the orange logo and icons (`assets/*_unstable.*`) everywhere: in the app, the macOS app and disk image, the Windows executable and the Linux download. Its releases are signed with `unstable` (see [Releases](Releasing.md)). It also shows the version and commit at the top right of the window, such as `0.12.0 (8e2940e)`, and a banner on the **About** page: amber, or red if `updates` is `false`, too. It changes nothing else; whether a release is offered only to people who include pre-releases still depends on its version number.
- `dev_options`: with `false`, the **Development options** switch and the **Development** page are gone, also for anyone who had them turned on, and the code behind the roundtrip tests is left out. With `true` everything on the page works in debug and release builds alike, whatever `updates` says: a mock update brings the **Updates** page with it.
- `disable_dirty`: a release build made with uncommitted changes normally says so after its commit, such as `8e2940e-dirty`. With `true` it never does, so the commit alone no longer tells whether the source was changed. `scripts/release.sh` still warns about it.
- `updates`: with `false`, Lyra never checks for or installs updates, and the **Updates** page, the dot on the tabs and **Check for Updates…** in the menu are gone. Anyone using such a version has to download the next one themselves.
- `auto_updates`: with `false`, Lyra only checks for updates when asked, and **Check automatically** is off and can't be turned on. The user's own choice is kept for a version that allows it. **Check now** still works. It makes no difference if `updates` is `false`.
- `allow_prerelease`: with `false`, Lyra never offers or installs pre-releases, and **Include pre-releases** is off and can't be turned on. The user's own choice is kept here, too.

`scripts/release.sh` lists them, and asks for confirmation, before it builds.

## Screenshot tour

Debug builds can step through every screen automatically and save a screenshot of each. This covers an empty Home, the list, encrypting, decrypting, a wrong password, every History state, every Settings page, the confirmation dialogs, light mode, and the minimum and a large window size:

```bash
LYRA_TOUR=./tour cargo run
```

Screenshots are saved as `.bmp` files in `./tour`. The tour creates its own sample files and uses a temporary history key, so your real history and keychain are not touched.

## Opening a single screen

Debug builds can also open one screen, menu or message with sample data and leave it open:

```bash
LYRA_SHOW=list cargo run            # prints every name
LYRA_SHOW=encrypting cargo run
LYRA_SHOW=encrypting:99 cargo run   # at another percentage
```

The same screens have buttons under **Open a screen** on the **Development** page in Settings; each opens in a second Lyra window. Jobs in progress are only pretended. Your real settings, history and keys are not touched. With `LYRA_SHOW_SAVE=<file.bmp>`, Lyra saves a screenshot and quits.

## Icons and logo

The icons are in `assets/`: `lyra_mac.svg` is the macOS app icon, drawn on its own rounded tile as macOS expects, and `lyra_win_lin.svg` is the icon on Windows and Linux, used for the window and for the Windows executable. macOS needs a PNG and the Windows executable an ICO, so after changing an SVG, render it again:

```bash
cargo run --example render_icon -- assets/lyra_mac.svg assets/lyra_mac.png
cargo run --example render_icon -- assets/lyra_win_lin.svg assets/lyra_win_lin.ico
```

`lyra_logo.png` is the full logo. **About** and **Updates** show it with a version number that Lyra draws in the same style (`src/gui/wordmark.rs`). They draw it from `lyra_logo.svg`, so it's sharp at any size. After changing the logo, render the PNG again:

```bash
cargo run --example render_icon -- assets/lyra_logo.svg assets/lyra_logo.png
```

After changing the macOS icon, also copy the `Lyra.icns` that `scripts/macos-bundle.sh` makes from it (in `Lyra.app/Contents/Resources`) to `assets/lyra_mac.icns`. Only a Mac can make one, so that copy is what other systems use.

The `_unstable` versions of all these, orange with a faint grid, are for unstable builds (see [Build flags](Building-from-source.md#build-flags)) and are made in the same way.

## Tests

```bash
cargo test
```

`tests/roundtrip.rs` encrypts and decrypts real files and checks that:

- single files and nested folders come back byte for byte
- a wrong password fails and leaves nothing behind
- tampered, truncated and non-Lyra files are rejected
- existing output is never overwritten unless asked
- duplicate top-level names and empty passwords are refused
- packing a folder into itself leaves the package out
- symlinks are skipped when packing, and a package containing a malicious symlink is rejected when unpacking

`tests/keys.rs` checks that key-locked packages open with any of their keys and with no others, that password and key packages can't be confused, that tampering is caught, and that key files, recovery keys and public key files round-trip (including a generated passphrase typed with different capitalisation, spacing and look-alike characters).

There are also unit tests for the key list (secrets never reach `keys.json`, a damaged list is never overwritten) and for History (it stays encrypted on disk, is private on Unix, prunes and de-duplicates correctly, and forgets names when asked), for update version comparison, for update manifests (unknown keys, tampering and manifests for another version are refused, and releases that can't be offered are told apart by reason) and for installing updates (archives with links or paths outside the app are refused, and a wrong version, or one that can't run, leaves the installed app untouched), and for going back to the previous version (only when the new one ends without reporting that it works, and nothing is deleted before that).
