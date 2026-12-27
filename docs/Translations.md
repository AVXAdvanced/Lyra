Lyra is available in several languages. Choose a language under Settings › General › Language, or let Lyra match your system's language. [Languages.md](../Languages.md) lists every language Lyra may support and the status of each.

Each language in the Language window has a mark beside its name. Hovering over the mark explains it, and clicking it opens a short description:

| Mark | Meaning |
|---|---|
| Seal with a tick | **Checked.** A fluent speaker has reviewed the translation. English also has this mark. |
| Circled "i" | **AI-generated.** The translation was generated with AI and hasn't been reviewed by a fluent speaker yet. |

AI-generated translations make Lyra usable in more languages sooner, but they can contain unnatural or incorrect wording. In an app that protects your files, a misunderstood warning matters, so if anything is unclear, switch to English to see the original text. A translation is marked as checked only after someone fluent in the language has reviewed all of it.

Text that hasn't been translated yet is shown in English.

## Helping with a translation

Each language is a gettext `.po` file in `lang/`, which any PO editor (Poedit, Lokalize, Weblate…) can open. [lang/README.md](../lang/README.md) explains how to add a language, correct one, or review one so it can be marked as checked. To report a mistake without editing anything, open an issue on GitHub with the language, the text as it appears, and what it should say.

Right-to-left languages such as Arabic and Hebrew aren't available yet, because Lyra's layouts don't mirror.
