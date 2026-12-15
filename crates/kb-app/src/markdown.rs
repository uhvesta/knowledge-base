//! A note's body as blocks the views draw: headings, paragraphs, tasks,
//! lists, code, quotes, and Mermaid flowcharts drawn natively.

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    /// The type label in front of a link to an attached file.
    pub badge: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// A `[[wikilink]]` or a link to a `.md` file: a note, by title.
    Note(String),
    /// A `[[name.ext]]`: a file attached to the note.
    File(String),
    Url(String),
    /// A `{{compacted:id|label}}` pill: compacted text, kept aside, that
    /// opens in place on a click.
    Pill(String),
}

/// A run of text with one style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
    pub link: Option<Link>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading {
        level: u8,
        spans: Vec<Span>,
    },
    Paragraph(Vec<Span>),
    /// A `- [ ]` item; `line` is its line in the body, for ticking it.
    Task {
        line: usize,
        done: bool,
        depth: usize,
        spans: Vec<Span>,
    },
    Item {
        number: Option<u64>,
        depth: usize,
        spans: Vec<Span>,
    },
    Code {
        lang: String,
        text: String,
    },
    Flowchart {
        chart: Flowchart,
        source: String,
    },
    Quote(Vec<Span>),
    Rule,
    /// `![[name]]` or `![[name|caption]]`: an attached file shown in the
    /// note, as a diff, a picture or a chip.
    Attachment {
        name: String,
        caption: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Across,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Box,
    Round,
    Decision,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowNode {
    pub id: String,
    pub label: String,
    pub shape: Shape,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowEdge {
    pub from: usize,
    pub to: usize,
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flowchart {
    pub direction: Direction,
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<FlowEdge>,
}

impl Flowchart {
    /// The nodes in drawing order: each after the ones that lead to it, so
    /// a chain reads in the direction of its arrows. Cycles keep the order
    /// the nodes were written in.
    pub fn ordered(&self) -> Vec<usize> {
        let count = self.nodes.len();
        let mut incoming = vec![0usize; count];
        for edge in &self.edges {
            incoming[edge.to] += 1;
        }
        let mut placed = vec![false; count];
        let mut order = Vec::with_capacity(count);
        while order.len() < count {
            let next = (0..count)
                .find(|&i| !placed[i] && incoming[i] == 0)
                .or_else(|| (0..count).find(|&i| !placed[i]));
            let Some(node) = next else { break };
            placed[node] = true;
            order.push(node);
            for edge in self.edges.iter().filter(|e| e.from == node) {
                incoming[edge.to] = incoming[edge.to].saturating_sub(1);
            }
        }
        order
    }

    /// The nodes in columns (or rows, drawn down): each node one step
    /// after the furthest node that leads to it.
    pub fn layers(&self) -> Vec<Vec<usize>> {
        let order = self.ordered();
        let mut position = vec![0usize; self.nodes.len()];
        for (at, &node) in order.iter().enumerate() {
            position[node] = at;
        }
        let mut layer = vec![0usize; self.nodes.len()];
        for &node in &order {
            for edge in &self.edges {
                // Arrows back to an earlier node don't push it on.
                if edge.from == node && position[edge.to] > position[node] {
                    layer[edge.to] = layer[edge.to].max(layer[node] + 1);
                }
            }
        }
        let depth = layer.iter().max().map_or(0, |d| d + 1);
        let mut layers = vec![Vec::new(); depth];
        for &node in &order {
            layers[layer[node]].push(node);
        }
        layers
    }

    /// The labels on the arrows from one layer to the next.
    pub fn labels_between(&self, from: &[usize], to: &[usize]) -> Vec<&str> {
        self.edges
            .iter()
            .filter(|e| from.contains(&e.from) && to.contains(&e.to))
            .filter_map(|e| e.label.as_deref())
            .collect()
    }

    /// The label on the arrow from `from` to `to`, if there's an arrow.
    pub fn edge(&self, from: usize, to: usize) -> Option<&FlowEdge> {
        self.edges.iter().find(|e| e.from == from && e.to == to)
    }
}

const ARROWS: [&str; 4] = ["-.->", "-->", "==>", "---"];

/// Parses the flowcharts Mermaid writes as `flowchart LR` or `graph TD`:
/// nodes as `A[box]`, `A(round)` or `A{decision}`, chained with `-->` and
/// an optional `|label|`. Anything else returns `None`, and the block shows
/// as code instead.
pub fn parse_flowchart(source: &str) -> Option<Flowchart> {
    let mut lines = source
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("%%"));
    let mut header = lines.next()?.split_whitespace();
    if !matches!(header.next()?, "flowchart" | "graph") {
        return None;
    }
    let direction = match header.next().unwrap_or("TD") {
        "LR" | "RL" => Direction::Across,
        _ => Direction::Down,
    };
    let mut chart = Flowchart {
        direction,
        nodes: Vec::new(),
        edges: Vec::new(),
    };
    for line in lines {
        let mut rest = line.trim_end_matches(';');
        let mut previous: Option<usize> = None;
        let mut label: Option<String> = None;
        loop {
            let (node, after) = node(rest)?;
            let index = add(&mut chart, node);
            if let Some(from) = previous {
                chart.edges.push(FlowEdge {
                    from,
                    to: index,
                    label: label.take(),
                });
            }
            previous = Some(index);
            let after = after.trim_start();
            if after.is_empty() {
                break;
            }
            let arrow = ARROWS.into_iter().find(|arrow| after.starts_with(arrow))?;
            let mut after = after[arrow.len()..].trim_start();
            if let Some(text) = after.strip_prefix('|') {
                let end = text.find('|')?;
                label = Some(text[..end].trim().to_string());
                after = text[end + 1..].trim_start();
            }
            rest = after;
        }
    }
    (!chart.nodes.is_empty()).then_some(chart)
}

fn node(text: &str) -> Option<(FlowNode, &str)> {
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(text.len());
    let id = &text[..end];
    if id.is_empty() {
        return None;
    }
    let rest = &text[end..];
    for (open, close, shape) in [
        ("[", ']', Shape::Box),
        ("(", ')', Shape::Round),
        ("{", '}', Shape::Decision),
    ] {
        if let Some(inner) = rest.strip_prefix(open) {
            let stop = inner.find(close)?;
            let label = inner[..stop].trim_matches(['(', ')', '[', ']', '"', ' ']).to_string();
            // `A((circle))` and `A[[sub]]` close with a doubled bracket.
            let after = inner[stop..].trim_start_matches(close);
            return Some((
                FlowNode {
                    id: id.into(),
                    label,
                    shape,
                },
                after,
            ));
        }
    }
    Some((
        FlowNode {
            id: id.into(),
            label: String::new(),
            shape: Shape::Box,
        },
        rest,
    ))
}

/// Adds a node, or fills in the label of one already seen by its id.
fn add(chart: &mut Flowchart, node: FlowNode) -> usize {
    if let Some(index) = chart.nodes.iter().position(|n| n.id == node.id) {
        if !node.label.is_empty() {
            chart.nodes[index].label = node.label;
            chart.nodes[index].shape = node.shape;
        }
        return index;
    }
    let label = if node.label.is_empty() {
        node.id.clone()
    } else {
        node.label
    };
    chart.nodes.push(FlowNode { label, ..node });
    chart.nodes.len() - 1
}

/// Where the parser is while it walks the events.
#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    /// Where each block's text is in the body, by the same index.
    ranges: Vec<Range<usize>>,
    /// The first and last bytes of the block being read.
    first: Option<usize>,
    last: usize,
    spans: Vec<Span>,
    style: Style,
    link: Option<Link>,
    /// The start number of each open list, `None` for bullets.
    lists: Vec<Option<u64>>,
    /// The next number of each open numbered list.
    counters: Vec<u64>,
    task: Option<(bool, usize)>,
    in_item: bool,
    heading: Option<u8>,
    quote: usize,
    code: Option<(String, String)>,
    /// An `![[embed]]` being read: its target and the text after its `|`.
    embed: Option<(String, String)>,
}

impl Builder {
    /// Notes that the block being read covers `range` of the body.
    fn cover(&mut self, range: &Range<usize>) {
        self.first = Some(self.first.map_or(range.start, |f| f.min(range.start)));
        self.last = self.last.max(range.end);
    }

    /// Adds a block made of what was covered since the last one.
    fn add(&mut self, block: Block) {
        let start = self.first.take().unwrap_or(self.last);
        self.ranges.push(start..self.last.max(start));
        self.blocks.push(block);
    }

    fn push(&mut self, text: &str, code: bool) {
        let style = Style {
            code: code || self.style.code,
            ..self.style.clone()
        };
        match self.spans.last_mut() {
            Some(last) if last.style == style && last.link == self.link => last.text.push_str(text),
            _ => self.spans.push(Span {
                text: text.to_string(),
                style,
                link: self.link.clone(),
            }),
        }
    }

    fn flush(&mut self) {
        let spans = split_pills(std::mem::take(&mut self.spans));
        if spans.iter().all(|span| span.text.trim().is_empty()) {
            self.first = None;
            return;
        }
        let depth = self.lists.len().saturating_sub(1);
        let block = if let Some(level) = self.heading {
            Block::Heading { level, spans }
        } else if self.in_item {
            match self.task.take() {
                Some((done, line)) => Block::Task {
                    line,
                    done,
                    depth,
                    spans,
                },
                None => {
                    let number = match (self.lists.last(), self.counters.last_mut()) {
                        (Some(Some(_)), Some(next)) => {
                            let number = *next;
                            *next += 1;
                            Some(number)
                        }
                        _ => None,
                    };
                    let mut spans = spans;
                    // A labelled link line, `- blocked by:: [[Other]]`, reads
                    // as "blocked by: Other".
                    let linked = spans.len() > 1;
                    if let Some(first) = spans.first_mut()
                        && linked
                        && first.link.is_none()
                        && let Some(at) = first.text.find(":: ")
                    {
                        first.text.replace_range(at..at + 2, ":");
                    }
                    Block::Item { number, depth, spans }
                }
            }
        } else if self.quote > 0 {
            Block::Quote(spans)
        } else {
            Block::Paragraph(spans)
        };
        self.add(block);
    }
}

/// The body as blocks.
pub fn parse(body: &str) -> Vec<Block> {
    parse_with_ranges(body).0
}

/// The body as blocks, with the lines of the body each was read from: the
/// markdown to edit when the block is edited in place.
pub fn parse_with_ranges(body: &str) -> (Vec<Block>, Vec<Range<usize>>) {
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(body.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let line_of = |offset: usize| line_starts.partition_point(|&start| start <= offset) - 1;
    let options =
        Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_WIKILINKS | Options::ENABLE_TABLES;
    let mut b = Builder::default();
    for (event, range) in Parser::new_ext(body, options).into_offset_iter() {
        // A block's source runs from the first to the last of these events
        // that it is made of, widened to whole lines below.
        let covers = matches!(
            &event,
            Event::Text(_)
                | Event::Code(_)
                | Event::TaskListMarker(_)
                | Event::SoftBreak
                | Event::HardBreak
                | Event::Start(Tag::Link { .. })
        );
        if covers {
            b.cover(&range);
        }
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                b.flush();
                b.heading = Some(match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                });
            }
            Event::End(TagEnd::Heading(_)) => {
                b.flush();
                b.heading = None;
            }
            Event::End(TagEnd::Paragraph) => b.flush(),
            Event::Start(Tag::List(start)) => {
                b.flush();
                b.lists.push(start);
                b.counters.push(start.unwrap_or(1));
            }
            Event::End(TagEnd::List(_)) => {
                b.flush();
                b.lists.pop();
                b.counters.pop();
                b.in_item = !b.lists.is_empty();
            }
            Event::Start(Tag::Item) => {
                b.flush();
                b.in_item = true;
                b.task = None;
            }
            Event::End(TagEnd::Item) => b.flush(),
            Event::TaskListMarker(done) => b.task = Some((done, line_of(range.start))),
            Event::Start(Tag::BlockQuote(_)) => {
                b.flush();
                b.quote += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                b.flush();
                b.quote -= 1;
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                b.flush();
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or("").to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                b.code = Some((lang, String::new()));
                b.cover(&range);
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((lang, text)) = b.code.take() {
                    let text = text.trim_end_matches('\n').to_string();
                    let chart = (lang == "mermaid").then(|| parse_flowchart(&text)).flatten();
                    b.add(match chart {
                        Some(chart) => Block::Flowchart { chart, source: text },
                        None => Block::Code { lang, text },
                    });
                }
            }
            Event::Start(Tag::Strong) => b.style.bold = true,
            Event::End(TagEnd::Strong) => b.style.bold = false,
            Event::Start(Tag::Emphasis) => b.style.italic = true,
            Event::End(TagEnd::Emphasis) => b.style.italic = false,
            Event::Start(Tag::Strikethrough) => b.style.strike = true,
            Event::End(TagEnd::Strikethrough) => b.style.strike = false,
            Event::Start(Tag::Link {
                link_type, dest_url, ..
            }) => {
                b.link = Some(match link_type {
                    LinkType::WikiLink { .. } if kb_core::attachments::is_file_name(&dest_url) => {
                        let name = dest_url.to_string();
                        b.link = Some(Link::File(name.clone()));
                        b.style.badge = true;
                        b.push(
                            &format!("\u{2009}{}\u{2009}", kb_core::attachments::badge(&name)),
                            false,
                        );
                        b.style.badge = false;
                        Link::File(name)
                    }
                    LinkType::WikiLink { .. } => Link::Note(dest_url.to_string()),
                    _ if !dest_url.contains("://") && dest_url.ends_with(".md") => {
                        let stem = dest_url.trim_end_matches(".md");
                        Link::Note(stem.rsplit('/').next().unwrap_or(stem).replace('-', " "))
                    }
                    _ => Link::Url(dest_url.to_string()),
                });
            }
            Event::End(TagEnd::Link) => b.link = None,
            Event::Start(Tag::Image {
                link_type: LinkType::WikiLink { .. },
                dest_url,
                ..
            }) => {
                b.flush();
                b.embed = Some((dest_url.to_string(), String::new()));
                b.cover(&range);
            }
            Event::End(TagEnd::Image) => {
                if let Some((name, caption)) = b.embed.take() {
                    let caption = caption.trim();
                    let caption = (!caption.is_empty() && caption != name).then(|| caption.to_string());
                    b.add(Block::Attachment { name, caption });
                }
            }
            Event::Text(text) => match (&mut b.code, &mut b.embed) {
                (Some((_, buffer)), _) => buffer.push_str(&text),
                (None, Some((_, caption))) => caption.push_str(&text),
                (None, None) => b.push(&text, false),
            },
            Event::Code(text) => b.push(&text, true),
            Event::SoftBreak => b.push(" ", false),
            Event::HardBreak => b.push("\n", false),
            Event::Rule => {
                b.flush();
                b.cover(&range);
                b.add(Block::Rule);
            }
            Event::End(TagEnd::TableCell) => b.push("   ", false),
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => b.flush(),
            _ => {}
        }
    }
    b.flush();
    let ranges = b.ranges.into_iter().map(|range| whole_lines(body, range)).collect();
    (b.blocks, ranges)
}

