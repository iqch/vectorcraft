//! Session UI resources exposed by the Python host. No Qt dependency for static icons.
use super::{
    Bound, HOST, Path, PathBuf, PyModule, PyModuleMethods, PyResult, PyRuntimeError, PyValueError, VectorcraftApp, host, pyfunction, wrap_pyfunction,
};
use std::sync::Arc;

type Rgba = (u8, u8, u8, u8);

pub(super) struct Icon {
    pixels: Arc<egui::ColorImage>,
    texture: Option<egui::TextureHandle>,
    mask: Option<egui::TextureHandle>,
    monochrome: bool,
    color: Option<Rgba>,
}

fn icon_path(root: &Path, name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name.len() > 256 || name.contains(['/', '\\', ':']) || name == "." || name == ".." {
        return Err("Use an icon file name without a directory".into());
    }
    let mut path = root.join("icons").join(name);
    if path.extension().is_none() {
        path.set_extension("png");
    }
    Ok(path)
}

fn assets_root() -> PathBuf {
    if let Some(path) = std::env::var_os("VECTORCRAFT_ASSETS").filter(|p| !p.is_empty()) {
        return path.into();
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.join("assets")))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"))
}

fn resolve(name: &str) -> Result<PathBuf, String> {
    icon_path(&assets_root(), name)
}

impl Icon {
    fn load(name: &str, monochrome: bool, color: Option<Rgba>, legacy_path: bool) -> Result<Self, String> {
        let path = if legacy_path && Path::new(name).is_absolute() { PathBuf::from(name) } else { resolve(name)? };
        let file = std::fs::File::open(&path).map_err(|e| format!("Cannot load icon {}: {e}", path.display()))?;
        if file.metadata().map_err(|e| e.to_string())?.len() > 4 * 1024 * 1024 {
            return Err("Icon file exceeds 4 MiB".into());
        }
        let pixels = if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
            use std::io::Read as _;
            let mut bytes = Vec::new();
            file.take(4 * 1024 * 1024 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            if bytes.len() > 4 * 1024 * 1024 {
                return Err("Icon file exceeds 4 MiB".into());
            }
            egui_extras::image::load_svg_bytes_with_size(
                &bytes,
                egui::load::SizeHint::Size { width: 128, height: 128, maintain_aspect_ratio: true },
                &Default::default(),
            )?
        } else {
            let mut reader = image::ImageReader::new(std::io::BufReader::new(file)).with_guessed_format().map_err(|e| e.to_string())?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(4096);
            limits.max_image_height = Some(4096);
            limits.max_alloc = Some(64 * 1024 * 1024);
            reader.limits(limits);
            let image = reader.decode().map_err(|e| e.to_string())?.thumbnail(128, 128).to_rgba8();
            egui::ColorImage::from_rgba_unmultiplied([image.width() as usize, image.height() as usize], image.as_raw())
        };
        Ok(Self { pixels: Arc::new(pixels), texture: None, mask: None, monochrome, color })
    }

    fn mask_pixels(&self) -> egui::ColorImage {
        let mut image = self.pixels.as_ref().clone();
        for pixel in &mut image.pixels {
            *pixel = egui::Color32::from_rgba_unmultiplied(255, 255, 255, pixel.a());
        }
        image
    }

    fn image(&mut self, ctx: &egui::Context, size: f32) -> egui::Image<'static> {
        let tint = self
            .color
            .map(|(r, g, b, a)| egui::Color32::from_rgba_unmultiplied(r, g, b, a))
            .unwrap_or_else(|| if self.monochrome { ctx.global_style().visuals.text_color() } else { egui::Color32::WHITE });
        let texture = if self.monochrome || self.color.is_some() {
            if self.mask.is_none() {
                self.mask = Some(ctx.load_texture("python-icon-mask", self.mask_pixels(), egui::TextureOptions::LINEAR));
            }
            self.mask.as_ref()
        } else {
            if self.texture.is_none() {
                self.texture = Some(ctx.load_texture("python-icon", self.pixels.clone(), egui::TextureOptions::LINEAR));
            }
            self.texture.as_ref()
        };
        let source_size = egui::vec2(self.pixels.size[0] as f32, self.pixels.size[1] as f32);
        let fitted = source_size * (size / source_size.max_elem().max(1.0));
        egui::Image::new((texture.map_or(egui::TextureId::default(), |t| t.id()), source_size)).fit_to_exact_size(fitted).tint(tint)
    }

    fn frame(&mut self, pixels: egui::ColorImage) {
        self.pixels = Arc::new(pixels);
        if self.mask.is_some() {
            let pixels = self.mask_pixels();
            if let Some(texture) = &mut self.mask {
                texture.set(pixels, egui::TextureOptions::LINEAR);
            }
        }
        if let Some(texture) = &mut self.texture {
            texture.set(self.pixels.clone(), egui::TextureOptions::LINEAR);
        }
    }
}

