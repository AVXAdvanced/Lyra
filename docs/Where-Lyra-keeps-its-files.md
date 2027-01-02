| | macOS | Windows | Linux |
| --- | --- | --- | --- |
| Settings | `~/Library/Application Support/lyra/settings.conf` | `%APPDATA%\lyra\settings.conf` | `~/.config/lyra/settings.conf` |
| History | `~/Library/Application Support/lyra/history.age` | `%LOCALAPPDATA%\lyra\history.age` | `~/.local/share/lyra/history.age` |
| Last update check | `~/Library/Application Support/lyra/updates.json` | `%APPDATA%\lyra\updates.json` | `~/.config/lyra/updates.json` |
| Key list | `~/Library/Application Support/lyra/keys.json` | `%LOCALAPPDATA%\lyra\keys.json` | `~/.local/share/lyra/keys.json` |

While a package is being opened, a file in the folder `unfinished`, next to the key list, says where its temporary folder is, so Lyra can delete it if it's ended before it's done.

The key list holds names, public keys and contacts. It contains no secret keys, which are kept in the credential store, but it's still readable only by you.

The settings file is plain `key=value` text and safe to edit by hand while Lyra is closed. Unknown keys are ignored, and invalid values fall back to the defaults.

<details>
<summary>All settings keys</summary>

```ini
theme=system            # system | light | dark
accent=default          # default | high-contrast | red | orange | yellow | green | teal | blue | indigo | purple | pink | custom
custom_accent=#d6a54e   # the colour that custom uses
font=lyra               # lyra | system | atkinson | opendyslexic
reduce_motion=false
playable_strings=true
clear_after=true
reveal_after=true
save_on_desktop=false
extract_on_desktop=false
min_password=8          # 4 to 32
update_checks=true      # check for updates automatically
update_prereleases=false # also offer pre-releases
history=true
history_names=true
history_keep=forever    # 30d | 1y | forever
dev_options=false
language=system         # system, or a language code such as de or pt_BR
```

</details>

Secret keys and the key for the history are not in these folders. They're in the credential store: the Keychain on macOS, Credential Manager on Windows, and the system keyring (Secret Service) on Linux.
