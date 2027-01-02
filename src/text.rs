//! Path-shaped mentions in comments, doc comments, string literals and Markdown.

use pulldown_cmark::{
    BrokenLink, CodeBlockKind, CowStr, Event, LinkType, Options, Parser, Tag, TagEnd,
};
use ra_ap_rustc_lexer::{
    DocStyle, FrontmatterAllowed, LiteralKind, TokenKind, is_id_continue, is_id_start, is_ident,
};

use crate::manifest::is_dependency_table;
use crate::removal::{self, Segment};
use crate::{Context, HashMap, HashSet, Kind, Source};

#[derive(Debug)]
pub(crate) struct MarkdownError;

/// What a mention names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Named {
    /// An item path, in [`Spelled::segments`].
    Path,
    /// A crate by package or dependency name.
    Crate(String),
    /// A feature, of `package` when the mention says which.
    Feature {
        package: Option<String>,
        name: String,
    },
    /// A binary target.
    Binary(String),
    /// An example target.
    Example(String),
    /// A name written alone, an identifier or a hyphenated word.
    Name {
        word: String,
        /// Whether the word sits in a data example, where only serialized spellings count.
        data: bool,
    },
}

/// A path or manifest name spelled in text, before resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Spelled {
    /// Byte offset of the first character in the file.
    pub(crate) start: usize,
    /// Byte offset one past the last character in the file.
    pub(crate) end: usize,
    pub(crate) named: Named,
    /// The segments of a path without generic arguments or `r#`, empty for other names.
    pub(crate) segments: Vec<String>,
    /// Whether the path starts with `::`.
    pub(crate) leading_colon: bool,
    /// Whether a link names a field by its `field@` prefix or `#structfield.` anchor, as one
    /// must where a method shares the path.
    pub(crate) field: bool,
    /// For a rustdoc page link, where its item starts and which release it documents.
    pub(crate) url: Option<PageUrl>,
    pub(crate) context: Context,
}

/// The parts of a rustdoc page URL that are not path segments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PageUrl {
    /// The index of the first segment naming the item rather than a directory of the URL.
    pub(crate) item: usize,
    /// Whether the URL documents one published release, so its item belongs to that release
    /// rather than to the current tree.
    pub(crate) pinned: bool,
}

impl Spelled {
    fn name(start: usize, end: usize, named: Named, context: Context) -> Self {
        Self {
            start,
            end,
            named,
            segments: Vec::new(),
            leading_colon: false,
            field: false,
            url: None,
            context,
        }
    }
}

/// rustdoc page names of items with their own page, before the `.Name.html` part.
const PAGE_KINDS: [&str; 15] = [
    "struct",
    "union",
    "enum",
    "fn",
    "type",
    "static",
    "trait",
    "macro",
    "primitive",
    "constant",
    "foreigntype",
    "keyword",
    "attr",
    "derive",
    "traitalias",
];

/// rustdoc anchor names of members shown on their parent's page.
const MEMBER_KINDS: [&str; 6] = [
    "method",
    "tymethod",
    "structfield",
    "variant",
    "associatedconstant",
    "associatedtype",
];

