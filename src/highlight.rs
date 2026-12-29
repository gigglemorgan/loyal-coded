use gpui::*;
use std::ops::Range;
use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter};

const COLORS: &[(&str, u32)] = &[
    ("keyword", 0x569cd6),
    ("function", 0xdcdcaa),
    ("type", 0x4ec9b0),
    ("string", 0xce9178),
    ("comment", 0x6a9955),
    ("constant", 0xb5cea8),
    ("property", 0x9cdcfe),
    ("attribute", 0xc586c0),
];

pub type Spans = Vec<(Range<usize>, u32)>;

// Her satır için renkli aralıkları döndürür
pub fn highlight(path: &str, src: &str) -> Vec<Spans> {
    let mut lines: Vec<Spans> = src.split('\n').map(|_| Vec::new()).collect();
    if !path.ends_with(".rs") || src.len() > 200_000 {
        return lines;
    }
    let Ok(mut config) = HighlightConfiguration::new(
        tree_sitter_rust::LANGUAGE.into(),
        "rust",
        tree_sitter_rust::HIGHLIGHTS_QUERY,
        "",
        "",
    ) else {
        return lines;
    };
    let names: Vec<&str> = COLORS.iter().map(|c| c.0).collect();
    config.configure(&names);

    let mut highlighter = Highlighter::new();
    let Ok(events) = highlighter.highlight(&config, src.as_bytes(), None, |_| None) else {
        return lines;
    };
    let mut stack = Vec::new();
    let (mut line, mut line_start) = (0, 0);
    for event in events.flatten() {
        match event {
            HighlightEvent::HighlightStart(h) => stack.push(COLORS[h.0].1),
            HighlightEvent::HighlightEnd => {
                stack.pop();
            }
            HighlightEvent::Source { start, end } => {
                let mut pos = start;
                for part in src[start..end].split_inclusive('\n') {
                    let len = part.trim_end_matches(['\r', '\n']).len();
                    if let Some(&color) = stack.last() {
                        if len > 0 {
                            lines[line].push((pos - line_start..pos - line_start + len, color));
                        }
                    }
                    pos += part.len();
                    if part.ends_with('\n') {
                        line += 1;
                        line_start = pos;
                    }
                }
            }
        }
    }
    lines
}

// Tabları 4 boşluk yapıp renkleri yazıya uygular
pub fn styled(line: &str, spans: Option<&Spans>) -> StyledText {
    let shift = |i: usize| i + line[..i].matches('\t').count() * 3;
    let highlights: Vec<(Range<usize>, HighlightStyle)> = spans
        .into_iter()
        .flatten()
        .map(|(r, color)| {
            let style = HighlightStyle {
                color: Some(rgb(*color).into()),
                ..Default::default()
            };
            (shift(r.start)..shift(r.end), style)
        })
        .collect();
    StyledText::new(line.replace('\t', "    ")).with_highlights(highlights)
}
