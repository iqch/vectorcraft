//! Exact raster whitelist semantics, with source visibility and clip geometry preserved.
use serde_json::{Value, json};
use vectorcraft_color::{Color, Paint};
use vectorcraft_doc::{Node, NodeId, NodeKind};
use vectorcraft_geom::FillRule;

use crate::Session;

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width":100,"height":100})).unwrap();
    s.edit("Fixture layer", |doc, _| {
        let id = doc.layers.first().unwrap().id;
        doc.node_mut(id).unwrap().name = Some("Root".into());
        Ok(())
    })
    .unwrap();
    rectangle(&mut s, "AREA", [0, 0, 100, 100], "#ffffff");
    s
}

fn rectangle(s: &mut Session, name: &str, [x, y, width, height]: [u32; 4], color: &str) -> NodeId {
    let result = s.execute("shape.rectangle", &json!({"name":name,"x":x,"y":y,"width":width,"height":height})).unwrap();
    let id = NodeId(result["id"].as_u64().unwrap());
    s.edit("Fixture paint", |doc, _| {
        let node = doc.node_mut(id).unwrap();
        node.appearance.set_fill(Paint::solid(Color::from_hex(color).unwrap()));
        node.appearance.set_stroke(Paint::None);
        Ok(())
    })
    .unwrap();
    id
}

fn group(s: &mut Session, ids: &[NodeId], name: &str, clip: bool, compound: bool) -> NodeId {
    s.edit("Fixture group", |doc, _| {
        let id = doc.alloc_id();
        doc.wrap(ids, |children| {
            let mut node = if compound { Node::new(id, NodeKind::Compound { children, rule: FillRule::EvenOdd }) } else { Node::group(id, children) };
            node.name = Some(name.into());
            node.set_clips(clip);
            if compound {
                node.appearance.set_fill(Paint::solid(Color::from_hex("#ff0000").unwrap()));
                node.appearance.set_stroke(Paint::None);
            }
            node
        })
        .unwrap();
        Ok(id)
    })
    .unwrap()
}

fn render(s: &mut Session, objects: Option<Value>) -> image::RgbaImage {
    let mut params = json!({"name":"AREA","width":100,"height":100,"exclude":true});
    if let Some(objects) = objects {
        params["objects"] = objects;
    }
    let result = s.execute("document.rasterRegion", &params).unwrap();
    let bytes = vectorcraft_format::base64_decode(result["dataBase64"].as_str().unwrap()).unwrap();
    image::load_from_memory(&bytes).unwrap().to_rgba8()
}

#[test]
fn explicit_list_shows_hidden_ancestors_without_showing_siblings() {
    let mut s = session();
    let red = rectangle(&mut s, "Red", [0, 0, 40, 100], "#ff0000");
    let blue = rectangle(&mut s, "Blue", [60, 0, 40, 100], "#0000ff");
    let parent = group(&mut s, &[red, blue], "Hidden", false, false);
    s.edit("Fixture hidden group", |doc, _| {
        doc.node_mut(parent).unwrap().visible = false;
        Ok(())
    })
    .unwrap();
    assert_eq!(render(&mut s, None).get_pixel(20, 50).0[3], 0);
    let image = render(&mut s, Some(json!(["#Root/Hidden", "#Root/Hidden.Red"])));
    assert_eq!(image.get_pixel(20, 50).0, [255, 0, 0, 255]);
    assert_eq!(image.get_pixel(80, 50).0[3], 0);
    assert!(!s.doc().unwrap().doc.node(parent).unwrap().visible);
    assert!(s.doc().unwrap().doc.node(blue).unwrap().visible);
}

#[test]
fn omitted_null_empty_and_missing_lists_have_distinct_semantics() {
    let mut s = session();
    rectangle(&mut s, "Art", [0, 0, 100, 100], "#ff0000");
    let normal = render(&mut s, None);
    assert_eq!(normal.as_raw(), render(&mut s, Some(Value::Null)).as_raw());
    assert_eq!(normal.get_pixel(50, 50).0[3], 255);
    for objects in [json!([]), json!(["Missing"])] {
        assert!(render(&mut s, Some(objects)).pixels().all(|p| p.0[3] == 0));
    }
}