/// Rust's strict and reserved keywords, which as plain identifier tokens name no item.
pub(crate) const KEYWORDS: [&str; 52] = [
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "Self", "static", "struct", "super", "trait", "true", "try", "type",
    "typeof", "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// Mentions and suppression markers located in one source file.
#[derive(Default)]
pub(crate) struct Read {
    pub(crate) mentions: Vec<Spelled>,
    pub(crate) markers: Vec<MarkerName>,
    /// The ascending offsets where sections of the file start, at each comment, doc comment
    /// and string literal of Rust and at each heading of Markdown, a doc comment's included.
    pub(crate) sections: Vec<usize>,
    /// Where each code span and uncompiled code block of its text starts and ends.
    pub(crate) code: Vec<(usize, usize)>,
    /// Where each piece of running text of its comments, doc comments and Markdown starts and
    /// ends, code blocks left out.
    pub(crate) prose: Vec<(usize, usize)>,
}

/// Every mention in a Rust source file's comments, documentation and strings.
pub(crate) fn rust(source: &str, scan_commented_code: bool) -> Result<Read, MarkdownError> {
    let skip = ra_ap_rustc_lexer::strip_shebang(source).unwrap_or(0);
    let mut tokens = Vec::new();
    let mut read = Read::default();
    let mut offset = skip;
    for token in ra_ap_rustc_lexer::tokenize(&source[skip..], FrontmatterAllowed::Yes) {
        let len = usize::try_from(token.len).expect("token lengths fit in usize");
        if matches!(
            token.kind,
            TokenKind::LineComment { .. }
                | TokenKind::BlockComment {
                    doc_style: Some(_),
                    ..
                }
        ) {
            marker_names(&source[offset..offset + len], offset, &mut read.markers);
        }
        tokens.push((offset, len, token.kind));
        offset += len;
    }

    let mut attribute = Attribute::default();
    let mut i = 0;
    while i < tokens.len() {
        let (offset, len, kind) = tokens[i];
        let doc = match kind {
            TokenKind::Pound if !attribute.inside() => doc_attribute(source, &tokens, i)
                .filter(|(_, _, docs)| !docs.is_empty())
                .map(|(style, _, _)| style),
            TokenKind::LineComment { doc_style } => doc_style,
            _ => None,
        };
        if let Some(style) = doc {
            read.sections.push(offset);
            i = doc_run(source, &tokens, i, style, scan_commented_code, &mut read)?;
        } else {
            attribute.step(kind);
            let text = &source[offset..offset + len];
            match kind {
                TokenKind::BlockComment {
                    doc_style: Some(_),
                    terminated: true,
                } => {
                    read.sections.push(offset);
                    let doc = Doc::from_block(source, offset, len);
                    markdown(
                        &doc.text,
                        |at| doc.file_offset(at),
                        Source::DocComment,
                        &mut read,
                    )?;
                }
                TokenKind::LineComment { doc_style: None } => {
                    read.sections.push(offset);
                    i = comment_run(source, &tokens, i, scan_commented_code, &mut read);
                }
                TokenKind::BlockComment { .. } => {
                    read.sections.push(offset);
                    let body = text.strip_prefix("/*").unwrap_or(text);
                    let body = body.strip_suffix("*/").unwrap_or(body);
                    if scan_commented_code || !is_code(body) {
                        scan_prose(text, offset, comment(), &mut read.mentions);
                        code_spans(text, offset, &mut read.code);
                        read.prose.push((offset, offset + len));
                    }
                }
                TokenKind::Literal {
                    kind:
                        LiteralKind::Str { .. }
                        | LiteralKind::ByteStr { .. }
                        | LiteralKind::CStr { .. }
                        | LiteralKind::RawStr { .. }
                        | LiteralKind::RawByteStr { .. }
                        | LiteralKind::RawCStr { .. },
                    ..
                } => {
                    read.sections.push(offset);
                    string_literal(text, offset, attribute.inside(), &mut read.mentions);
                }
                _ => {}
            }
        }
        i += 1;
    }
    read.sections.sort_unstable();
    Ok(read)
}

/// Mentions in the string literal `text` at `offset`, read as an attribute argument when
/// `in_attribute`.
fn string_literal(text: &str, offset: usize, in_attribute: bool, out: &mut Vec<Spelled>) {
    let context = Context {
        source: Source::StringLiteral,
        kind: Kind::Text,
    };
    if in_attribute {
        spelled(text, offset, context, out);
    } else if let Some(span) = identifier_body(text) {
        out.push(name(text, offset, span, true, context));
    } else {
        scan_prose(text, offset, context, out);
    }
}

fn comment_run(
    source: &str,
    tokens: &[(usize, usize, TokenKind)],
    start: usize,
    scan_commented_code: bool,
    read: &mut Read,
) -> usize {
    let (offset, len, _) = tokens[start];
    let mut lines = vec![(offset, len)];
    let mut last = start;
    while let (Some(&(gap, gap_len, TokenKind::Whitespace)), Some(&(o, l, next))) =
        (tokens.get(last + 1), tokens.get(last + 2))
        && next == (TokenKind::LineComment { doc_style: None })
        && source[gap..gap + gap_len].matches('\n').count() == 1
    {
        lines.push((o, l));
        last += 2;
    }
    plain_run(source, &lines, scan_commented_code, read);
    last
}

/// Scans the consecutive `//` comment `lines` of `source` as comments, unless together they are
/// commented-out code and `scan_commented_code` is off.
fn plain_run(source: &str, lines: &[(usize, usize)], scan_commented_code: bool, read: &mut Read) {
    let body: Vec<&str> = lines.iter().map(|&(o, l)| &source[o + 2..o + l]).collect();
    if scan_commented_code || !is_code(&body.join("\n")) {
        let out = &mut read.mentions;
        let from = out.len();
        for &(o, l) in lines {
            scan(&source[o..o + l], o, comment(), out);
        }
        let (first, (o, l)) = (lines[0].0, lines[lines.len() - 1]);
        let text = &source[first..o + l];
        removal::drop_records(text, first, &[Segment::Text(0..text.len())], out, from);
        comment_examples(source, lines, out);
        code_spans(text, first, &mut read.code);
        read.prose.push((first, o + l));
    }
}

/// Adds to `out` where the code between two runs of as many backticks in the comment `text` at
/// `base` starts and ends.
fn code_spans(text: &str, base: usize, out: &mut Vec<(usize, usize)>) {
    let mut fences = text.split_inclusive(|c| c != '`').scan(0, |at, piece| {
        let ticks = piece.bytes().take_while(|&byte| byte == b'`').count();
        let start = *at;
        *at += piece.len();
        Some((start, ticks))
    });
    while let Some((start, ticks)) = fences.by_ref().find(|&(_, ticks)| ticks > 0) {
        let mut rest = fences.clone();
        if let Some((end, _)) = rest.find(|&(_, closing)| closing == ticks) {
            out.push((base + start + ticks, base + end));
            fences = rest;
        }
    }
}

/// Mentions in running `text` at `base`, as [`scan`] finds them, apart from those whose clause
/// states their removal.
fn scan_prose(text: &str, base: usize, context: Context, out: &mut Vec<Spelled>) {
    let from = out.len();
    scan(text, base, context, out);
    removal::drop_records(text, base, &[Segment::Text(0..text.len())], out, from);
}

/// The identifier span of a string literal body, excluding its quotes.
fn identifier_body(text: &str) -> Option<(usize, usize)> {
    let (open, close) = (text.find('"')?, text.rfind('"')?);
    let body = text.get(open + 1..close)?;
    let (_, after) = ident(body, 0)?;
    (after == body.len()).then_some((open + 1, close))
}

/// Reads the doc comment of `style` starting at token `start`, a doc comment line or a doc
/// attribute, across whitespace, plain comments and attributes of the same style, the strings
/// of `doc = "…"` arguments counting as doc lines, and returns its last token. Plain comments
/// inside it are scanned as comments.
fn doc_run(
    source: &str,
    tokens: &[(usize, usize, TokenKind)],
    start: usize,
    style: DocStyle,
    scan_commented_code: bool,
    read: &mut Read,
) -> Result<usize, MarkdownError> {
    const PREFIX: usize = 3;
    let mut lines: Vec<(usize, &str)> = Vec::new();
    let mut plain = Vec::new();
    let mut pending = Vec::new();
    let mut last = start;
    let mut j = start;
    while j < tokens.len() {
        let (o, l, kind) = tokens[j];
        match kind {
            TokenKind::Whitespace => {}
            TokenKind::LineComment { doc_style: Some(s) } if s == style => {
                lines.push((o + PREFIX, &source[o + PREFIX..o + l]));
                plain.append(&mut pending);
                last = j;
            }
            TokenKind::LineComment { doc_style: None } => pending.push((o, l)),
            TokenKind::Pound => {
                let Some((_, end, docs)) =
                    doc_attribute(source, tokens, j).filter(|attribute| attribute.0 == style)
                else {
                    break;
                };
                for &k in &docs {
                    let (at, len, _) = tokens[k];
                    let literal = &source[at..at + len];
                    if let (Some(open), Some(close)) = (literal.find('"'), literal.rfind('"')) {
                        let mut line_at = at + open + 1;
                        for line in literal[open + 1..close].split('\n') {
                            lines.push((line_at, line));
                            line_at += line.len() + 1;
                        }
                    }
                }
                if !docs.is_empty() {
                    plain.append(&mut pending);
                    last = end;
                }
                j = end;
            }
            _ => break,
        }
        j += 1;
    }
    let doc = Doc::unindent(&lines);
    markdown(
        &doc.text,
        |at| doc.file_offset(at),
        Source::DocComment,
        read,
    )?;
    // Plain comments on consecutive lines form one run, as they do outside a doc comment.
    let consecutive = |&(o, l): &(usize, usize), &(next, _): &(usize, usize)| {
        let gap = &source[o + l..next];
        gap.trim().is_empty() && gap.matches('\n').count() == 1
    };
    for run in plain.chunk_by(consecutive) {
        plain_run(source, run, scan_commented_code, read);
    }
    Ok(last)
}

/// The style, closing bracket token and `doc = "…"` string literal tokens of the attribute whose
/// `#` is token `at`, `None` when no attribute opens there.
fn doc_attribute(
    source: &str,
    tokens: &[(usize, usize, TokenKind)],
    at: usize,
) -> Option<(DocStyle, usize, Vec<usize>)> {
    let solid = |from: usize| (from..tokens.len()).find(|&k| tokens[k].2 != TokenKind::Whitespace);
    let before = |k: usize| (0..k).rev().find(|&p| tokens[p].2 != TokenKind::Whitespace);
    let mut open = solid(at + 1)?;
    let style = if tokens[open].2 == TokenKind::Bang {
        open = solid(open + 1)?;
        DocStyle::Inner
    } else {
        DocStyle::Outer
    };
    if tokens[open].2 != TokenKind::OpenBracket {
        return None;
    }
    let mut depth = 0usize;
    let mut docs = Vec::new();
    for (k, &(_, _, kind)) in tokens.iter().enumerate().skip(open) {
        match kind {
            TokenKind::OpenBracket | TokenKind::OpenParen | TokenKind::OpenBrace => depth += 1,
            TokenKind::CloseBracket | TokenKind::CloseParen | TokenKind::CloseBrace => {
                depth -= 1;
                if depth == 0 {
                    return Some((style, k, docs));
                }
            }
            TokenKind::Literal {
                kind: LiteralKind::Str { .. } | LiteralKind::RawStr { .. },
                ..
            } => {
                let key = before(k)
                    .filter(|&p| tokens[p].2 == TokenKind::Eq)
                    .and_then(before);
                if key.is_some_and(|p| &source[tokens[p].0..tokens[p].0 + tokens[p].1] == "doc") {
                    docs.push(k);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether comment `body` is Rust code, items or the statements of a block, rather than prose.
fn is_code(body: &str) -> bool {
    if let Ok(file) = syn::parse_str::<syn::File>(body) {
        return !file.items.is_empty();
    }
    syn::parse_str::<syn::Block>(&format!("{{{body}\n}}"))
        .is_ok_and(|block| !block.stmts.is_empty())
}

/// Whether the tokens read so far sit inside an attribute, `#[...]` or `#![...]`.
#[derive(Default)]
struct Attribute {
    /// The brackets open inside the attribute.
    depth: usize,
    /// Whether a `#` that may open an attribute was just read.
    pound: bool,
}

impl Attribute {
    fn step(&mut self, kind: TokenKind) {
        match kind {
            TokenKind::Pound => self.pound = true,
            TokenKind::Bang | TokenKind::Whitespace => {}
            TokenKind::OpenBracket => {
                if self.pound || self.depth > 0 {
                    self.depth += 1;
                }
                self.pound = false;
            }
            TokenKind::CloseBracket => {
                self.depth = self.depth.saturating_sub(1);
                self.pound = false;
            }
            _ => self.pound = false,
        }
    }

    fn inside(&self) -> bool {
        self.depth > 0
    }
}

/// Every mention in a Markdown file.
pub(crate) fn markdown_file(source: &str) -> Result<Read, MarkdownError> {
    let mut read = Read::default();
    read.markers = markdown(source, |at| at, Source::Markdown, &mut read)?;
    Ok(read)
}

fn comment() -> Context {
    Context {
        source: Source::Comment,
        kind: Kind::Text,
    }
}

/// A doc comment's Markdown with the file offset of each of its lines.
struct Doc {
    text: String,
    /// `(offset in text, offset in file)` of each line start.
    lines: Vec<(usize, usize)>,
}

impl Doc {
    /// The Markdown of a `/** */` or `/*! */` comment at `offset`, dropping leading `*` decoration.
    fn from_block(source: &str, offset: usize, len: usize) -> Self {
        const OPEN: usize = 3;
        const CLOSE: usize = 2;
        let body_start = offset + OPEN;
        let body = &source[body_start..offset + len - CLOSE];
        let mut lines = Vec::new();
        let mut start = body_start;
        for line in body.split('\n') {
            lines.push((start, line));
            start += line.len() + 1;
        }
        let decorated = lines
            .iter()
            .skip(1)
            .filter(|(_, line)| !line.trim().is_empty())
            .all(|(_, line)| line.trim_start().starts_with('*'));
        if decorated {
            for (start, line) in lines.iter_mut().skip(1) {
                let trimmed = line.trim_start();
                if let Some(rest) = trimmed.strip_prefix('*') {
                    *start += line.len() - rest.len();
                    *line = rest;
                }
            }
        }
        Self::unindent(&lines)
    }

    /// Joins `lines` after removing their common leading whitespace, as rustdoc does.
    fn unindent(lines: &[(usize, &str)]) -> Self {
        let indent = lines
            .iter()
            .filter(|(_, line)| !line.trim().is_empty())
            .map(|(_, line)| line.len() - line.trim_start_matches([' ', '\t']).len())
            .min()
            .unwrap_or(0);
        let mut text = String::new();
        let mut map = Vec::with_capacity(lines.len());
        for (start, line) in lines {
            let cut = indent.min(line.len() - line.trim_start_matches([' ', '\t']).len());
            map.push((text.len(), start + cut));
            text.push_str(&line[cut..]);
            text.push('\n');
        }
        Self { text, lines: map }
    }

    fn file_offset(&self, at: usize) -> usize {
        let line = self.lines.partition_point(|&(start, _)| start <= at) - 1;
        let (doc_start, file_start) = self.lines[line];
        file_start + (at - doc_start)
    }
}

/// Keeps an undefined link label as its destination, so intra-doc links reach the event stream.
#[expect(
    clippy::unnecessary_wraps,
    reason = "pulldown-cmark's broken link callback returns an Option"
)]
fn keep_label(link: BrokenLink<'_>) -> Option<(CowStr<'_>, CowStr<'_>)> {
    Some((link.reference, CowStr::Borrowed("")))
}

/// Text the Markdown reader fails on in unit tests, standing in for a parser panic.
#[cfg(test)]
pub(crate) const FAILING_MARKDOWN: &str = "refquiem-test-reader-failure";

/// Adds to `read` what Markdown `text` holds, its offsets turned into file offsets by `map`,
/// apart from its markers, which it returns.
fn markdown(
    text: &str,
    map: impl Fn(usize) -> usize,
    source: Source,
    read: &mut Read,
) -> Result<Vec<MarkerName>, MarkdownError> {
    let mut found = std::panic::catch_unwind(|| {
        #[cfg(test)]
        assert!(
            !text.contains(FAILING_MARKDOWN),
            "the test Markdown reader fails"
        );
        markdown_mentions(text, source)
    })
    .map_err(|_| MarkdownError)?;
    for mut path in found.mentions {
        path.start = map(path.start);
        path.end = map(path.end);
        read.mentions.push(path);
    }
    read.sections.extend(found.sections.into_iter().map(&map));
    let code = found.code.into_iter();
    read.code
        .extend(code.map(|(start, end)| (map(start), map(end))));
    let prose = found.prose.into_iter();
    read.prose
        .extend(prose.map(|(start, end)| (map(start), map(end))));
    for marker in &mut found.markers {
        marker.start = map(marker.start);
    }
    Ok(found.markers)
}

/// Mentions in Markdown `text`, at offsets into `text`.
fn markdown_mentions(text: &str, source: Source) -> Read {
    let in_context = |kind| Context { source, kind };
    let mut events =
        Parser::new_with_broken_link_callback(text, Options::empty(), Some(keep_label))
            .into_offset_iter();
    let mut block: Option<Block> = None;
    let mut in_label_link = false;
    let mut found = Vec::new();
    let mut markers = Vec::new();
    let mut sections = Vec::new();
    let mut code = Vec::new();
    let mut declared = HashSet::new();
    let mut segments = Vec::new();
    for (event, range) in events.by_ref() {
        running_text(&mut segments, &event, range.clone(), block.is_some());
        match event {
            Event::Start(Tag::CodeBlock(kind)) => block = Some(Block::new(&kind, source)),
            Event::Start(Tag::Heading { .. }) => sections.push(range.start),
            Event::End(TagEnd::CodeBlock) => {
                if let Some(block) = block.take() {
                    declared.extend(block.finish(text, source, &mut found));
                }
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                ..
            }) => {
                in_label_link = link_start(
                    &text[range.clone()],
                    range.start,
                    link_type,
                    &dest_url,
                    in_context(Kind::Link),
                    &mut found,
                );
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                let raw = &text[range.clone()];
                destination(
                    raw,
                    range.start,
                    &dest_url,
                    in_context(Kind::Link),
                    &mut found,
                );
            }
            Event::End(TagEnd::Link) => in_label_link = false,
            Event::Code(_) => {
                let raw = &text[range.clone()];
                let inner = raw.trim_start_matches('`');
                let at = range.start + raw.len() - inner.len();
                let inner = inner.trim_end_matches('`');
                code.push((at, at + inner.len()));
                if !in_label_link {
                    scan(inner, at, in_context(Kind::CodeSpan), &mut found);
                }
            }
            // Label and autolink text repeats its link at the same offset, which grouping drops.
            Event::Text(_) => {
                let kind = match &mut block {
                    Some(block) => {
                        block.read(range.clone(), &mut code);
                        Kind::CodeBlock {
                            compiled: block.compiled,
                        }
                    }
                    None => Kind::Text,
                };
                scan(
                    &text[range.clone()],
                    range.start,
                    in_context(kind),
                    &mut found,
                );
            }
            Event::Html(_) | Event::InlineHtml(_) if source == Source::Markdown => {
                for (relative, _) in text[range.clone()].match_indices("<!--") {
                    let open = range.start + relative;
                    let close = text[open..].find("-->").map_or(text.len(), |at| open + at);
                    marker_names(&text[open..close], open, &mut markers);
                }
            }
            _ => {}
        }
    }
    for (_, def) in events.reference_definitions().iter() {
        let (raw, start) = (&text[def.span.clone()], def.span.start);
        destination(raw, start, &def.dest, in_context(Kind::Link), &mut found);
    }
    removal::drop_records(text, 0, &segments, &mut found, 0);
    // A name an example of the same doc comment declares is that example's, in prose too.
    found.retain(|spelled| {
        let prose = matches!(spelled.context.kind, Kind::Text | Kind::CodeSpan);
        !(prose && matches!(&spelled.named, Named::Name { word, .. } if declared.contains(word.as_str())))
    });
    Read {
        mentions: found,
        markers,
        sections,
        code,
        prose: prose(&segments),
    }
}

/// Where each piece of running text of `segments` starts and ends.
fn prose(segments: &[Segment]) -> Vec<(usize, usize)> {
    segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Text(range) => Some((range.start, range.end)),
            Segment::Code(_) | Segment::Stop => None,
        })
        .collect()
}

/// Adds what `event` at `range` contributes to the running text `segments`. Text inside a code
/// block is none of it, and a block boundary ends every clause.
fn running_text(
    segments: &mut Vec<Segment>,
    event: &Event<'_>,
    range: std::ops::Range<usize>,
    in_code_block: bool,
) {
    match event {
        Event::Text(_) if in_code_block => {}
        Event::Text(_) => match segments.last_mut() {
            Some(Segment::Text(last)) if last.end == range.start => last.end = range.end,
            _ => segments.push(Segment::Text(range)),
        },
        Event::Code(_) => segments.push(Segment::Code(range)),
        Event::Start(
            Tag::Emphasis
            | Tag::Strong
            | Tag::Strikethrough
            | Tag::Superscript
            | Tag::Subscript
            | Tag::Link { .. }
            | Tag::Image { .. },
        )
        | Event::End(
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::Link
            | TagEnd::Image,
        ) => {}
        Event::Start(_) | Event::End(_) | Event::Html(_) | Event::Rule | Event::DisplayMath(_) => {
            segments.push(Segment::Stop);
        }
        _ => {}
    }
}

/// Fence languages of data formats whose keys and values serde may spell.
const DATA_FORMATS: [&str; 5] = ["json", "yaml", "yml", "toml", "ron"];

/// A code block being read.
struct Block {
    compiled: bool,
    /// Whether the fence names `toml`, whose dependency tables count.
    toml: bool,
    /// Whether the fence names one of [`DATA_FORMATS`].
    data: bool,
    /// The offsets of the block's text in the Markdown.
    span: Option<(usize, usize)>,
}

impl Block {
    fn new(kind: &CodeBlockKind<'_>, source: Source) -> Self {
        let language = match kind {
            CodeBlockKind::Fenced(info) => info.split([',', ' ']).next().unwrap_or_default(),
            CodeBlockKind::Indented => "",
        };
        Self {
            compiled: compiled(kind, source),
            toml: language == "toml",
            data: DATA_FORMATS.contains(&language),
            span: None,
        }
    }

    /// Extends the block by the text at `range`, adding it to `code` unless rustdoc compiles it.
    fn read(&mut self, range: std::ops::Range<usize>, code: &mut Vec<(usize, usize)>) {
        if !self.compiled {
            code.push((range.start, range.end));
        }
        let start = self.span.map_or(range.start, |(start, _)| start);
        self.span = Some((start, range.end));
    }

    /// Records the dependency tables, serialized spellings and code identifiers of a finished
    /// block in Markdown `text` from `source`, and returns the names a compiled block binds.
    fn finish(self, text: &str, source: Source, out: &mut Vec<Spelled>) -> Vec<String> {
        let Some((start, end)) = self.span else {
            return Vec::new();
        };
        let block = &text[start..end];
        let kind = Kind::CodeBlock {
            compiled: self.compiled,
        };
        let context = Context { source, kind };
        if self.toml {
            toml(block, start, context, out);
        }
        if self.data {
            for (from, to) in runs(block, true) {
                if !block[from..].starts_with(|c: char| c.is_ascii_digit()) {
                    out.push(name(block, start, (from, to), true, context));
                }
            }
        }
        if self.compiled {
            code_names(block, start, context, out)
        } else {
            Vec::new()
        }
    }
}

/// The non-trivia tokens of `code` as `(start, end, kind)`.
fn code_tokens(code: &str) -> Vec<(usize, usize, TokenKind)> {
    let mut tokens = Vec::new();
    let mut offset = 0;
    for token in ra_ap_rustc_lexer::tokenize(code, FrontmatterAllowed::No) {
        let len = usize::try_from(token.len).expect("token lengths fit in usize");
        let trivia = matches!(
            token.kind,
            TokenKind::Whitespace | TokenKind::LineComment { .. } | TokenKind::BlockComment { .. }
        );
        if !trivia {
            tokens.push((offset, offset + len, token.kind));
        }
        offset += len;
    }
    tokens
}

/// The non-trivia tokens of one compiled code block and the code they span.
#[derive(Clone, Copy)]
struct Tokens<'c> {
    code: &'c str,
    tokens: &'c [(usize, usize, TokenKind)],
}

