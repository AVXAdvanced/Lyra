# Lyra

**Lyra** bundles files and folders into a single, passphrase-encrypted `.lyra` package — and opens them again. It's a desktop app written in Rust with a [Slint](https://slint.dev) UI, built on top of the audited [`age`](https://github.com/str4d/rage) encryption library.

> [!CAUTION]
> Lyra is still in a **very early stage of development** and should not be used to secure important files.
> If you do, your files may be **permanently** lost and recovery will **not** be possible. Keep other copies of anything you encrypt with it.

> [!NOTE]
> Lyra is a spiritual successor to my previous encryption project, [Friend File Encryptor](https://github.com/AVXAdvanced/FFE), which is no longer maintained.
> The two projects share no technology or code.
> If you still use Friend File Encryptor, look for an alternative for the time being — Lyra is not yet a viable replacement.

---

## Contents

- [Features](#features)
- [How it works](#how-it-works)
- [Using Lyra](#using-lyra)
- [History](#history)
- [Settings](#settings)
- [Package format](#package-format)
- [Security model](#security-model)
- [Building from source](#building-from-source)
- [Testing](#testing)
- [Project layout](#project-layout)
- [Using the core as a library](#using-the-core-as-a-library)
- [License](#license)

---

## Features

- **One file out.** Any mix of files and folders goes into one `.lyra` package, with the folder structure intact.
- **Drag and drop.** Drop files anywhere in the window (or click to browse). Drops of many files are batched into a single action.
- **Automatic mode.** Stage a single `.lyra` file and Lyra offers to *decrypt*; stage anything else and it offers to *encrypt*.
- **Streaming encryption.** Packages of any size are streamed in 64 KiB authenticated chunks and never held in memory.
- **Nothing half-written.** Encryption writes to a temporary file and only moves it into place when complete; decryption extracts into a staging folder that is only renamed into place after the *entire* package is authenticated. A wrong password, tampering or truncation leaves nothing behind.
- **Never overwrites.** New packages and extraction folders get a unique name (`name`, `name 2`, `name 3`, …) and existing files are left alone.
- **Hostile-package protection.** Symlinks, hard links, devices, absolute paths and `..` components inside a package cause it to be rejected outright.
- **Encrypted history** of packages you've made, keyed from your OS credential store. Optional, and searchable.
- **Live progress**, with an animated lyre whose strings light up as work progresses (and droop when something fails). You can also strum them with the mouse, because why not.
- **Themes.** Light, dark or follow-the-system, with six accent colours: Brass, Ember, Rose, Iris, Tide and Bone.
- **Cross-platform.** macOS, Windows and Linux, with native file dialogs and “Show in Finder / Explorer / Open folder”.

## How it works

```mermaid
flowchart LR
    A[Files & folders] --> B[tar archive]
    B --> C[age: scrypt passphrase<br/>ChaCha20-Poly1305]
    C --> D["LYRA" header + stream<br/>→ name.lyra]
    D -. decrypt .-> E[staging folder]
    E -- fully authenticated --> F[new folder]
```

Encryption walks every input up front (to know the total size and reject name clashes before writing anything), streams it through `tar` into `age`, and writes the result behind a tiny plaintext header. Decryption reverses that, checking every entry before it's allowed onto disk.

## Using Lyra

### Encrypting

1. Drag files or folders into the window, or click to choose them. They appear in the **Staged** list with their sizes (folder sizes are measured in the background).
2. Click **Encrypt N items**.
3. Name the package, pick a destination folder (**Change…**) and enter the password twice.
4. Optionally tick **Open the folder when done** to reveal the new package afterwards.

The default package name is the file's name for a single file, the folder's name for a single folder, or the shared parent folder's name for several items.

> [!IMPORTANT]
> There is no password recovery. If you lose the password, the files inside the package **cannot be recovered** — by you, by me, or by anyone else.

### Decrypting

1. Stage a single `.lyra` file (drop it in, or use **Decrypt** from [History](#history)).
2. Click **Decrypt** and enter the password.
3. The contents are extracted into a **new folder** named after the package, next to it (or on the Desktop — see [Settings](#settings)).

### Passwords

- New packages require a minimum password length (**8** by default, adjustable from **4** to **32** in Settings).
- Passwords are cleared from the UI the moment you submit, and handled as secret strings internally.
- The scrypt work factor is chosen by `age` to take roughly a second on your machine, making brute-forcing expensive.

### What gets skipped

> [!WARNING]
> Symlinks and special files (sockets, devices, FIFOs) are **not** included when encrypting. Only regular files and directories are packaged. The library returns the skipped paths in `EncryptReport::skipped`, but the app doesn't list them yet.

On Unix, file permission bits (`rwx`) are recorded; on other platforms, only read-only vs. writable. Permissions are **not** re-applied on extraction, and modification times are preserved.

## History

The **History** tab lists the packages you've made with Lyra, so you can find, decrypt or reveal them later.

For each package Lyra remembers:

| Kept | Never kept |
| --- | --- |
| Where the `.lyra` file is | The password |
| When it was made | Anything from inside your files |
| Its size, the number of items and files, and the bytes before encryption | Where the original files were |
| *Optionally*, the names of the top-level files and folders inside | |

You can search the list, expand an entry to see its contents, **Decrypt** it, reveal it in your file manager, or **Remove from history**. The list is capped at 1,000 entries, and making a new package at the same path replaces the old entry.

> [!TIP]
> Don't want file names in your history? Turn off **Remember file names** in Settings → General. Existing names are wiped immediately; everything else in each entry stays.

### How History is protected

The history file is itself encrypted with `age` (X25519). Its private key lives in your OS credential store — **not** next to the file — so a copied or backed-up history file is unreadable on its own.

| Platform | Key stored in | History file |
| --- | --- | --- |
| macOS | the macOS Keychain | `~/Library/Application Support/lyra/history.age` |
| Windows | Windows Credential Manager | `%LOCALAPPDATA%\lyra\history.age` |
| Linux | the system keyring (Secret Service) | `~/.local/share/lyra/history.age` |

On Unix the file is owner-only (`0600`) inside an owner-only folder (`0700`). It's written atomically, so a crash never leaves a half-written history.

> [!IMPORTANT]
> If the credential store can't be used, **no history is kept at all** — there is no plaintext fallback. The History tab tells you why, with **Retry** and **Learn more** options.

> [!WARNING]
> If the history key is lost (e.g. the keychain entry is deleted) the existing history can never be read again. Lyra won't silently replace it; instead it offers **Start over**, which deletes the unreadable history and its key. Your `.lyra` packages are unaffected either way — they're protected by their own passwords, not by this key.

## Settings

Settings are stored as plain `key=value` lines in `lyra/settings.conf` inside your platform's config directory, and can be opened from **Settings → About**.

<details>
<summary><b>General</b></summary>

| Setting | Default | What it does |
| --- | --- | --- |
| Clear the list when done | On | Empties the staged list after a successful encrypt/decrypt. |
| Minimum password length | 8 | Required length for new packages (4–32). |
| Keep a history | On | Keeps the encrypted [History](#history). Turning it off asks for confirmation and deletes the existing history. |
| Remember file names | On | Stores top-level item names in History entries. |
| Keep entries for | Forever | 30 days, 1 year, or forever. Older entries are pruned. |

</details>

<details>
<summary><b>Appearance</b></summary>

| Setting | Default | What it does |
| --- | --- | --- |
| Theme | System | System, light or dark. |
| Accent colour | Brass | Brass, Ember, Rose, Iris, Tide or Bone. |
| Motion | Animated | *Reduced* keeps the strings and files still. |
| Playable strings | On | Lets you strum the background strings with the mouse. |

</details>

<details>
<summary><b>Files</b></summary>

| Setting | Default | What it does |
| --- | --- | --- |
| Save new packages | Next to the files | Or on the Desktop. |
| Extract packages | Next to the package | Or on the Desktop. |
| Open the folder when done | On | Reveals the result in Finder / Explorer / your file manager. |

</details>

<details>
<summary><b>Updates</b> &amp; <b>About</b></summary>

- **Updates** shows the installed version and can check GitHub Releases for a newer one, either on demand or automatically.
- **About** shows the version, package format (`v1`), license, and links to the settings file and source code.

</details>

> [!NOTE]
> Update checks are implemented but **switched off** until releases are published (`CHECKS_ENABLED` in `src/gui/updates.rs`). Until then, new versions are posted on [GitHub](https://github.com/AVXAdvanced/Lyra). When enabled, Lyra only contacts `api.github.com`.

> [!NOTE]
> The **Keys** tab is a placeholder — key management isn't part of Lyra yet.

## Package format

A `.lyra` file (format **v1**) is laid out as:

```text
+--------+---------+----------------------------------------------+
| "LYRA" | version | age (scrypt passphrase) encrypted stream     |
| 4 B    | 1 B     |   └─ plaintext: a tar archive of the inputs  |
+--------+---------+----------------------------------------------+
```

- The 5-byte plaintext header only identifies the file type and lets the format evolve. It holds nothing secret.
- Everything after it is a standard [age](https://age-encryption.org) stream using a scrypt passphrase recipient and ChaCha20-Poly1305 in 64 KiB chunks.
- The plaintext is a GNU tar archive. Each input is a top-level entry under its own name.

> [!TIP]
> Because the payload is plain `age`, you can decrypt a package without Lyra in a pinch — strip the first 5 bytes and feed the rest to `age -d`, then untar the result:
> ```bash
> tail -c +6 package.lyra | age -d | tar -x
> ```

## Security model

> [!IMPORTANT]
> All cryptography is delegated to the `age` crate. Lyra implements **no** cryptographic primitives of its own.

What Lyra defends against:

- **Wrong passwords** — reported as such, with nothing written to disk.
- **Tampering & truncation** — every chunk is authenticated, and the stream is read to the very end so a truncated *or extended* package is detected.
- **Malicious packages** — only regular files and directories are accepted; symlinks, hard links, devices, absolute paths and `..` traversal reject the whole package.
- **Packing a package into itself** — the output file is excluded when its own folder is being encrypted.
- **Clobbering** — encryption uses an atomic create-if-absent, and extraction refuses to write into an existing folder.

> [!CAUTION]
> Lyra has **not** been independently audited (only `age` has). File and folder names, sizes and timestamps are encrypted inside the package, but the overall package size is visible to anyone who can see the file.

## Building from source

You'll need a recent stable [Rust toolchain](https://rustup.rs) — the project uses the **2024 edition**, so Rust 1.85 or newer.

```bash
git clone https://github.com/AVXAdvanced/Lyra.git
```

```bash
cd Lyra
```

```bash
cargo run --release
```

> [!NOTE]
> On Linux, Slint needs the usual windowing/font development packages (e.g. `libfontconfig1-dev`, `libxkbcommon-dev`), and History needs a running Secret Service provider such as GNOME Keyring or KWallet.

> [!TIP]
> Dependencies are compiled with `opt-level = 3` even in debug builds, because scrypt and ChaCha20 are painfully slow unoptimised. `cargo run` behaves like the real thing.

### Visual tour (debug builds only)

Debug builds include a scripted tour that walks the UI through every state — idle, staging, encrypting, failure, History, every Settings page, confirm dialogs, light mode and multiple window sizes — and saves a `.bmp` snapshot of each:

```bash
LYRA_TOUR=./tour cargo run
```

The tour uses throwaway sample files and a throwaway history key, so it never touches your real history or keychain.

## Testing

```bash
cargo test
```

The integration tests in `tests/roundtrip.rs` cover:

- single-file and nested-folder round trips
- wrong passwords failing cleanly with no leftover output
- tampered and truncated packages being rejected
- non-Lyra files being rejected
- refusing to overwrite without permission
- duplicate top-level names and empty passwords
- packing a folder into itself
- symlinks being skipped on pack, and malicious symlink entries rejected on unpack

Unit tests also cover History (encryption at rest, file permissions, pruning, de-duplication, forgetting names) and update version comparison.

## Project layout

```text
src/
├── lib.rs           Core crate: public API and format docs (no UI dependencies)
├── pack.rs          Encrypt: inputs → tar → age → .lyra
├── unpack.rs        Decrypt: .lyra → age → tar → files (with safety checks)
├── format.rs        The 5-byte "LYRA" + version header
├── progress.rs      Byte-counting reader for progress callbacks
├── error.rs         User-facing error types
├── main.rs          Entry point (no console window on Windows release builds)
└── gui/
    ├── mod.rs       App state, drag & drop, encrypt/decrypt jobs, wiring
    ├── history.rs   Encrypted history store + OS keychain integration
    ├── settings.rs  Preferences (settings.conf)
    ├── updates.rs   GitHub release checker
    └── tour.rs      Debug-only visual tour
ui/                  Slint UI: app, staged pane, sheet, history, settings,
                     confirm dialogs, tabs, widgets, theme and the animated strings
tests/roundtrip.rs   End-to-end encrypt/decrypt tests
```

## Using the core as a library

The core is a UI-free library crate (`lyra`); the GUI is just a thin frontend over it.

```rust
use std::path::PathBuf;
use lyra::{EncryptOptions, SecretString, decrypt_package, encrypt_paths};

let inputs = vec![PathBuf::from("photos"), PathBuf::from("notes.txt")];
let report = encrypt_paths(
    &inputs,
    "backup.lyra".as_ref(),
    SecretString::from("correct horse battery staple".to_string()),
    &EncryptOptions::default(),
    &mut |done, total| println!("{done}/{total} bytes"),
)?;
println!("{} files, {} folders, {} skipped", report.files, report.dirs, report.skipped.len());

decrypt_package(
    "backup.lyra".as_ref(),
    "restored".as_ref(), // must not exist yet
    SecretString::from("correct horse battery staple".to_string()),
    &mut |_, _| {},
)?;
```

| Item | Purpose |
| --- | --- |
| `encrypt_paths` | Encrypt files/folders into one package. Returns an `EncryptReport` (files, dirs, bytes, skipped). |
| `decrypt_package` | Decrypt and extract into a new folder. Returns a `DecryptReport` (files, dirs). |
| `EncryptOptions` | `overwrite` an existing output; override the `scrypt_work_factor` (leave as `None` in production). |
| `LyraError` | Every failure, with messages meant to be shown to users as-is. |
| `EXTENSION` | `"lyra"` |

> [!WARNING]
> Only lower `scrypt_work_factor` for tests. A low work factor makes passwords far cheaper to brute-force.

## License

Lyra is licensed under the [GNU Affero General Public License v3.0](LICENSE).

Bundled fonts — IBM Plex Mono and Instrument Serif — are licensed under the SIL Open Font License; see `ui/fonts/`.
