# Contributing to Lyra

Lyra is a small project with one maintainer. Help is welcome, and the notes below save us both time.

## Reporting a bug

[Open an issue](https://github.com/AVXAdvanced/Lyra/issues) with:

- your Lyra version (**Settings → About**)
- your OS and its version
- what you did, what you expected, and what happened instead
- the exact message Lyra showed, if there was one

Never attach a package you care about, or any password, key file or recovery key. If a bug needs a package to reproduce, make a throwaway one with a throwaway password.

If the bug lets someone read a package without its password or key, get files written outside the destination folder, or get past update signing, don't open an issue. See [SECURITY.md](SECURITY.md).

## Translations

[lang/README.md](lang/README.md) explains how to add a language, correct one, or review one.

Most of the included languages were generated with AI and haven't been checked yet. If you speak one of them fluently, reviewing it is the most useful thing you can do. A language is marked as checked only once someone has reviewed all of it.

To report a single wrong string without editing anything, open an issue with the language, the text as it appears, and what it should say.

## Pull requests

For anything bigger than a small fix, open an issue first so we can agree on the approach before you spend time on it.

Before sending a pull request:

- run `cargo test` and make sure it passes
- add a test if you're fixing a bug in `src/` outside `src/gui/`, or changing how packages are read or written
- keep the change focused on one thing
- if you change how settings, history or keys are stored, make sure the previous version can still read them until the new one has settled in (see `src/gui/rollback.rs`)
- update the README if you change behaviour it describes

Setup and build steps are in [Building](README.md#building).

## What won't be accepted

- **Changes to the cryptography.** Lyra does no cryptography of its own; it uses [age](https://age-encryption.org) and nothing else. That's deliberate. Pull requests that add a cipher, change how keys are derived, or replace age will be closed.
- **Changes to the `.lyra` format** without discussion in an issue first. Every package anyone has ever made has to keep opening.
- **Telemetry or network calls** beyond the update check.

## Licence

Lyra is licensed under the [GNU Affero General Public License v3.0](LICENSE). By contributing, you agree that your contribution is licensed under it too.