impl<'c> Tokens<'c> {
    /// The kind of token `i`, `None` past the end.
    fn kind(self, i: usize) -> Option<TokenKind> {
        self.tokens.get(i).map(|token| token.2)
    }

    /// The text of token `i`, which its callers bound to the token range.
    fn text(self, i: usize) -> &'c str {
        &self.code[self.tokens[i].0..self.tokens[i].1]
    }

    /// Whether token `i` is a `:`.
    fn colon(self, i: usize) -> bool {
        self.kind(i) == Some(TokenKind::Colon)
    }

    /// Whether token `i` opens brackets, parentheses or braces.
    fn opens(self, i: usize) -> bool {
        matches!(
            self.kind(i),
            Some(TokenKind::OpenParen | TokenKind::OpenBracket | TokenKind::OpenBrace)
        )
    }

    /// Whether token `i` closes brackets, parentheses or braces.
    fn closes(self, i: usize) -> bool {
        matches!(
            self.kind(i),
            Some(TokenKind::CloseParen | TokenKind::CloseBracket | TokenKind::CloseBrace)
        )
    }

    /// Whether token `a` ends where token `b` begins.
    fn touches(self, a: usize, b: usize) -> bool {
        self.tokens[a].1 == self.tokens[b].0
    }

    /// Whether token `i` is a segment of a path, next to a `::`.
    fn path_segment(self, i: usize) -> bool {
        (self.colon(i + 1) && self.colon(i + 2))
            || (i >= 2 && self.colon(i - 1) && self.colon(i - 2))
    }

    /// Whether the `=` at token `i` starts a `=>`.
    fn fat_arrow(self, i: usize) -> bool {
        self.tokens
            .get(i + 1)
            .is_some_and(|next| next.2 == TokenKind::Gt && self.tokens[i].1 == next.0)
    }
}

