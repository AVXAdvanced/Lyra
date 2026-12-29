Drop files or folders onto the window, choose a password, and Lyra creates a single `.lyra` file. Drop that file back in and enter the password to get a folder with everything restored as it was: the same names, folder structure and file modification times. (Folders themselves get the time they were extracted.)

Lyra chooses the operation based on what you've added. `.lyra` files are decrypted, everything else is encrypted. With both in the list, a switch above the form picks which to work on.

## Encrypting

> [!NOTE]
> "Encrypt N items" means the same thing as "Encrypt _ items" (e.g. "Encrypt 4 items"), "N" being the variable for the number
> of items being encrypted.

1. Drag files and folders onto the window, or click it to open a file picker. What you've added lands on the strings, one file on each, with the form beside it. Folder sizes show as "measuring…" until they've been counted in the background.
2. Remove anything you didn't mean to add: point at it and click the cross, or select it and press Delete. **Clear all** empties the list.
3. Check the package name and the destination folder (**Change…** to pick another).
4. Under **Lock with**, choose **Password** and type it twice, or choose **Keys** and tick who should be able to open it (see [Keys](Keys.md)).
5. Click **Encrypt N items**, or press Enter. Each file's string lights up while that file is being packed, and all of them ring once the package is saved.

### Names and folders

The suggested name is the file's name for a single file, the folder's name for a single folder, and the name of the shared parent folder when you stage several items from the same place. Otherwise it defaults to `package`. If a package with that name is already in the destination folder, a number is added. Names can't contain slashes or start with a dot.

New packages are saved next to the first item unless you've told Lyra to use the Desktop instead.

> [!IMPORTANT]
> There's no way to recover a forgotten password. If you lose it, the contents of the package are gone.

Passwords for new packages have to be at least 8 characters. You can turn this limit off in **Settings → General**, but short passwords are easy to guess. The minimum only applies when encrypting, so you can always open an old package that used a shorter password.

### What doesn't get included

Only regular files and folders may be encrypted into a package. Symlinks, sockets, devices and named pipes inside a folder are skipped, and Lyra lists them once the package is created. If you add a symlink to the list directly, the file or folder it points to is packed instead. (Windows `.lnk` shortcuts are ordinary files, so those do get included.) If you're packing a folder that contains the output file itself, that file is left out too.

On macOS and Linux, each file's permission bits are recorded. On Windows, only the read-only flag is. They're applied again when extracting. Folder permissions aren't recorded.

To make several packages in one go, see [Several packages at once](Several-packages-at-once.md).

## Decrypting

1. Drop one or more `.lyra` files onto the window, or click **Decrypt** on an entry in [History](History.md).
2. Enter the password and press Enter. With several packages, it's tried on every locked one, and Lyra asks again for those it doesn't open. Packages locked with a key don't ask for anything: Lyra tries the keys on this computer.

The contents go into a new folder named after the package (`photos.lyra` → `photos/`), next to the package or on the Desktop, depending on your settings. If something with that name is already there, a number is added. Lyra won't extract into a folder that already exists, so nothing gets overwritten.

If the package was downloaded from the internet, the extracted files are marked as downloaded too (the quarantine attribute on macOS, the Mark of the Web on Windows), so your system still checks them before they're opened. On Linux, which has no such check, the note browsers leave about where a file came from is copied instead.

If some files can't be marked, Lyra lists them and asks before putting anything in the destination folder. **Cancel & Delete** deletes everything extracted from that package, and **Keep files** keeps it all. The package itself isn't touched either way.

## While it runs

- Packages are streamed, so a 50 GB folder does not need 50 GB of memory.
- Lyra will not leave partial or incomplete output behind. A package is written to a hidden temp file and only renamed into place once it's complete. Extraction goes into a hidden folder only you can open, and the files are only moved into place after the whole package has been verified. If you close Lyra meanwhile, it asks first and deletes what isn't finished; after a crash or a power cut it does so the next time it starts.
- Files with the same name as the target package will not be overwritten. If `photos.lyra` already exists, the suggested name will change to `photos 2`, then `photos 3`, and so on. The same goes for extraction folders: if `photos` already exists, the contents go into `photos 2`.
- Packages attempting to write outside of their folder are stopped and rejected (see [Security](Security.md)).
