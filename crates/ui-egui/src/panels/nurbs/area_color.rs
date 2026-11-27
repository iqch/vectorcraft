//! Small live colour picker with adjacent copy/eyedropper actions.
use egui::{
    Color32, Sense, Stroke, Ui, Vec2,
    ecolor::{Hsva, HsvaGamma},
    epaint::Mesh,
};

fn icon_button(ui: &mut Ui, name: &'static str, tooltip: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    let tokens = ui.visuals().clone();
    if response.hovered() {
        ui.painter().rect_filled(rect, 3.0, tokens.widgets.hovered.bg_fill);
    }
    crate::extension_widgets::paint_icon(ui, name, rect.shrink(3.0), tokens.text_color());
    response.on_hover_text(tooltip).clicked()
}

fn gradient_quad(mesh: &mut Mesh, rect: egui::Rect, colors: [Color32; 4]) {
    let start = mesh.vertices.len() as u32;
    for (point, color) in [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()].into_iter().zip(colors) {
        mesh.colored_vertex(point, color);
    }
    mesh.add_triangle(start, start + 1, start + 2);
    mesh.add_triangle(start, start + 2, start + 3);
}

/// Returns (RGB changed, eyedropper requested). Pointer movement applies immediately.
pub(super) fn picker(ui: &mut Ui, color: &mut Color32) -> (bool, bool) {
    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_width(280.0);
        picker_contents(ui, color)
    })
    .inner
}