/// Drops the mentions of `out` that a fenced Rust example inside the `//` comment `lines` of
/// `source` names by one of its own names, the way a compiled doc example's own names are none.
fn comment_examples(source: &str, lines: &[(usize, usize)], out: &mut Vec<Spelled>) {
    // The first line of a Rust example with its code so far, or `None` inside another fence.
    let mut fence: Option<Option<(usize, String)>> = None;
    for &(o, l) in lines {
        let body = &source[o + 2..o + l];
        let body = body.strip_prefix(' ').unwrap_or(body);
        if let Some(info) = body.trim_start().strip_prefix("```") {
            fence = match fence.take() {
                None => Some(rust_fence(info).then(|| (o, String::new()))),
                Some(Some((start, code))) => {
                    let tokens = code_tokens(&code);
                    let bound = bindings(Tokens {
                        code: &code,
                        tokens: &tokens,
                    });
                    out.retain(|spelled| {
                        !((start..o).contains(&spelled.start) && names_bound(spelled, &bound))
                    });
                    None
                }
                Some(None) => None,
            };
        } else if let Some(Some((_, code))) = &mut fence {
            code.push_str(body);
            code.push('\n');
        }
    }
}

/// Whether `spelled` is a bare name in `bound` or a path starting at one.
fn names_bound(spelled: &Spelled, bound: &HashSet<&str>) -> bool {
    match &spelled.named {
        Named::Path => path_bound(spelled, bound),
        Named::Name { word, .. } => bound.contains(word.as_str()),
        _ => false,
    }
}

/// Whether `spelled` is a path that starts at a bare name in `bound`.
fn path_bound(spelled: &Spelled, bound: &HashSet<&str>) -> bool {
    spelled.named == Named::Path
        && !spelled.leading_colon
        && spelled
            .segments
            .first()
            .is_some_and(|first| bound.contains(first.as_str()))
}

/// The identifier tokens of compiled `code` at `base`, outside its paths and attribute arguments
/// and other than the names it binds itself, whose paths starting at such a name are dropped
/// from `out`. Its mentions are then read through its own imports. Returns the names it binds.
fn code_names(code: &str, base: usize, context: Context, out: &mut Vec<Spelled>) -> Vec<String> {
    let tokens = code_tokens(code);
    let block = Tokens {
        code,
        tokens: &tokens,
    };
    let bound = bindings(block);
    // The block is finished, so only its own and earlier mentions are in `out` yet.
    out.retain(|spelled| !(path_bound(spelled, &bound) && base <= spelled.start));
    let arguments = attribute_arguments(block);
    let taken: Vec<(usize, usize)> = paths(code, 0, context)
        .iter()
        .map(|path| (path.start, path.end))
        .collect();
    for (&(start, end, kind), argument) in tokens.iter().zip(arguments) {
        let span = match kind {
            TokenKind::Ident if !KEYWORDS.contains(&&code[start..end]) => (start, end),
            TokenKind::RawIdent => (start + 2, end),
            _ => continue,
        };
        let free = taken.iter().all(|&(s, e)| span.1 <= s || e <= span.0);
        if free && !argument && !bound.contains(&code[span.0..span.1]) {
            out.push(name(code, base, span, false, context));
        }
    }
    let imports = imports(block);
    if !imports.is_empty() {
        for spelled in out.iter_mut().filter(|spelled| base <= spelled.start) {
            read_through(spelled, &imports);
        }
    }
    bound.into_iter().map(str::to_owned).collect()
}

/// The names the `use` declarations of compiled `block` bring into scope, each with the path
/// it imports, read through the block's earlier imports. Globs bring no name.
fn imports(block: Tokens<'_>) -> HashMap<String, Vec<String>> {
    let mut imports = HashMap::new();
    for (i, &(start, _, kind)) in block.tokens.iter().enumerate() {
        if kind != TokenKind::Ident || block.text(i) != "use" {
            continue;
        }
        let end = block.tokens[i..]
            .iter()
            .find(|token| token.2 == TokenKind::Semi)
            .map_or(block.code.len(), |token| token.1);
        if let Ok(item) = syn::parse_str::<syn::ItemUse>(&block.code[start..end]) {
            use_tree(&item.tree, &mut Vec::new(), &mut imports);
        }
    }
    imports
}

/// Adds the names `tree`, under the path `prefix`, brings into scope to `imports`.
fn use_tree(
    tree: &syn::UseTree,
    prefix: &mut Vec<String>,
    imports: &mut HashMap<String, Vec<String>>,
) {
    use syn::ext::IdentExt;
    let (ident, alias) = match tree {
        syn::UseTree::Path(path) => {
            prefix.push(path.ident.unraw().to_string());
            use_tree(&path.tree, prefix, imports);
            prefix.pop();
            return;
        }
        syn::UseTree::Group(group) => {
            for tree in &group.items {
                use_tree(tree, prefix, imports);
            }
            return;
        }
        syn::UseTree::Glob(_) => return,
        syn::UseTree::Name(name) => (name.ident.unraw().to_string(), None),
        syn::UseTree::Rename(rename) => (
            rename.ident.unraw().to_string(),
            Some(rename.rename.unraw().to_string()),
        ),
    };
    let mut source = match prefix.first().and_then(|first| imports.get(first)) {
        Some(imported) => imported.iter().chain(&prefix[1..]).cloned().collect(),
        None => prefix.clone(),
    };
    if ident != "self" {
        source.push(ident);
    }
    let name = alias.or_else(|| source.last().cloned());
    if let Some(name) = name.filter(|name| name != "_" && source.len() >= 2) {
        imports.insert(name, source);
    }
}

/// Reads `spelled`, a bare name or a path starting at one, as the path the import of that name
/// in `imports` spells.
fn read_through(spelled: &mut Spelled, imports: &HashMap<String, Vec<String>>) {
    let first = match &spelled.named {
        Named::Path if !spelled.leading_colon => spelled.segments.first(),
        Named::Name { word, data: false } => Some(word),
        _ => None,
    };
    let Some(source) = first.and_then(|first| imports.get(first)) else {
        return;
    };
    if spelled.named == Named::Path {
        spelled.segments.splice(..1, source.iter().cloned());
    } else {
        spelled.named = Named::Path;
        spelled.segments.clone_from(source);
    }
}

/// Which of `block`'s tokens sit inside the arguments of an attribute, where words name the
/// attribute's options rather than items, the list of a `derive(…)` excepted.
fn attribute_arguments(block: Tokens<'_>) -> Vec<bool> {
    let mut inside = vec![false; block.tokens.len()];
    let mut i = 0;
    while let Some(token) = block.kind(i) {
        let open = if block.kind(i + 1) == Some(TokenKind::Bang) {
            i + 2
        } else {
            i + 1
        };
        if token != TokenKind::Pound || block.kind(open) != Some(TokenKind::OpenBracket) {
            i += 1;
            continue;
        }
        let mut depth = 0usize;
        let mut derive = None;
        i = open;
        while let Some(token) = block.kind(i) {
            if block.opens(i) {
                depth += 1;
            } else if block.closes(i) {
                depth -= 1;
                if derive == Some(depth) {
                    derive = None;
                }
                if depth == 0 {
                    break;
                }
            } else if token == TokenKind::Ident
                && block.text(i) == "derive"
                && block.kind(i + 1) == Some(TokenKind::OpenParen)
            {
                derive = Some(depth);
            } else if depth >= 2 && derive.is_none() {
                inside[i] = true;
            }
            i += 1;
        }
    }
    inside
}

