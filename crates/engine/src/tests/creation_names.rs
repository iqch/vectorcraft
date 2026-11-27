//! Creation labels belong to the insertion transaction, independently of source file names.
use serde_json::{Value, json};
use vectorcraft_doc::{NodeId, NodeKind};

use crate::Session;

fn session() -> Session {
    let mut session = Session::new();
    session.execute("file.new", &json!({"width":400,"height":300})).unwrap();
    session
}

fn created(session: &mut Session, command: &str, params: Value) -> NodeId {
    let reply = session.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
    NodeId(reply["id"].as_u64().unwrap())
}

fn assert_name(session: &Session, id: NodeId, expected: &str) {
    assert_eq!(session.doc().unwrap().doc.node(id).unwrap().name.as_deref(), Some(expected));
}

#[test]
fn command_metadata_advertises_creation_names() {
    for command in [
        "shape.rectangle",
        "shape.ellipse",
        "shape.polygon",
        "shape.star",
        "shape.flare",
        "shape.line",
        "shape.spiral",
        "shape.arc",
        "shape.rectangularGrid",
        "shape.polarGrid",
        "path.create",
        "text.create",
        "nurbs.create",
        "nurbs.region.create",
        "nurbs.areas.create",
        "sdf.meta.create",
        "pose.create",
        "hydra.create",
        "dimension.create",
        "graph.create",
        "object.group",
        "object.slice.create",
        "addon.pathtools.shape.create",
    ] {
        let spec = crate::cmd::find_command(command).unwrap();
        assert!(spec.params.starts_with("{name?: string,"), "{command}: {}", spec.params);
    }
    assert!(crate::cmd::find_command("file.place").unwrap().params.starts_with("{objectName?: string"));
}

#[test]
fn named_primitives_are_created_and_undone_as_one_step() {
    let cases = [
        ("shape.rectangle", json!({"x":0,"y":0,"width":40,"height":30,"rotation":15})),
        ("shape.ellipse", json!({"x":0,"y":0,"width":40,"height":30})),
        ("shape.polygon", json!({"cx":20,"cy":20,"radius":10})),
        ("shape.star", json!({"cx":20,"cy":20,"radius1":10,"radius2":5})),
        ("shape.flare", json!({"cx":20,"cy":20,"diameter":10})),
        ("shape.line", json!({"x1":0,"y1":0,"x2":20,"y2":20})),
        ("shape.spiral", json!({"cx":20,"cy":20,"radius":10})),
        ("shape.arc", json!({"x1":0,"y1":0,"x2":20,"y2":20})),
        ("shape.rectangularGrid", json!({"x":0,"y":0,"width":40,"height":30})),
        ("shape.polarGrid", json!({"x":0,"y":0,"width":40,"height":30})),
        ("path.create", json!({"d":"M0 0 L10 0 L10 10 Z"})),
        ("nurbs.create", json!({"controls":[{"x":0,"y":0},{"x":10,"y":20},{"x":20,"y":0}]})),
        ("text.create", json!({"x":10,"y":20,"text":"Named text"})),
        ("pose.create", json!({})),
        ("graph.create", json!({"x":10,"y":10})),
        ("dimension.create", json!({"a":[0,0],"b":[30,0]})),
        ("addon.pathtools.shape.create", json!({"center":[20,20]})),
    ];
    for (command, mut params) in cases {
        let mut session = session();
        let label = format!("  {command} \u{1f40d}  ");
        params["name"] = json!(label);
        let id = created(&mut session, command, params);
        assert_name(&session, id, &label);
        session.execute("edit.undo", &json!({})).unwrap();
        assert!(session.doc().unwrap().doc.node(id).is_none(), "{command}: one Undo removes the whole object");
        session.execute("edit.redo", &json!({})).unwrap();
        assert_name(&session, id, &label);
    }
}

#[test]
fn named_group_keeps_member_names_and_is_one_undo_step() {
    let mut session = session();
    let a = created(&mut session, "shape.rectangle", json!({"x":0,"y":0,"width":10,"height":10,"name":"Member"}));
    let b = created(&mut session, "shape.ellipse", json!({"x":20,"y":0,"width":10,"height":10}));
    session.execute("select.set", &json!({"ids":[a.0,b.0]})).unwrap();
    let group = created(&mut session, "object.group", json!({"name":"Container"}));
    assert_name(&session, group, "Container");
    assert_name(&session, a, "Member");
    session.execute("edit.undo", &json!({})).unwrap();
    assert!(session.doc().unwrap().doc.node(group).is_none());
    assert_name(&session, a, "Member");
}

#[test]
fn named_compositions_keep_the_name_after_regeneration_and_undo() {
    for command in ["nurbs.region.create", "nurbs.areas.create", "sdf.meta.create"] {
        let mut session = session();
        let outer = created(
            &mut session,
            "nurbs.create",
            json!({"periodic":true,"controls":[
                {"x":0,"y":0},{"x":100,"y":0},{"x":100,"y":100},{"x":0,"y":100}
            ]}),
        );
        let params = if command == "nurbs.region.create" {
            let inner = created(
                &mut session,
                "nurbs.create",
                json!({"periodic":true,"controls":[
                    {"x":40,"y":40},{"x":60,"y":40},{"x":60,"y":60},{"x":40,"y":60}
                ]}),
            );
            json!({"outer":outer.0,"inner":inner.0,"name":"Composition"})
        } else if command == "nurbs.areas.create" {
            json!({"base":outer.0,"dividers":[],"name":"Composition"})
        } else {
            json!({"ids":[outer.0],"name":"Composition","detail":32})
        };
        let id = created(&mut session, command, params);
        assert_name(&session, id, "Composition");
        session.execute("edit.undo", &json!({})).unwrap();
        assert!(session.doc().unwrap().doc.node(id).is_none());
        assert!(session.doc().unwrap().doc.node(outer).is_some());
        session.execute("edit.redo", &json!({})).unwrap();
        assert_name(&session, id, "Composition");
    }
}