fn picker_contents(ui: &mut Ui, color: &mut Color32) -> (bool, bool) {
    let id = ui.scope_id().with("area-hsv-gamma");
    let mut hsv =
        ui.ctx().data(|d| d.get_temp::<HsvaGamma>(id)).unwrap_or_else(|| HsvaGamma::from(Hsva::from_srgb([color.r(), color.g(), color.b()])));
    let rgb = Hsva::from(hsv).to_srgba_unmultiplied();
    if [rgb[0], rgb[1], rgb[2]] != [color.r(), color.g(), color.b()] {
        hsv = HsvaGamma::from(Hsva::from_srgb([color.r(), color.g(), color.b()]));
    }
    let before = *color;
    let before_hsv = hsv;
    let mut channels = [color.r(), color.g(), color.b()];
    let mut eyedropper = false;
    ui.horizontal(|ui| {
        let mut numeric = ui.global_style().visuals.numeric_color_space;
        if numeric.toggle_button_ui(ui).changed() {
            ui.ctx().all_styles_mut(|style| style.visuals.numeric_color_space = numeric);
        }
        if icon_button(ui, "copy", "Copy Color") {
            let text = match numeric {
                egui::style::NumericColorSpace::GammaByte => format!("{}, {}, {}", channels[0], channels[1], channels[2]),
                egui::style::NumericColorSpace::Linear => {
                    let rgb = Hsva::from(hsv).to_rgba_unmultiplied();
                    format!("{:.6}, {:.6}, {:.6}", rgb[0], rgb[1], rgb[2])
                }
            };
            ui.copy_text(text);
        }
        eyedropper = icon_button(ui, "pipette", "Pick an Object's Fill Color");
        let mut changed = false;
        match numeric {
            egui::style::NumericColorSpace::GammaByte => {
                for (channel, label) in channels.iter_mut().zip(["R ", "G ", "B "]) {
                    changed |= ui.add(egui::DragValue::new(channel).range(0..=255).speed(0.5).prefix(label)).changed();
                }
                if changed {
                    hsv = HsvaGamma::from(Hsva::from_srgb(channels));
                }
            }
            egui::style::NumericColorSpace::Linear => {
                let mut rgb = Hsva::from(hsv).to_rgba_unmultiplied();
                for (channel, label) in rgb.iter_mut().take(3).zip(["R ", "G ", "B "]) {
                    changed |= ui.add(egui::DragValue::new(channel).range(0.0..=1.0).speed(0.001).prefix(label)).changed();
                }
                if changed {
                    hsv = HsvaGamma::from(Hsva::from_rgb([rgb[0], rgb[1], rgb[2]]));
                }
            }
        }
    });
    // Keep hit geometry fixed while RGB values and their text widths change.
    let width = 280.0;
    let (preview, _) = ui.allocate_exact_size(egui::vec2(width, 18.0), Sense::hover());
    egui::color_picker::show_color_at(ui.painter(), Color32::from(hsv), preview);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, width), Sense::click_and_drag());
    if (response.is_pointer_button_down_on() || response.dragged() || response.clicked())
        && let Some(at) = response.interact_pointer_pos()
    {
        hsv.s = ((at.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        hsv.v = (1.0 - (at.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
    }
    ui.painter().add(egui::Shape::mesh(saturation_value_mesh(rect, hsv.h)));
    let at = egui::pos2(rect.left() + hsv.s * rect.width(), rect.bottom() - hsv.v * rect.height());
    ui.painter().circle_filled(at, 8.0, Color32::from(hsv));
    ui.painter().circle_stroke(at, 9.0, Stroke::new(2.0, Color32::BLACK));
    ui.painter().circle_stroke(at, 8.0, Stroke::new(1.0, Color32::WHITE));
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 18.0), Sense::click_and_drag());
    if (response.is_pointer_button_down_on() || response.dragged() || response.clicked())
        && let Some(at) = response.interact_pointer_pos()
    {
        hsv.h = ((at.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
    }
    let mut mesh = Mesh::default();
    for index in 0..36 {
        let a = index as f32 / 36.0;
        let b = (index + 1) as f32 / 36.0;
        let left = Color32::from(HsvaGamma { h: a, s: 1.0, v: 1.0, a: 1.0 });
        let right = Color32::from(HsvaGamma { h: b, s: 1.0, v: 1.0, a: 1.0 });
        let part = egui::Rect::from_min_max(
            egui::pos2(rect.left() + a * rect.width(), rect.top()),
            egui::pos2(rect.left() + b * rect.width(), rect.bottom()),
        );
        gradient_quad(&mut mesh, part, [left, right, right, left]);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    let x = rect.left() + hsv.h * rect.width();
    ui.painter().line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())], Stroke::new(2.0, Color32::WHITE));
    let rgb = Hsva::from(hsv).to_srgba_unmultiplied();
    *color = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    ui.ctx().data_mut(|d| d.insert_temp(id, hsv));
    if hsv != before_hsv {
        ui.ctx().request_repaint();
    }
    (*color != before, eyedropper)
}

fn saturation_value_mesh(rect: egui::Rect, hue: f32) -> Mesh {
    // Sample the same gamma-adjusted HSV function used by pointer picking.
    // Four corner colours cannot represent this two-dimensional gradient.
    const STEPS: u32 = 36;
    let mut mesh = Mesh::default();
    for row in 0..=STEPS {
        let v = 1.0 - row as f32 / STEPS as f32;
        for column in 0..=STEPS {
            let s = column as f32 / STEPS as f32;
            let point = egui::pos2(rect.left() + s * rect.width(), rect.top() + (1.0 - v) * rect.height());
            mesh.colored_vertex(point, Color32::from(HsvaGamma { h: hue, s, v, a: 1.0 }));
            if row < STEPS && column < STEPS {
                let top_left = row * (STEPS + 1) + column;
                let bottom_left = top_left + STEPS + 1;
                mesh.add_triangle(top_left, top_left + 1, bottom_left);
                mesh.add_triangle(top_left + 1, bottom_left + 1, bottom_left);
            }
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, color: &mut Color32, events: Vec<egui::Event>) -> (bool, egui::Rect, Vec<egui::epaint::Vertex>) {
        let mut changed = false;
        let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            changed = picker(ui, color).0;
        });
        output.textures_delta.clear();
        let mesh = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.vertices.len() == 37 * 37 => Some(mesh),
                _ => None,
            })
            .expect("saturation/value field");
        let rect = egui::Rect::from_min_max(mesh.vertices.first().unwrap().pos, mesh.vertices.last().unwrap().pos);
        (changed, rect, mesh.vertices.clone())
    }

    #[test]
    fn drag_matches_visible_colors_without_release_or_layout_jumps() {
        let ctx = crate::testing::ui_context();
        craft::ui::primitives::register_app_icons(&crate::icons::APP_ICONS);
        let mut color = Color32::YELLOW;
        frame(&ctx, &mut color, vec![]);
        let (_, rect, _) = frame(&ctx, &mut color, vec![]);
        let point = rect.min + rect.size() / 3.0;
        let press = egui::Event::PointerButton { pos: point, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() };
        let (changed, pressed_rect, mesh) = frame(&ctx, &mut color, vec![egui::Event::PointerMoved(point), press]);
        assert!(changed);
        assert_eq!(rect, pressed_rect);
        assert_eq!(color, mesh[12 * 37 + 12].color, "selected colour must match the displayed field");
        let point = rect.min + rect.size() * 0.75;
        let (changed, dragged_rect, mesh) = frame(&ctx, &mut color, vec![egui::Event::PointerMoved(point)]);
        assert!(changed, "colour must update while the mouse is still held");
        assert_eq!(rect, dragged_rect);
        assert_eq!(color, mesh[27 * 37 + 27].color);
        let release = egui::Event::PointerButton { pos: point, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() };
        frame(&ctx, &mut color, vec![release]);
        let committed = color;
        assert!(!frame(&ctx, &mut color, vec![]).0);
        assert_eq!(color, committed);
    }
}