/// The lowercase names of `let` and `for` patterns and of closure and declared `fn` parameters
/// in `block`'s code, and every name and generic parameter its item declarations introduce.
fn bindings(block: Tokens<'_>) -> HashSet<&str> {
    // A `:` of a `::` ends no pattern, and a pattern's tokens never sit at index 0.
    let joined = |a: usize, b: usize| block.colon(a) && block.colon(b) && block.touches(a, b);
    let in_path = |i: usize| joined(i, i + 1) || joined(i - 1, i);
    // The `for` of an impl header, after its trait, or of a `for<'a>` bound opens no loop.
    let opens_loop = |i: usize| {
        let after_type = i > 0
            && matches!(
                block.kind(i - 1),
                Some(TokenKind::Ident | TokenKind::RawIdent | TokenKind::Gt)
            );
        !after_type && block.kind(i + 1) != Some(TokenKind::Lt)
    };
    let mut bound = HashSet::new();
    let mut i = 0;
    while i < block.tokens.len() {
        let opens_closure = block.kind(i) == Some(TokenKind::Or)
            && (i == 0
                || matches!(
                    block.kind(i - 1),
                    Some(
                        TokenKind::OpenParen
                            | TokenKind::Comma
                            | TokenKind::Eq
                            | TokenKind::OpenBrace
                            | TokenKind::Semi
                    )
                )
                || block.text(i - 1) == "move");
        let pattern = match (block.kind(i), block.text(i)) {
            (Some(TokenKind::Ident), "let") => Pattern::Let,
            (Some(TokenKind::Ident), "for") if opens_loop(i) => Pattern::For,
            _ if opens_closure => Pattern::Closure,
            (Some(TokenKind::Ident), keyword) => {
                declaration(block, i, keyword, &mut bound);
                arms_and_keys(block, i, keyword, &mut bound);
                i += 1;
                continue;
            }
            _ => {
                i += 1;
                continue;
            }
        };
        let mut depth = 0usize;
        i += 1;
        while let Some(kind) = block.kind(i) {
            if block.opens(i) {
                depth += 1;
            } else if block.closes(i) {
                let Some(inner) = depth.checked_sub(1) else {
                    break;
                };
                depth = inner;
            } else if depth == 0 && !in_path(i) && pattern.ends(kind, block.text(i)) {
                break;
            } else if kind == TokenKind::Ident && binds(block.text(i)) && !block.path_segment(i) {
                bound.insert(block.text(i));
            }
            i += 1;
        }
        i += 1;
    }
    bound
}

/// Whether pattern identifier `name` binds a variable, as lowercase names do apart from `mut`
/// and `ref`.
fn binds(name: &str) -> bool {
    name.starts_with(|c: char| c.is_lowercase() || c == '_') && !matches!(name, "mut" | "ref")
}

/// Adds local item names, generic parameters and function parameters to `bound`.
fn declaration<'c>(block: Tokens<'c>, at: usize, keyword: &str, bound: &mut HashSet<&'c str>) {
    let mut i = at + 1;
    match keyword {
        "fn" | "struct" | "enum" | "union" | "trait" | "type" | "mod" | "const" | "impl" => {}
        "static" => {
            while block.kind(i) == Some(TokenKind::Ident) && matches!(block.text(i), "mut" | "ref")
            {
                i += 1;
            }
        }
        "macro_rules" if block.kind(i) == Some(TokenKind::Bang) => i += 1,
        _ => return,
    }
    if keyword != "impl" {
        match block.kind(i) {
            Some(TokenKind::Ident) => bound.insert(block.text(i)),
            Some(TokenKind::RawIdent) => bound.insert(&block.text(i)[2..]),
            _ => return,
        };
        i += 1;
    }
    if block.kind(i) == Some(TokenKind::Lt) {
        let mut depth = 0usize;
        let mut opens_parameter = true;
        while let Some(token) = block.kind(i) {
            match token {
                TokenKind::Lt => depth += 1,
                TokenKind::Gt
                    if block.kind(i - 1) == Some(TokenKind::Minus) && block.touches(i - 1, i) => {}
                TokenKind::Gt => depth -= 1,
                TokenKind::Comma => opens_parameter = true,
                TokenKind::Ident if depth == 1 && opens_parameter => {
                    if block.text(i) != "const" {
                        bound.insert(block.text(i));
                        opens_parameter = false;
                    }
                }
                _ => opens_parameter = false,
            }
            i += 1;
            if depth == 0 {
                break;
            }
        }
    }
    if matches!(keyword, "struct" | "union" | "enum") {
        members(block, i, keyword == "enum", bound);
        return;
    }
    if keyword != "fn" || block.kind(i) != Some(TokenKind::OpenParen) {
        return;
    }
    let mut depth = 0usize;
    let mut in_pattern = true;
    while let Some(token) = block.kind(i) {
        if block.opens(i) {
            depth += 1;
        } else if block.closes(i) {
            depth -= 1;
            if depth == 0 {
                return;
            }
        } else if token == TokenKind::Comma && depth == 1 {
            in_pattern = true;
        } else if token == TokenKind::Colon && depth == 1 {
            in_pattern = false;
        } else if token == TokenKind::Ident && in_pattern && binds(block.text(i)) {
            bound.insert(block.text(i));
        }
        i += 1;
    }
}

/// Adds the field names of the struct, union or enum whose declaration continues at token `at`
/// after its name and generics, and its variant names when `is_enum`.
fn members<'c>(block: Tokens<'c>, at: usize, is_enum: bool, bound: &mut HashSet<&'c str>) {
    // The body is the first brace outside brackets, unless a `;` ends a unit or tuple struct.
    let mut i = at;
    let mut depth = 0usize;
    loop {
        match block.kind(i) {
            Some(TokenKind::OpenBrace) if depth == 0 => break,
            Some(TokenKind::Semi) if depth == 0 => return,
            Some(TokenKind::OpenParen | TokenKind::OpenBracket) => depth += 1,
            Some(TokenKind::CloseParen | TokenKind::CloseBracket) => {
                depth = depth.saturating_sub(1);
            }
            None => return,
            _ => {}
        }
        i += 1;
    }
    while let Some(token) = block.kind(i) {
        if block.opens(i) {
            depth += 1;
        } else if block.closes(i) {
            depth -= 1;
            if depth == 0 {
                return;
            }
        } else if matches!(token, TokenKind::Ident | TokenKind::RawIdent) {
            let field = block.colon(i + 1) && !block.colon(i + 2);
            let variant = is_enum
                && depth == 1
                && matches!(
                    block.kind(i - 1),
                    Some(TokenKind::OpenBrace | TokenKind::Comma | TokenKind::CloseBracket)
                );
            if field || variant {
                let name = block.text(i);
                bound.insert(name.strip_prefix("r#").unwrap_or(name));
            }
        }
        i += 1;
    }
}

/// Adds the names bound by the `match` arms, `select!` branches or macro arguments that the
/// identifier `keyword` at token `at` opens.
fn arms_and_keys<'c>(block: Tokens<'c>, at: usize, keyword: &str, bound: &mut HashSet<&'c str>) {
    let opens = block.opens(at + 2);
    if block.kind(at + 1) == Some(TokenKind::Bang) && opens {
        macro_keys(block, at + 2, bound);
        if keyword == "select" {
            arms(block, at + 2, true, bound);
        }
        return;
    }
    if keyword != "match" {
        return;
    }
    let mut depth = 0usize;
    for (i, &(_, _, token)) in block.tokens.iter().enumerate().skip(at) {
        if token == TokenKind::OpenBrace && depth == 0 {
            return arms(block, i, false, bound);
        } else if block.opens(i) {
            depth += 1;
        } else if block.closes(i) {
            depth = depth.saturating_sub(1);
        }
    }
}

/// Adds the lowercase names the arm patterns opening after token `open` bind, those of a
/// `match` or, when `select`, the branch patterns of a `select!`. A pattern ends at its guard,
/// at a `select!` branch's `=` or at its `=>`.
fn arms<'c>(block: Tokens<'c>, open: usize, select: bool, bound: &mut HashSet<&'c str>) {
    let mut depth = 0usize;
    let mut in_pattern = true;
    // Whether the current arm's body is a block, whose closing brace ends the arm.
    let mut block_body = false;
    let mut i = open + 1;
    while let Some(token) = block.kind(i) {
        if block.opens(i) {
            depth += 1;
        } else if block.closes(i) {
            let Some(inner) = depth.checked_sub(1) else {
                return;
            };
            depth = inner;
            if depth == 0 && block_body {
                in_pattern = true;
                block_body = false;
            }
        } else if token == TokenKind::Eq && depth == 0 && block.fat_arrow(i) {
            in_pattern = false;
            block_body = block.kind(i + 2) == Some(TokenKind::OpenBrace);
        } else if token == TokenKind::Eq && depth == 0 && select {
            in_pattern = false;
        } else if token == TokenKind::Comma && depth == 0 {
            in_pattern = true;
        } else if token == TokenKind::Ident && block.text(i) == "if" {
            in_pattern = false;
        } else if token == TokenKind::Ident
            && in_pattern
            && binds(block.text(i))
            && !block.path_segment(i)
        {
            bound.insert(block.text(i));
        }
        i += 1;
    }
}

