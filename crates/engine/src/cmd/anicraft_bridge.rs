//! VectorCraft → AniCraft: per-root source identity, linked symbols, embedded images.
//! Every selected top-level group travels as one Graphic Symbol, even in raw mode.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use super::{CommandSpec, Result, Session, bad, cmd, has_selection};
use serde_json::{Value, json};
use vectorcraft_doc::{NodeId, NodeKind};

const CMD: &str = "anicraft.sendSelection";
const MAX_SVG: usize = 48 * 1024 * 1024;
const MAX_REQUEST: usize = 64 * 1024 * 1024;
const LEGACY_REQUEST_LIMIT: usize = 4 * 1024 * 1024;

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "anicraft.sendSelection", "Send Selection to AniCraft (Update)", ["File", "Export"], None,
            "{port?: 7980, preservePosition?: true, mode?: update (default) | copy | raw} send each selected root separately. Update all linked AC symbol definitions, or create them when missing; selected groups remain one symbol. Source identity is the VC document path and node ID", has_selection, send_selection),
        cmd!(query "anicraft.sendSelectionCopy", "Send Copy to AniCraft", ["File", "Export"], None,
            "{port?: 7980, preservePosition?: true} always create an independent linked AC Graphic Symbol for each selected root, preserving AC's existing instances", has_selection, send_copy),
        cmd!(query "anicraft.sendSelectionRaw", "Send Raw Shapes to AniCraft", ["File", "Export"], None,
            "{port?: 7980, preservePosition?: true} place editable raw shapes for ungrouped roots; a selected VC group is always a single AC Graphic Symbol", has_selection, send_raw),
    ]
}

fn send_selection(s: &mut Session, p: &Value) -> Result<Value> {
    send_with_mode(s, p, None)
}
fn send_copy(s: &mut Session, p: &Value) -> Result<Value> {
    send_with_mode(s, p, Some("copy"))
}
fn send_raw(s: &mut Session, p: &Value) -> Result<Value> {
    send_with_mode(s, p, Some("raw"))
}

fn send_with_mode(s: &mut Session, p: &Value, override_mode: Option<&str>) -> Result<Value> {
    let mode = match override_mode {
        Some(value) => value,
        None => match p.get("mode") {
            None | Some(Value::Null) => "update",
            Some(Value::String(value)) if matches!(value.as_str(), "update" | "copy" | "raw") => value,
            _ => return Err(bad(CMD, "mode must be update, copy, or raw")),
        },
    };
    let port = match p.get("port") {
        None | Some(Value::Null) => {
            std::env::var("VECTORCRAFT_ANICRAFT_PORT").ok().and_then(|text| text.parse::<u16>().ok()).filter(|port| *port > 0).unwrap_or(7980)
        }
        Some(value) => value
            .as_u64()
            .and_then(|value| u16::try_from(value).ok())
            .filter(|port| *port > 0)
            .ok_or_else(|| bad(CMD, "port must be between 1 and 65535"))?,
    };
    let preserve = match p.get("preservePosition") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(value)) => *value,
        _ => return Err(bad(CMD, "preservePosition must be true or false")),
    };
    // Roots in paint order: choosing a group and one of its descendants does not
    // send that descendant twice. Template-layer artwork is never transmitted.
    let selected = super::edit::selected_roots(s)?;
    let st = s.doc()?;
    let doc = &st.doc;
    let is_template = |id| doc.node(id).is_some_and(|node| matches!(node.kind, NodeKind::Layer { template: true, .. }));
    let roots: Vec<NodeId> =
        selected.into_iter().filter(|id| !doc.ancestry(*id).is_some_and(|parents| parents.into_iter().any(&is_template))).collect();
    if roots.is_empty() {
        return Err(bad(CMD, "select artwork outside template layers"));
    }
    if roots.len() > 256 {
        return Err(bad(CMD, "send at most 256 selected roots at a time"));
    }
    let source_document = st.path.as_deref().map_or_else(
        || format!("unsaved-session:{}:{}:{}", std::process::id(), st.uid, doc.title),
        |path| {
            let normalized = path.replace('\\', "/");
            if cfg!(windows) { normalized.to_lowercase() } else { normalized }
        },
    );
    let mut results = Vec::new();
    let mut warnings = Vec::new();
    for id in roots {
        let (svg, bounds, name, is_group, encode_warnings) = {
            let st = s.doc()?;
            let node = st.doc.node(id).ok_or_else(|| bad(CMD, format!("selected object {} no longer exists", id.0)))?;
            let name = node.name.clone().filter(|name| !name.is_empty()).unwrap_or_else(|| format!("VC object {}", id.0));
            let is_group = matches!(node.kind, NodeKind::Group { .. });
            let (isolated, bounds) = super::fileio::isolated(&st.doc, &[id], "VectorCraft selection")
                .ok_or_else(|| bad(CMD, format!("object {} has no visible artwork", id.0)))?;
            let (svg, warnings) = super::fileio::encode_with_warnings(&isolated, "svg", &json!({"images":"embed", "includeArtboardFill":false}))?;
            if svg.is_empty() || svg.len() > MAX_SVG {
                return Err(bad(CMD, format!("object {} exceeds the 48 MiB SVG limit", id.0)));
            }
            let svg = String::from_utf8(svg).map_err(|_| bad(CMD, "SVG encoder returned non-UTF-8 bytes"))?;
            (svg, bounds, name, is_group, warnings)
        };
        let mut import = json!({
            "svg":svg, "mode":mode, "sourceDocument":source_document.clone(),
            "sourceObject":id.0, "sourceName":name.clone(), "isGroup":is_group,
        });
        if preserve {
            import["x"] = json!(bounds.x0);
            import["y"] = json!(bounds.y0);
        }
        let answer = send_request(port, import).map_err(|e| bad(CMD, format!("after {} successful objects, source {}: {e}", results.len(), id.0)))?;
        results.push(json!({"sourceObject":id.0,"sourceName":name,"isGroup":is_group,"result":answer}));
        warnings.extend(encode_warnings);
    }
    Ok(json!({"mode":mode,"count":results.len(),"objects":results,"warnings":warnings,"sourceDocument":source_document}))
}

