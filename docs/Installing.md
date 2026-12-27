Download Lyra only from its [Releases](https://github.com/AVXAdvanced/Lyra/releases) page.

| System | Download |
| --- | --- |
| macOS, Intel and Apple Silicon | `Lyra-<version>.dmg` |
| Windows, 64-bit | `Lyra.exe` |
| Linux, 64-bit, glibc 2.28 or later | `Lyra-<version>-linux-x64.tar.gz` |

The other files on a release are for Lyra's own updates. You don't need them.

## macOS

Open the disk image and drag Lyra onto the Applications shortcut.

Lyra isn't signed with an Apple Developer ID, so macOS says it can't verify the developer the first time you open it. Try to open Lyra once, then go to **System Settings › Privacy & Security** and allow it there. On macOS 14 and earlier, you can also right-click Lyra in Applications and choose **Open**. You only have to do this once.

## Windows

`Lyra.exe` is the whole program; there's no installer. Put it in a folder you can write to, such as one in your user folder, and open it. Lyra can't update itself in Program Files.

Lyra isn't signed with a certificate Windows knows, so SmartScreen may warn you the first time. If you downloaded it from the page above, choose **More info**, then **Run anyway**.

## Linux

Unpack the archive and run the script inside it:

```bash
tar -xzf Lyra-<version>-linux-x64.tar.gz
cd Lyra
./install.sh
```

This installs Lyra for your account as `~/.local/bin/lyra` and adds it to the applications menu. It doesn't need administrator rights. You can also skip the script and run `lyra` straight from the unpacked folder, as long as you can write to it.

[History](History.md) and [Keys](Keys.md) need a Secret Service provider, such as GNOME Keyring or KWallet. Most desktops start one for you. Without it, encrypting and decrypting with a password still work.

## Checking a download

If the release notes list SHA-256 checksums, you can compare them with your file:

| System | Command |
| --- | --- |
| macOS | `shasum -a 256 Lyra-<version>.dmg` |
| Windows (PowerShell) | `Get-FileHash Lyra.exe` |
| Linux | `sha256sum Lyra-<version>-linux-x64.tar.gz` |

A match means the file arrived intact. After that, Lyra checks the signature of every update it installs itself; see [Updates](Updates.md).

## Removing Lyra

> [!CAUTION]
> Your secret keys live in the system's credential store. Back them up under [Keys](Keys.md#backing-up-and-moving-a-key) before you clear anything, or every package locked only to them is lost.

Delete the app. On Linux, `./install.sh --uninstall` does it for you. Settings, history and the key list stay in the folders listed in [Where Lyra keeps its files](Where-Lyra-keeps-its-files.md); delete those too if you want them gone.
