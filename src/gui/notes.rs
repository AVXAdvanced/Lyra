//! Release notes, written in Markdown on GitHub, turned into blocks the
//! Updates page can show.
//!
//! Slint's `StyledText` renders inline Markdown (bold, italic, strikethrough,
//! code and links) but rejects headings, quotes, code blocks, tables and
//! rules, and a single one of those would make it refuse the whole text. So
//! the notes are parsed here: each heading, paragraph, list item, quote, code
//! block, table or rule becomes its own block, styled by the UI, and only the
//! inline content of each block or table cell goes through `StyledText`,
//! re-written in the Markdown it understands.

use pulldown_cmark::{Alignment, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use slint::{ModelRc, StyledText, VecModel};

use super::{NoteBlock, NoteCell, NoteLink, NoteRow};

/// The longest notes shown; anything past this is cut at a block boundary.
const MAX_LEN: usize = 20_000;

/// What a block is. The numbers are what `NoteBlock.kind` holds in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Paragraph = 0,
    Title = 1,
    Heading = 2,
    Subheading = 3,
    Item = 4,
    Quote = 5,
    Code = 6,
    Rule = 7,
    Table = 8,
}

/// A block before it becomes a `NoteBlock`: the parts tests can look at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    /// How deep in nested lists (0 at the top level).
    pub depth: i32,
    /// A list item's bullet or number, e.g. "•" or "3.".
    pub marker: String,
    /// The inline content in the Markdown `StyledText` understands.
    pub markdown: String,
    /// The same without any formatting: for screen readers, and if that
    /// Markdown is ever refused.
    pub plain: String,
    /// The links in it, a table's included: the text each is on, and its
    /// address.
    pub links: Vec<(String, String)>,
    /// A table's rows; empty for every other kind.
    pub rows: Vec<Row>,
    /// A table's columns, as many as each row has cells.
    pub columns: Vec<Column>,
}

