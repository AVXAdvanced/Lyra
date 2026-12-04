# Languages

Every language Lyra may support, in alphabetical order. See [Translations](README.md#translations) in the README for how translations are made and checked.

| Mark | Meaning |
|---|---|
| ✓ Checked | Reviewed by a fluent speaker. Shown in Lyra with a seal. |
| ⓘ AI-generated | Generated with AI and not yet reviewed. Shown in Lyra with a circled "i". |
| Original | English, the language Lyra is written in. |

**Status** is whether the language is in Lyra. The **Code** is the language's folder in `lang/` (`de` is `lang/de/LC_MESSAGES/lyra.po`).

This list is checked against `lang/` by a test (`cargo test`): a language marked Included must have a translation file whose `X-Translation-Checked` header matches the Checked column, and every `.po` file must be listed here as Included. When a translation is added or checked, update both.

| Language | Native name | Code | Status | Checked | Notes |
|---|---|---|---|---|---|
| Afrikaans | Afrikaans | `af` | — | | |
| Albanian | Shqip | `sq` | — | | |
| Amharic | አማርኛ | `am` | — | | Ethiopic script; untested |
| Arabic | العربية | `ar` | — | | Right to left; needs mirrored layouts first |
| Armenian | Հայերեն | `hy` | — | | |
| Azerbaijani | Azərbaycan dili | `az` | — | | |
| Basque | Euskara | `eu` | — | | |
| Belarusian | Беларуская | `be` | — | | Cyrillic |
| Bengali | বাংলা | `bn` | — | | Bengali script; untested |
| Bosnian | Bosanski | `bs` | — | | |
| Bulgarian | Български | `bg` | — | | Cyrillic |
| Burmese | မြန်မာ | `my` | — | | Myanmar script; untested |
| Catalan | Català | `ca` | — | | |
| Chinese (Simplified) | 简体中文 | `zh_CN` | Included | ⓘ AI-generated | |
| Chinese (Traditional) | 繁體中文 | `zh_TW` | — | | |
| Croatian | Hrvatski | `hr` | — | | |
| Czech | Čeština | `cs` | — | | |
| Danish | Dansk | `da` | — | | |
| Dutch | Nederlands | `nl` | — | | |
| English | English | `en` | Included | Original | Built in; no `.po` file |
| Estonian | Eesti | `et` | — | | |
| Filipino | Filipino | `fil` | — | | |
| Finnish | Suomi | `fi` | — | | |
| French | Français | `fr` | Included | ⓘ AI-generated | |
| Galician | Galego | `gl` | — | | |
| Georgian | ქართული | `ka` | — | | Georgian script; untested |
| German | Deutsch | `de` | Included | ⓘ AI-generated | |
| Greek | Ελληνικά | `el` | — | | |
| Gujarati | ગુજરાતી | `gu` | — | | Gujarati script; untested |
| Hausa | Hausa | `ha` | — | | |
| Hebrew | עברית | `he` | — | | Right to left; needs mirrored layouts first |
| Hindi | हिन्दी | `hi` | — | | Devanagari; untested |
| Hungarian | Magyar | `hu` | — | | |
| Icelandic | Íslenska | `is` | — | | |
| Indonesian | Bahasa Indonesia | `id` | — | | |
| Irish | Gaeilge | `ga` | — | | |
| Italian | Italiano | `it` | Included | ⓘ AI-generated | |
| Japanese | 日本語 | `ja` | Included | ⓘ AI-generated | |
| Kannada | ಕನ್ನಡ | `kn` | — | | Kannada script; untested |
| Kazakh | Қазақ тілі | `kk` | — | | Cyrillic |
| Khmer | ខ្មែរ | `km` | — | | Khmer script; untested |
| Korean | 한국어 | `ko` | — | | |
| Lao | ລາວ | `lo` | — | | Lao script; untested |
| Latvian | Latviešu | `lv` | — | | |
| Lithuanian | Lietuvių | `lt` | — | | |
| Macedonian | Македонски | `mk` | — | | Cyrillic |
| Malay | Bahasa Melayu | `ms` | — | | |
| Malayalam | മലയാളം | `ml` | — | | Malayalam script; untested |
| Marathi | मराठी | `mr` | — | | Devanagari; untested |
| Mongolian | Монгол | `mn` | — | | Cyrillic |
| Nepali | नेपाली | `ne` | — | | Devanagari; untested |
| Norwegian Bokmål | Norsk bokmål | `nb` | — | | |
| Persian | فارسی | `fa` | — | | Right to left; needs mirrored layouts first |
| Polish | Polski | `pl` | — | | |
| Portuguese (Brazil) | Português (Brasil) | `pt_BR` | Included | ⓘ AI-generated | |
| Portuguese (Portugal) | Português (Portugal) | `pt_PT` | — | | |
| Punjabi | ਪੰਜਾਬੀ | `pa` | — | | Gurmukhi script; untested |
| Romanian | Română | `ro` | — | | |
| Russian | Русский | `ru` | Included | ⓘ AI-generated | |
| Serbian | Српски | `sr` | — | | Cyrillic |
| Sinhala | සිංහල | `si` | — | | Sinhala script; untested |
| Slovak | Slovenčina | `sk` | — | | |
| Slovenian | Slovenščina | `sl` | — | | |
| Spanish | Español | `es` | Included | ⓘ AI-generated | |
| Swahili | Kiswahili | `sw` | — | | |
| Swedish | Svenska | `sv` | — | | |
| Tamil | தமிழ் | `ta` | — | | Tamil script; untested |
| Telugu | తెలుగు | `te` | — | | Telugu script; untested |
| Thai | ไทย | `th` | — | | No spaces between words; line breaking untested |
| Turkish | Türkçe | `tr` | — | | |
| Ukrainian | Українська | `uk` | — | | Cyrillic |
| Urdu | اردو | `ur` | — | | Right to left; needs mirrored layouts first |
| Uzbek | Oʻzbek | `uz` | — | | |
| Vietnamese | Tiếng Việt | `vi` | — | | |
| Welsh | Cymraeg | `cy` | — | | |
| Zulu | isiZulu | `zu` | — | | |