#[derive(Default)]
pub(super) struct UiState {
    repaint: bool,
    indicator: Option<Icon>,
    tooltip: String,
    visible: bool,
    main_window_id: Option<u64>,
}

impl UiState {
    pub(super) fn request_repaint(&mut self) {
        self.repaint = true;
    }
}

#[pyfunction]
fn _asset_path(name: String) -> PyResult<String> {
    let path = resolve(&name).map_err(PyValueError::new_err)?;
    if !path.is_file() {
        return Err(PyValueError::new_err(format!("Icon not found: {}", path.display())));
    }
    Ok(path.to_string_lossy().into_owned())
}

#[pyfunction]
#[pyo3(signature = (name, tooltip, monochrome, color=None))]
fn _status_icon(name: String, tooltip: String, monochrome: bool, color: Option<Rgba>) -> PyResult<()> {
    let icon = Icon::load(&name, monochrome, color, false).map_err(PyValueError::new_err)?;
    host(|h| {
        h.ui.indicator = Some(icon);
        h.ui.tooltip = tooltip;
        h.ui.visible = true;
        h.ui.repaint = true;
        Ok(())
    })
}

#[pyfunction]
fn _status_icon_visible(visible: bool) -> PyResult<()> {
    host(|h| {
        h.ui.visible = visible;
        h.ui.repaint = true;
        Ok(())
    })
}

#[pyfunction]
fn _status_icon_clear() -> PyResult<()> {
    host(|h| {
        h.ui.indicator = None;
        h.ui.visible = false;
        h.ui.repaint = true;
        Ok(())
    })
}

#[pyfunction]
#[pyo3(signature = (color=None, monochrome=false))]
fn _status_icon_color(color: Option<Rgba>, monochrome: bool) -> PyResult<()> {
    host(|h| {
        if let Some(icon) = &mut h.ui.indicator {
            icon.color = color;
            icon.monochrome = monochrome;
        }
        h.ui.repaint = true;
        Ok(())
    })
}

#[pyfunction]
fn _status_icon_frame(width: usize, height: usize, bytes: Vec<u8>) -> PyResult<()> {
    if width == 0 || height == 0 || width > 256 || height > 256 || bytes.len() != width * height * 4 {
        return Err(PyValueError::new_err("Invalid icon frame dimensions"));
    }
    host(|h| {
        if let Some(icon) = &mut h.ui.indicator {
            icon.frame(egui::ColorImage::from_rgba_unmultiplied([width, height], &bytes));
        }
        h.ui.repaint = true;
        Ok(())
    })
}

#[pyfunction]
fn _main_window_id() -> PyResult<u64> {
    host(|h| h.ui.main_window_id.ok_or_else(|| PyRuntimeError::new_err("Native window handle is unavailable on this platform")))
}

#[pyfunction]
#[pyo3(signature = (path, name, monochrome, color=None))]
fn _menu_icon(path: Vec<String>, name: String, monochrome: bool, color: Option<Rgba>) -> PyResult<()> {
    let glyph = is_glyph(&name);
    let icon = if name.is_empty() || glyph { None } else { Some(Icon::load(&name, monochrome, color, false).map_err(PyValueError::new_err)?) };
    host(|h| {
        if !h.paths.contains(&path) {
            return Err(PyValueError::new_err("Menu does not exist"));
        }
        if let Some(icon) = icon {
            h.menu_icons.insert(path.clone(), icon);
        } else {
            h.menu_icons.remove(&path);
        }
        if glyph {
            h.menu_glyphs.insert(path.clone(), name);
        } else {
            h.menu_glyphs.remove(&path);
        }
        h.ui.repaint = true;
        Ok(())
    })
}

