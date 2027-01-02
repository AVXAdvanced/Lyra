A key is an alternative to using a password. Packages are locked with a key stored on your computer instead of a password you type. You can also lock a package for other people using their public keys, without sharing a password.

Every key has two halves:

- The **secret key** opens packages. It stays in your system's credential store (the same place as the [History](History.md#how-history-is-protected) key) and is never written to disk in any readable form.
- The **public key** (`age1pq1…`) can only lock packages. It isn't secret, so you can send it to anyone to exchange files.

Keys are age hybrid post-quantum keys (ML-KEM-768 + X25519), designed to resist attacks from future quantum computers.

The **Keys** tab has three pages, selected from the bar at the bottom:

| Page | What's on it |
| --- | --- |
| **Your keys** | Your keys, each with a fingerprint and whether it's been backed up. Expand a key to copy or save its public key, export it, show its recovery key, rename it, make it the default, or delete it. |
| **Contacts** | Other people's public keys. Add one by pasting it or opening their `.lyrapub` file. |
| **Transfer** | Export and import key files, enter a recovery key, and share your public key. |

## Making your first key

Open the **Keys** tab and choose **Create a key**. Give it a name you'll recognise, such as the name of the computer; anyone who gets the public key can see it. It becomes your default key. Lyra then asks you to back it up. Do it now, not later.

## Locking a package with keys

In the form on Home, choose **Keys** under **Lock with**. Your default key is selected; select any contacts who should also be able to open the package. Anyone holding one of the selected keys can open it. If none of your own keys are selected, Lyra warns you that you won't be able to open the package yourself.

## Backing up and moving a key

> [!IMPORTANT]
> A key that only exists on one computer is lost with that computer, and so is every package locked only to it. Lyra prompts you to back up each new key and marks keys that have never been backed up.

A key can be backed up or moved to another computer in two ways:

- **Key file** (`.lyrakey`): the key, encrypted with a passphrase. By default Lyra generates the passphrase (24 random characters, such as `K3F9-2QXA-7MLD-0PRT-WB4E-HN6C`) and only shows it on screen. You can also choose your own password, which has to be at least 8 characters unless the limit is turned off in Settings. On the other computer, open **Keys → Transfer → Import a key file** and type the passphrase. Capitals, spaces and look-alike characters (O and 0, I and 1) don't matter when typing a generated passphrase.
- **Recovery key**: the secret key as text (`AGE-SECRET-KEY-PQ-1…`), to write on paper. Enter it with **Keys → Transfer → Enter a recovery key**.

> [!TIP]
> Send the key file and its passphrase by different routes. For example, copy the file to a USB drive or your cloud storage, and type the passphrase yourself. Never send them in the same message.

## Sharing with other people

Send someone your public key with **Copy** or **Save…** (a `.lyrapub` file). They add it under **Contacts**, and you add theirs. Both of you see the same fingerprint, a short code such as `NV8S QRRK VVZE 7K85`. Verify it with them in person or on a call to confirm the key belongs to them.

A package locked with your key doesn't prove who made it: anyone who has your public key can make one.

## A package won't open

- **None of your keys can open this package**: import the key it was locked with under **Keys → Transfer**, or ask the sender to lock it for your public key.
- **Keys unavailable**: Lyra couldn't read the credential store. See [Troubleshooting](Troubleshooting.md#credential-store-problems).
