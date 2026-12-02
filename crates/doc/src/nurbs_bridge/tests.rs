use super::*;
use hcolor::{Color, Gradient, GradientKind, GradientPaint, GradientStop, Paint};
use hgeom::{Anchor, AnchorKind, PathData, Point, SubPath};

#[test]
fn nurbs_bridge_preserves_editable_handles_and_wire_data() {
    let anchor = Anchor { p: Point::new(2.0, 3.0), h_in: Point::new(-7.0, 4.0), h_out: Point::new(8.0, 9.0), kind: AnchorKind::Smooth };
    let path = PathData::new(vec![
        SubPath::new(vec![anchor, Anchor::corner(Point::new(12.0, 2.0))], true),
        SubPath::new(vec![Anchor::corner(Point::new(40.0, 2.0))], false),
    ]);
    let neutral = path.to_nurbs();
    assert_eq!(path, PathData::from_nurbs(&neutral));
    assert_eq!(serde_json::to_value(&path).unwrap(), serde_json::to_value(&neutral).unwrap());
}

#[test]
fn nurbs_bridge_preserves_paint_models_links_alpha_and_geometry() {
    let mut stop = GradientStop::new(0.23, Color::cmyk(0.2, 0.3, 0.4, 0.1));
    stop.opacity = 0.37;
    stop.midpoint = 0.73;
    stop.swatch = Some("Press spot".into());
    stop.tint = 0.42;
    stop.plates = Some([0.1, 0.2, 0.3, 0.4]);
    let mut paint = GradientPaint::new(Gradient::new(GradientKind::Conic, vec![stop, GradientStop::new(1.0, Color::lab(52.0, -13.0, 23.0))]));
    paint.angle = 32.5;
    paint.swatch = Some("Gradient swatch".into());
    let colors = [Color::rgb(0.1, 0.2, 0.3), Color::cmyk(0.2, 0.3, 0.4, 0.5), Color::gray(0.3), Color::lab(42.0, -12.0, 25.0)];
    for c in colors {
        assert_eq!(c, Color::from_nurbs(&c.to_nurbs()));
    }
    for p in [
        Paint::Gradient(Box::new(paint)),
        Paint::Pattern { pattern: "Raster pattern".into(), xf: hgeom::Affine::translate((10.0, 20.0)) },
        Paint::Solid { color: colors[1], swatch: Some("Ink".into()), tint: 0.32 },
        Paint::None,
    ] {
        let neutral = p.to_nurbs();
        assert_eq!(p, Paint::from_nurbs(&neutral));
        assert_eq!(serde_json::to_value(&p).unwrap(), serde_json::to_value(&neutral).unwrap());
    }
}

#[test]
fn nurbs_bridge_cms_preserves_wide_gamut_and_restores_previous_context() {
    use hcolor::cms;
    let original = ncolor::cms::active_settings();
    let settings = cms::ColorSettings { rgb: cms::DISPLAY_P3.into(), ..Default::default() };
    let host = std::sync::Arc::new(cms::Cms::new(&settings).unwrap());
    cms::with_active(host, || {
        with_cms(|| {
            for color in [Color::rgb(0.8, 0.2, 0.1), Color::cmyk(0.2, 0.3, 0.1, 0.1), Color::lab(50.0, 20.0, -15.0)] {
                let a = color.to_rgb();
                let b = color.to_nurbs().to_rgb();
                assert!(a.iter().zip(b).all(|(x, y)| (*x - y).abs() < 1e-5), "{a:?} != {b:?}");
            }
            Ok(())
        })
        .unwrap();
    });
    assert_eq!(original, ncolor::cms::active_settings());
}

#[test]
fn nurbs_bridge_registers_host_icc_in_separate_library_registry() {
    use hcolor::cms;
    let bytes = cms::icc_bytes(cms::DISPLAY_P3).unwrap();
    let info = cms::register_icc(&bytes, Some("NURBS adapter custom RGB test".into())).unwrap();
    let host = std::sync::Arc::new(cms::Cms::new(&cms::ColorSettings { rgb: info.name, ..Default::default() }).unwrap());
    cms::with_active(host, || {
        with_cms(|| {
            let color = Color::rgb(0.7, 0.3, 0.15);
            let a = color.to_rgb();
            let b = color.to_nurbs().to_rgb();
            assert!(a.iter().zip(b).all(|(x, y)| (*x - y).abs() < 1e-5));
            Ok(())
        })
        .unwrap()
    });
}

#[test]
fn nurbs_bridge_keeps_existing_colored_stroke_serialization() {
    let stroke = crate::nurbs_color::ColorStroke::default();
    let wire = serde_json::to_value(&stroke).unwrap();
    let neutral: craft_nurbs::colored::ColorStroke = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(wire, serde_json::to_value(neutral).unwrap());
    assert_eq!(stroke, serde_json::from_value(wire).unwrap());
}

#[test]
fn nurbs_bridge_keeps_existing_area_documents_readable() {
    use crate::nurbs_areas::{Areas, Material};
    let mut areas: Areas = Areas::new(crate::NodeId(1), vec![crate::NodeId(2)], crate::NodeId(3));
    areas.add_material(Material::Paint { paint: Paint::solid(Color::cmyk(0.1, 0.2, 0.3, 0.4)) }).unwrap();
    let wire = serde_json::to_value(&areas).unwrap();
    let neutral: craft_nurbs::areas::Areas<crate::Appearance, crate::ImageObject> = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(wire, serde_json::to_value(&neutral).unwrap());
    assert_eq!(areas, serde_json::from_value(wire).unwrap());
}
