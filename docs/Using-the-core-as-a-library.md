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
