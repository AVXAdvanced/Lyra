# Lyra

Lyra packs files and folders into a single encrypted `.lyra` file, locked with a password or a key, and unpacks them again. It's a desktop app for macOS, Windows and Linux, written in Rust with a [Slint](https://slint.dev) interface. The encryption itself is done by [age](https://age-encryption.org), not by anything I wrote.

> [!CAUTION]
> Lyra is still in a **very early stage of development** and should not be used to secure important files.
> If you do, your files may be **permanently** lost and recovery will **not** be possible.

> [!NOTE]
> Lyra is a spiritual successor to my previous encryption project, [Friend File Encryptor](https://github.com/AVXAdvanced/FFE), which is no longer maintained.
> The two projects don't share any technology or code.
> If you still use Friend File Encryptor, look for an alternative for now. Lyra isn't a viable replacement yet.

## Contents

- [What it does](#what-it-does)
- [Encrypting](#encrypting)
- [Decrypting](#decrypting)
- [When something goes wrong](#when-something-goes-wrong)
- [Keys](#keys)
- [History](#history)
- [Settings](#settings)
- [Where Lyra keeps its files](#where-lyra-keeps-its-files)
- [The .lyra format](#the-lyra-format)
- [Security](#security)
- [Building](#building)
- [Tests](#tests)
- [Using the core as a Rust library](#using-the-core-as-a-rust-library)
- [Project layout](#project-layout)
- [License](#license)

## What it does

You drop files or folders onto the window, pick a password, and get one `.lyra` file back. Drop that file back in, enter the password, and you get a folder with everything restored as it was: same names, same folder structure, same modification times.

Lyra decides what to do from what you've staged. A single `.lyra` file means decrypt. Anything else, including a `.lyra` file mixed with other things, means encrypt.

A few things it's careful about:

- Packages are streamed, so a 50 GB folder doesn't need 50 GB of memory.
- It never writes a half-finished result. A package is written to a hidden temp file and only renamed into place once it's complete. Extraction goes into a hidden staging folder that's only renamed after the whole package has been verified.
- It never overwrites anything. If `photos.lyra` already exists, the suggested name becomes `photos 2`, then `photos 3`, and so on. The same goes for extraction folders.
- It refuses packages that try to write outside their own folder (see [Security](#security)).

## Encrypting

1. Drag files and folders onto the window, or click it to open a file picker. Everything you add shows up in the **Staged** list. Folder sizes show as "measuring…" until they've been counted in the background.
2. Remove anything you didn't mean to add, or use **Clear all**.
3. Click **Encrypt N items**.
4. Check the package name and the destination folder (**Change…** to pick another).
5. Under **Lock with**, choose **Password** and type it twice, or choose **Keys** and tick who should be able to open it (see [Keys](#keys)).
6. Click **Encrypt**.

The suggested name is the file's name for a single file, the folder's name for a single folder, and the name of the shared parent folder when you stage several items from the same place. Otherwise it's `package`. Names can't contain slashes or start with a dot.

New packages are saved next to the first staged item unless you've told Lyra to use the Desktop instead.

> [!IMPORTANT]
> There's no way to recover a forgotten password. If you lose it, the contents of the package are gone.

Passwords for new packages have to be at least 8 characters by default. You can change the minimum anywhere from 4 to 32 in **Settings → General**. The minimum only applies when encrypting, so you can always open an old package that used a shorter password.

### What doesn't get included

Only regular files and folders go into a package. Symlinks, sockets, devices and named pipes are skipped. (Windows `.lnk` shortcuts are ordinary files, so those do get included.) If you're packing a folder that contains the output file itself, that file is left out too.

On macOS and Linux, each file's permission bits are recorded. On Windows only the read-only flag is. Permissions aren't applied again when extracting.

## Decrypting

1. Drop a single `.lyra` file onto the window, or click **Decrypt** on an entry in [History](#history).
2. Click **Decrypt** and enter the password. Packages locked with a key don't ask for anything: Lyra tries the keys on this computer.

The contents go into a new folder named after the package (`photos.lyra` → `photos/`), next to the package or on the Desktop, depending on your settings. Lyra won't extract into a folder that already exists, so nothing gets overwritten.

## When something goes wrong

If an operation fails, the strings go slack and Lyra tells you why. Your staged list is kept so you can **Try again** without adding everything back.

| Message | What it means |
| --- | --- |
| Wrong password | The password doesn't match. The package hasn't been touched. |
| No matching key | None of the keys on this computer can open it. Import the key it was locked with. |
| Keys unavailable | Lyra couldn't read your keys from the system credential store. |
| This package is damaged | The file was changed, cut short or corrupted after it was made. |
| Not a Lyra package | The file doesn't start with Lyra's header. |
| Package format version N is not supported | It was made by a newer version of Lyra. |
| Package contains an unsafe entry and was rejected | It contains a symlink, link, device or path that would escape the destination folder. |
| Two inputs are both named "…" | Two staged items have the same name. Rename one or put them in a folder. |
| Output already exists | Something with that name appeared while Lyra was working. |

In every one of these cases nothing is left behind on disk.

## Keys

A key is an alternative to a password. Lock a package with a key and there's nothing to type or remember when you open it. You can also lock a package for other people using their public keys, without sharing a password with them.

Every key has two halves:

- The **secret key** opens packages. It stays in your system's credential store (the same place as the [History](#how-history-is-protected) key) and is never written to disk in readable form.
- The **public key** (`age1pq1…`) can only lock packages. It isn't secret, so you can send it to anyone.

Keys are age hybrid post-quantum keys (ML-KEM-768 + X25519), so packages locked with them stay safe even against a future quantum computer.

The **Keys** tab has three pages, picked from the bar at the bottom:

| Page | What's on it |
| --- | --- |
| **Your keys** | Your keys, each with a fingerprint and whether it's been backed up. Expand a key to copy or save its public key, export it, show its recovery key, rename it, make it the default, or delete it. |
| **Contacts** | Other people's public keys. Add one by pasting it or opening their `.lyrapub` file. |
| **Transfer** | Export and import key files, enter a recovery key, and share your public key. |

### Locking a package with keys

In the encrypt dialog, choose **Keys** under **Lock with**. Your default key is ticked; tick any contacts who should be able to open the package too. Anyone holding one of the ticked keys can open it. If you leave all of your own keys unticked, Lyra warns you that you won't be able to open the package yourself.

### Backing up and moving a key

> [!IMPORTANT]
> A key that only exists on one computer is lost with that computer, and so is every package locked only to it. Lyra offers a backup as soon as you create a key, and marks keys that have never been backed up.

There are two ways to back up a key or move it to another computer:

- **Key file** (`.lyrakey`): the key, encrypted with a passphrase. By default Lyra generates the passphrase (24 random characters, such as `K3F9-2QXA-7MLD-0PRT-WB4E-HN6C`) and only shows it on screen. You can also choose your own password, which has to meet the minimum password length. On the other computer, open **Keys → Transfer → Import a key file** and type the passphrase. Capitals, spaces and look-alike characters (O and 0, I and 1) don't matter when typing a generated passphrase.
- **Recovery key**: the secret key as text (`AGE-SECRET-KEY-PQ-1…`), to write on paper. Enter it with **Keys → Transfer → Enter a recovery key**.

> [!TIP]
> Send the key file and its passphrase by different routes. For example, copy the file to a USB drive or your cloud storage, and type the passphrase yourself. Never send them in the same message.

### Sharing with other people

Send someone your public key with **Copy** or **Save…** (a `.lyrapub` file); they add it under **Contacts**, and you add theirs. Both of you see the same fingerprint, a short code like `NV8S QRRK VVZE 7K85`. Check it with them in person or on a call, so you know the key really is theirs.

## History

The **History** tab lists the packages you've made, so you can find them later. You can search it, expand an entry to see what went in, decrypt a package straight from the list, show it in your file manager, or remove the entry.

Here's what's saved for each package:

- where the `.lyra` file is
- when it was made
- its size, how many items and files went in, and how big they were before encryption
- the names of the top-level files and folders inside, if **Remember file names** is on (up to 12 are shown per entry, followed by "and N more")

Here's what's never saved: the password, anything from inside your files, or where the original files were.

The list is capped at 1,000 entries, with the oldest dropped first. Making a new package at the same path replaces its old entry.

### How History is protected

The history file is encrypted with its own age key. That key is stored in your system's credential store, not next to the file, so a copied or backed-up history file can't be read on its own.

| System | Where the key lives |
| --- | --- |
| macOS | Keychain |
| Windows | Credential Manager |
| Linux | the system keyring, via Secret Service (GNOME Keyring, KWallet, …) |

On macOS and Linux the file and its folder are readable only by you.

> [!IMPORTANT]
> If Lyra can't reach the credential store, it doesn't keep a history at all. There is no unencrypted fallback. The History tab explains what went wrong and offers **Retry**.

> [!WARNING]
> If the key goes missing (say, you cleared your keychain), the old history can't be opened again. Lyra won't quietly replace it. It offers **Start over**, which deletes the old history and makes a new key. Your packages aren't affected by any of this; they only depend on their own passwords.

Turning **Keep a history** off deletes the history file and its key, after asking you first. **Clear history** empties the list but keeps the feature on.

## Settings

Changes save as soon as you make them.

**General**

| Setting | Default | |
| --- | --- | --- |
| Clear the list when done | On | Empties the Staged list after a successful encrypt or decrypt. |
| Minimum password length | 8 | For new packages, from 4 to 32. |
| Keep a history | On | See [History](#history). |
| Remember file names | On | Turning it off also removes names already saved. |
| Keep entries for | Forever | 30 days, a year, or forever. |

**Appearance**

| Setting | Default | |
| --- | --- | --- |
| Theme | System | System, light or dark. |
| Accent colour | Brass | Brass, Ember, Rose, Iris, Tide or Bone. |
| Motion | Animated | *Reduced* keeps the strings and files still. |
| Playable strings | On | Lets you pluck the background strings by moving the mouse across them. |

**Files**

| Setting | Default | |
| --- | --- | --- |
| Save new packages | Next to the files | Or on the Desktop. |
| Extract packages | Next to the package | Or on the Desktop. |
| Open the folder when done | On | Shows the result in Finder or Explorer, or opens its folder on Linux. You can also change this per operation in the password dialog. |

**Updates** shows the installed version and will check GitHub for new releases. The check is built but turned off until there are releases to find, so for now [watch the repository](https://github.com/AVXAdvanced/Lyra) instead. When it's on, the only server Lyra contacts is `api.github.com`.

**About** shows the version, the package format version, the license, and buttons to open the settings file and this repository.

## Where Lyra keeps its files

| | macOS | Windows | Linux |
| --- | --- | --- | --- |
| Settings | `~/Library/Application Support/lyra/settings.conf` | `%APPDATA%\lyra\settings.conf` | `~/.config/lyra/settings.conf` |
| History | `~/Library/Application Support/lyra/history.age` | `%LOCALAPPDATA%\lyra\history.age` | `~/.local/share/lyra/history.age` |
| Key list | `~/Library/Application Support/lyra/keys.json` | `%LOCALAPPDATA%\lyra\keys.json` | `~/.local/share/lyra/keys.json` |

The key list holds names, public keys and contacts. It contains no secret keys, which are kept in the credential store, but it's still readable only by you.

The settings file is plain `key=value` text and safe to edit by hand while Lyra is closed. Unknown keys are ignored, and invalid values fall back to the defaults.

<details>
<summary>All settings keys</summary>

```ini
theme=system            # system | light | dark
accent=0                # 0 Brass, 1 Ember, 2 Rose, 3 Iris, 4 Tide, 5 Bone
reduce_motion=false
playable_strings=true
clear_after=true
reveal_after=true
save_on_desktop=false
extract_on_desktop=false
min_password=8          # 4 to 32
auto_check_updates=false
history=true
history_names=true
history_keep=forever    # 30d | 1y | forever
```

</details>

## The .lyra format

A package looks like this:

```text
+--------+---------+----------------------------------------------+
| "LYRA" | version | age encrypted stream                         |
| 4 B    | 1 B     |   └─ plaintext: a tar archive of the inputs  |
+--------+---------+----------------------------------------------+
```

| Version | Locked with |
| --- | --- |
| 1 | a password (age scrypt) |
| 2 | one or more keys (age ML-KEM-768 + X25519 recipients) |

The first 5 bytes are unencrypted. They only say "this is a Lyra file" and how it's locked, so Lyra knows whether to ask for a password, and older versions of Lyra report a key-locked package as unsupported instead of damaged.

Everything after that is a standard age file. For a password package, age turns the password into a key with scrypt and encrypts the data with ChaCha20-Poly1305 in 64 KiB chunks, each with its own authentication tag. Inside is an ordinary tar archive with one top-level entry per item you staged.

> [!TIP]
> Since the payload is plain age and tar, you aren't locked into Lyra. With the [age command-line tool](https://github.com/FiloSottile/age) installed, you can open a package by hand:
>
> ```bash
> tail -c +6 photos.lyra | age -d | tar -x
> ```
>
> `tail -c +6` skips the 5-byte header. For a key-locked package, use `age -d -i key.txt` with the recovery key saved in `key.txt`. Unlike Lyra, `tar` *will* extract symlinks and overwrite existing files, so only do this with packages you trust.

## Security

All of the cryptography comes from the [`age` crate](https://github.com/str4d/rage). Lyra doesn't implement any of its own.

What Lyra checks for:

- **Wrong passwords** are detected before anything is extracted.
- **Tampering and truncation** are caught by age's per-chunk authentication. Lyra reads the stream right to the end, so extra data added after the real end is caught too, not just missing data.
- **Malicious packages**: Lyra itself only ever writes regular files and folders. A package containing symlinks, hard links, devices, absolute paths or `..` is rejected as a whole, because those could be used to write outside the destination folder.
- **Wrong keys** are detected before anything is extracted, and a key package can't be opened with a password or the other way round.
- **Key files** are encrypted with age's scrypt passphrase mode. A generated passphrase has 120 random bits, so the file is safe to carry over untrusted routes as long as the passphrase travels separately.
- **Secret keys** are only read from the credential store when they're used, never written to disk in readable form, and wiped from memory after use where possible.
- **Passwords in memory**: the password fields are cleared as soon as you submit, and the password is passed around as a secret type rather than a plain string.
- **Slow guessing**: age tunes the scrypt cost so that deriving the key takes about a second on the machine making the package. That makes each guess expensive for anyone trying to brute-force it.

> [!WARNING]
> The **contents** of a package are hidden, file names and sizes included. The **size of the package itself** isn't, so anyone who can see the file has a rough idea of how much is in it. Lyra itself hasn't been audited; only age has.

## Building

You need [Rust](https://rustup.rs). The project uses the 2024 edition, so Rust 1.85 is the bare minimum, but the latest stable release is the safe bet.

```bash
git clone https://github.com/AVXAdvanced/Lyra.git
```

```bash
cd Lyra
```

```bash
cargo run --release
```

On Linux, History needs a Secret Service provider running (GNOME Keyring and KWallet both work). Without one, everything else still works and History shows as unavailable.

Dependencies are built with full optimisation even in debug builds. scrypt and ChaCha20 are painfully slow without it, and this way `cargo run` behaves like the release build.

### Screenshot tour

Debug builds can click through every screen on their own and save a screenshot of each one. That includes idle, staging, encrypting, success, failure, every History state, every Settings page, the confirmation dialogs, light mode, and the smallest and a large window size:

```bash
LYRA_TOUR=./tour cargo run
```

Screenshots are saved as `.bmp` files in `./tour`. The tour makes its own sample files and uses a throwaway history key, so your real history and keychain are left alone.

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

`tests/keys.rs` checks that key-locked packages open with any of their keys and with no others, that password and key packages can't be confused, that tampering is caught, and that key files, recovery keys and public key files round-trip (including a sloppily typed generated passphrase).

There are also unit tests for the key list (secrets never reach `keys.json`, a damaged list is never overwritten) and for History (it stays encrypted on disk, is private on Unix, prunes and de-duplicates correctly, and forgets names when asked) and for update version comparison.

## Using the core as a Rust library

The encryption code lives in a library crate with no UI dependencies. The app is a thin layer on top of it, so you can use the same functions from your own code:

```rust
use std::path::PathBuf;
use lyra::{EncryptOptions, SecretString, decrypt_package, encrypt_paths};

fn main() -> Result<(), lyra::LyraError> {
    let inputs = vec![PathBuf::from("photos"), PathBuf::from("notes.txt")];
    let password = || SecretString::from("correct horse battery staple".to_string());

    let report = encrypt_paths(
        &inputs,
        "backup.lyra".as_ref(),
        password(),
        &EncryptOptions::default(),
        &mut |done, total| println!("{done} / {total} bytes"),
    )?;
    println!("{} files, {} folders, {} skipped", report.files, report.dirs, report.skipped.len());

    // The destination folder must not exist yet.
    decrypt_package("backup.lyra".as_ref(), "restored".as_ref(), password(), &mut |_, _| {})?;
    Ok(())
}
```

| | |
| --- | --- |
| `encrypt_paths` | Packs files and folders into one package. Returns an `EncryptReport` with file, folder and byte counts, plus the paths that were skipped. |
| `decrypt_package` | Extracts a package into a new folder. Returns a `DecryptReport` with file and folder counts. |
| `encrypt_paths_with`, `decrypt_package_with` | The same, with a `Lock` / `Unlock`: a password, or keys (`Lock::Keys(vec![public_key])`, `Unlock::Keys(vec![secret_key])`). |
| `package_kind` | Reads only the header and says whether a package needs a password or a key. |
| `SecretKey`, `PublicKey` | Generate keys, get fingerprints, and convert to and from recovery and public key text. |
| `keys::export_key`, `keys::import_key` | Key files, encrypted with a passphrase. `keys::generate_passphrase` makes one. |
| `EncryptOptions` | `overwrite` replaces an existing output file. `scrypt_work_factor` overrides the scrypt cost. |
| `LyraError` | Every way things can fail. The messages are written to be shown to users as-is. |
| `EXTENSION` | `"lyra"` |

The progress callback receives `(bytes_done, bytes_total)`: plaintext bytes when encrypting, package bytes when decrypting.

> [!WARNING]
> Leave `scrypt_work_factor` as `None` outside of tests. A lower value makes the password much cheaper to brute-force.

## Project layout

```text
src/
├── lib.rs           library entry point and format docs
├── pack.rs          encrypting: files → tar → age → .lyra
├── unpack.rs        decrypting: .lyra → age → tar → files, with safety checks
├── format.rs        the 5-byte header
├── keys.rs          keys, fingerprints, key files and generated passphrases
├── progress.rs      byte counting for progress callbacks
├── error.rs         error types
├── main.rs          app entry point
└── gui/
    ├── mod.rs       app state, drag and drop, running jobs
    ├── history.rs   encrypted history and credential store access
    ├── keys.rs      the key list and secret keys in the credential store
    ├── key_screens.rs  the Keys page and its dialogs
    ├── settings.rs  reading and writing settings.conf
    ├── updates.rs   GitHub release check
    └── tour.rs      screenshot tour (debug builds only)
ui/                  Slint files for every screen, plus the theme and fonts
tests/roundtrip.rs   end-to-end encrypt/decrypt tests
tests/keys.rs        key packages, key files, recovery keys and public keys
```

## License

Lyra is licensed under the [GNU Affero General Public License v3.0](LICENSE).

The bundled fonts, IBM Plex Mono and Instrument Serif, are under the SIL Open Font License. Their license texts are in `ui/fonts/`.
