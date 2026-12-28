## Messages

If an operation fails, the strings go slack, the ones under the files it failed with turn red, and one of the error messages below will be displayed in the form. The list is kept in memory, so you can try again without re-adding every file or re-creating your groups. If a package can't be opened at all, because it's damaged or none of your keys fits, the form is replaced by the reason.

| Message | What it means |
| --- | --- |
| Incorrect password. | The password you entered isn't the one the package was locked with. The package has not been decrypted or edited. |
| No key on this computer can open this package. | The package is locked with a key that isn't stored on this computer. Import the key it was locked with under **Keys → Transfer**, or ask the sender to lock it for your public key. |
| Keys unavailable | Lyra couldn't read your keys from the system credential store. The error message in the form says why. See [Credential store problems](#credential-store-problems). |
| The package is damaged or has been tampered with. | The file was edited, cut short or corrupted after it was made. It cannot be decrypted. |
| This is not a Lyra package. | The file doesn't start with Lyra's header, so it either belongs to a different program or is damaged at the very beginning. |
| This package uses format version N, which this version of Lyra cannot open. | The package was created by a newer version of Lyra. Check the "Updates" page under "Settings" or the "Releases" section on AVXAdvanced/Lyra. |
| The package contains an unsafe item and was rejected: … | The package contains a symlink, hard link or device, or a path with `..`, any of which could be used to write outside the destination folder. The package may accidentally or intentionally harm your computer and cannot be decrypted. |
| Two items are named "…". | Two items in a package have the same name. Rename one or put them in a folder. |
| … was modified during encryption. | A file was replaced by another file or a link after encryption started. Try again. |
| … already exists. | Something with that name is already in the destination folder, or appeared there while Lyra was working. Remove it, or choose a different name or folder. |

In all of the above cases, atomic processing will ensure that no corrupted or incomplete files are left on your computer.

## Credential store problems

[Keys](Keys.md) and [History](History.md) both rely on the system's credential store. Packages locked with a password don't, so they keep working.

- **macOS**: if a Keychain prompt was denied, click **Retry** in Lyra and allow it.
- **Windows**: Credential Manager is part of the system and should just work. If it doesn't, please [open an issue](https://github.com/AVXAdvanced/Lyra/issues).
- **Linux**: a Secret Service provider (GNOME Keyring or KWallet) has to be running and unlocked. Minimal window managers often don't start one. If you start one while Lyra is open, restart Lyra.

## My system won't open Lyra

Lyra isn't signed with a certificate that Apple or Microsoft sells, so macOS and Windows may warn you the first time. [Installing](Installing.md) has the steps for each.

## An update can't be installed

Lyra is probably in a folder it can't write to. Move it to another one (on macOS, Applications; on Windows, anything but Program Files) and try again, or download the release by hand. If the new version doesn't start, see [If the new version doesn't start](Updates.md#if-the-new-version-doesnt-start).

## A translation reads wrong

Translations marked with a circled "i" were generated with AI and haven't been reviewed. Switch to English under **Settings → General → Language** to read the original, and [open an issue](https://github.com/AVXAdvanced/Lyra/issues) with the language, the text as it appears, and what it should say.

## Reporting a bug

[Open an issue](https://github.com/AVXAdvanced/Lyra/issues) with your Lyra version (**Settings → About**, where **Copy** puts the details on the clipboard), your system and its version, what you did, and the exact message. Never attach a package you care about, or its password.
