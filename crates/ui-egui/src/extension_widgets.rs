//! Local controls for extension panels, using the shared theme and icon registry.
use egui::{Rect, Response, Sense, Ui, Vec2};
use craft::behavior::IconId;
use craft::ui::primitives::{IconSpec, paint_icon as paint_shared};
use craft::ui::runtime::env::Env;
pub(crate) fn section_header(ui: &mut Ui, text: &str) { ui.label(egui::RichText::new(text).strong()); }
pub(crate) fn paint_icon(ui: &mut Ui, name: &'static str, rect: Rect, _color: egui::Color32) {
    let env = Env::of(ui);
    paint_shared(ui.painter(), &env.tokens, craft::ui::runtime::env::Direction::Ltr, rect, &IconSpec::svg(IconId::new(name)));
}
pub(crate) fn icon_button(ui: &mut Ui, icon: &'static str, tip: &str, selected: bool, size: f32) -> Response {
    icon_button_enabled(ui, icon, tip, selected, true, size)
}
pub(crate) fn icon_button_enabled(ui: &mut Ui, icon: &'static str, tip: &str, selected: bool, enabled: bool, size: f32) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
        if selected || response.hovered() { ui.painter().rect_filled(rect, 3.0, ui.visuals().widgets.hovered.bg_fill); }
        paint_icon(ui, icon, rect.shrink(3.0), ui.visuals().text_color());
        response.on_hover_text(tip)
    }).inner
}
pub fn popover<R>(resp: &Response, toggle: bool, content: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let ctx = &resp.ctx;
    let id = resp.id.with("popover");
    let frame = ctx.cumulative_frame_nr();
    let was_open = popover_is_open(ctx, resp.id);
    let mut open = if toggle {
        !was_open
    } else {
        // Popups (this one and those it opened) are on foreground layers; a click anywhere
        // else closes it. While the pointer is down or a panel paint drag is active, keep the
        // popover open so a Fill/Stroke proxy drag can finish (#3440).
        let pointer_down = ctx.input(|i| i.pointer.any_down());

        let click_pos = ctx.input(|i| i.pointer.any_click().then(|| i.pointer.interact_pos()).flatten());
        let clicked_anchor = click_pos.is_some_and(|pos| resp.rect.contains(pos));
        let clicked_elsewhere = !pointer_down
            && !clicked_anchor
            && click_pos.is_some_and(|pos| ctx.layer_id_at(pos).is_none_or(|l| l.order != egui::Order::Foreground));
        was_open && !clicked_elsewhere
    };
    let inner =
        egui::Popup::menu(resp).id(id).open_bool(&mut open).close_behavior(egui::PopupCloseBehavior::IgnoreClicks).show(content).map(|r| r.inner);
    ctx.data_mut(|d| {
        if open {
            d.insert_temp(id, frame);
        } else {
            d.remove::<u64>(id);
        }
    });
    inner
}

fn popover_is_open(ctx: &egui::Context, anchor: egui::Id) -> bool {
    ctx.data(|d| d.get_temp::<u64>(anchor.with("popover"))).is_some_and(|frame| frame.saturating_add(1) >= ctx.cumulative_frame_nr())
}