impl Block {
    fn new(kind: Kind, depth: usize) -> Self {
        Block {
            kind,
            depth: depth as i32,
            marker: String::new(),
            markdown: String::new(),
            plain: String::new(),
            links: Vec::new(),
            rows: Vec::new(),
            columns: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub header: bool,
    pub cells: Vec<Cell>,
}

/// A table cell's content, in the same two forms as a block's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cell {
    pub markdown: String,
    pub plain: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column {
    /// 0 start, 1 centre, 2 end: what `NoteCell.align` holds in the UI.
    pub align: i32,
    /// How much of the table's width it gets, relative to the others. Every
    /// row is laid out on its own, so this is what lines the columns up.
    pub share: usize,
}

pub fn blocks(markdown: &str) -> Vec<NoteBlock> {
    parse(markdown).into_iter().map(to_note_block).collect()
}

fn to_note_block(b: Block) -> NoteBlock {
    let text = if b.kind == Kind::Code {
        StyledText::from_plain_text(&b.plain)
    } else {
        styled(&b.markdown, &b.plain)
    };
    let rows: Vec<NoteRow> = b.rows.iter().map(|row| to_note_row(row, &b.columns)).collect();
    let links = b.links.into_iter().map(|(label, url)| NoteLink { label: label.into(), url: url.into() });
    NoteBlock {
        kind: b.kind as i32,
        depth: b.depth,
        marker: b.marker.into(),
        text,
        plain: b.plain.into(),
        links: model(links.collect()),
        rows: model(rows),
    }
}

fn to_note_row(row: &Row, columns: &[Column]) -> NoteRow {
    let cells = row.cells.iter().zip(columns);
    let cells = cells.map(|(cell, column)| NoteCell { text: styled(&cell.markdown, &cell.plain), plain: (&cell.plain).into(), align: column.align, share: column.share as f32 });
    NoteRow { header: row.header, cells: model(cells.collect()) }
}

fn styled(markdown: &str, plain: &str) -> StyledText {
    StyledText::from_markdown(markdown).unwrap_or_else(|_| StyledText::from_plain_text(plain))
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

/// An inline style being collected, closed by its end event.
enum Frame {
    Strong,
    Emphasis,
    Strike,
    /// a link to this address, and where its text starts in `plain`
    Link(String, usize),
    /// an image's alt text, which isn't shown
    Image,
}

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    /// the block being written, if any
    current: Option<Block>,
    /// inline styles open in `current`, each with where its text starts
    frames: Vec<(Frame, usize)>,
    /// for each open list, the next number (`None` for bullets)
    lists: Vec<Option<u64>>,
    /// how many quotes the current text is inside
    quotes: usize,
    /// inside a heading: its kind
    heading: Option<Kind>,
    in_code: bool,
    /// the table being collected, row by row; its cells are written in
    /// `current` and moved here
    table: Option<Block>,
    length: usize,
}

pub fn parse(markdown: &str) -> Vec<Block> {
    // U+E541 is how Slint marks interpolated values in styled text.
    let markdown = markdown.replace('\u{e541}', "");
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let mut b = Builder::default();
    for event in Parser::new_ext(&markdown, options) {
        if b.length > MAX_LEN {
            break;
        }
        b.event(event);
    }
    b.finish();
    // cut off in the middle of a table: show the rows so far
    b.finish_table();
    b.blocks
}

impl Builder {
    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => {
                if self.in_code {
                    let block = self.open(Kind::Code);
                    block.plain.push_str(&text);
                } else if !self.hiding() {
                    let linked = self.in_link();
                    let block = self.open(Kind::Paragraph);
                    block.plain.push_str(&text);
                    push_text(&mut block.markdown, &mut block.links, &text, !linked);
                }
            }
            Event::Code(code) => {
                if !self.hiding() {
                    let block = self.open(Kind::Paragraph);
                    block.plain.push_str(&code);
                    push_code(&mut block.markdown, &code);
                }
            }
            // GitHub shows a line break in release notes where the text has one
            Event::SoftBreak | Event::HardBreak => {
                if let Some(block) = self.current.as_mut() {
                    block.plain.push('\n');
                    block.markdown.push('\n');
                }
            }
            Event::Rule => {
                self.finish();
                self.push(Block::new(Kind::Rule, 0));
            }
            Event::TaskListMarker(done) => {
                if let Some(block) = self.current.as_mut() {
                    block.marker = if done { "☑" } else { "☐" }.into();
                }
            }
            // `<br>` and the like; other HTML, footnotes and maths aren't shown
            Event::InlineHtml(html) if html.trim().eq_ignore_ascii_case("<br>") || html.trim().eq_ignore_ascii_case("<br/>") => {
                if let Some(block) = self.current.as_mut() {
                    block.plain.push('\n');
                    block.markdown.push('\n');
                }
            }
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph => {
                // A list item's first paragraph is the item itself; later
                // ones are indented paragraphs under it.
                let continues_item = self.current.as_ref().is_some_and(|c| c.kind == Kind::Item && c.plain.is_empty());
                if !continues_item {
                    self.finish();
                }
            }
            Tag::Heading { level, .. } => {
                self.finish();
                self.heading = Some(match level {
                    HeadingLevel::H1 => Kind::Title,
                    HeadingLevel::H2 => Kind::Heading,
                    _ => Kind::Subheading,
                });
            }
            Tag::BlockQuote(_) => {
                self.finish();
                self.quotes += 1;
            }
            Tag::CodeBlock(_) => {
                self.finish();
                self.in_code = true;
                self.open(Kind::Code);
            }
            Tag::List(start) => {
                self.finish();
                self.lists.push(start);
            }
            Tag::Item => {
                self.finish();
                let depth = self.lists.len().saturating_sub(1);
                let marker = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        let marker = format!("{n}.");
                        *n += 1;
                        marker
                    }
                    _ => ["•", "◦", "▪"][depth % 3].to_string(),
                };
                self.current = Some(Block { marker, ..Block::new(Kind::Item, depth) });
            }
            Tag::Strong => self.frame(Frame::Strong),
            Tag::Emphasis => self.frame(Frame::Emphasis),
            Tag::Strikethrough => self.frame(Frame::Strike),
            Tag::Link { dest_url, .. } => {
                let at = self.open(Kind::Paragraph).plain.len();
                self.frame(Frame::Link(dest_url.to_string(), at));
            }
            Tag::Image { .. } => self.frame(Frame::Image),
            Tag::Table(alignments) => {
                self.finish();
                let columns = alignments.iter().map(|a| Column {
                    align: match a {
                        Alignment::None | Alignment::Left => 0,
                        Alignment::Center => 1,
                        Alignment::Right => 2,
                    },
                    share: 0,
                });
                self.table = Some(Block { columns: columns.collect(), ..Block::new(Kind::Table, self.lists.len()) });
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(table) = self.table.as_mut() {
                    table.rows.push(Row { header: matches!(tag, Tag::TableHead), cells: Vec::new() });
                }
            }
            Tag::TableCell => {
                if self.table.as_ref().and_then(|t| t.rows.last()).is_some_and(|r| r.header) {
                    self.frame(Frame::Strong);
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item => {
                self.finish();
                self.heading = None;
            }
            TagEnd::TableCell => {
                // empty cells count too, or the rest would move over
                let block = self.take();
                let (cell, links) = block.map(|b| (Cell { markdown: b.markdown, plain: b.plain }, b.links)).unwrap_or_default();
                if let Some(table) = self.table.as_mut() {
                    table.links.extend(links);
                }
                self.length += cell.plain.len() + 1;
                if let Some(row) = self.table.as_mut().and_then(|t| t.rows.last_mut()) {
                    row.cells.push(cell);
                }
            }
            TagEnd::Table => self.finish_table(),
            TagEnd::BlockQuote(_) => {
                self.finish();
                self.quotes = self.quotes.saturating_sub(1);
            }
            TagEnd::CodeBlock => {
                if let Some(block) = self.current.as_mut() {
                    let trimmed = block.plain.trim_end_matches('\n').len();
                    block.plain.truncate(trimmed);
                }
                self.finish();
                self.in_code = false;
            }
            TagEnd::List(_) => {
                self.finish();
                self.lists.pop();
            }
            TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough | TagEnd::Link | TagEnd::Image => self.close(),
            _ => {}
        }
    }

