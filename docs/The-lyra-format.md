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

## Opening packages without Lyra

The contents are standard age and tar, so if Lyra ever disappears, your packages can still be opened with the [age command-line tool](https://github.com/FiloSottile/age). `tail -c +6` skips the 5-byte header.

> [!CAUTION]
> Lyra refuses packages with links, devices or paths that lead outside the destination, and never overwrites anything. `tar` *will* extract links and overwrite existing files. Only do this in an empty folder, with packages you trust.

### Password packages

```bash
tail -c +6 photos.lyra | age -d | tar -x
```

age asks for the password.

### Key packages

You need age 1.3 or later. Save the recovery key (`AGE-SECRET-KEY-PQ-1…`, from **Keys → Your keys → Recovery key…**) in a file, say `key.txt`, on one line and without the spaces Lyra shows it with. Then:

```bash
tail -c +6 photos.lyra | age -d -i key.txt | tar -x
```

Delete `key.txt` afterwards.