pub(super) fn item_icon(name: &str, monochrome: bool, color: Option<Rgba>) -> PyResult<Option<Icon>> {
    if name.is_empty() || is_glyph(name) || name.chars().count() == 1 && !resolve(name).is_ok_and(|p| p.is_file()) {
        return Ok(None);
    }
    Icon::load(name, monochrome, color, true).map(Some).map_err(PyValueError::new_err)
}

// Emoji may contain variation selectors, skin tones and joiners, not just one scalar.
fn is_glyph(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 32
        && name.chars().all(|c| matches!(c as u32, 0x200d | 0x20e3 | 0xfe0e..=0xfe0f | 0x2190..=0x2bff | 0x1f000..=0x1faff | 0xe0020..=0xe007f))
}

pub(super) fn install(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(_asset_path, module)?)?;
    module.add_function(wrap_pyfunction!(_status_icon, module)?)?;
    module.add_function(wrap_pyfunction!(_status_icon_visible, module)?)?;
    module.add_function(wrap_pyfunction!(_status_icon_clear, module)?)?;
    module.add_function(wrap_pyfunction!(_status_icon_color, module)?)?;
    module.add_function(wrap_pyfunction!(_status_icon_frame, module)?)?;
    module.add_function(wrap_pyfunction!(_main_window_id, module)?)?;
    module.add_function(wrap_pyfunction!(_menu_icon, module)?)?;
    Ok(())
}

pub fn menu_button(ui: &mut egui::Ui, path: &[String], text: egui::RichText) -> egui::Button<'static> {
    let glyph = HOST.with(|h| h.borrow().menu_glyphs.get(path).cloned());
    let text = match glyph {
        Some(glyph) => egui::RichText::new(format!("{glyph}  {}", text.text())),
        None => text,
    };
    let image = HOST.with(|h| h.borrow_mut().menu_icons.get_mut(path).map(|icon| icon.image(ui.ctx(), 16.0)));
    match image {
        Some(image) => egui::Button::image_and_text(image, text).image_tint_follows_text_color(false),
        None => egui::Button::new(text),
    }
}

pub(super) fn item_image(id: u64, ctx: &egui::Context) -> Option<egui::Image<'static>> {
    HOST.with(|h| h.borrow_mut().items.iter_mut().find(|i| i.id == id).and_then(|i| i.image.as_mut()).map(|icon| icon.image(ctx, 16.0)))
}

/// The hint text's remaining area and the indicator's painted bounds.
pub struct IndicatorLayout {
    pub text: egui::Rect,
    pub icon: Option<egui::Rect>,
}

/// Paints at the right end without changing the enclosing bar's minimum width.
pub fn indicator(ui: &mut egui::Ui) -> IndicatorLayout {
    let available = ui.available_rect_before_wrap();
    let mut layout = IndicatorLayout { text: available, icon: None };
    let size = (available.height() - 4.0).clamp(0.0, 24.0).min(available.width());
    if size <= 0.0 {
        return layout;
    }
    let content = HOST.with(|h| {
        let mut h = h.borrow_mut();
        let state = &mut h.ui;
        if !state.visible {
            return None;
        }
        let image = state.indicator.as_mut()?.image(ui.ctx(), size);
        Some((image, state.tooltip.clone()))
    });
    if let Some((image, tooltip)) = content {
        let center = egui::pos2(available.right() - size * 0.5, available.center().y);
        let rect = egui::Rect::from_center_size(center, egui::vec2(size, size));
        let icon_ui = ui.new_child(egui::UiBuilder::new().id_salt("python-status-icon").max_rect(rect));
        image.paint_at(&icon_ui, rect);
        icon_ui.interact(rect, icon_ui.scope_id().with("hover"), egui::Sense::hover()).on_hover_text(tooltip);
        layout.text.max.x = (rect.left() - 8.0).max(available.left());
        layout.icon = Some(rect);
    }
    layout
}

pub(super) fn refresh_window(app: &VectorcraftApp) {
    HOST.with(|h| h.borrow_mut().ui.main_window_id = app.services.main_window_id);
}