    /// The block text goes into, started if there isn't one: a heading,
    /// quote or the given kind, indented under the list it's in.
    fn open(&mut self, kind: Kind) -> &mut Block {
        if self.current.is_none() {
            let kind = self.heading.unwrap_or(if self.quotes > 0 && kind == Kind::Paragraph { Kind::Quote } else { kind });
            self.current = Some(Block::new(kind, self.lists.len()));
        }
        self.current.as_mut().expect("just set")
    }

    fn frame(&mut self, frame: Frame) {
        let at = self.open(Kind::Paragraph).markdown.len();
        self.frames.push((frame, at));
    }

    /// Ends the innermost style: wraps the text written since it started.
    fn close(&mut self) {
        let Some((frame, at)) = self.frames.pop() else { return };
        let Some(block) = self.current.as_mut() else { return };
        let inner = block.markdown.split_off(at.min(block.markdown.len()));
        let wrapped = match frame {
            // bold inside bold (a table's header is bold already) adds nothing
            Frame::Strong if self.frames.iter().any(|(f, _)| matches!(f, Frame::Strong)) => inner,
            Frame::Strong => wrap(&inner, "**"),
            Frame::Emphasis => wrap(&inner, "*"),
            Frame::Strike => wrap(&inner, "~~"),
            Frame::Link(url, start) => match safe_url(&url) {
                Some(url) if !inner.trim().is_empty() => {
                    let wrapped = format!("[{inner}](<{url}>)");
                    let label = block.plain.get(start..).unwrap_or_default().trim().to_string();
                    block.links.push((label, url));
                    wrapped
                }
                _ => inner,
            },
            Frame::Image => String::new(),
        };
        block.markdown.push_str(&wrapped);
    }

    fn hiding(&self) -> bool {
        self.frames.iter().any(|(f, _)| matches!(f, Frame::Image))
    }

    fn in_link(&self) -> bool {
        self.frames.iter().any(|(f, _)| matches!(f, Frame::Link(..)))
    }

    /// Ends the current block, keeping it if it has anything to show.
    fn finish(&mut self) {
        if let Some(block) = self.take().filter(|b| !b.plain.trim().is_empty()) {
            self.push(block);
        }
    }

    /// Ends the current block and hands it over.
    fn take(&mut self) -> Option<Block> {
        while !self.frames.is_empty() {
            self.close();
        }
        let mut block = self.current.take()?;
        let trimmed = block.markdown.trim_end().len();
        block.markdown.truncate(trimmed);
        Some(block)
    }

