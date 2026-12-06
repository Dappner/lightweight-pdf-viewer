//! The chrome's shared pieces: icon buttons, the floating panel frame and the modal dialog,
//! so the tab strip, find bar, annotate bar and dialogs look and behave alike.

use eframe::egui::{
    Align2, Color32, Context, CornerRadius, CursorIcon, Frame, Id, Margin, Modal, ModalResponse, Rect, Response, Sense,
    Stroke, Ui, Vec2, vec2,
};

use crate::theme::Palette;

const BUTTON_RADIUS: u8 = 6;
const ICON_STROKE: f32 = 1.3;

/// Labels for controls whose keyboard gestures differ between platforms.
pub const fn platform_label(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") { mac } else { other }
}

/// An icon button in `rect`, shaded while `on` (a mode it toggles is active) or hovered.
/// Returns its response and the stroke to draw its icon with.
pub fn icon_button_at(ui: &mut Ui, rect: Rect, id: Id, on: bool, palette: &Palette) -> (Response, Stroke) {
    let response = ui.interact(rect, id, Sense::click());
    shade(ui, rect, response, on, palette)
}

/// [`icon_button_at`], laid out in the next `size` of `ui`.
pub fn icon_button(ui: &mut Ui, size: Vec2, on: bool, palette: &Palette) -> (Response, Stroke) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    shade(ui, rect, response, on, palette)
}

fn shade(ui: &Ui, rect: Rect, response: Response, on: bool, palette: &Palette) -> (Response, Stroke) {
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if on || response.hovered() {
        let fill = if on { palette.separator } else { palette.hover };
        ui.painter().rect_filled(rect, CornerRadius::same(BUTTON_RADIUS), fill);
    }
    let color = if on { palette.text } else { palette.text_weak };
    (response, Stroke::new(ICON_STROKE, color))
}

/// Paints the hover shade on an icon button whose menu is open, before its icon is drawn.
pub fn shade_open(ui: &Ui, rect: Rect, palette: &Palette) {
    ui.painter().rect_filled(rect, CornerRadius::same(BUTTON_RADIUS), palette.hover);
}

/// The outlined, rounded frame of a panel floating over the window.
pub fn panel_frame(palette: &Palette, radius: u8, margin: Margin) -> Frame {
    Frame::new()
        .fill(palette.content)
        .stroke(Stroke::new(1.0_f32, palette.separator))
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(margin)
}

/// A dialog centred `top` below the window's top edge over a dimmed window, holding what
/// `add` draws inside a `margin`.
pub fn modal<R>(
    ctx: &Context,
    id: Id,
    top: f32,
    margin: i8,
    palette: &Palette,
    add: impl FnOnce(&mut Ui) -> R,
) -> ModalResponse<R> {
    let area = Modal::default_area(id).anchor(Align2::CENTER_TOP, vec2(0.0, top));
    Modal::new(id)
        .area(area)
        .frame(panel_frame(palette, 10, Margin::same(margin)))
        .backdrop_color(Color32::from_black_alpha(60))
        .show(ctx, add)
}