pub(super) fn repaint(ctx: &egui::Context) {
    if HOST.with(|h| std::mem::take(&mut h.borrow_mut().ui.repaint)) {
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::python::Host;
    #[test]
    fn emoji_icons_are_glyphs_and_asset_names_are_files() {
        for name in ["🐍", "⚙️", "👩‍💻", "👍🏽"] {
            assert!(is_glyph(name));
            assert!(item_icon(name, false, None).unwrap().is_none());
        }
        for name in ["", "tools", "tools.svg", "🐍.png"] {
            assert!(!is_glyph(name));
        }
    }
    #[test]
    fn menu_emoji_assignment_can_be_replaced_and_removed() {
        HOST.with(|h| {
            let mut h = h.borrow_mut();
            h.active = true;
            h.paths.push(vec!["Python Tools".into()]);
        });
        let path = vec!["Python Tools".into()];
        _menu_icon(path.clone(), "\u{1f40d}".into(), false, None).unwrap();
        HOST.with(|h| assert_eq!(h.borrow().menu_glyphs.get(&path).map(String::as_str), Some("\u{1f40d}")));
        _menu_icon(path.clone(), "\u{2699}\u{fe0f}".into(), false, None).unwrap();
        _menu_icon(path.clone(), String::new(), false, None).unwrap();
        HOST.with(|h| {
            assert!(!h.borrow().menu_glyphs.contains_key(&path));
            *h.borrow_mut() = Host::default();
        });
    }
    #[test]
    fn indicator_uses_the_hint_bar_without_narrowing_the_dock() {
        HOST.with(|h| {
            let mut h = h.borrow_mut();
            h.ui.visible = true;
            h.ui.indicator = Some(Icon {
                pixels: Arc::new(egui::ColorImage::from_rgba_unmultiplied([1, 1], &[255, 0, 0, 255])),
                texture: None,
                mask: None,
                monochrome: false,
                color: None,
            });
        });
        let ctx = egui::Context::default();
        let mut hints = egui::Rect::NOTHING;
        let mut readouts = egui::Rect::NOTHING;
        let mut dock = egui::Rect::NOTHING;
        let mut text_right = 0.0;
        let mut icon_left = 0.0;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            readouts = egui::Panel::bottom("test-readouts").exact_size(24.0).show(ui, |_| {}).response.rect;
            hints = egui::Panel::bottom("test-hints")
                .exact_size(28.0)
                .show(ui, |ui| {
                    let area = indicator(ui);
                    icon_left = area.icon.expect("the indicator is visible").left();
                    let response = ui.scope_builder(egui::UiBuilder::new().max_rect(area.text), |ui| {
                        ui.add(egui::Label::new("Hint text ".repeat(2048)).truncate())
                    });
                    text_right = response.inner.rect.right();
                })
                .response
                .rect;
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                dock = ui.available_rect_before_wrap();
            });
        });
        output.textures_delta.clear();
        assert!(hints.bottom() <= readouts.top());
        assert!(dock.bottom() <= hints.top());
        assert!((dock.width() - hints.width()).abs() < 1.0);
        assert!(text_right < icon_left, "hint text leaves a gap before the indicator");
        HOST.with(|h| *h.borrow_mut() = Host::default());
    }
    #[test]
    fn icon_names_are_resolved_inside_icons_and_default_to_png() {
        let root = Path::new("assets");
        assert_eq!(icon_path(root, "busy").unwrap(), root.join("icons/busy.png"));
        assert_eq!(icon_path(root, "busy.svg").unwrap(), root.join("icons/busy.svg"));
        for name in ["", "..", "../outside", "folder/icon", "C:\\icon.png"] {
            assert!(icon_path(root, name).is_err());
        }
    }
    #[test]
    fn recoloring_preserves_alpha_instead_of_multiplying_original_colors() {
        let mut icon = Icon {
            pixels: Arc::new(egui::ColorImage::from_rgba_unmultiplied([1, 1], &[0, 0, 0, 128])),
            texture: None,
            mask: None,
            monochrome: false,
            color: None,
        };
        assert_eq!(icon.mask_pixels().pixels[0].to_srgba_unmultiplied(), [255, 255, 255, 128]);
        icon.frame(egui::ColorImage::from_rgba_unmultiplied([1, 1], &[255, 0, 0, 64]));
        assert_eq!(icon.mask_pixels().pixels[0].a(), 64);
    }
}