    /// Ends the table, if one is open, and works out its columns' widths.
    fn finish_table(&mut self) {
        let Some(mut table) = self.table.take() else { return };
        // rows with nothing in them, such as the header Markdown insists on
        // when a table has none
        table.rows.retain(|r| r.cells.iter().any(|c| !c.plain.trim().is_empty()));
        for (i, column) in table.columns.iter_mut().enumerate() {
            let widest = table.rows.iter().filter_map(|r| r.cells.get(i)).map(|c| text_width(&c.plain)).max().unwrap_or(0);
            column.share = widest.clamp(MIN_COLUMN, MAX_COLUMN);
        }
        if !table.rows.is_empty() {
            self.push(table);
        }
    }

    fn push(&mut self, block: Block) {
        self.length += block.plain.len() + 1;
        self.blocks.push(block);
    }
}

/// The least and most a column counts for when a table's width is shared
/// out, in letters: a short one keeps room for its padding, and a long one
/// wraps rather than squeezing the others.
const MIN_COLUMN: usize = 8;
const MAX_COLUMN: usize = 40;

/// Roughly how wide `text` is, in Latin letters: its longest line, with
/// Chinese, Japanese and Korean characters counting twice.
fn text_width(text: &str) -> usize {
    let width = |line: &str| line.chars().map(|c| if ('\u{1100}'..='\u{115f}').contains(&c) || c >= '\u{2e80}' { 2 } else { 1 }).sum();
    text.lines().map(width).max().unwrap_or(0)
}

/// `text` as literal Markdown: every ASCII punctuation mark escaped, so
/// nothing in it is read as formatting. Bare web addresses become links, as
/// on GitHub, unless the text is already part of one, and are added to `links`.
fn push_text(out: &mut String, links: &mut Vec<(String, String)>, text: &str, autolink: bool) {
    let mut rest = text;
    while autolink && let Some(start) = find_url(rest) {
        escape_into(out, &rest[..start]);
        let tail = &rest[start..];
        let mut end = tail.find(|c: char| c.is_whitespace() || c == '<' || c == '>').unwrap_or(tail.len());
        // trailing punctuation belongs to the sentence, not the address
        while end > 0 && tail[..end].ends_with(['.', ',', ';', ':', '!', '?', ')', '\'', '"']) {
            end -= 1;
        }
        let url = &tail[..end];
        match safe_url(url) {
            Some(safe) => {
                out.push('[');
                escape_into(out, url);
                out.push_str(&format!("](<{safe}>)"));
                links.push((url.to_string(), safe));
            }
            None => escape_into(out, url),
        }
        rest = &tail[end..];
        if end == 0 {
            // not an address after all; move past the scheme
            escape_into(out, &rest[..1]);
            rest = &rest[1..];
        }
    }
    escape_into(out, rest);
}