/// `range` widened to the whole lines it touches, without the last line's
/// newline, so a list item keeps its bullet and a heading its `#`.
fn whole_lines(body: &str, range: Range<usize>) -> Range<usize> {
    let start = body[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let mut end = range.end.max(range.start);
    while end > range.start && body.as_bytes()[end - 1] == b'\n' {
        end -= 1;
    }
    let end = body[end..].find('\n').map_or(body.len(), |i| end + i);
    let end = if body[..end].ends_with('\r') { end - 1 } else { end };
    start..end.max(start)
}

/// Spans with each `{{compacted:id|label}}` in their text made a pill
/// span of its own, which shows its label. The label may have been split
/// into styled runs; the pill shows its plain words.
fn split_pills(spans: Vec<Span>) -> Vec<Span> {
    if !spans.iter().any(|s| s.text.contains("{{compacted:")) {
        return spans;
    }
    let text: String = spans.iter().map(|s| s.text.as_str()).collect();
    // Code and links keep what they say, pill or not.
    let mut kept = Vec::new();
    let mut at = 0;
    for span in &spans {
        if span.style.code || span.link.is_some() {
            kept.push(at..at + span.text.len());
        }
        at += span.text.len();
    }
    let pills: Vec<_> = kb_core::compact::pills(&text)
        .into_iter()
        .filter(|p| !kept.iter().any(|k| k.start < p.span.end && p.span.start < k.end))
        .collect();
    if pills.is_empty() {
        return spans;
    }
    let mut out = Vec::with_capacity(spans.len() + 2 * pills.len());
    // The spans' text between two bytes of the whole, with their styles.
    let copy = |out: &mut Vec<Span>, from: usize, to: usize| {
        let mut at = 0;
        for span in &spans {
            let (start, end) = (at, at + span.text.len());
            at = end;
            let (a, b) = (from.max(start), to.min(end));
            if a < b {
                out.push(Span {
                    text: span.text[a - start..b - start].to_string(),
                    ..span.clone()
                });
            }
        }
    };
    let mut at = 0;
    for pill in pills {
        copy(&mut out, at, pill.span.start);
        let label = if pill.label.is_empty() {
            "Compacted".to_string()
        } else {
            pill.label
        };
        out.push(Span {
            text: label,
            style: Style::default(),
            link: Some(Link::Pill(pill.id)),
        });
        at = pill.span.end;
    }
    copy(&mut out, at, text.len());
    out
}

/// The pills of a paragraph made of nothing else, as (id, label): drawn
/// as pills of their own rather than inside a line of text.
pub fn only_pills(block: &Block) -> Option<Vec<(String, String)>> {
    let Block::Paragraph(spans) = block else { return None };
    let mut pills = Vec::new();
    for span in spans {
        match &span.link {
            Some(Link::Pill(id)) => pills.push((id.clone(), span.text.clone())),
            _ if span.text.trim().is_empty() => {}
            _ => return None,
        }
    }
    (!pills.is_empty()).then_some(pills)
}

/// The ids of the pills in a block, in order.
pub fn pills_in(block: &Block) -> Vec<String> {
    let spans = match block {
        Block::Heading { spans, .. }
        | Block::Paragraph(spans)
        | Block::Quote(spans)
        | Block::Item { spans, .. }
        | Block::Task { spans, .. } => spans,
        _ => return Vec::new(),
    };
    spans
        .iter()
        .filter_map(|span| match &span.link {
            Some(Link::Pill(id)) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

/// Where a run of a block's drawn text, `range` of `plain`, is in the
/// block's markdown `source`. Each drawn character is matched to the next
/// like one in the source, so markup in between is passed over and a space
/// matches a line break. A link, code or pill the run touches is taken
/// whole, and bold or italics it starts or ends inside of are too, so the
/// markup around a pill put there stays whole.
pub fn source_span(source: &str, plain: &str, range: Range<usize>) -> Range<usize> {
    let mut at = 0;
    let mut start = None;
    let mut end = 0;
    for (i, c) in plain.char_indices() {
        if i >= range.end {
            break;
        }
        let found = source[at..]
            .char_indices()
            .find(|&(_, s)| s == c || (c == ' ' && s.is_whitespace()))
            .map(|(j, s)| (at + j, at + j + s.len_utf8()));
        let Some((from, to)) = found else { continue };
        at = to;
        if i >= range.start {
            start.get_or_insert(from);
            end = to;
        }
    }
    let Some(start) = start else { return at..at };
    let mut span = start..end.max(start);
    let mut whole: Vec<Range<usize>> = kb_core::compact::pills(source).into_iter().map(|p| p.span).collect();
    let mut nests = Vec::new();
    for (event, range) in
        Parser::new_ext(source, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_WIKILINKS).into_offset_iter()
    {
        match event {
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) | Event::Code(_) => whole.push(range),
            Event::Start(Tag::Strong | Tag::Emphasis | Tag::Strikethrough) => nests.push(range),
            _ => {}
        }
    }
    let holds = |outer: &Range<usize>, inner: &Range<usize>| outer.start <= inner.start && inner.end <= outer.end;
    loop {
        let wider = whole
            .iter()
            .filter(|r| r.start < span.end && span.start < r.end && !holds(&span, r))
            .chain(
                nests
                    .iter()
                    .filter(|r| r.start < span.end && span.start < r.end && !holds(&span, r) && !holds(r, &span)),
            )
            .fold(span.clone(), |s, r| s.start.min(r.start)..s.end.max(r.end));
        if wider == span {
            return span;
        }
        span = wider;
    }
}

/// The plain text of some spans.
pub fn plain(spans: &[Span]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pill_reads_as_its_label_alone_or_inside_a_sentence() {
        let blocks =
            parse("{{compacted:a1b2|Run 1}}\n\nSee {{compacted:c3|old **runs**}} here.\n\n`{{compacted:x|y}}`\n");
        assert_eq!(only_pills(&blocks[0]), Some(vec![("a1b2".into(), "Run 1".into())]));
        assert_eq!(only_pills(&blocks[1]), None);
        assert_eq!(pills_in(&blocks[1]), vec!["c3".to_string()]);
        let Block::Paragraph(spans) = &blocks[1] else { panic!() };
        assert_eq!(plain(spans), "See old runs here.");
        assert!(pills_in(&blocks[2]).is_empty());
    }

    #[test]
    fn drawn_text_finds_its_markdown_and_pills_go_whole() {
        let source = "- We **tried** [three](x.md) ways\n  to cache {{compacted:a1|old runs}} it.";
        let blocks = parse(source);
        let Block::Item { spans, .. } = &blocks[0] else {
            panic!()
        };
        let plain = plain(spans);
        assert_eq!(plain, "We tried three ways to cache old runs it.");
        let at = |words: &str| {
            let start = plain.find(words).unwrap();
            let span = source_span(source, &plain, start..start + words.len());
            &source[span]
        };
        assert_eq!(at("tried three"), "**tried** [three](x.md)");
        assert_eq!(at("rie"), "rie");
        assert_eq!(at("ways to"), "ways\n  to");
        assert_eq!(at("cache old"), "cache {{compacted:a1|old runs}}");
        assert_eq!(at("runs"), "{{compacted:a1|old runs}}");
    }

    /// The source of each block, as edited in place.
    fn sources(body: &str) -> Vec<&str> {
        let (blocks, ranges) = parse_with_ranges(body);
        assert_eq!(blocks.len(), ranges.len());
        ranges.into_iter().map(|range| &body[range]).collect()
    }

    #[test]
    fn each_block_knows_its_source_lines() {
        let body = "# Title\n\nOne **bold**\nline [[Link]].\n\n- first\n  - nested\n- [ ] task\n\n> quoted\n\n```rust\nfn main() {}\n```\n\n---\n\n![[pic.png]]\n\n1. one\n2. two\n";
        assert_eq!(
            sources(body),
            [
                "# Title",
                "One **bold**\nline [[Link]].",
                "- first",
                "  - nested",
                "- [ ] task",
                "> quoted",
                "```rust\nfn main() {}\n```",
                "---",
                "![[pic.png]]",
                "1. one",
                "2. two",
            ]
        );
    }

    #[test]
    fn block_sources_cope_with_windows_line_ends_and_no_final_newline() {
        assert_eq!(sources("Para one\r\n\r\nPara two"), ["Para one", "Para two"]);
    }

    #[test]
    fn a_labelled_link_line_reads_with_one_colon() {
        let blocks = parse("## Links\n\n- blocked by:: [[Spike]]\n- a:: b\n");
        assert!(matches!(&blocks[1], Block::Item { spans, .. } if plain(spans) == "blocked by: Spike"));
        assert!(matches!(&blocks[2], Block::Item { spans, .. } if plain(spans) == "a:: b"));
    }

    #[test]
    fn headings_paragraphs_and_links() {
        let blocks = parse("# Title\n\nSee [[Git primer]] and **bold** text, or [docs](https://x.dev).\n\n## Next\n");
        assert!(matches!(&blocks[0], Block::Heading { level: 1, spans } if plain(spans) == "Title"));
        let Block::Paragraph(spans) = &blocks[1] else {
            panic!("{blocks:?}")
        };
        assert_eq!(plain(spans), "See Git primer and bold text, or docs.");
        assert!(
            spans
                .iter()
                .any(|s| s.link == Some(Link::Note("Git primer".into())) && s.text == "Git primer")
        );
        assert!(spans.iter().any(|s| s.style.bold && s.text == "bold"));
        assert!(spans.iter().any(|s| s.link == Some(Link::Url("https://x.dev".into()))));
        assert!(matches!(&blocks[2], Block::Heading { level: 2, .. }));
    }

    #[test]
    fn relative_markdown_links_point_at_notes() {
        let Block::Paragraph(spans) = &parse("Read [this](notes/sync-design.md).")[0] else {
            panic!()
        };
        assert_eq!(spans[1].link, Some(Link::Note("sync design".into())));
    }

    #[test]
    fn tasks_know_their_line_and_depth() {
        let body = "Intro\n\n- [x] Done thing\n- [ ] Open thing\n  - [ ] Nested\n";
        let tasks: Vec<_> = parse(body)
            .into_iter()
            .filter_map(|block| match block {
                Block::Task {
                    line,
                    done,
                    depth,
                    spans,
                } => Some((line, done, depth, plain(&spans))),
                _ => None,
            })
            .collect();
        assert_eq!(
            tasks,
            [
                (2, true, 0, "Done thing".to_string()),
                (3, false, 0, "Open thing".to_string()),
                (4, false, 1, "Nested".to_string()),
            ]
        );
    }

    #[test]
    fn numbered_lists_count_up_from_their_start() {
        let numbers: Vec<_> = parse("3. one\n4. two\n5. three\n\n- bullet\n")
            .into_iter()
            .filter_map(|block| match block {
                Block::Item { number, .. } => Some(number),
                _ => None,
            })
            .collect();
        assert_eq!(numbers, [Some(3), Some(4), Some(5), None]);
    }

    #[test]
    fn mermaid_flowcharts_are_parsed() {
        let body = "```mermaid\nflowchart LR\n  A[File changed] --> B{Idle for 3 s?}\n  B -->|yes| C[Commit with message] --> D(Push to remote)\n```\n";
        let Block::Flowchart { chart, .. } = &parse(body)[0] else {
            panic!()
        };
        assert_eq!(chart.direction, Direction::Across);
        let labels: Vec<_> = chart.ordered().iter().map(|&i| chart.nodes[i].label.as_str()).collect();
        assert_eq!(
            labels,
            ["File changed", "Idle for 3 s?", "Commit with message", "Push to remote"]
        );
        assert_eq!(chart.nodes[1].shape, Shape::Decision);
        assert_eq!(chart.nodes[3].shape, Shape::Round);
        assert_eq!(chart.edge(1, 2).and_then(|e| e.label.as_deref()), Some("yes"));
    }

    #[test]
    fn branches_share_a_layer() {
        let chart =
            parse_flowchart("flowchart LR\nA[Start] --> B{Ok?}\nB -->|yes| C[Ship]\nB -->|no| D[Fix]\nD --> B\n")
                .unwrap();
        let layers: Vec<Vec<&str>> = chart
            .layers()
            .iter()
            .map(|l| l.iter().map(|&i| chart.nodes[i].label.as_str()).collect())
            .collect();
        assert_eq!(layers, [vec!["Start"], vec!["Ok?"], vec!["Ship", "Fix"]]);
        assert_eq!(chart.labels_between(&[1], &[2, 3]), ["yes", "no"]);
    }

    #[test]
    fn cycles_still_place_every_node() {
        let chart = parse_flowchart("graph TD\nA --> B\nB --> A\n").unwrap();
        assert_eq!(chart.ordered().len(), 2);
        assert_eq!(chart.direction, Direction::Down);
    }

    #[test]
    fn other_code_stays_code() {
        let blocks = parse("```mermaid\nsequenceDiagram\n  A->>B: hi\n```\n\n```rust\nfn main() {}\n```\n");
        assert!(matches!(&blocks[0], Block::Code { lang, .. } if lang == "mermaid"));
        assert!(matches!(&blocks[1], Block::Code { lang, text } if lang == "rust" && text == "fn main() {}"));
    }

    #[test]
    fn embeds_become_attachments() {
        let blocks = parse("Before.\n\n![[fix.diff]]\n\n![[shot.png|The banner]]\n\nSee [[trace.log]].\n");
        assert!(matches!(&blocks[0], Block::Paragraph(_)));
        assert_eq!(
            blocks[1],
            Block::Attachment {
                name: "fix.diff".into(),
                caption: None
            }
        );
        assert_eq!(
            blocks[2],
            Block::Attachment {
                name: "shot.png".into(),
                caption: Some("The banner".into())
            }
        );
        let Block::Paragraph(spans) = &blocks[3] else { panic!() };
        assert!(spans[1].style.badge);
        assert_eq!(spans[1].text, "\u{2009}LOG\u{2009}");
        assert_eq!(spans[2].link, Some(Link::File("trace.log".into())));
        assert_eq!(spans[2].text, "trace.log");
    }

    #[test]
    fn quotes_and_rules() {
        let blocks = parse("> quoted *words*\n\n---\n\nafter\n");
        assert!(matches!(&blocks[0], Block::Quote(spans) if plain(spans) == "quoted words"));
        assert_eq!(blocks[1], Block::Rule);
        assert!(matches!(&blocks[2], Block::Paragraph(_)));
    }
}
