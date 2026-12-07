# Security

Lyra is an encryption tool, so security bugs matter more than most. Please report them privately.

## Reporting a vulnerability

Use GitHub's private reporting: **[Report a vulnerability](https://github.com/AVXAdvanced/Lyra/security/advisories/new)**, also under the **Security** tab of this repository.

Don't open a public issue, and don't post details anywhere else until a fix is released.

Include the Lyra version, your OS, what an attacker can do, and the steps to reproduce it. A proof of concept helps, but don't send real packages, passwords or keys.

I'll reply as soon as I can and keep you posted until it's fixed. This is a one-person project, so give it a little time. Unless you'd rather not be named, you'll be credited in the release notes.

## What counts

- Reading any part of a package's contents, including file names, without its password or key
- A package that makes Lyra write outside the destination folder, or overwrite an existing file
- Getting Lyra to offer or install an update that isn't signed with the release key
- Secret keys, passwords or history ending up readable on disk or in another process
- Anything that makes Lyra accept a tampered or truncated package as valid

## What doesn't

- The size of a package showing roughly how much data it holds. This is known and documented.
- Someone who already controls your user account or your unlocked credential store
- Weak passwords chosen by the user
- Bugs in [age](https://github.com/str4d/rage) itself. Report those to the age project; if Lyra needs a change because of one, tell me too.

## Supported versions

Only the latest release gets security fixes. Lyra updates itself on macOS; keep it current.
