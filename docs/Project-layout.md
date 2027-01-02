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
    ├── touchbar.rs  the tab bar on the Touch Bar (macOS)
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
