The **History** tab lists the packages you've created. You can search it, expand an entry to see what went in, decrypt a package straight from the list, show it in your file manager, or remove the entry.

Each entry records:

- where the `.lyra` file is
- when it was created
- its size, how many items and files went in, and how big they were before encryption
- the names of the top-level files and folders inside, if **Remember file names** is on (up to 12 are shown per entry, followed by "and N more")

History never stores the password, file contents, or the location of the original files.

The list is capped at 1,000 entries, with the oldest dropped first. Creating a new package at the same path replaces its old entry.

## How History is protected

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

If History is unavailable, [Troubleshooting](Troubleshooting.md#credential-store-problems) has the steps for each system. Encrypting and decrypting work either way.