fn send_request(port: u16, import: Value) -> std::result::Result<Value, String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut socket = TcpStream::connect_timeout(&addr, Duration::from_millis(1500))
        .map_err(|e| format!("Cannot connect to AniCraft at {addr}: {e}. Enable API Control there."))?;
    socket.set_read_timeout(Some(Duration::from_secs(60))).map_err(|e| e.to_string())?;
    socket.set_write_timeout(Some(Duration::from_secs(30))).map_err(|e| e.to_string())?;
    let request = json!({"id":1,"method":"engine.execute","params":{"command":"bridge.import_svg","params":import}});
    let bytes = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
    if bytes.len() + 1 > MAX_REQUEST {
        return Err("JSON transfer exceeds the 64 MiB bridge limit".into());
    }
    let probe = b"{\"id\":0,\"method\":\"automation.status\",\"params\":{}}\n";
    socket.write_all(probe).map_err(|e| format!("AniCraft preflight failed: {e}"))?;
    let mut status_line = String::new();
    BufReader::new(&socket).read_line(&mut status_line).map_err(|e| format!("AniCraft preflight response: {e}"))?;
    let status: Value = serde_json::from_str(&status_line).map_err(|e| format!("Invalid AniCraft preflight response: {e}"))?;
    let capabilities = status.get("result").ok_or("AniCraft did not return API capabilities")?;
    let receiver_limit =
        capabilities.get("maxRequestBytes").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or(LEGACY_REQUEST_LIMIT);
    if bytes.len() + 1 > receiver_limit {
        return Err(format!(
            "AniCraft permits {} MiB per request; this object needs {:.1} MiB",
            receiver_limit / (1024 * 1024),
            (bytes.len() + 1) as f64 / (1024.0 * 1024.0)
        ));
    }
    if import_contains_image(&request) && capabilities.get("supportsEmbeddedImages") != Some(&Value::Bool(true)) {
        return Err("AniCraft does not advertise embedded-raster support".into());
    }
    let mut sent = 0usize;
    for chunk in bytes.chunks(256 * 1024) {
        socket.write_all(chunk).map_err(|e| format!("connection lost after {sent}/{} bytes: {e}", bytes.len() + 1))?;
        sent += chunk.len();
    }
    socket.write_all(b"\n").map_err(|e| format!("connection lost after {sent} bytes: {e}"))?;
    let mut reply = String::new();
    BufReader::new(socket).read_line(&mut reply).map_err(|e| format!("AniCraft response: {e}"))?;
    if reply.is_empty() || reply.len() > 1024 * 1024 {
        return Err("AniCraft response is empty or too large".into());
    }
    let response: Value = serde_json::from_str(&reply).map_err(|e| format!("Invalid AniCraft response: {e}"))?;
    if response.get("id") != Some(&json!(1)) {
        return Err("Unexpected response id from AniCraft".into());
    }
    if let Some(error) = response.get("error") {
        return Err(format!("AniCraft rejected the import: {}", error.get("message").and_then(Value::as_str).unwrap_or("unknown error")));
    }
    response.get("result").cloned().ok_or_else(|| "AniCraft returned no result".into())
}

fn import_contains_image(request: &Value) -> bool {
    request
        .get("params")
        .and_then(|value| value.get("params"))
        .and_then(|value| value.get("svg"))
        .and_then(Value::as_str)
        .is_some_and(|svg| svg.contains("data:image/"))
}
