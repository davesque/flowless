use super::{
    layout::Cell,
    schema::boolean,
};
use ratatui::{
    style::Style,
    text::Span,
};

pub(super) fn style(header: bool, color: bool, value: &str) -> Style {
    if !color {
        Style::default()
    } else if header {
        Style::default().cyan().bold()
    } else if boolean(value) {
        Style::default().blue()
    } else {
        Style::default()
    }
}
impl Cell<'_> {
    pub(super) fn span(self, style: Style) -> Span<'static> {
        let mut text = String::with_capacity(self.before + self.shown.len() + self.after);
        text.extend(std::iter::repeat_n(' ', self.before));
        text.push_str(&self.shown);
        text.extend(std::iter::repeat_n(' ', self.after));
        Span::styled(text, style)
    }
}
