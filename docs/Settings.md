Changes are saved immediately. Buttons with a small arrow open a page on GitHub in your web browser, after Lyra shows the address and you confirm.

## General

| Setting | Default | |
| --- | --- | --- |
| Language | Match the system | See [Translations](Translations.md). |
| Clear the list when finished | On | Takes items off the list once they've been encrypted or decrypted. |
| Minimum password length | On | Passwords for new packages and key files must have at least 8 characters. Turning it off asks first. |
| Keep a history | On | See [History](History.md). |
| Remember file names | On | Turning it off also removes names already saved. |
| Keep entries for | Forever | 30 days, a year, or forever. |
| Development options | Off | Adds the Development page. |

## Appearance

| Setting | Default | |
| --- | --- | --- |
| Theme | System | System, light or dark. |
| Accent colour | Default | *Default* is a plain bone without any colour. *High contrast* makes all of Lyra black and white, with stronger text and lines. Then Red, Orange, Yellow, Green, Teal, Blue, Indigo, Purple or Pink, or *Custom*: any colour, from a colour wheel or as a hex code. Lyra adjusts very dark and very light ones so that text stays readable. |
| Font | Lyra | *Lyra* uses Instrument Serif for headings and buttons, IBM Plex Mono for keys, and the system's font for the rest. *System* uses only the system's fonts. *Atkinson* (Atkinson Hyperlegible) keeps similar letters and digits apart, and *OpenDyslexic* has heavier, wider letters that some people with dyslexia prefer. Letters that a font doesn't have are shown in the system's. The logo stays the same. Lyra is laid out for its own fonts, so it asks before using another: some elements may look irregular, and some text may be cut off. |
| Animations | Enabled | *Disabled* turns off all animations, including fades, hover effects and smooth scrolling. Progress still shows as it happens. |
| Playable strings | On | The background strings lean towards the pointer and glow around it. Move across them to pluck them. |

## Files

| Setting | Default | |
| --- | --- | --- |
| Save new packages | Next to the files | Or on the Desktop. |
| Extract packages | Next to the package | Or on the Desktop. |
| Open the folder when finished | On | Shows the result in Finder or Explorer, or opens its folder on Linux. |

## Updates

Checking for new versions and installing them. See [Updates](Updates.md).

## Development

This page is hidden unless **Development options** is turned on in **General** (off by default). It contains tools for testing Lyra, such as running the roundtrip tests and showing mock updates. The roundtrip tests need cargo and the source checkout Lyra was built in. A Lyra built without development options (see [Build flags](Building-from-source.md#build-flags)) has neither the switch nor the page.

## About

Shows the installed version beside the logo, the commit it was built from (**Copy** puts the build details on the clipboard for a bug report), and buttons to open the license, the settings file and this repository. Clicking the logo opens the version details: the system, the encryption, the libraries Lyra is built with, and credits.

The settings can also be edited as a text file; see [Where Lyra keeps its files](Where-Lyra-keeps-its-files.md).
