//! Compare words without flattening the syntax colors of the original spans.
use ratatui::{
    style::Color,
    text::{
        Line,
        Span,
    },
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

const MAX_WORDS: usize = 128;
pub(super) const REMOVED: Color = Color::Rgb(86, 42, 48);
pub(super) const ADDED: Color = Color::Rgb(31, 73, 52);

pub(super) fn emphasize(old: &mut Line<'static>, new: &mut Line<'static>) {
    let left = old.to_string();
    let right = new.to_string();
    fn words(s: &str) -> Vec<(usize, &str)> {
        s.split_word_bound_indices().take(MAX_WORDS + 1).collect()
    }
    let a = words(&left[1..]);
    let b = words(&right[1..]);
    if a.len().max(b.len()) > MAX_WORDS {
        return;
    }

    // Bounded longest common subsequence. Unmatched tokens are the edits.
    let stride = b.len() + 1;
    let mut scores = vec![0u8; (a.len() + 1) * stride];
    for (i, x) in a.iter().enumerate().rev() {
        for (j, y) in b.iter().enumerate().rev() {
            let k = i * stride + j;
            scores[k] = if x.1 == y.1 {
                1 + scores[k + stride + 1]
            } else {
                scores[k + stride].max(scores[k + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut removed = Vec::new();
    let mut added = Vec::new();
    while i < a.len() || j < b.len() {
        let k = i * stride + j;
        if i < a.len() && j < b.len() && a[i].1 == b[j].1 {
            i += 1;
            j += 1;
        } else if j == b.len() || (i < a.len() && scores[k + stride] >= scores[k + 1]) {
            removed.push(a[i].0..a[i].0 + a[i].1.len());
            i += 1;
        } else {
            added.push(b[j].0..b[j].0 + b[j].1.len());
            j += 1;
        }
    }
    paint(old, &removed, REMOVED);
    paint(new, &added, ADDED);
}

fn paint(line: &mut Line<'static>, edits: &[Range<usize>], color: Color) {
    let mut edits = edits.iter().peekable();
    let mut offset = 0;
    let mut spans = vec![line.spans[0].clone()];
    for span in &line.spans[1..] {
        let end = offset + span.content.len();
        let mut pos = offset;
        while pos < end {
            while edits.next_if(|r| r.end <= pos).is_some() {}
            let (next, style) = match edits.peek() {
                Some(r) if r.start <= pos => (end.min(r.end), span.style.bg(color)),
                Some(r) => (end.min(r.start), span.style),
                None => (end, span.style),
            };
            spans.push(Span::styled(
                span.content[pos - offset..next - offset].to_owned(),
                style,
            ));
            pos = next;
        }
        offset = end;
    }
    line.spans = spans;
}