#[test]
fn duplicate_qualified_paths_use_ids_and_bare_names_match_all() {
    let mut s = session();
    let first = rectangle(&mut s, "Item", [0, 0, 40, 100], "#ff0000");
    let second = rectangle(&mut s, "Item", [60, 0, 40, 100], "#0000ff");
    s.edit("Fixture hidden item", |doc, _| {
        doc.node_mut(second).unwrap().visible = false;
        Ok(())
    })
    .unwrap();
    let image = render(&mut s, Some(json!([format!("#Root/Item@{}", first.0)])));
    assert_eq!(image.get_pixel(20, 50).0, [255, 0, 0, 255]);
    assert_eq!(image.get_pixel(80, 50).0[3], 0);
    let image = render(&mut s, Some(json!(["Item", "Item"])));
    assert_eq!(image.get_pixel(80, 50).0, [0, 0, 255, 255]);
    let image = render(&mut s, Some(json!(["#Root/Item"])));
    assert_eq!(image.get_pixel(80, 50).0, [0, 0, 255, 255]);
    s.edit("Fixture remove duplicate", |doc, _| {
        doc.remove(second)?;
        Ok(())
    })
    .unwrap();
    assert_eq!(render(&mut s, Some(json!([format!("#Root/Item@{}", first.0)]))).get_pixel(20, 50).0, [255, 0, 0, 255]);
}

#[test]
fn escaped_layer_and_group_names_match_the_python_path_contract() {
    let mut s = session();
    let art = rectangle(&mut s, "a@b%*?.", [0, 0, 100, 100], "#ff0000");
    group(&mut s, &[art], "Group/Name", false, false);
    s.edit("Fixture escaped layer", |doc, _| {
        let root = doc.layers.first().unwrap().id;
        doc.node_mut(root).unwrap().name = Some("Layer.Name".into());
        Ok(())
    })
    .unwrap();
    let image = render(&mut s, Some(json!(["#Layer%2EName/Group%2FName.a%40b%25%2A%3F%2E"])));
    assert_eq!(image.get_pixel(50, 50).0, [255, 0, 0, 255]);
}

#[test]
fn a_compound_does_not_paint_an_unlisted_member() {
    let mut s = session();
    let left = rectangle(&mut s, "Left", [0, 0, 40, 100], "#ff0000");
    let right = rectangle(&mut s, "Right", [60, 0, 40, 100], "#ff0000");
    group(&mut s, &[left, right], "Compound", false, true);
    let image = render(&mut s, Some(json!(["#Root/Compound.Left"])));
    assert_eq!(image.get_pixel(20, 50).0, [255, 0, 0, 255]);
    assert_eq!(image.get_pixel(80, 50).0[3], 0);
    assert!(s.doc().unwrap().doc.node(right).is_some());
}

#[test]
fn an_unlisted_mask_clips_without_contributing_its_own_fill() {
    let mut s = session();
    let mask = rectangle(&mut s, "Mask", [0, 0, 50, 100], "#ff0000");
    let art = rectangle(&mut s, "Art", [0, 0, 30, 100], "#0000ff");
    group(&mut s, &[mask, art], "Clip", true, false);
    assert_eq!(render(&mut s, None).get_pixel(40, 50).0, [255, 0, 0, 255]);
    let image = render(&mut s, Some(json!(["#Root/Clip.Art"])));
    assert_eq!(image.get_pixel(10, 50).0, [0, 0, 255, 255]);
    assert_eq!(image.get_pixel(40, 50).0[3], 0);
    assert_eq!(image.get_pixel(70, 50).0[3], 0);
    assert_eq!(render(&mut s, None).get_pixel(40, 50).0, [255, 0, 0, 255]);
}

#[test]
fn compound_clip_geometry_keeps_its_hole_when_members_are_unlisted() {
    let mut s = session();
    let outer = rectangle(&mut s, "Outer", [0, 0, 100, 100], "#ff0000");
    let hole = rectangle(&mut s, "Hole", [40, 40, 20, 20], "#ff0000");
    let mask = group(&mut s, &[outer, hole], "Donut", false, true);
    let art = rectangle(&mut s, "Art", [0, 0, 100, 100], "#0000ff");
    group(&mut s, &[mask, art], "Clip", true, false);
    let image = render(&mut s, Some(json!(["#Root/Clip.Art"])));
    assert_eq!(image.get_pixel(20, 20).0, [0, 0, 255, 255]);
    assert_eq!(image.get_pixel(50, 50).0[3], 0);
}

#[test]
fn malformed_whitelists_are_rejected_without_mutating_the_document() {
    let mut s = session();
    let art = rectangle(&mut s, "Art", [0, 0, 100, 100], "#ff0000");
    for objects in [json!(true), json!("Art"), json!([17]), json!(["x".repeat(16385)])] {
        assert!(s.execute("document.rasterRegion", &json!({"name":"AREA","width":10,"height":10,"objects":objects})).is_err());
        assert!(s.doc().unwrap().doc.node(art).unwrap().visible);
    }
}
