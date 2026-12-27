For the maintainer: this needs the release key.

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

## Options

Building one system adds to what's already there for the others and signs it all again with the level given last, as long as the source hasn't changed in between; otherwise the folder is emptied first. Without the release key, or with `--unsigned`, the files are built but not signed. With `--backup`, the backup key signs.

`unstable` at the end says in the signed manifest that this is an unstable build. **Updates** then shows the new version with the orange logo, and any other with the blue one, whichever kind of Lyra is looking. Versions up to 0.10.0 show every update in blue. The word has to agree with `unstable` in `flags.toml`, or the script stops before building.

`--force` at the end skips all of the script's checks: what they find is printed as a warning, and the script goes on. It can't make up for something that's really missing, such as a compiler, and a release made this way may not install, so run `check` (below) after publishing it.

## Publishing

Upload all the files to the GitHub release tagged with the version. Systems that a release has no files for aren't offered it. Lyra 0.9.3 and earlier don't know that yet and would point Mac users to a release without a Mac download, so releases should include macOS for now.

A version with a suffix, such as `0.5.0-beta.1`, should be published as a pre-release on GitHub: Lyra only offers those to people who turned on **Include pre-releases**, and sorts them before the release they lead up to. The level decides how Lyra offers the release: `normal`, `important` (red banner and a reminder at each start), `manual` (Lyra only opens the release page), or `hidden` (Lyra doesn't offer it at all). A release without a valid signed manifest is never offered; Lyra tells users that it isn't finished, or, if the signature doesn't match, not to install it. That includes a release signed with a new key that the user's version doesn't know yet, so first publish one that has the new key and is signed with an old one.

## Keys

Signing asks for the passphrase of the release key in `~/.lyra-release/`, outside the repository. The keys are made once with `cargo run --example release -- keygen`, which prints the public halves for `PUBLIC_KEYS` in `src/release.rs`. After publishing, `cargo run --example release -- check` downloads the release from GitHub and checks it exactly as Lyra does. See `examples/release.rs` for details.
