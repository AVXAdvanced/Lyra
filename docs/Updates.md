**Settings → Updates** shows the installed version and checks GitHub for new releases.

## When Lyra checks

By default:

- when it starts
- every hour while it's open
- when you open the Updates page

Starting Lyra or opening the page again within 5 minutes of a check doesn't check again. If a check fails, for example because you're offline, Lyra tries again after a minute, then less and less often, up to once an hour.

Under **Options…** you can change two things:

- **Check automatically**: turn it off to check only when you click **Check now** or change **Include pre-releases**.
- **Include pre-releases**: also offers test versions. They're marked as such, and they may contain more errors.

When there's a new version, a small dot in the accent colour appears on the **Settings** tab, or on **Updates** while Settings is open. It's hidden while you're on the Updates page and stays until the update is installed. The page shows the release notes. Links in them open only web pages, and only after Lyra shows the address and you confirm.

### What is sent

The check contacts only GitHub: `api.github.com` for the list of releases, and `github.com` for the small signed file that comes with each one, or for the newest release if the list can't be loaded. Nothing about you or your files is sent, only the version of Lyra you're using.

## Installing an update

Click **Update to Lyra …** and confirm. Lyra downloads the new version, checks it, replaces the installed app and restarts, with a window showing the progress. Finish what you're doing first: the list of files on Home is lost.

Lyra has to be in a folder you can write to. On macOS, Applications is, for an administrator account; on Windows, Program Files isn't. If it isn't, the update stops before anything is replaced and offers the release page instead, to download it yourself.

In a version you built yourself for a system without official releases, such as Linux on ARM, there's nothing to update to. A Lyra built without updates (see [Build flags](Building-from-source.md#build-flags)) has no Updates page.

## If the new version doesn't start

The previous version is only deleted once the new one has been running for about ten seconds. If the new version closes before that without you having quit it, the previous one asks what to do:

- **Restore** puts the previous version back where it was. Your packages, keys and settings are kept.
- **Try again** opens the new version once more.

If you close that window, or the computer shuts down, nothing changes for now. The next time you open Lyra, the previous version watches again and asks again if the new one still doesn't start.

If the new version is running but hasn't answered after 30 seconds, it may be frozen, or just waiting for you, for example to allow access to the keychain. The previous version then asks whether to **keep waiting** (it asks again a minute later) or to **restore**, which force-quits the new version first. If the new version turns out to work, the window closes by itself.

Going back works from the second update on after installing a version that has it (0.10.0 or later), since it's always the older version that does the watching. Asking again after the window was closed, and noticing a frozen version, need 0.13.0 or later in the same way.

If an update failed, because it couldn't be installed or because you went back to the previous version, Lyra keeps offering it with an amber banner that says so, and warns you again before installing.

## Marked releases

- **Important**: a red banner appears next to "Lyra" at the top of the window, and Lyra reminds you each time it starts until you've updated.
- **Manual**: the release has to be downloaded and installed by hand, so Lyra only opens its page. A signed release that your version is too old to understand is offered this way, too.

If there's a newer version that Lyra can't offer, it's shown above the newest one it can, with the reason. Click it for more.

| Reason | What it means |
| --- | --- |
| The signature file or the update information is missing (amber) | The release may still be uploading. Check again later. |
| Not available for your operating system (amber) | The release has no download for your system. The next one that does is offered as usual. |
| The signature does not match (red) | The release may not come from Lyra's developer. **Do not download or install that version manually.** Lyra also warns you once about each such version, and the dot on the tabs is red. |

## Why you can trust an update

Only releases signed by Lyra's developer are offered. Every release comes with a list of its files and their checksums, signed with a key that only the developer holds. Lyra has the public halves of a main and a backup key built in, so someone who took over the GitHub account still couldn't get an update installed.

The new version also has to start and name its version before it replaces anything. Lyra refuses anything that isn't newer than what you have. [Security](Security.md) has the details.

This doesn't cover a download you install by hand. For that, see [Checking a download](Installing.md#checking-a-download).
