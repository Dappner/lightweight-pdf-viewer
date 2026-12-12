//! ⌥⌘G Go to Page: type a page number and press Enter.

use eframe::egui::{Context, FontId, Id, Key, Margin, Modifiers, RichText, TextEdit, Ui};

use crate::theme::Palette;
use crate::widgets;

const WIDTH: f32 = 240.0;
const TOP: f32 = 80.0;

pub struct GoTo {
    text: String,
    /// How many pages the document has.
    pub pages: usize,
}

pub enum Outcome {
    /// Go to this page, counted from 0.
    Go(usize),
    Dismiss,
}

impl GoTo {
    pub fn new(pages: usize) -> Self {
        Self { text: String::new(), pages }
    }

    pub fn show(&mut self, ctx: &Context, palette: &Palette) -> Option<Outcome> {
        let width = WIDTH.min(ctx.content_rect().width() - 32.0);
        let modal = widgets::modal(ctx, Id::new("go_to"), TOP, 8, palette, |ui| self.contents(ui, width, palette));
        if modal.should_close() {
            return Some(Outcome::Dismiss);
        }
        modal.inner.map(Outcome::Go)
    }

    fn contents(&mut self, ui: &mut Ui, width: f32, palette: &Palette) -> Option<usize> {
        ui.set_width(width);
        // Taken before the field sees it: Enter would otherwise only end editing.
        let enter = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        ui.horizontal(|ui| {
            let count = format!("of {}", self.pages);
            let count_width = ui.painter().layout_no_wrap(count.clone(), FontId::proportional(13.0), palette.text_weak);
            let field = ui.add(
                TextEdit::singleline(&mut self.text)
                    .hint_text("Go to page…")
                    .font(FontId::proportional(15.0))
                    .text_color(palette.text)
                    .frame(false)
                    .margin(Margin::symmetric(6, 6))
                    .desired_width(width - count_width.size().x - 24.0),
            );
            field.request_focus();
            ui.label(RichText::new(count).color(palette.text_weak).size(13.0));
        });
        self.text.retain(|c| c.is_ascii_digit());
        enter.then(|| page(&self.text, self.pages)).flatten()
    }
}

/// The page `text` names (counted from 0) in a document of `pages`: the nearest there is to
/// the number typed, or `None` if it isn't a number.
fn page(text: &str, pages: usize) -> Option<usize> {
    if pages == 0 || text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // A number too long to parse is past the last page.
    let number = text.parse::<usize>().unwrap_or(usize::MAX);
    Some(number.clamp(1, pages) - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_numbers_count_from_one_and_stay_in_the_document() {
        assert_eq!(page("1", 800), Some(0));
        assert_eq!(page("42", 800), Some(41));
        assert_eq!(page("0", 800), Some(0));
        assert_eq!(page("801", 800), Some(799));
        assert_eq!(page("99999999999999999999999999", 800), Some(799));
        assert_eq!(page("", 800), None);
        assert_eq!(page("x", 800), None);
        assert_eq!(page("1", 0), None);
    }
}