#[test]
fn hydra_and_slice_creation_accept_names_without_external_services() {
    let mut session = session();
    let hydra = created(&mut session, "hydra.create", json!({"name":"Scene view","spec":{"scene":"synthetic.usda","width":16,"height":16}}));
    assert_name(&session, hydra, "Scene view");
    let slice = created(&mut session, "object.slice.create", json!({"name":"Export part","x":0,"y":0,"width":30,"height":20}));
    assert_eq!(session.doc().unwrap().doc.slice(slice).unwrap().options.name, "Export part");
}

fn png() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(2, 3, image::Rgba([20, 40, 60, 255])).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

fn raster_params() -> Value {
    json!({"name":"source.png","dataBase64":vectorcraft_format::base64_encode(&png()),"link":false,"objectName":"Result"})
}

#[test]
fn place_object_name_is_independent_of_the_source_and_is_undoable() {
    let mut session = session();
    let reply = session.execute("file.place", &raster_params()).unwrap();
    assert_eq!(reply["name"], "source.png");
    assert_eq!(reply["objectName"], "Result");
    let id = NodeId(reply["ids"][0].as_u64().unwrap());
    assert_name(&session, id, "Result");
    assert!(matches!(session.doc().unwrap().doc.node(id).unwrap().kind, NodeKind::Image(_)));
    session.execute("edit.undo", &json!({})).unwrap();
    assert!(session.doc().unwrap().doc.node(id).is_none());
    session.execute("edit.redo", &json!({})).unwrap();
    assert_name(&session, id, "Result");
}

#[test]
fn placed_clip_group_gets_object_name_without_renaming_its_sources() {
    let mut session = session();
    let mask = created(&mut session, "shape.ellipse", json!({"x":0,"y":0,"width":30,"height":30,"name":"Mask"}));
    let mut params = raster_params();
    params["clip"] = json!(true);
    params["fit"] = json!(true);
    let reply = session.execute("file.place", &params).unwrap();
    let group = NodeId(reply["ids"][0].as_u64().unwrap());
    assert_name(&session, group, "Result");
    assert_name(&session, mask, "Mask");
    let doc = &session.doc().unwrap().doc;
    let image = doc.node(group).unwrap().children().unwrap().iter().find(|n| matches!(n.kind, NodeKind::Image(_))).unwrap();
    assert_eq!(image.name.as_deref(), Some("source.png"));
}

#[test]
fn place_handoff_template_and_replace_keep_the_requested_name() {
    for mode in ["handoff", "template", "replace"] {
        let mut session = session();
        let mut params = raster_params();
        if mode == "replace" {
            created(&mut session, "shape.rectangle", json!({"x":0,"y":0,"width":30,"height":30,"name":"Old"}));
            params["replace"] = json!(true);
        } else if mode == "template" {
            params["template"] = json!(true);
        }
        let reply = if mode == "handoff" {
            let read = session.prepare_place(&params).unwrap().read().unwrap();
            session.place_read(read).unwrap()
        } else {
            session.execute("file.place", &params).unwrap()
        };
        assert_eq!(reply["name"], "source.png");
        assert_name(&session, NodeId(reply["ids"][0].as_u64().unwrap()), "Result");
    }
}

#[test]
fn bad_names_are_rejected_before_an_object_or_history_step_is_created() {
    let mut session = session();
    let previous = created(&mut session, "shape.rectangle", json!({"x":0,"y":0,"width":10,"height":10,"name":"Previous"}));
    for name in [json!(false), json!(17), json!([]), json!({}), json!("x".repeat(65537))] {
        assert!(session.execute("shape.rectangle", &json!({"x":0,"y":0,"width":10,"height":10,"name":name})).is_err());
        let mut params = raster_params();
        params["objectName"] = name;
        assert!(session.prepare_place(&params).is_err());
        assert_name(&session, previous, "Previous");
    }
    session.execute("edit.undo", &json!({})).unwrap();
    assert!(session.doc().unwrap().doc.node(previous).is_none());
}

#[test]
fn omitted_or_null_names_keep_the_previous_defaults() {
    let mut session = session();
    let mut params = raster_params();
    params.as_object_mut().unwrap().remove("objectName");
    let reply = session.execute("file.place", &params).unwrap();
    assert_name(&session, NodeId(reply["ids"][0].as_u64().unwrap()), "source.png");
    let pose = created(&mut session, "pose.create", json!({"name":null}));
    assert_name(&session, pose, "Pose");
    let rect = created(&mut session, "shape.rectangle", json!({"x":0,"y":0,"width":10,"height":10}));
    assert_eq!(session.doc().unwrap().doc.node(rect).unwrap().name, None);
}