/// Adds each name the arguments of the macro invocation opening at token `open` give a single
/// `=` at their top level, such as `gone_key` in `info_span!("x", gone_key = "yes")`.
fn macro_keys<'c>(block: Tokens<'c>, open: usize, bound: &mut HashSet<&'c str>) {
    let single_eq = |i: usize| {
        block.kind(i) == Some(TokenKind::Eq)
            && !block.kind(i + 1).is_some_and(|next| {
                matches!(next, TokenKind::Eq | TokenKind::Gt) && block.touches(i, i + 1)
            })
    };
    let mut depth = 0usize;
    let mut i = open;
    while let Some(token) = block.kind(i) {
        if block.opens(i) {
            depth += 1;
        } else if block.closes(i) {
            depth -= 1;
            if depth == 0 {
                return;
            }
        } else if token == TokenKind::Ident
            && depth == 1
            && matches!(
                block.kind(i - 1),
                Some(
                    TokenKind::Comma
                        | TokenKind::OpenParen
                        | TokenKind::OpenBracket
                        | TokenKind::OpenBrace
                )
            )
            && single_eq(i + 1)
        {
            bound.insert(block.text(i));
        }
        i += 1;
    }
}

/// A binding pattern of compiled code, by the keyword or token that opens it.
#[derive(Clone, Copy)]
enum Pattern {
    Let,
    For,
    Closure,
}

impl Pattern {
    /// Whether the token of `kind` spelled `text`, outside any brackets, ends the pattern.
    fn ends(self, kind: TokenKind, text: &str) -> bool {
        match self {
            Self::Let => matches!(kind, TokenKind::Eq | TokenKind::Semi | TokenKind::Colon),
            Self::For => text == "in",
            Self::Closure => kind == TokenKind::Or,
        }
    }
}

/// Records what destination `dest`, last written in `raw` at `start`, names.
fn destination(raw: &str, start: usize, dest: &str, context: Context, found: &mut Vec<Spelled>) {
    if let Some(at) = raw.rfind(dest) {
        found.extend(link_path(dest, start + at, context));
    }
}

/// Records what the link spanning `raw` at `start` names. Returns whether the link's label must
/// not be scanned again, as for an intra-doc label recorded here or the label of a reference
/// definition, which names only what the definition does and the definitions pass records.
fn link_start(
    raw: &str,
    start: usize,
    link_type: LinkType,
    dest: &str,
    context: Context,
    found: &mut Vec<Spelled>,
) -> bool {
    match link_type {
        LinkType::ShortcutUnknown | LinkType::CollapsedUnknown => {
            let label_end = raw.find(']').unwrap_or(raw.len());
            let label = &raw[1.min(label_end)..label_end];
            let written = label.trim_matches('`');
            let at = start + 1 + label.find(written).unwrap_or(0);
            let path = link_path(written, at, context);
            let label_link = path.is_some();
            found.extend(path);
            label_link
        }
        LinkType::Inline | LinkType::ReferenceUnknown | LinkType::Autolink => {
            destination(raw, start, dest, context, found);
            false
        }
        LinkType::Shortcut | LinkType::Collapsed => true,
        _ => false,
    }
}

/// Paths, cargo flags, `cfg(feature)` predicates, URLs and bare names in plain `text` at `base`.
fn scan(text: &str, base: usize, context: Context, out: &mut Vec<Spelled>) {
    let taken = spelled(text, base, context, out);
    names(text, base, context, &taken, out);
}

/// Paths, cargo flags, `cfg(feature)` predicates and URLs in plain `text` at `base`. Returns the
/// ranges of `text` they cover, with every URL and, in a string literal, every `{...}` format
/// argument.
fn spelled(
    text: &str,
    base: usize,
    context: Context,
    out: &mut Vec<Spelled>,
) -> Vec<(usize, usize)> {
    let first = out.len();
    out.extend(paths(text, base, context));
    cargo_flags(text, base, context, out);
    cargo_add(text, base, context, out);
    cfg_features(text, base, context, out);
    bare_urls(text, base, context, out);
    let mut taken: Vec<(usize, usize)> = out[first..]
        .iter()
        .map(|spelled| (spelled.start - base, spelled.end - base))
        .collect();
    taken.extend(urls(text));
    if context.source == Source::StringLiteral {
        for (open, _) in text.match_indices('{') {
            if let Some(close) = text[open..].find('}') {
                taken.push((open, open + close + 1));
            }
        }
    }
    taken
}

/// Bare names in `text` at `base` outside the `taken` ranges of `text`. Those are the
/// code-shaped words of running text and a code span holding one identifier or hyphenated
/// word. Compiled code blocks yield theirs once whole, in [`Block::finish`].
fn names(
    text: &str,
    base: usize,
    context: Context,
    taken: &[(usize, usize)],
    out: &mut Vec<Spelled>,
) {
    let free = |(start, end): (usize, usize)| taken.iter().all(|&(s, e)| end <= s || e <= start);
    let named = |word: &str| word.contains('-') || word.starts_with(is_id_start);
    match context.kind {
        Kind::Text => {
            for span in runs(text, true) {
                let word = &text[span.0..span.1];
                if free(span) && code_shaped(word) && standalone(text, span.0, span.1) {
                    out.push(name(text, base, span, false, context));
                }
            }
        }
        Kind::CodeSpan => {
            let trimmed = text.trim_start();
            let whole = trimmed
                .trim_end()
                .trim_end_matches("()")
                .trim_end_matches('!');
            let from = text.len() - trimmed.len();
            let span = (from, from + whole.len());
            if runs(whole, true) == [(0, whole.len())] && named(whole) && free(span) {
                out.push(name(text, base, span, false, context));
            }
        }
        Kind::CodeBlock { .. } | Kind::Link => {}
    }
}

/// Whether `word` of running text looks like code rather than prose. It has a `_` or a `-`, or
/// an uppercase letter after its first character together with a lowercase letter.
pub(crate) fn code_shaped(word: &str) -> bool {
    if !word.starts_with(is_id_start) && !word.contains('-') {
        return false;
    }
    let inner_upper = word.chars().skip(1).any(char::is_uppercase);
    word.contains(['_', '-']) || (inner_upper && word.chars().any(char::is_lowercase))
}

/// The bare name at `span` of `text`, which sits at `base`.
fn name(text: &str, base: usize, span: (usize, usize), data: bool, context: Context) -> Spelled {
    let word = text[span.0..span.1].to_owned();
    Spelled::name(
        base + span.0,
        base + span.1,
        Named::Name { word, data },
        context,
    )
}

