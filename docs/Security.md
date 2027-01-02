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

To report a vulnerability, see [SECURITY.md](../SECURITY.md). Please don't open a public issue for it.
