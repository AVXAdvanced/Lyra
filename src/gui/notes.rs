//! Release notes, written in Markdown on GitHub, turned into blocks the
//! Updates page can show.
//!
//! Slint's `StyledText` renders inline Markdown (bold, italic, strikethrough,
//! code and links) but rejects headings, quotes, code blocks and rules, and a
//! single one of those would make it refuse the whole text. So the notes are
//! parsed here: each heading, paragraph, list item, quote, code block or rule
//! becomes its own block, styled by the UI, and only the inline content of
//! each block goes through `StyledText`, re-written in the Markdown it
//! understands.

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use slint::{SharedString, StyledText};

use super::NoteBlock;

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
    /// The same without any formatting, if that Markdown is ever refused.
    pub plain: String,
}

pub fn blocks(markdown: &str) -> Vec<NoteBlock> {
    parse(markdown).into_iter().map(to_note_block).collect()
}

fn to_note_block(b: Block) -> NoteBlock {
    let text = if b.kind == Kind::Code {
        StyledText::from_plain_text(&b.plain)
    } else {
        StyledText::from_markdown(&b.markdown).unwrap_or_else(|_| StyledText::from_plain_text(&b.plain))
    };
    NoteBlock { kind: b.kind as i32, depth: b.depth, marker: SharedString::from(b.marker), text }
}

/// An inline style being collected, closed by its end event.
enum Frame {
    Strong,
    Emphasis,
    Strike,
    /// a link to this address
    Link(String),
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
    /// a table row, collected cell by cell
    in_table_head: bool,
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
                    push_text(&mut block.markdown, &text, !linked);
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
                self.push(Block { kind: Kind::Rule, depth: 0, marker: String::new(), markdown: String::new(), plain: String::new() });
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
                self.current = Some(Block {
                    kind: Kind::Item,
                    depth: depth as i32,
                    marker,
                    markdown: String::new(),
                    plain: String::new(),
                });
            }
            Tag::Strong => self.frame(Frame::Strong),
            Tag::Emphasis => self.frame(Frame::Emphasis),
            Tag::Strikethrough => self.frame(Frame::Strike),
            Tag::Link { dest_url, .. } => self.frame(Frame::Link(dest_url.to_string())),
            Tag::Image { .. } => self.frame(Frame::Image),
            Tag::TableHead => {
                self.finish();
                self.in_table_head = true;
            }
            Tag::TableRow => self.finish(),
            Tag::TableCell => {
                // cells of a row, side by side in one line
                if let Some(block) = self.current.as_mut().filter(|b| !b.plain.is_empty()) {
                    block.plain.push_str("  ·  ");
                    block.markdown.push_str("  ·  ");
                }
                if self.in_table_head {
                    self.frame(Frame::Strong);
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::TableRow => {
                self.finish();
                self.heading = None;
            }
            TagEnd::TableHead => {
                self.finish();
                self.in_table_head = false;
            }
            TagEnd::TableCell if self.in_table_head => self.close(),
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
            self.current = Some(Block {
                kind,
                depth: self.lists.len() as i32,
                marker: String::new(),
                markdown: String::new(),
                plain: String::new(),
            });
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
            Frame::Strong => wrap(&inner, "**"),
            Frame::Emphasis => wrap(&inner, "*"),
            Frame::Strike => wrap(&inner, "~~"),
            Frame::Link(url) => match safe_url(&url) {
                Some(url) if !inner.trim().is_empty() => format!("[{inner}](<{url}>)"),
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
        self.frames.iter().any(|(f, _)| matches!(f, Frame::Link(_)))
    }

    /// Ends the current block, keeping it if it has anything to show.
    fn finish(&mut self) {
        while !self.frames.is_empty() {
            self.close();
        }
        if let Some(mut block) = self.current.take() {
            let trimmed = block.markdown.trim_end().len();
            block.markdown.truncate(trimmed);
            if !block.plain.trim().is_empty() {
                self.push(block);
            }
        }
    }

    fn push(&mut self, block: Block) {
        self.length += block.plain.len() + 1;
        self.blocks.push(block);
    }
}

/// `text` as literal Markdown: every ASCII punctuation mark escaped, so
/// nothing in it is read as formatting. Bare web addresses become links, as
/// on GitHub, unless the text is already part of one.
fn push_text(out: &mut String, text: &str, autolink: bool) {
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
pub fn safe_url(url: &str) -> Option<&str> {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let web = lower.starts_with("https://") || lower.starts_with("http://");
    let plain = url.len() <= 2048 && !url.chars().any(|c| c.is_whitespace() || c.is_control() || "<>\"'`\\^{}|".contains(c));
    (web && plain).then_some(url)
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
        assert_eq!(safe_url("https://github.com/x"), Some("https://github.com/x"));
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "lyra://x", "https://a b", "https://x/\"y"] {
            assert_eq!(safe_url(bad), None, "{bad}");
        }
        // a link to something else keeps its text but isn't a link
        let blocks = parse("[click](file:///Applications/Calculator.app)");
        assert_eq!(blocks[0].markdown, "click");
    }
}