/// The maximal runs of identifier characters in `text`, joined by inner `-` when `hyphens`.
fn runs(text: &str, hyphens: bool) -> Vec<(usize, usize)> {
    let inside = |c: char| is_id_continue(c) || (hyphens && c == '-');
    let mut out = Vec::new();
    let mut start = None;
    for (at, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        match (start, inside(c)) {
            (None, true) => start = Some(at),
            (Some(from), false) => {
                start = None;
                let run = &text[from..at];
                let trimmed = run.trim_start_matches('-');
                let from = from + run.len() - trimmed.len();
                let to = from + trimmed.trim_end_matches('-').len();
                if from < to {
                    out.push((from, to));
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether the word at `start..end` of running text stands alone rather than being part of a
/// file name, an address, an email or a path.
fn standalone(text: &str, start: usize, end: usize) -> bool {
    let before = text[..start].chars().next_back();
    let mut after = text[end..].chars();
    let (next, then) = (after.next(), after.next());
    let glued_before = matches!(
        before,
        Some('.' | ':' | '/' | '\\' | '@' | '#' | '$' | '%' | '&' | '=' | '~')
    );
    let glued_after = match next {
        Some('/' | '\\' | '@') => true,
        Some('.') => then.is_some_and(is_id_continue),
        Some(':') => then == Some(':'),
        _ => false,
    };
    !glued_before && !glued_after
}

/// `--features`, `-F`, `--bin`, `--example`, `-p` and `--package` arguments.
fn cargo_flags(text: &str, base: usize, context: Context, out: &mut Vec<Spelled>) {
    const FLAGS: [&str; 6] = ["--features", "-F", "--bin", "--example", "-p", "--package"];
    for flag in FLAGS {
        for (at, _) in text.match_indices(flag) {
            let before = text[..at].chars().next_back();
            if before.is_some_and(|c| !c.is_whitespace() && !matches!(c, '`' | '"' | '\'' | '(')) {
                continue;
            }
            let mut cursor = at + flag.len();
            let rest = &text[cursor..];
            let separators = rest.len() - rest.trim_start_matches([' ', '\t', '=']).len();
            if separators == 0 {
                continue;
            }
            cursor += separators;
            let (value, value_at) =
                if let Some(quote @ ('"' | '\'')) = text[cursor..].chars().next() {
                    let body = &text[cursor + 1..];
                    let len = body.find([quote, '\n']).unwrap_or(body.len());
                    (&body[..len], cursor + 1)
                } else {
                    let body = &text[cursor..];
                    let len = body
                        .find(|c: char| c.is_whitespace() || "`\"')|;&<>".contains(c))
                        .unwrap_or(body.len());
                    (&body[..len], cursor)
                };
            for (offset, part) in split_list(value) {
                let start = base + value_at + offset;
                let end = start + part.len();
                let named = match flag {
                    "--bin" => Named::Binary(part.to_owned()),
                    "--example" => Named::Example(part.to_owned()),
                    "-p" | "--package" => Named::Crate(part.to_owned()),
                    _ => match part.split_once('/') {
                        Some((package, name)) => Named::Feature {
                            package: Some(package.trim_end_matches('?').to_owned()),
                            name: name.to_owned(),
                        },
                        None => Named::Feature {
                            package: None,
                            name: part.to_owned(),
                        },
                    },
                };
                let start = match &named {
                    Named::Feature { name, .. } => end - name.len(),
                    _ => start,
                };
                out.push(Spelled::name(start, end, named, context));
            }
        }
    }
}

/// The crates a `cargo add` command names, each word of crate name characters up to the first
/// that is none, such as a flag or punctuation, without its `@version` suffix.
fn cargo_add(text: &str, base: usize, context: Context, out: &mut Vec<Spelled>) {
    const COMMAND: &str = "cargo add";
    let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    for (at, _) in text.match_indices(COMMAND) {
        let mut cursor = at + COMMAND.len();
        loop {
            let rest = &text[cursor..];
            let word = rest.trim_start_matches([' ', '\t']);
            let len = word.find(|c: char| !is_name(c)).unwrap_or(word.len());
            if word.len() == rest.len() || len == 0 || word.starts_with('-') {
                break;
            }
            let word_at = text.len() - word.len();
            let named = Named::Crate(word[..len].to_owned());
            out.push(Spelled::name(
                base + word_at,
                base + word_at + len,
                named,
                context,
            ));
            let version = word[len..]
                .strip_prefix('@')
                .map_or(0, |v| 1 + v.find(char::is_whitespace).unwrap_or(v.len()));
            cursor = word_at + len + version;
        }
    }
}

/// The non-empty items of a comma or space separated list with their offsets.
fn split_list(value: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c) in value
        .char_indices()
        .chain(std::iter::once((value.len(), ',')))
    {
        if c == ',' || c.is_whitespace() {
            if i > start {
                out.push((start, &value[start..i]));
            }
            start = i + c.len_utf8();
        }
    }
    out
}

/// `feature = "name"` predicates inside the parentheses of a `cfg`, `cfg!` or `cfg_attr`.
fn cfg_features(text: &str, base: usize, context: Context, out: &mut Vec<Spelled>) {
    for (at, _) in text.match_indices("feature") {
        if !inside_cfg(&text[..at]) {
            continue;
        }
        let rest = &text[at + "feature".len()..];
        let after_eq = rest.trim_start();
        let Some(after_eq) = after_eq.strip_prefix('=') else {
            continue;
        };
        let value = after_eq.trim_start();
        let Some(body) = value.strip_prefix('"') else {
            continue;
        };
        let Some(len) = body.find('"') else {
            continue;
        };
        let start = base + text.len() - body.len();
        out.push(Spelled::name(
            start,
            start + len,
            Named::Feature {
                package: None,
                name: body[..len].to_owned(),
            },
            context,
        ));
    }
}

/// Whether `before` ends inside the still open parentheses of its last `cfg`, `cfg!` or
/// `cfg_attr`, however many lines they span.
fn inside_cfg(before: &str) -> bool {
    let Some(start) = before.rfind("cfg") else {
        return false;
    };
    let rest = &before[start + "cfg".len()..];
    let Some(open) = rest.find('(') else {
        return false;
    };
    if !matches!(rest[..open].trim(), "" | "!" | "_attr") {
        return false;
    }
    let mut depth = 0_usize;
    for c in rest[open..].chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth > 0
}

/// `http://` and `https://` URLs in running text, read as crate links or rustdoc pages.
fn bare_urls(text: &str, base: usize, context: Context, out: &mut Vec<Spelled>) {
    for (start, end) in urls(text) {
        out.extend(link_path(&text[start..end], base + start, context));
    }
}

/// The spans of the `http://` and `https://` URLs in `text`.
fn urls(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for scheme in ["https://", "http://"] {
        for (at, _) in text.match_indices(scheme) {
            let body = &text[at..];
            let len = body
                .find(|c: char| c.is_whitespace() || "<>()[]\"'`".contains(c))
                .unwrap_or(body.len());
            let url = body[..len].trim_end_matches(['.', ',', ';', ':', '!', '?']);
            out.push((at, at + url.len()));
        }
    }
    out
}

/// Dependency keys and their requested features in a `toml` code block at `base`.
fn toml(block: &str, base: usize, context: Context, out: &mut Vec<Spelled>) {
    let mut table: Option<Option<String>> = None;
    let mut line_start = 0;
    for line in block.split_inclusive('\n') {
        let at = line_start;
        line_start += line.len();
        let trimmed = line.trim_start();
        let indent = at + line.len() - trimmed.len();
        if trimmed.starts_with('[') {
            let header = trimmed.trim_start_matches('[');
            let inner_start = indent + trimmed.len() - header.len();
            let inner = &header[..header.find(']').unwrap_or(header.len())];
            let keys = dotted_keys(inner);
            table = match keys.as_slice() {
                [.., (_, last)] if is_dependency_table(last) => Some(None),
                [.., (_, kind), (offset, key)] if is_dependency_table(kind) => {
                    let start = base + inner_start + offset;
                    out.push(Spelled::name(
                        start,
                        start + key.len(),
                        Named::Crate(key.clone()),
                        context,
                    ));
                    Some(Some(key.clone()))
                }
                _ => None,
            };
            continue;
        }
        match &table {
            Some(None) => {
                let key_len = trimmed
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                    .unwrap_or(trimmed.len());
                let after = trimmed[key_len..].trim_start();
                if key_len == 0 || !(after.starts_with('=') || after.starts_with('.')) {
                    continue;
                }
                let key = &trimmed[..key_len];
                let start = base + indent;
                out.push(Spelled::name(
                    start,
                    start + key_len,
                    Named::Crate(key.to_owned()),
                    context,
                ));
                requested_features(trimmed, base + indent, key, context, out);
            }
            Some(Some(key)) if trimmed.starts_with("features") => {
                requested_features(trimmed, base + indent, key, context, out);
            }
            _ => {}
        }
    }
}

/// The strings of a `features = [...]` array on `line`, features of `package`.
fn requested_features(
    line: &str,
    base: usize,
    package: &str,
    context: Context,
    out: &mut Vec<Spelled>,
) {
    let Some(features) = line.find("features") else {
        return;
    };
    let Some(open) = line[features..].find('[').map(|i| features + i) else {
        return;
    };
    let close = line[open..].find(']').map_or(line.len(), |i| open + i);
    // Between the brackets, every odd part of a split at `"` is a string, when a quote closes it.
    let mut parts = line[open + 1..close].split('"').enumerate().peekable();
    let mut at = base + open + 1;
    while let Some((index, part)) = parts.next() {
        if index % 2 == 1 && parts.peek().is_some() {
            out.push(Spelled::name(
                at,
                at + part.len(),
                Named::Feature {
                    package: Some(package.to_owned()),
                    name: part.to_owned(),
                },
                context,
            ));
        }
        at += part.len() + 1;
    }
}

/// The keys of a dotted TOML table name with their offsets, quotes removed.
fn dotted_keys(header: &str) -> Vec<(usize, String)> {
    let mut keys = Vec::new();
    let mut start = 0;
    let mut quote = None;
    for (i, c) in header
        .char_indices()
        .chain(std::iter::once((header.len(), '.')))
    {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '.') => {
                let raw = &header[start..i];
                let trimmed = raw.trim();
                let offset = start + raw.len() - raw.trim_start().len();
                let key = trimmed.trim_matches(['"', '\'']);
                let offset = offset + usize::from(trimmed.len() != key.len());
                keys.push((offset, key.to_owned()));
                start = i + 1;
            }
            _ => {}
        }
    }
    keys
}

/// Whether rustdoc compiles a code block of `kind` found in `source`.
fn compiled(kind: &CodeBlockKind<'_>, source: Source) -> bool {
    if source != Source::DocComment {
        return false;
    }
    let CodeBlockKind::Fenced(info) = kind else {
        return true;
    };
    fence_tokens(info, rust_token)
}

/// Whether a fence `info` line marks Rust code, an `ignore` example included.
fn rust_fence(info: &str) -> bool {
    fence_tokens(info, |token| token == "ignore" || rust_token(token))
}

/// Whether every token of the fence `info` line passes `accepts`.
fn fence_tokens(info: &str, accepts: impl Fn(&str) -> bool) -> bool {
    without_comments(info)
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|token| !token.is_empty())
        .all(accepts)
}

/// Whether fence token `token` keeps a Rust example compiled.
fn rust_token(token: &str) -> bool {
    matches!(
        token,
        "rust" | "should_panic" | "no_run" | "compile_fail" | "test_harness" | "standalone_crate"
    ) || token.starts_with("edition")
        || token.starts_with('{')
        || (token.starts_with('E') && token[1..].bytes().all(|b| b.is_ascii_digit()))
}

/// A fence info line without its `(…)` comments, which rustdoc skips.
fn without_comments(info: &str) -> String {
    let mut out = String::with_capacity(info.len());
    let mut inside = false;
    for c in info.chars() {
        match c {
            '(' => inside = true,
            ')' => inside = false,
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

/// The path or name a link destination or intra-doc label names, located at `at`.
fn link_path(dest: &str, at: usize, context: Context) -> Option<Spelled> {
    let end = at + dest.len();
    if dest.contains("://") || dest.contains(".html") || dest.starts_with(['#', '/', '.']) {
        let (segments, url) = page_path(dest)?;
        return Some(Spelled {
            start: at,
            end,
            named: Named::Path,
            segments,
            leading_colon: false,
            field: dest.contains("#structfield."),
            url: Some(url),
            context,
        });
    }
    let (kind, unprefixed) = match dest.split_once('@') {
        Some((kind, rest)) if kind.bytes().all(|b| b.is_ascii_lowercase()) => (kind, rest),
        _ => ("", dest),
    };
    let bare = unprefixed
        .trim_end_matches("()")
        .trim_end_matches(['!', '(', ')', '[', ']', '{', '}']);
    if let Some((word, after)) = ident(bare, 0)
        && after == bare.len()
    {
        let named = Named::Name { word, data: false };
        return Some(Spelled::name(at, end, named, context));
    }
    let path = paths(bare, 0, context).into_iter().next()?;
    if path.start != 0 || path.end != bare.len() {
        return None;
    }
    Some(Spelled {
        start: at,
        end,
        field: kind == "field",
        ..path
    })
}

/// The segments a rustdoc page URL names, with where its item starts and whether it is pinned.
fn page_path(dest: &str) -> Option<(Vec<String>, PageUrl)> {
    let dest = dest.split('?').next().unwrap_or(dest);
    let (mut path, anchor) = match dest.split_once('#') {
        Some((path, anchor)) => (path, Some(anchor)),
        None => (dest, None),
    };
    let mut skip = 0;
    let mut pinned = false;
    if let Some((_, rest)) = path.split_once("://") {
        let (host, rest) = rest.split_once('/').unwrap_or((rest, ""));
        path = rest;
        if host == "docs.rs" {
            skip = 2;
            let version = path.split('/').filter(|c| !c.is_empty()).nth(1);
            pinned = version.is_some_and(|version| !matches!(version, "latest" | "*"));
        }
    }
    let mut components: Vec<&str> = path
        .split('/')
        .filter(|c| !c.is_empty() && *c != "." && *c != "..")
        .skip(skip)
        .collect();
    let file = components.pop()?;
    let mut item = Vec::new();
    if file != "index.html" {
        let (kind, name) = file.strip_suffix(".html")?.split_once('.')?;
        if !PAGE_KINDS.contains(&kind) || !is_ident(name) {
            return None;
        }
        item.push(name.to_owned());
    }
    if let Some((kind, name)) = anchor.and_then(|a| a.split_once('.'))
        && MEMBER_KINDS.contains(&kind)
        && is_ident(name)
    {
        item.push(name.to_owned());
    }
    let mut segments: Vec<String> = components
        .into_iter()
        .filter(|c| is_ident(c))
        .map(str::to_owned)
        .collect();
    let url = PageUrl {
        item: segments.len(),
        pinned,
    };
    segments.extend(item);
    (!segments.is_empty()).then_some((segments, url))
}

/// Every path of two or more segments in `text`, offsets shifted by `base`.
pub(crate) fn paths(text: &str, base: usize, context: Context) -> Vec<Spelled> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        let previous = text[..i].chars().next_back();
        let boundary = previous.is_none_or(|p| !is_id_continue(p) && p != ':' && p != '#');
        let leading_colon = boundary && text[i..].starts_with("::") && starts_ident(&text[i + 2..]);
        if boundary && (leading_colon || starts_ident(&text[i..])) {
            let start = i;
            let mut cursor = if leading_colon { i + 2 } else { i };
            let mut segments = Vec::new();
            let mut end;
            loop {
                let (segment, after) = ident(text, cursor).expect("an identifier starts here");
                segments.push(segment);
                end = after;
                cursor = after;
                let mut probe = cursor;
                if text[probe..].starts_with('<') {
                    let Some(after_angles) = skip_angles(text, probe) else {
                        break;
                    };
                    probe = after_angles;
                }
                if !text[probe..].starts_with("::") {
                    break;
                }
                probe += 2;
                if text[probe..].starts_with('<') {
                    let Some(after_angles) = skip_angles(text, probe) else {
                        break;
                    };
                    end = after_angles;
                    if !text[after_angles..].starts_with("::") {
                        break;
                    }
                    probe = after_angles + 2;
                }
                if !starts_ident(&text[probe..]) {
                    break;
                }
                cursor = probe;
            }
            if segments.len() >= 2 {
                out.push(Spelled {
                    start: base + start,
                    end: base + end,
                    named: Named::Path,
                    segments,
                    leading_colon,
                    field: false,
                    url: None,
                    context,
                });
            }
            // The path's first identifier ends past `i`.
            i = end;
        } else {
            i += c.len_utf8();
        }
    }
    out
}

fn starts_ident(text: &str) -> bool {
    let text = text.strip_prefix("r#").unwrap_or(text);
    text.chars().next().is_some_and(is_id_start)
}

/// The identifier at `at` without `r#`, and the offset after it.
fn ident(text: &str, at: usize) -> Option<(String, usize)> {
    let body = if text[at..].starts_with("r#") {
        at + 2
    } else {
        at
    };
    let mut chars = text[body..].char_indices();
    let (_, first) = chars.next()?;
    if !is_id_start(first) {
        return None;
    }
    let len = chars
        .find(|(_, c)| !is_id_continue(*c))
        .map_or(text.len() - body, |(offset, _)| offset);
    Some((text[body..body + len].to_owned(), body + len))
}

/// The offset after the balanced `<...>` starting at `at`.
fn skip_angles(text: &str, at: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, c) in text[at..].char_indices() {
        match c {
            '<' => depth += 1,
            '>' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at + offset + 1);
                }
            }
            '\n' | '`' | '(' | ')' | '{' | '}' | ';' => return None,
            _ => {}
        }
    }
    None
}

