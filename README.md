<p align="center">
  <img src="assets/readme_banner.svg" alt="Lyra" width="100%">
</p>

> [!NOTE]
> Happy New Year!

Lyra packs files and folders into a single encrypted `.lyra` file, locked with a password or a key, and unpacks them again. It's a desktop app for macOS, Windows and Linux, written in Rust with a [Slint](https://slint.dev) interface. Encryption is handled by [age](https://age-encryption.org); Lyra doesn't implement any cryptography of its own.

> [!WARNING]
> Lyra is currently in an early stage of development, meaning issues and bugs may arise as you use it. Please be aware that files corrupted or otherwise lost
> due to a bug in Lyra cannot be recovered. Always back up your important files and keep Lyra up to date in this stage of development.

> [!NOTE]
> Lyra's development is assisted using Generative AI. Lyra remains manually reviewed to maintain its quality. Generative AI helps Lyra progress faster and helps find security issues and/or bugs that would've been missed otherwise. Generative AI also helps create translations for other languages which makes Lyra more accessible. Lyra's encryption itself is created by the independent 'age' project.

## Contents

- [What it does](#what-it-does)
- [Encrypting](#encrypting)
- [Decrypting](#decrypting)
- [When something goes wrong](#when-something-goes-wrong)
- [Keys](#keys)
- [History](#history)
- [Settings](#settings)
- [Keyboard and screen readers](#keyboard-and-screen-readers)
- [Translations](#translations)
- [Where Lyra keeps its files](#where-lyra-keeps-its-files)
- [The .lyra format](#the-lyra-format)
- [Security](#security)
- [Building](#building)
- [Tests](#tests)
- [Using the core as a Rust library](#using-the-core-as-a-rust-library)
- [Project layout](#project-layout)
- [License](#license)

## What it does

Drop files or folders onto the window, choose a password, and Lyra creates a single `.lyra` file. Drop that file back in and enter the password to get a folder with everything restored as it was: the same names, folder structure and file modification times. (Folders themselves get the time they were extracted.)

Lyra chooses the operation based on what you've added. `.lyra` files are decrypted, everything else is encrypted. With both in the list, a switch above the form picks which to work on.

Safeguards:

- Packages are streamed, so a 50 GB folder does not need 50 GB of memory.
- Lyra will not leave partial or incomplete output behind. A package is written to a hidden temp file and only renamed into place once it's complete. Extraction goes into a hidden folder only you can open, and the files are only moved into place after the whole package has been verified. If you close Lyra meanwhile, it asks first and deletes what isn't finished; after a crash or a power cut it does so the next time it starts.
- Files with the same name as the target package will not be overwritten. If `photos.lyra` already exists, the suggested name will change to `photos 2`, then `photos 3`, and so on. The same goes for extraction folders: if `photos` already exists, the contents go into `photos 2`.
- Packages attempting to write outside of their folder are stopped and rejected (see [Security](#security)).

## Encrypting

> [!NOTE]
> "Encrypt N items" means the same thing as "Encrypt _ items" (e.g. "Encrypt 4 items"), "N" being the variable for the number
> of items being encrypted.

1. Drag files and folders onto the window, or click it to open a file picker. What you've added lands on the strings, one file on each, with the form beside it. Folder sizes show as "measuring…" until they've been counted in the background.
2. Remove anything you didn't mean to add: point at it and click the cross, or select it and press Delete. **Clear all** empties the list.
3. Check the package name and the destination folder (**Change…** to pick another).
4. Under **Lock with**, choose **Password** and type it twice, or choose **Keys** and tick who should be able to open it (see [Keys](#keys)).
5. Click **Encrypt N items**, or press Enter. Each file's string lights up while that file is being packed, and all of them ring once the package is saved.

### Several packages at once

Files in the list can be split into groups, and each group becomes a package of its own:

- Drag a file below the others, or select some and click **Group**. Dragging one of several selected files moves them all.
- Drag files from one group to another to move them.
- **Split all** gives every file its own package, and **Merge all** puts everything back into one.

Click a group's name to change it. **Encrypt N groups** locks them all the same way. To give groups different passwords, point at each in turn and click **Encrypt only this**.

### Names and folders

The suggested name is the file's name for a single file, the folder's name for a single folder, and the name of the shared parent folder when you stage several items from the same place. Otherwise it defaults to `package`. If a package with that name is already in the destination folder, a number is added. Names can't contain slashes or start with a dot.

New packages are saved next to the first item unless you've told Lyra to use the Desktop instead.

> [!IMPORTANT]
> There's no way to recover a forgotten password. If you lose it, the contents of the package are gone.

Passwords for new packages have to be at least 8 characters. You can turn this limit off in **Settings → General**, but short passwords are easy to guess. The minimum only applies when encrypting, so you can always open an old package that used a shorter password.

### What doesn't get included

Only regular files and folders may be encrypted into a package. Symlinks, sockets, devices and named pipes inside a folder are skipped, and Lyra lists them once the package is created. If you add a symlink to the list directly, the file or folder it points to is packed instead. (Windows `.lnk` shortcuts are ordinary files, so those do get included.) If you're packing a folder that contains the output file itself, that file is left out too.

On macOS and Linux, each file's permission bits are recorded. On Windows, only the read-only flag is. They're applied again when extracting. Folder permissions aren't recorded.

## Decrypting

1. Drop one or more `.lyra` files onto the window, or click **Decrypt** on an entry in [History](#history).
2. Enter the password and press Enter. With several packages, it's tried on every locked one, and Lyra asks again for those it doesn't open. Packages locked with a key don't ask for anything: Lyra tries the keys on this computer.

The contents go into a new folder named after the package (`photos.lyra` → `photos/`), next to the package or on the Desktop, depending on your settings. If something with that name is already there, a number is added. Lyra won't extract into a folder that already exists, so nothing gets overwritten.

If the package was downloaded from the internet, the extracted files are marked as downloaded too (the quarantine attribute on macOS, the Mark of the Web on Windows), so your system still checks them before they're opened. On Linux, which has no such check, the note browsers leave about where a file came from is copied instead.

If some files can't be marked, Lyra lists them and asks before putting anything in the destination folder. **Cancel & Delete** deletes everything extracted from that package, and **Keep files** keeps it all. The package itself isn't touched either way.

## When something goes wrong

If an operation fails, the strings go slack, the ones under the files it failed with turn red, and one of the error messages below will be displayed in a pop-up, or below the password if that's what is wrong. The same pop-up appears when you add a package that can't be opened. The list is kept in memory, so you can try again without re-adding every file or re-creating your groups.

| Message | What it means |
| --- | --- |
| Incorrect password. | The password you entered isn't the one the package was locked with. The package has not been decrypted or edited. |
| None of your keys can open this package. | The package is locked with a key that isn't stored on this computer. Import the key it was locked with. |
| Keys unavailable | Lyra couldn't read your keys from the system credential store. The pop-up says why. |
| The package is damaged or has been tampered with. | The file was edited, cut short or corrupted after it was made. It cannot be decrypted. |
| This is not a Lyra package. | The file doesn't start with Lyra's header, so it either belongs to a different program or is damaged at the very beginning. |
| This package was created by a newer version of Lyra (format N). Update Lyra to open it. | Check the "Updates" page under "Settings" or the "Releases" section on AVXAdvanced/Lyra. |
| The package contains an unsafe item and was rejected: … | The package contains a symlink, hard link or device, or a path with `..`, any of which could be used to write outside the destination folder. The package may accidentally or intentionally harm your computer and cannot be decrypted. |
| Two items are named "…". | Two items in a package have the same name. Rename one or put it in a folder. |
| … changed while it was being encrypted. | A file was replaced by another file or a link after encryption started. Try again. |
| … already exists. | Something with that name is already in the destination folder, or appeared there while Lyra was working. Remove it, or choose a different name or folder. |

In all of the above cases, atomic processing will ensure that no corrupted or incomplete files are left on your computer.

## Keys

A key is an alternative to using a password. Packages are locked with a key stored on your computer instead of a password you type. You can also lock a package for other people using their public keys, without sharing a password.

Every key has two halves:

- The **secret key** opens packages. It stays in your system's credential store (the same place as the [History](#how-history-is-protected) key) and is never written to disk in any readable form.
- The **public key** (`age1pq1…`) can only lock packages. It isn't secret, so you can send it to anyone to exchange files.

Keys are age hybrid post-quantum keys (ML-KEM-768 + X25519), designed to resist attacks from future quantum computers.

The **Keys** tab has three pages, selected from the bar at the bottom:

| Page | What's on it |
| --- | --- |
| **Your keys** | Your keys, each with a fingerprint and whether it's been backed up. Expand a key to copy or save its public key, export it, show its recovery key, rename it, make it the default, or delete it. |
| **Contacts** | Other people's public keys. Add one by pasting it or opening their `.lyrapub` file. |
| **Transfer** | Export and import key files, enter a recovery key, and share your public key. |

### Locking a package with keys

In the form on Home, choose **Keys** under **Lock with**. Your default key is selected; select any contacts who should also be able to open the package. Anyone holding one of the selected keys can open it. If none of your own keys are selected, Lyra warns you that you won't be able to open the package yourself.

### Backing up and moving a key

> [!IMPORTANT]
> A key that only exists on one computer is lost with that computer, and so is every package locked only to it. Lyra prompts you to back up each new key and marks keys that have never been backed up.

A key can be backed up or moved to another computer in two ways:

- **Key file** (`.lyrakey`): the key, encrypted with a passphrase. By default Lyra generates the passphrase (24 random characters, such as `K3F9-2QXA-7MLD-0PRT-WB4E-HN6C`) and only shows it on screen. You can also choose your own password, which has to be at least 8 characters unless the limit is turned off in Settings. On the other computer, open **Keys → Transfer → Import a key file** and type the passphrase. Capitals, spaces and look-alike characters (O and 0, I and 1) don't matter when typing a generated passphrase.
- **Recovery key**: the secret key as text (`AGE-SECRET-KEY-PQ-1…`), to write on paper. Enter it with **Keys → Transfer → Enter a recovery key**.

> [!TIP]
> Send the key file and its passphrase by different routes. For example, copy the file to a USB drive or your cloud storage, and type the passphrase yourself. Never send them in the same message.

### Sharing with other people

Send someone your public key with **Copy** or **Save…** (a `.lyrapub` file). They add it under **Contacts**, and you add theirs. Both of you see the same fingerprint, a short code such as `NV8S QRRK VVZE 7K85`. Verify it with them in person or on a call to confirm the key belongs to them.

## History

The **History** tab lists the packages you've created. You can search it, expand an entry to see what went in, decrypt a package straight from the list, show it in your file manager, or remove the entry.

Each entry records:

- where the `.lyra` file is
- when it was created
- its size, how many items and files went in, and how big they were before encryption
- the names of the top-level files and folders inside, if **Remember file names** is on (up to 12 are shown per entry, followed by "and N more")

History never stores the password, file contents, or the location of the original files.

The list is capped at 1,000 entries, with the oldest dropped first. Creating a new package at the same path replaces its old entry.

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
> If the key is lost (for example, after clearing your keychain), the old history can't be opened. Lyra won't replace it silently. It offers **Start over**, which deletes the old history and makes a new key. Your packages are not affected; they depend only on their own passwords or keys.

Turning off **Keep a history** deletes the history file and its key after confirmation. **Clear history** empties the list but keeps the feature on.

## Settings

Changes are saved immediately. Buttons with a small arrow open a page on GitHub in your web browser, after Lyra shows the address and you confirm.

**General**

| Setting | Default | |
| --- | --- | --- |
| Language | Match the system | See [Translations](#translations). |
| Clear the list when finished | On | Takes items off the list once they've been encrypted or decrypted. |
| Minimum password length | On | Passwords for new packages and key files must have at least 8 characters. Turning it off asks first. |
| Keep a history | On | See [History](#history). |
| Remember file names | On | Turning it off also removes names already saved. |
| Keep entries for | Forever | 30 days, a year, or forever. |
| Development options | Off | Adds the Development page. |

**Appearance**

| Setting | Default | |
| --- | --- | --- |
| Theme | System | System, light or dark. |
| Accent colour | Default | *Default* is a plain bone without any colour. *High contrast* makes all of Lyra black and white, with stronger text and lines. Then Red, Orange, Yellow, Green, Teal, Blue, Indigo, Purple or Pink, or *Custom*: any colour, from a colour wheel or as a hex code. Lyra adjusts very dark and very light ones so that text stays readable. |
| Font | Lyra | *Lyra* uses Instrument Serif for headings and buttons, IBM Plex Mono for keys, and the system's font for the rest. *System* uses only the system's fonts. *Atkinson* (Atkinson Hyperlegible) keeps similar letters and digits apart, and *OpenDyslexic* has heavier, wider letters that some people with dyslexia prefer. Letters that a font doesn't have are shown in the system's. The logo stays the same. Lyra is laid out for its own fonts, so it asks before using another: some elements may look irregular, and some text may be cut off. |
| Animations | Enabled | *Disabled* turns off all animations, including fades, hover effects and smooth scrolling. Progress still shows as it happens. |
| Playable strings | On | The background strings lean towards the pointer and glow around it. Move across them to pluck them. |

**Files**

| Setting | Default | |
| --- | --- | --- |
| Save new packages | Next to the files | Or on the Desktop. |
| Extract packages | Next to the package | Or on the Desktop. |
| Open the folder when finished | On | Shows the result in Finder or Explorer, or opens its folder on Linux. |

**Updates** shows the installed version and checks GitHub for new releases. By default, Lyra checks when it starts, every hour while it's open, and when you open the Updates page (starting Lyra or opening the page again within 5 minutes of a check doesn't check again). If a check fails, for example because you're offline, Lyra tries again after a minute, then less and less often, up to once an hour. Turn off **Check automatically** under **Options…** to check only when you click **Check now** or change **Include pre-releases**. That option, in the same place, also offers test versions published as pre-releases on GitHub; they're marked as such on the Updates page. The check contacts only GitHub (`api.github.com` for the list of releases, and `github.com` for the small signed file that comes with each one, or for the newest release if the list can't be loaded) and sends nothing about you or your files, only the version of Lyra you're using. When a new version is found, the Updates page shows its release notes, formatted as on GitHub (headings, lists, bold, links and so on; links open only web pages, and only after Lyra shows the address and you confirm), and a small dot in the accent colour appears on the **Settings** tab, or on **Updates** while Settings is open. It's hidden while you're on the Updates page and stays until the update is installed.

**Update to Lyra …** asks first, then downloads the new version, checks it, replaces the installed app and restarts Lyra, with a window showing the progress. Lyra has to be in a folder you can write to (on macOS, Applications is, for an administrator account; on Windows, Program Files isn't). If it isn't, the update stops before anything is replaced and offers the release page instead, to download it yourself. In a version you built yourself for a system without official releases, such as Linux on ARM, there's nothing to update to.

The previous version is only deleted once the new one has been running for about ten seconds. If the new version closes before that without you having quit it, the previous one asks whether to **restore** it or to **try again**. Restoring puts it back where it was, and Lyra still offers the version that failed, with a warning. This works from the second update on after installing a version that has it, since it's always the older version that does the watching.

If an update failed, because it couldn't be installed or because it didn't start and you went back to the previous version, Lyra keeps offering it, with an amber banner that says so. The question before installing then warns about it, too.

Some releases are marked:

- **Important**: a red banner appears next to "Lyra" at the top of the window, and Lyra reminds you each time it starts until you've updated.
- **Manual**: the release has to be downloaded and installed by hand, so Lyra only opens its page and won't install it itself.

Only releases signed by Lyra's developer are offered at all; see [Security](#security). If there's a newer version that Lyra can't offer, it's shown above the newest one it can, with the reason. Click it for more:

- **The signature file is missing** or **the update information is missing** (amber): the release may still be uploading. Check again later.
- **Not available for your operating system** (amber): the release has no download for your system. The next one that does is offered as usual.
- **The signature does not match** (red): the release may not come from Lyra's developer. Do not download or install that version manually. Lyra also warns you once about each such version, and the dot on the tabs is red.

A release that is signed, but made in a way your version of Lyra is too old to understand, is offered as a **Manual** one.

**Development** is hidden unless **Development options** is turned on in **General** (off by default). It contains tools for testing Lyra, such as running the roundtrip tests and showing mock updates. The roundtrip tests need cargo and the source checkout Lyra was built in. A Lyra built without development options (see [Build flags](#build-flags)) has neither the switch nor the page.

**About** shows the installed version beside the logo, the commit it was built from (**Copy** puts the build details on the clipboard for a bug report), and buttons to open the license, the settings file and this repository. Clicking the logo opens the version details: the system, the encryption, the libraries Lyra is built with, and credits.

## Keyboard and screen readers

Everything in Lyra can be used without a mouse, and has a name and a state for screen readers such as VoiceOver (macOS), Narrator and NVDA (Windows) and Orca (Linux).

| Key | What it does |
| --- | --- |
| Tab, Shift+Tab | To the next or previous control. An outline shows where you are. |
| Space | Presses a button, flips a switch, ticks a key. |
| Enter | Presses a button. Anywhere else on Home it starts encrypting or decrypting, and in a dialog it picks the highlighted button. |
| Arrow keys | Move between tabs, between the choices of a setting, and through the files on Home. |
| Shift+Up, Shift+Down | Select several files. |
| Delete | Removes the selected files from the list. |
| Page Up, Page Down, Home, End | Scroll a page that doesn't fit in the window. |
| Escape | Closes a dialog or window. On Home it lets go of the selection, and then clears the list. |

Lyra says by itself when files were added, what it's working on, how it went, and what's wrong with the form. While a dialog is open, the page behind it can still be read, but not used.

Files can be moved into an existing group only by dragging. Without a mouse, select the files that belong together and choose **Group**.

## Translations

Lyra is available in several languages. Choose a language under Settings › General › Language, or let Lyra match your system's language. [Languages.md](Languages.md) lists every language Lyra may support and the status of each.

Each language in the Language window has a mark beside its name. Hovering over the mark explains it, and clicking it opens a short description:

| Mark | Meaning |
|---|---|
| Seal with a tick | **Checked.** A fluent speaker has reviewed the translation. English also has this mark. |
| Circled "i" | **AI-generated.** The translation was generated with AI and hasn't been reviewed by a fluent speaker yet. |

AI-generated translations make Lyra usable in more languages sooner, but they can contain unnatural or incorrect wording. In an app that protects your files, a misunderstood warning matters, so if anything is unclear, switch to English to see the original text. A translation is marked as checked only after someone fluent in the language has reviewed all of it.

Text that hasn't been translated yet is shown in English.

### Helping with a translation

Each language is a gettext `.po` file in `lang/`, which any PO editor (Poedit, Lokalize, Weblate…) can open. [lang/README.md](lang/README.md) explains how to add a language, correct one, or review one so it can be marked as checked. To report a mistake without editing anything, open an issue on GitHub with the language, the text as it appears, and what it should say.

Right-to-left languages such as Arabic and Hebrew aren't available yet, because Lyra's layouts don't mirror.

## Where Lyra keeps its files

| | macOS | Windows | Linux |
| --- | --- | --- | --- |
| Settings | `~/Library/Application Support/lyra/settings.conf` | `%APPDATA%\lyra\settings.conf` | `~/.config/lyra/settings.conf` |
| History | `~/Library/Application Support/lyra/history.age` | `%LOCALAPPDATA%\lyra\history.age` | `~/.local/share/lyra/history.age` |
| Last update check | `~/Library/Application Support/lyra/updates.json` | `%APPDATA%\lyra\updates.json` | `~/.config/lyra/updates.json` |
| Key list | `~/Library/Application Support/lyra/keys.json` | `%LOCALAPPDATA%\lyra\keys.json` | `~/.local/share/lyra/keys.json` |

While a package is being opened, a file in the folder `unfinished`, next to the key list, says where its temporary folder is, so Lyra can delete it if it's ended before it's done.

The key list holds names, public keys and contacts. It contains no secret keys, which are kept in the credential store, but it's still readable only by you.

The settings file is plain `key=value` text and safe to edit by hand while Lyra is closed. Unknown keys are ignored, and invalid values fall back to the defaults.

<details>
<summary>All settings keys</summary>

```ini
theme=system            # system | light | dark
accent=default          # default | high-contrast | red | orange | yellow | green | teal | blue | indigo | purple | pink | custom
custom_accent=#d6a54e   # the colour that custom uses
font=lyra               # lyra | system | atkinson | opendyslexic
reduce_motion=false
playable_strings=true
clear_after=true
reveal_after=true
save_on_desktop=false
extract_on_desktop=false
min_password=8          # 4 to 32
update_checks=true      # check for updates automatically
update_prereleases=false # also offer pre-releases
history=true
history_names=true
history_keep=forever    # 30d | 1y | forever
dev_options=false
language=system         # system, or a language code such as de or pt_BR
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

The first 5 bytes are unencrypted. They identify the file as a Lyra package and record how it's locked, so Lyra knows whether to ask for a password, and older versions report a key-locked package as unsupported rather than damaged.

Everything after that is a standard age file. For a password package, age turns the password into a key with scrypt and encrypts the data with ChaCha20-Poly1305 in 64 KiB chunks, each with its own authentication tag. Inside is an ordinary tar archive with one top-level entry per item you staged.

> [!TIP]
> Because the payload is standard age and tar, packages can be opened without Lyra. With the [age command-line tool](https://github.com/FiloSottile/age) installed, you can open a package by hand:
>
> ```bash
> tail -c +6 photos.lyra | age -d | tar -x
> ```
>
> `tail -c +6` skips the 5-byte header. For a key-locked package, use `age -d -i key.txt` with the recovery key saved in `key.txt`, on one line and without the spaces Lyra shows it with. Unlike Lyra, `tar` *will* extract symlinks and overwrite existing files, so only do this with packages you trust.

## Security

All cryptography is provided by the [`age` crate](https://github.com/str4d/rage). Lyra doesn't implement any of its own.

What Lyra checks for:

- **Wrong passwords** are detected before anything is extracted.
- **Tampering and truncation** are caught by age's per-chunk authentication. Lyra reads the stream to the end, so appended data is detected as well as missing data.
- **Malicious packages**: Lyra itself only ever writes regular files and folders. A package containing symlinks, hard links, devices or `..` in a path is rejected as a whole, because those could be used to write outside the destination folder. Absolute paths are treated as relative ones, so those items end up inside the destination folder too. On Windows, so is one with a colon in a name, which would hide a file behind another one. A package with an absurdly long header, which could keep Lyra busy for minutes, is refused as well; that's why a package can be locked with at most 500 keys.
- **Downloaded packages**: extracted files get the package's "downloaded from the internet" mark, whatever permissions they have, so your system's own checks still apply. You're warned about any that can't be marked.
- **Wrong keys** are detected before anything is extracted, and a key package can't be opened with a password or the other way round.
- **Key files** are encrypted with age's scrypt passphrase mode. A generated passphrase has 120 random bits, so the file is safe to carry over untrusted routes as long as the passphrase travels separately.
- **Secret keys** are only read from the credential store when they're used, never written to disk in readable form, and wiped from memory after use where possible.
- **Passwords in memory**: the password fields are cleared as soon as you submit, and the password is passed around as a secret type rather than a plain string.
- **Slow guessing**: the scrypt cost is chosen so that deriving the key takes about a second on the machine making the package, and always between 2^18 (256 MiB of memory) and 2^20 (1 GiB). This makes brute-force attempts expensive, and lets smaller computers open the package. Opening accepts up to 2^22 (4 GiB), which earlier versions could pick on very fast computers; packages asking for more are refused. A package made to need that much can still be too much for a computer with little memory.
- **Updates** are signed. Every release Lyra offers comes with a manifest (`lyra-update.json`) listing its version, how it's offered and the size and SHA-256 of the archive Lyra updates itself from, signed with an Ed25519 release key that only the developer holds. Lyra has the public halves of a main and a backup release key built in, and never offers a release whose manifest isn't signed by one of them, so someone who took over the GitHub account or repository still couldn't get an update installed. Before installing, Lyra fetches the manifest again, checks the download's size and checksum against it, only unpacks plain files and folders inside `Lyra.app`, checks the new app's identifier and version, and refuses anything that isn't newer than the installed version. On Windows the download is the program itself, and on Linux only plain files in one folder are unpacked. The new version then has to start and name its version. The old app is only replaced once all of that passes, by renaming, and is put back if the new one can't be moved into place, or, if you choose to, when it doesn't start. Only the version that was just replaced can come back that way, never an older one. The disk image isn't listed in the manifest, so a download you install by hand isn't covered by this signature.
- **Other programs' files next to Lyra**: on Windows, Lyra only loads system libraries from the system's own folder, so a fake one next to `Lyra.exe`, such as in Downloads, isn't used (Windows 10 version 1607 or later). Folders left by updates are only used if they belong to you or to whoever owns Lyra.

> [!NOTE]
> A package doesn't say who made it. Anyone with your public key can lock a package with it, and someone who can replace a package you were sent can put their own in its place. If it matters who a package is from, get it, or its checksum, in a way you trust.

> [!WARNING]
> The **contents** of a package are hidden, file names and sizes included. The **size of the package itself** is not, so anyone with access to the file can estimate how much data it contains. Lyra itself hasn't been audited; only age has.

## Building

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

On macOS, `cargo run` starts Lyra from an app bundle at `target/<profile>/Lyra.app`, so it shows as "Lyra" in the menu bar and Dock (see `.cargo/config.toml`). The bundle is rebuilt on every run and is never installed anywhere. To make a bundle you can keep or share:

```bash
cargo build --release && scripts/macos-bundle.sh target/release/lyra
```

This creates `target/release/Lyra.app`. To make a disk image for installing it, with Lyra next to a shortcut to Applications on a background that says to drag one onto the other:

```bash
scripts/macos-dmg.sh
```

This builds the release app as a universal binary, which runs natively on both Intel and Apple Silicon Macs, and creates `target/release/Lyra-<version>.dmg`. Building for both needs the two Rust targets, installed once with `rustup target add x86_64-apple-darwin aarch64-apple-darwin`. It uses Finder to lay out the window, so the first time macOS asks whether your terminal may control Finder. The window's background is `assets/dmg_background.png`, with `assets/dmg_background@2x.png` for Retina screens. Both are drawn in Lyra's colours and fonts by `scripts/dmg-background.swift`; after changing that script, run `swift scripts/dmg-background.swift` to update them.

The app is signed only with a local (ad-hoc) signature, not an Apple Developer ID, so on another Mac Gatekeeper says it can't verify the developer. Open it with right-click › Open, or allow it under System Settings › Privacy & Security.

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

The `_unstable` versions of all these, orange with a faint grid, are for unstable builds (see [Build flags](#build-flags)) and are made in the same way.

On Linux, History needs a Secret Service provider running (GNOME Keyring and KWallet both work). Without one, History is unavailable but everything else works. Lyra connects to it once, so if you start one while Lyra is open, restart Lyra.

Dependencies are built with full optimisation even in debug builds, because scrypt and ChaCha20 are very slow without it. This also keeps `cargo run` performance close to a release build.

### Build flags

`flags.toml` sets what kind of Lyra is built. The flags are compiled in, so nothing in the finished app can change them, and changing one takes a new build:

- `hardened`: with `true`, the macOS app is signed with the hardened runtime, which keeps other programs from loading code into Lyra or attaching a debugger. This applies to `cargo run` as well as releases, so set it to `false` to debug the app. It has no effect on Windows and Linux.
- `unstable`: for betas and internal test versions. With `true`, Lyra has the orange logo and icons (`assets/*_unstable.*`) everywhere: in the app, the macOS app and disk image, the Windows executable and the Linux download. Its releases are signed with `unstable` (see [Releases](#releases)). It also shows the version and commit at the top right of the window, such as `0.12.0 (8e2940e)`, and a banner on the **About** page: amber, or red if `updates` is `false`, too. It changes nothing else; whether a release is offered only to people who include pre-releases still depends on its version number.
- `dev_options`: with `false`, the **Development options** switch and the **Development** page are gone, also for anyone who had them turned on, and the code behind the roundtrip tests is left out. With `true` everything on the page works in debug and release builds alike, whatever `updates` says: a mock update brings the **Updates** page with it.
- `disable_dirty`: a release build made with uncommitted changes normally says so after its commit, such as `8e2940e-dirty`. With `true` it never does, so the commit alone no longer tells whether the source was changed. `scripts/release.sh` still warns about it.
- `updates`: with `false`, Lyra never checks for or installs updates, and the **Updates** page, the dot on the tabs and **Check for Updates…** in the menu are gone. Anyone using such a version has to download the next one themselves.
- `auto_updates`: with `false`, Lyra only checks for updates when asked, and **Check automatically** is off and can't be turned on. The user's own choice is kept for a version that allows it. **Check now** still works. It makes no difference if `updates` is `false`.
- `allow_prerelease`: with `false`, Lyra never offers or installs pre-releases, and **Include pre-releases** is off and can't be turned on. The user's own choice is kept here, too.

`scripts/release.sh` lists them, and asks for confirmation, before it builds.

### Releases

A release is built, packed and signed with:

```bash
scripts/release.sh all normal      # Windows, Linux and macOS
scripts/release.sh win important   # only Windows; or lin, mac
scripts/release.sh all normal unstable   # an unstable build
scripts/release.sh help            # all commands, levels and options
```

The second word is the level: `normal`, `important`, `manual` or `hidden`. The script runs on all three systems (on Windows in Git Bash) and builds for the others from there, with [Zig](https://ziglang.org/download/) and `cargo install --locked cargo-zigbuild`. It says what's missing before it starts, lists the selected options and flags, and asks for confirmation (y/n) before it builds or deletes anything: twice if something isn't normal for a public release. It also warns if uncommitted changes will mark the build `-dirty`. At the end it prints the SHA-256 checksum of every file. The files end up in `target/release-upload/<version>/`:

| System | Files |
|---|---|
| Windows, 64-bit | `Lyra.exe` |
| Linux, 64-bit, glibc 2.28 or later | `Lyra-<version>-linux-x64.tar.gz`, with an `install.sh` that adds Lyra to the applications menu |
| macOS, Intel and Apple Silicon | `Lyra-<version>.dmg`, and `Lyra-<version>-macos.tar.gz` for updating |
| all | `lyra-update.json` and its signature `lyra-update.json.sig` |

macOS is best built on a Mac. Elsewhere there's no disk image, and it needs `SDKROOT` set to Apple's macOS SDK, which Apple licenses only for use on its own computers, and `cargo install --locked apple-codesign`.

Building one system adds to what's already there for the others and signs it all again with the level given last, as long as the source hasn't changed in between; otherwise the folder is emptied first. Without the release key, or with `--unsigned`, the files are built but not signed. With `--backup`, the backup key signs.

`unstable` at the end says in the signed manifest that this is an unstable build. **Updates** then shows the new version with the orange logo, and any other with the blue one, whichever kind of Lyra is looking. Versions up to 0.10.0 show every update in blue. The word has to agree with `unstable` in `flags.toml`, or the script stops before building.

`--force` at the end skips all of the script's checks: what they find is printed as a warning, and the script goes on. It can't make up for something that's really missing, such as a compiler, and a release made this way may not install, so run `check` (below) after publishing it.

Upload all the files to the GitHub release tagged with the version. Systems that a release has no files for aren't offered it. Lyra 0.9.3 and earlier don't know that yet and would point Mac users to a release without a Mac download, so releases should include macOS for now.

A version with a suffix, such as `0.5.0-beta.1`, should be published as a pre-release on GitHub: Lyra only offers those to people who turned on **Include pre-releases**, and sorts them before the release they lead up to. The level decides how Lyra offers the release: `normal`, `important` (red banner and a reminder at each start), `manual` (Lyra only opens the release page), or `hidden` (Lyra doesn't offer it at all). A release without a valid signed manifest is never offered; Lyra tells users that it isn't finished, or, if the signature doesn't match, not to install it. That includes a release signed with a new key that the user's version doesn't know yet, so first publish one that has the new key and is signed with an old one.

Signing asks for the passphrase of the release key in `~/.lyra-release/`, outside the repository. The keys are made once with `cargo run --example release -- keygen`, which prints the public halves for `PUBLIC_KEYS` in `src/release.rs`. After publishing, `cargo run --example release -- check` downloads the release from GitHub and checks it exactly as Lyra does. See `examples/release.rs` for details.

### Screenshot tour

Debug builds can step through every screen automatically and save a screenshot of each. This covers an empty Home, the list, encrypting, decrypting, a wrong password, every History state, every Settings page, the confirmation dialogs, light mode, and the minimum and a large window size:

```bash
LYRA_TOUR=./tour cargo run
```

Screenshots are saved as `.bmp` files in `./tour`. The tour creates its own sample files and uses a temporary history key, so your real history and keychain are not touched.

### Opening a single screen

Debug builds can also open one screen, menu or message with sample data and leave it open:

```bash
LYRA_SHOW=list cargo run            # prints every name
LYRA_SHOW=encrypting cargo run
LYRA_SHOW=encrypting:99 cargo run   # at another percentage
```

The same screens have buttons under **Open a screen** on the **Development** page in Settings; each opens in a second Lyra window. Jobs in progress are only pretended. Your real settings, history and keys are not touched. With `LYRA_SHOW_SAVE=<file.bmp>`, Lyra saves a screenshot and quits.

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

## Using the core as a Rust library

The encryption code lives in a library crate with no UI code. The app is a thin layer on top of it, and the same functions can be used from your own code. Both are in the same package, though, so depending on the library also builds the app's dependencies, Slint included.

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
| `decrypt_package` | Extracts a package into a new folder. Returns a `DecryptReport` with file and folder counts, plus any files that couldn't be marked as downloaded. |
| `encrypt_paths_with`, `decrypt_package_with` | The same, with a `Lock` / `Unlock`: a password, or keys (`Lock::Keys(vec![public_key])`, `Unlock::Keys(vec![secret_key])`). |
| `decrypt_package_asking` | Like `decrypt_package_with`, but asks a callback whether to keep files that couldn't be marked as downloaded, before anything is put in place. |
| `decrypt_package_watched` | Like `decrypt_package_asking`, for programs that can be closed meanwhile: it can be cancelled from another thread, and says which temporary folder it uses. `discard_unfinished` deletes that folder if the program was ended before it could. |
| `package_kind` | Reads only the header and says whether a package needs a password or a key. |
| `check_unlock` | Finds out whether a password or key opens a package, without extracting it. |
| `SecretKey`, `PublicKey` | Generate keys, get fingerprints, and convert to and from recovery and public key text. |
| `keys::export_key`, `keys::import_key` | Key files, encrypted with a passphrase. `keys::generate_passphrase` makes one. |
| `release` | Signed update manifests: signing them, checking them and the public release keys. |
| `EncryptOptions` | `overwrite` replaces an existing output file. `scrypt_work_factor` overrides the scrypt cost. `cancel` stops it from another thread. |
| `LyraError` | All error cases. Messages are written to be shown directly to users. |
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
├── format.rs        the 5-byte header, and the limit on age's own
├── keys.rs          keys, fingerprints, key files and generated passphrases
├── strength.rs      how hard passwords are to guess: the cost of scrypt
├── progress.rs      byte counting for progress callbacks
├── error.rs         error types
├── release.rs       signed update manifests and the release public keys
├── main.rs          app entry point
├── dlls.rs          where libraries are loaded from (Windows)
└── gui/
    ├── mod.rs       app state, startup, updates and history
    ├── home.rs      Home: the list, the form, and running jobs
    ├── groups.rs    where the list's rows and groups go, and what a drop does
    ├── history.rs   encrypted history and credential store access
    ├── keys.rs      the key list and secret keys in the credential store
    ├── key_screens.rs  the Keys page and its dialogs
    ├── accent.rs    accent colours: their names in the settings, and hex codes
    ├── font.rs      fonts: their names in the settings, and the system's monospaced one
    ├── motion.rs    reduced motion for what Slint moves by itself
    ├── settings.rs  reading and writing settings.conf
    ├── updates.rs   GitHub release check
    ├── install.rs   installing an update and restarting into it
    ├── rollback.rs  watching a new version start, and going back if it doesn't
    ├── owner.rs     who owns the folders updates leave
    ├── notes.rs     release notes: Markdown into blocks the Updates page shows
    ├── build_info.rs  the commit, compiler and libraries of this build
    ├── i18n.rs      translations for text made in Rust
    ├── quitting.rs  stopping and cleaning up when Lyra quits during a job
    ├── dev.rs       development options (roundtrip tests)
    └── tour.rs      screenshot tour (debug builds only)
ui/                  Slint files for every screen, plus the theme and fonts;
                     access.slint has what the keyboard and screen readers need
lang/                translations, one .po file per language (see lang/README.md)
Languages.md         every language Lyra may support, and its status
assets/              app icons (SVG sources and their rendered files) and the disk image background
scripts/             macOS app bundle for cargo run, the release disk image, and making a release
flags.toml           switches fixed at build time: hardened, unstable, dev_options, disable_dirty, updates, auto_updates, allow_prerelease
examples/render_icon.rs  renders the SVG icons for macOS and Windows
examples/release.rs  release keys, and packing, signing and checking releases
tests/roundtrip.rs   end-to-end encrypt/decrypt tests
tests/keys.rs        key packages, key files, recovery keys and public keys
```

## License

Lyra is licensed under the [GNU Affero General Public License v3.0](LICENSE).

The bundled fonts, IBM Plex Mono, Instrument Serif, Atkinson Hyperlegible Next and Mono, and OpenDyslexic, are under the SIL Open Font License. Their license texts are in `ui/fonts/`.