fn find_url(text: &str) -> Option<usize> {
    match (text.find("https://"), text.find("http://")) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn escape_into(out: &mut String, text: &str) {
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
}

/// Inline code: fenced with more backticks than it contains.
fn push_code(out: &mut String, code: &str) {
    let mut longest = 0;
    let mut run = 0;
    for c in code.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat(longest + 1);
    let pad = if code.starts_with('`') || code.ends_with('`') { " " } else { "" };
    out.push_str(&format!("{fence}{pad}{code}{pad}{fence}"));
}

/// `**text**`, with spaces moved outside the markers: Markdown only reads
/// `** text**` as bold when the markers touch the text.
fn wrap(inner: &str, marker: &str) -> String {
    let core = inner.trim();
    if core.is_empty() {
        return inner.to_string();
    }
    let lead = &inner[..inner.len() - inner.trim_start().len()];
    let trail = &inner[inner.trim_end().len()..];
    format!("{lead}{marker}{core}{marker}{trail}")
}

/// Links in the notes may only open web pages. Anything else (`file:`, app
/// schemes, `javascript:`) is shown as plain text instead.
///
/// The address comes back the way the browser will read it, as it's shown to
/// the user before it's opened: letters from other alphabets in the site's
/// name become `xn--…`, and invisible characters `%…`. One with a user name,
/// as in `https://github.com@example.com`, only serves to mislead.
pub fn safe_url(url: &str) -> Option<String> {
    if url.len() > 2048 || url.chars().any(|c| c.is_whitespace() || c.is_control() || "<>\"'`\\^{}|".contains(c)) {
        return None;
    }
    let url = url::Url::parse(url).ok()?;
    let web = matches!(url.scheme(), "https" | "http");
    (web && url.username().is_empty() && url.password().is_none()).then(|| url.into())
}

#[cfg(test)]
mod tests {
    use super::{Kind, parse, safe_url};

    fn kinds(md: &str) -> Vec<(Kind, String)> {
        parse(md).into_iter().map(|b| (b.kind, b.plain)).collect()
    }

    #[test]
    fn github_generated_notes() {
        let md = "## What's Changed\r\n* Faster folders by @someone in https://github.com/AVXAdvanced/Lyra/pull/12\r\n* **Fixed** a crash\r\n\r\n**Full Changelog**: https://github.com/AVXAdvanced/Lyra/compare/0.4.0...0.4.1";
        let blocks = parse(md);
        assert_eq!(blocks.iter().map(|b| b.kind).collect::<Vec<_>>(), [Kind::Heading, Kind::Item, Kind::Item, Kind::Paragraph]);
        assert_eq!(blocks[0].plain, "What's Changed");
        assert_eq!(blocks[1].marker, "•");
        // the bare address becomes a link
        assert!(blocks[1].markdown.contains("](<https://github.com/AVXAdvanced/Lyra/pull/12>)"), "{}", blocks[1].markdown);
        assert!(blocks[2].markdown.starts_with("**Fixed**"), "{}", blocks[2].markdown);
        assert!(blocks[3].markdown.starts_with("**Full Changelog**\\:"), "{}", blocks[3].markdown);
        // and every block is something StyledText accepts
        for b in &blocks {
            assert!(slint::StyledText::from_markdown(&b.markdown).is_ok(), "{}", b.markdown);
        }
    }

    #[test]
    fn every_kind_of_block() {
        let md = "# Title\n\nText with *style* and `code`.\n\n### Small\n\n1. one\n2. two\n   - nested\n\n> quoted\n\n```\nlet x = 1;\n```\n\n---\n\n- [x] done\n- [ ] todo\n";
        let k = kinds(md);
        let expect = [
            (Kind::Title, "Title"),
            (Kind::Paragraph, "Text with style and code."),
            (Kind::Subheading, "Small"),
            (Kind::Item, "one"),
            (Kind::Item, "two"),
            (Kind::Item, "nested"),
            (Kind::Quote, "quoted"),
            (Kind::Code, "let x = 1;"),
            (Kind::Rule, ""),
            (Kind::Item, "done"),
            (Kind::Item, "todo"),
        ];
        assert_eq!(k, expect.map(|(k, s)| (k, s.to_string())));
        let blocks = parse(md);
        assert_eq!([blocks[3].marker.as_str(), &blocks[4].marker, &blocks[5].marker], ["1.", "2.", "◦"]);
        assert_eq!(blocks[5].depth, 1);
        assert_eq!([blocks[9].marker.as_str(), &blocks[10].marker], ["☑", "☐"]);
    }

    #[test]
    fn tables() {
        let md = "Before\n\n| Platform | **File** | Size |\n|:--|:-:|--:|\n| macOS | `Lyra.dmg` | 12 |\n| Linux | | [9](https://e.com) |\n\nAfter";
        let blocks = parse(md);
        assert_eq!(blocks.iter().map(|b| b.kind).collect::<Vec<_>>(), [Kind::Paragraph, Kind::Table, Kind::Paragraph]);
        let table = &blocks[1];
        let plain: Vec<Vec<&str>> = table.rows.iter().map(|r| r.cells.iter().map(|c| c.plain.as_str()).collect()).collect();
        // an empty cell keeps its place
        assert_eq!(plain, [["Platform", "File", "Size"], ["macOS", "Lyra.dmg", "12"], ["Linux", "", "9"]]);
        assert_eq!(table.rows.iter().map(|r| r.header).collect::<Vec<_>>(), [true, false, false]);
        assert_eq!(table.columns.iter().map(|c| c.align).collect::<Vec<_>>(), [0, 1, 2]);
        // the header is bold once, even where the notes make it bold too
        assert_eq!(table.rows[0].cells[1].markdown, "**File**");
        assert_eq!(table.rows[1].cells[1].markdown, "`Lyra.dmg`");
        assert_eq!(table.rows[2].cells[2].markdown, "[9](<https://e.com/>)");
        for cell in table.rows.iter().flat_map(|r| &r.cells) {
            assert!(slint::StyledText::from_markdown(&cell.markdown).is_ok(), "{}", cell.markdown);
        }
    }

    #[test]
    fn unusual_tables() {
        // no header text: only the rows are shown
        let blocks = parse("| | |\n|-|-|\n| a | b |");
        assert_eq!(blocks[0].rows.len(), 1);
        assert!(!blocks[0].rows[0].header);
        // rows with too few or too many cells are evened out
        let blocks = parse("| a | b |\n|-|-|\n| 1 |\n| 1 | 2 | 3 |");
        assert!(blocks[0].rows.iter().all(|r| r.cells.len() == 2));
        // one too long is cut, not dropped
        let long = format!("| a | b |\n|-|-|\n{}", "| some text | more text |\n".repeat(5000));
        let blocks = parse(&long);
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0].rows.len() > 100 && blocks[0].rows.len() < 5000);
    }

    #[test]
    fn markdown_in_text_stays_text() {
        // characters that would be formatting once re-written are escaped
        let blocks = parse(r"Use \*stars\* and \# signs, 1\. not a list, <b>not bold</b>, {braces}");
        assert_eq!(blocks.len(), 1);
        let styled = slint::StyledText::from_markdown(&blocks[0].markdown);
        assert!(styled.is_ok(), "{}", blocks[0].markdown);
        assert!(blocks[0].plain.contains("*stars*") && blocks[0].plain.contains("{braces}"));
    }

    #[test]
    fn images_and_html_are_left_out() {
        let blocks = parse("![screenshot](https://example.com/a.png)\n\n<details>hidden</details>\n\nShown");
        assert_eq!(kinds("![x](https://e.com/a.png) after").first().map(|b| b.1.trim().to_string()), Some("after".into()));
        assert_eq!(blocks.last().map(|b| b.plain.as_str()), Some("Shown"));
        assert!(blocks.iter().all(|b| !b.plain.contains("hidden")));
    }

    #[test]
    fn only_web_links() {
        assert_eq!(safe_url("https://github.com/x?a=1&b=2#c").as_deref(), Some("https://github.com/x?a=1&b=2#c"));
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "lyra://x", "https://a b", "https://x/\"y"] {
            assert_eq!(safe_url(bad), None, "{bad}");
        }
        // an address can't pass for another one: a user name that looks like
        // the site, a Cyrillic "і", or text running right to left
        assert_eq!(safe_url("https://github.com@example.com/"), None);
        assert_eq!(safe_url("https://g\u{456}thub.com/").as_deref(), Some("https://xn--gthub-n2e.com/"));
        assert_eq!(safe_url("https://e.com/\u{202e}x").as_deref(), Some("https://e.com/%E2%80%AEx"));
        // a link to something else keeps its text but isn't a link
        let blocks = parse("[click](file:///Applications/Calculator.app)");
        assert_eq!(blocks[0].markdown, "click");
        assert!(blocks[0].links.is_empty());
    }

    #[test]
    fn links_are_listed() {
        let links = |md: &str| parse(md).into_iter().flat_map(|b| b.links).collect::<Vec<_>>();
        let link = |label: &str, url: &str| (label.to_string(), url.to_string());
        // with the text they're on, without its formatting
        assert_eq!(links("See [the **full** notes](https://e.com/a) for more."), [link("the full notes", "https://e.com/a")]);
        // bare addresses, as the address itself
        assert_eq!(links("Go to https://e.com/b."), [link("https://e.com/b", "https://e.com/b")]);
        // in a table, and one after another
        assert_eq!(links("| a |\n|-|\n| [1](https://e.com/1) |\n| [2](https://e.com/2) |"), [
            link("1", "https://e.com/1"),
            link("2", "https://e.com/2"),
        ]);
    }
}
