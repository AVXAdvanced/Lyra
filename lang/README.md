# Translations

All of Lyra's interface text is translated with gettext. English is the source
language and is written in the code itself. Every other language is one file:

```
lang/<code>/LC_MESSAGES/lyra.po
```

`<code>` is a language code such as `de`, `fr` or `pt_BR`. Each language is
compiled into the app and appears under Settings › General › Language. Lyra
chooses the one that matches the system unless the user picks another one.

## Adding a language

```sh
mkdir -p lang/de/LC_MESSAGES
msginit -l de -i lang/lyra.pot -o lang/de/LC_MESSAGES/lyra.po
```

Then set the header field `X-Language-Name` to the language's own name
(for example `Deutsch`), check `Plural-Forms`, and translate the `msgstr`s in
any PO editor (Poedit, Lokalize, Weblate…). Rebuild to see the result.

Finally, add the language to [Languages.md](../Languages.md) as Included,
with the same native name. `cargo test` fails until the two agree.

Untranslated and fuzzy entries are shown in English. The Language window
shows how much of each language is translated.

## Checked and AI-generated translations

Every language's header says whether a fluent speaker has reviewed it:

```
"X-Translation-Checked: no\n"
```

`no` shows a circled "i" next to the language in Lyra, explaining that the
translation was generated with AI; `yes` shows a seal with a tick. Set it to
`yes` only after the whole file has been reviewed by someone fluent in the
language, and change the Checked column in [Languages.md](../Languages.md) from
`ⓘ AI-generated` to `✓ Checked` at the same time. `cargo test` checks that the
two match.

When reviewing, compare every entry with the English, not just the ones that
look wrong, and check the result in the app as well: some text has to fit on
a button or in a tab. `LYRA_TOUR` (see the main README) screenshots every
screen.

## Writing translations

- Placeholders: `{}` takes the next value, `{0}` `{1}`… a numbered value
  (so you can reorder them), and `{n}` the number in plural forms. Keep them all.
- `msgctxt` explains where short or ambiguous text appears. For example,
  `month` is used for the abbreviations in "3 Mar".
- Plural entries have one `msgstr[i]` for each form in your language's
  `Plural-Forms`.

## After changing text in the code

User-facing text is written as `@tr("…")` in `.slint` files and as
`tr!("…")`, `trc!("context", "…")` or `trn!("one", "many", n)` in Rust (see
`src/gui/i18n.rs`). After changing any text, regenerate the template and merge
it into each language:

```sh
python3 lang/extract.py
msgmerge --update --backup=none lang/de/LC_MESSAGES/lyra.po lang/lyra.pot
```
