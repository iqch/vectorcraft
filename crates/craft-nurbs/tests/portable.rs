#![allow(clippy::unwrap_used, clippy::expect_used)]
use craft_nurbs::{ControlPoint, NodeId, NurbsPath, areas, geom::{Affine, Point, Rect, Shape, PathData}, model::{Appearance, Curve, Object, ObjectSet, PathSource}, prepare::PreparedRegion, raster::{self, Request}, region::Region, sdf_meta};
use craft_nurbs::color::{Color, Paint};
use std::collections::BTreeMap;

fn curve(lo: f64, hi: f64) -> Curve {
    let points = [(lo, lo), (hi, lo), (hi, hi), (lo, hi)].into_iter().map(|(x,y)| ControlPoint::new(Point::new(x,y), 1.0)).collect();
    Curve { path: NurbsPath::with_topology(points, vec![0,1,2,3], true).unwrap(), xf: Affine::IDENTITY, appearance: Appearance::default(), colored: None, opacity: 1.0, visible: true }
}
fn request(x: i32, y: i32, width: u32, height: u32) -> Request {
    Request { view: Affine::IDENTITY, x, y, width, height, threads: 1 }
}
#[test]
fn native_storage_and_region() {
    let set = ObjectSet { objects: BTreeMap::from([(NodeId(1), Object::Curve(curve(1.0,30.0))), (NodeId(2), Object::Curve(curve(10.0,20.0)))]) };
    let text = serde_json::to_string(&set).unwrap();
    let decoded: ObjectSet = serde_json::from_str(&text).unwrap();
    assert_eq!(decoded, set);
    let mut wire: serde_json::Value = serde_json::from_str(&text).unwrap();
    wire["version"] = 999.into();
    assert!(serde_json::from_value::<ObjectSet>(wire).is_err());
    let region = PreparedRegion::new(&Region::new(NodeId(1),NodeId(2)), &decoded, 0.05).unwrap();
    let image = region.rasterize(request(0,0,32,32), &Paint::solid(Color::WHITE)).unwrap();
    assert_eq!(image.pixels.len(), 32*32*4);
    assert!(image.pixels.chunks_exact(4).any(|p| p[3] > 0));
}
#[test]
fn roi_uses_global_pixel_coordinates() {
    let outline = Rect::new(2.0, 3.0, 29.0, 27.0).to_path(0.01);
    let paint = |p: Point| [p.x as f32 / 32.0, p.y as f32 / 32.0, 0.5, 0.7];
    let full = raster::rasterize_fill(&outline, request(0,0,32,32), false, paint).unwrap();
    let roi = raster::rasterize_fill(&outline, request(5,8,16,11), false, paint).unwrap();
    for y in 0..11 {
        assert_eq!(&full.pixels[((y+8)*32+5)*4..((y+8)*32+21)*4], &roi.pixels[y*16*4..(y+1)*16*4]);
    }
}
struct Ids(u64);
impl areas::AreaHost<areas::ImageResource> for Ids {
    fn allocate_id(&mut self) -> Result<NodeId, String> { self.0 += 1; Ok(NodeId(self.0)) }
    fn is_shared(&self, _: areas::MaterialRef) -> bool { false }
    fn external_material(&self, _: areas::MaterialRef) -> Option<areas::Material> { None }
}
#[test]
fn partition_keeps_face_id() {
    let set = ObjectSet { objects: BTreeMap::from([(NodeId(1), Object::Curve(curve(1.0,30.0)))]) };
    let mut spec = areas::Areas::new(NodeId(1), vec![], NodeId(3));
    let input = set.area_inputs(&spec).unwrap();
    let mut ids = Ids(10);
    areas::partition(&mut ids, NodeId(2), &mut spec, &input).unwrap();
    assert_eq!(spec.faces.len(), 1);
    let id = spec.faces[0].id;
    areas::partition(&mut ids, NodeId(2), &mut spec, &input).unwrap();
    assert_eq!(spec.faces[0].id, id);
    let json = serde_json::to_string(&spec).unwrap();
    assert_eq!(spec, serde_json::from_str::<areas::Areas>(&json).unwrap());
}
#[test]
fn meta_accepts_arbitrary_closed_paths() {
    let source = PathSource { path: PathData::from_bezpath(&Rect::new(8.0,8.0,24.0,24.0).to_path(0.01)), xf: Affine::IDENTITY, paint: Paint::solid(Color::WHITE), even_odd: false, opacity: 1.0, visible: true };
    let set = ObjectSet { objects: BTreeMap::from([(NodeId(1), Object::Path(source))]) };
    let spec = sdf_meta::Composition { method: sdf_meta::Method::Pixar, components: vec![sdf_meta::Component { source: NodeId(1), weight: 1.0, enabled: true }], radius: 3.0, threshold: 0.5, detail: 32, frame: Affine::IDENTITY, stroke: Appearance::default(), output: NodeId(3), outline: NodeId(4), sources: NodeId(5), problem: None };
    let prepared = sdf_meta::render(&spec, |id| set.meta_source(id)).unwrap();
    assert!(!prepared.outline.subpaths.is_empty());
    let image = raster::rasterize_meta(&prepared, request(0,0,32,32), 2).unwrap();
    assert!(image.pixels.chunks_exact(4).any(|p| p[3] > 0));
}