/// A name in a `refquiem: allow(...)` suppression marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MarkerName {
    /// Byte offset of the name in the file.
    pub(crate) start: usize,
    pub(crate) name: String,
}

/// The names of every `refquiem: allow(...)` in `text`, which sits at `base`, skipping a
/// marker that holds anything but names and paths.
fn marker_names(text: &str, base: usize, out: &mut Vec<MarkerName>) {
    const OPEN: &str = "refquiem: allow(";
    for (at, _) in text.match_indices(OPEN) {
        let inner = at + OPEN.len();
        let Some(len) = text[inner..].find(')') else {
            continue;
        };
        let mut names = Vec::new();
        let mut start = inner;
        for part in text[inner..inner + len].split(',') {
            let name = part.trim();
            if !name.is_empty() {
                let lead = part.len() - part.trim_start().len();
                names.push(MarkerName {
                    start: base + start + lead,
                    name: name.to_owned(),
                });
            }
            start += part.len() + 1;
        }
        if names.iter().all(|marker| is_marker_name(&marker.name)) {
            out.append(&mut names);
        }
    }
}

/// Whether `name` is an item path or a manifest entry name, whose segments may also hold
/// `-`, `+` and `.`.
fn is_marker_name(name: &str) -> bool {
    name.split("::").all(|segment| {
        segment.chars().any(|c| c.is_alphanumeric() || c == '_')
            && segment
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '+' | '.'))
    })
}

/// One-based line and character column of byte `offset` in `text`.
pub(crate) fn line_column(line_starts: &[usize], text: &str, offset: usize) -> (usize, usize) {
    let line = line_starts.partition_point(|&start| start <= offset);
    let start = line_starts[line - 1];
    (line, text[start..offset].chars().count() + 1)
}

/// The byte offsets where each line of `text` starts.
pub(crate) fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::rust;

    #[test]
    fn plain_comments_inside_a_doc_comment_are_judged_as_one_run() {
        let code = "// old::path::call(\n//     some_value,\n// );\n";
        let inside = format!("/// Docs.\n{code}/// More docs.\nfn f() {{}}\n");
        let standalone = format!("{code}fn f() {{}}\n");
        for (source, at) in [(&inside, "/// Docs.\n".len()), (&standalone, 0)] {
            let lines = at..at + code.len();
            let read = rust(source, false).unwrap();
            assert!(
                read.mentions.iter().all(|m| !lines.contains(&m.start)),
                "{source}"
            );
        }
    }
}
