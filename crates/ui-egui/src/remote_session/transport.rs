//! Bounded native transport. Each listener has one worker, one owner and no thread-per-peer.
use super::{Arc, Config, Duration, FRAME_BYTES, Instant, Ordering, RemoteRequest, Shared, Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};

const LINE_BYTES: usize = 512 * 1024;
const IO_BUDGET: Duration = Duration::from_secs(2);

pub(super) fn start(config: &Config, shared: Arc<Shared>, ctx: egui::Context) -> Result<Receiver<RemoteRequest>, String> {
    let control = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let media = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let descriptor = json!({"sessionId":config.session_id,"pid":std::process::id(),"host":"127.0.0.1",
        "controlPort":control.local_addr().map_err(|e| e.to_string())?.port(),
        "framePort":media.local_addr().map_err(|e| e.to_string())?.port(),"protocols":{"session":1,"input":1,"frame":1},"ready":false});
    control.set_nonblocking(true).map_err(|e| e.to_string())?;
    media.set_nonblocking(true).map_err(|e| e.to_string())?;
    let (tx, rx) = channel();
    let result = (|| -> Result<(), String> {
        for (listener, frames) in [(control, false), (media, true)] {
            let state = shared.clone();
            let token = config.token.clone();
            let id = config.session_id.clone();
            let ui = ctx.clone();
            let requests = tx.clone();
            std::thread::Builder::new()
                .name(if frames { "remote-frames" } else { "remote-control" }.into())
                .spawn(move || {
                    while !state.stop.load(Ordering::Acquire) {
                        match listener.accept() {
                            Ok((mut stream, _)) => {
                                let result = vectorcraft_engine::guard::catch_panic(|| -> Result<(), String> {
                                    stream.set_nonblocking(true).map_err(|e| e.to_string())?;
                                    stream.set_nodelay(true).map_err(|e| e.to_string())?;
                                    let hello = read_json(&mut stream, IO_BUDGET, &state)?;
                                    authenticate(&hello, &id, &token, frames)?;
                                    if frames {
                                        serve_frames(&mut stream, &state, &ui, &hello)
                                    } else {
                                        serve_control(&mut stream, &state, &ui, &requests, hello)
                                    }
                                })
                                .unwrap_or_else(|e| Err(format!("Internal remote transport error: {e}")));
                                if let Err(e) = result {
                                    // Don't log request payloads, tokens or arbitrary authentication values.
                                    log::debug!("remote {} connection ended: {e}", if frames { "frame" } else { "control" });
                                }
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(10)),
                            Err(e) => {
                                state.error(e);
                                break;
                            }
                        }
                    }
                })
                .map_err(|e| e.to_string())?;
        }
        // A new path avoids overwriting another instance's discovery. Readers retry incomplete JSON.
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&config.ready_file).map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut file, &descriptor).map_err(|e| e.to_string())?;
        file.flush().map_err(|e| e.to_string())?;
        Ok(())
    })();
    if result.is_err() {
        shared.stop.store(true, Ordering::Release);
    }
    result?;
    Ok(rx)
}

fn authenticate(hello: &Value, id: &str, token: &str, frames: bool) -> Result<(), String> {
    let p = &hello["params"];
    let expected = if frames { "stream.subscribe" } else { "session.hello" };
    if hello["method"].as_str() != Some(expected)
        || p["sessionId"].as_str() != Some(id)
        || p["token"].as_str() != Some(token)
        || p["version"].as_u64() != Some(1)
    {
        return Err("Authentication or protocol negotiation failed".into());
    }
    Ok(())
}

struct Owner<'a> {
    state: &'a Shared,
    ctx: &'a egui::Context,
}
impl Drop for Owner<'_> {
    fn drop(&mut self) {
        self.state.connected.store(false, Ordering::Release);
        self.state.epoch.fetch_add(1, Ordering::AcqRel);
        self.state.reset.store(true, Ordering::Release);
        self.ctx.request_repaint();
    }
}

fn serve_control(stream: &mut TcpStream, state: &Shared, ctx: &egui::Context, tx: &Sender<RemoteRequest>, hello: Value) -> Result<(), String> {
    let epoch = state.epoch.fetch_add(1, Ordering::AcqRel) + 1;
    state.reset.store(true, Ordering::Release);
    state.connected.store(true, Ordering::Release);
    let _owner = Owner { state, ctx };
    let mut message = hello;
    loop {
        let method = message["method"].as_str().ok_or("Missing method")?;
        let mut params = message.get("params").cloned().unwrap_or_else(|| json!({}));
        let fields = params.as_object_mut().ok_or("params must be an object")?;
        fields.remove("token");
        fields.insert("_remoteEpoch".into(), json!(epoch));
        let (req, reply) = RemoteRequest::new(method, params);
        let ticket = req.ticket();
        tx.send(req).map_err(|_| "UI stopped")?;
        ctx.request_repaint();
        let mut response = match reply.recv_timeout(Duration::from_secs(3)) {
            Ok(v) => v,
            Err(_) => {
                let withdrawn = ticket.give_up();
                let response = json!({"id":message.get("id"),"ok":false,"error":"UI response timeout; connection reset", "withdrawn":withdrawn});
                // Best effort: owner drop resets holds even if the peer cannot read this reply.
                let _ = write_json(stream, &response, state);
                return Err("UI timeout".into());
            }
        };
        response["id"] = message.get("id").cloned().unwrap_or(Value::Null);
        write_json(stream, &response, state)?;
        if method == "session.close" && response["ok"] == true {
            return Ok(());
        }
        // Any complete command is also a heartbeat. Idle and partial lines share one deadline.
        message = read_json(stream, Duration::from_secs(5), state)?;
    }
}

struct Subscription<'a>(&'a Shared);
impl Drop for Subscription<'_> {
    fn drop(&mut self) {
        self.0.streaming.store(false, Ordering::Release);
        if let Ok(mut latest) = self.0.frame.lock() {
            *latest = None;
        }
    }
}

fn serve_frames(stream: &mut TcpStream, state: &Shared, ctx: &egui::Context, hello: &Value) -> Result<(), String> {
    let connection = hello["params"]["connectionEpoch"].as_u64().ok_or("Missing connectionEpoch")?;
    if !state.connected.load(Ordering::Acquire) || connection != state.epoch.load(Ordering::Acquire) {
        return Err("No matching controller".into());
    }
    let epoch = state.stream_epoch.fetch_add(1, Ordering::AcqRel) + 1;
    if let Ok(mut latest) = state.frame.lock() {
        *latest = None;
    }
    let _subscription = Subscription(state);
    let encoder_path = std::env::var_os("VECTORCRAFT_VP9_FFMPEG").map(std::path::PathBuf::from).filter(|path| path.is_absolute() && path.is_file());
    let codec = match hello["params"].get("codecs") {
        None => Some("png"),
        Some(codecs) => codecs.as_array().and_then(|values| {
            values.iter().find_map(|value| match value.as_str() {
                Some("vp9") if encoder_path.is_some() => Some("vp9"),
                Some("png") => Some("png"),
                _ => None,
            })
        }),
    };
    let Some(codec) = codec else {
        return write_json(stream, &json!({"id":hello.get("id"),"ok":false,"error":"No mutually supported video codec"}), state);
    };
    write_json(
        stream,
        &json!({"id":hello.get("id"),"ok":true,"result":{"version":1,"streamEpoch":epoch,"codec":codec,"maxHeaderBytes":16384,"maxPayloadBytes":FRAME_BYTES}}),
        state,
    )?;
    state.streaming.store(true, Ordering::Release);
    ctx.request_repaint();
    let mut previous: Option<Arc<egui::ColorImage>> = None;
    let mut revision = None;
    let mut cursor = Value::Null;
    let mut encoder = None;
    let mut encoder_epoch = 0u64;
    while !state.stop.load(Ordering::Acquire) && state.connected.load(Ordering::Acquire) && connection == state.epoch.load(Ordering::Acquire) {
        // Detect a disconnected idle viewer too: no incoming application bytes are expected here.
        let mut probe = [0u8; 1];
        match stream.peek(&mut probe) {
            Ok(0) => return Ok(()),
            Ok(_) => return Err("Unexpected data after stream.subscribe".into()),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e.to_string()),
        }
        let frame = state.frame.lock().map_err(|_| "Frame queue unavailable")?.take();
        let Some(frame) = frame else {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        if frame.epoch != epoch || frame.captured.elapsed() > IO_BUDGET {
            continue;
        }
        let current_revision = frame.metadata["surfaceRevision"].as_u64();
        if revision == current_revision
            && cursor == frame.metadata["cursor"]
            && previous.as_ref().is_some_and(|p| p.size == frame.image.size && p.pixels == frame.image.pixels)
        {
            continue;
        }
        let rgba: Vec<u8> = frame.image.pixels.iter().flat_map(|c| c.to_array()).collect();
        let width = frame.image.width() as u32;
        let height = frame.image.height() as u32;
        let mut metadata = frame.metadata;
        let payload = if codec == "vp9" {
            let restart = encoder.is_none() || revision != current_revision || previous.as_ref().is_some_and(|p| p.size != frame.image.size);
            if restart {
                drop(encoder.take());
                let path = encoder_path.as_deref().ok_or("VP9 encoder is not configured")?;
                encoder = Some(super::vp9::Encoder::start(path, width, height)?);
                encoder_epoch += 1;
            }
            let packet = encoder.as_ref().ok_or("Missing VP9 encoder")?.encode(rgba)?;
            let key = super::vp9::is_key(&packet);
            if restart && !key {
                return Err("VP9 encoder did not start with a key frame".into());
            }
            metadata["codec"] = json!("vp9");
            metadata["encoderEpoch"] = json!(encoder_epoch);
            metadata["chunkType"] = json!(if key { "key" } else { "delta" });
            metadata["decoderConfig"] = json!({"codec":"vp09.00.51.08","codedWidth":width,"codedHeight":height,"optimizeForLatency":true});
            packet
        } else {
            vectorcraft_render::Rendered { width, height, pixels: rgba }.to_png().map_err(|e| e.to_string())?
        };
        if frame.captured.elapsed() > IO_BUDGET {
            if codec == "vp9" {
                return Err("VP9 encoding deadline exceeded".into());
            }
            continue;
        }
        if payload.len() > FRAME_BYTES {
            return Err("Encoded frame exceeds budget".into());
        }
        let header = serde_json::to_vec(&metadata).map_err(|e| e.to_string())?;
        if header.len() > 16384 {
            return Err("Frame header exceeds budget".into());
        }
        // One deadline spans the whole frame, including both prefix and payload.
        let deadline = Instant::now() + IO_BUDGET;
        write_bytes(stream, &(header.len() as u32).to_be_bytes(), deadline, state)?;
        write_bytes(stream, &(payload.len() as u32).to_be_bytes(), deadline, state)?;
        write_bytes(stream, &header, deadline, state)?;
        write_bytes(stream, &payload, deadline, state)?;
        revision = current_revision;
        cursor = metadata["cursor"].clone();
        previous = Some(frame.image);
    }
    Ok(())
}

fn read_json(stream: &mut TcpStream, budget: Duration, state: &Shared) -> Result<Value, String> {
    let deadline = Instant::now() + budget;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if state.stop.load(Ordering::Acquire) || Instant::now() >= deadline {
            return Err("Read deadline".into());
        }
        // Peek bounds the next read at the newline: never consume bytes from the next request.
        match stream.peek(&mut chunk) {
            Ok(0) => return Err("Peer closed".into()),
            Ok(n) => {
                let available = chunk.get(..n).ok_or("Invalid read length")?;
                let count = available.iter().position(|b| *b == b'\n').map_or(n, |p| p + 1);
                let part = chunk.get_mut(..count).ok_or("Invalid line length")?;
                let n = stream.read(part).map_err(|e| e.to_string())?;
                bytes.extend_from_slice(part.get(..n).ok_or("Invalid read length")?);
                if bytes.len() > LINE_BYTES {
                    return Err("Request line exceeds 512 KiB".into());
                }
                if bytes.last() == Some(&b'\n') {
                    return serde_json::from_slice(&bytes).map_err(|_| "Invalid JSON request".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => return Err(e.to_string()),
        }
    }
}

fn write_json(stream: &mut TcpStream, value: &Value, state: &Shared) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    write_bytes(stream, &bytes, Instant::now() + IO_BUDGET, state)
}

fn write_bytes(stream: &mut TcpStream, mut bytes: &[u8], deadline: Instant, state: &Shared) -> Result<(), String> {
    while !bytes.is_empty() {
        if state.stop.load(Ordering::Acquire) || Instant::now() >= deadline {
            return Err("Write deadline; reconnect to receive a fresh frame".into());
        }
        match stream.write(bytes) {
            Ok(0) => return Err("Peer closed".into()),
            Ok(n) => bytes = bytes.get(n..).ok_or("Invalid write length")?,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authentication_requires_all_fields_and_channel_role() {
        let good = json!({"method":"session.hello","params":{"sessionId":"test","token":"secret","version":1}});
        assert!(authenticate(&good, "test", "secret", false).is_ok());
        for bad in [
            Value::Null,
            json!({}),
            json!({"method":"session.hello","params":[]}),
            json!({"method":"session.hello","params":{"sessionId":"test","token":"wrong","version":1}}),
        ] {
            assert!(authenticate(&bad, "test", "secret", false).is_err());
        }
        assert!(authenticate(&good, "test", "secret", true).is_err());
        assert!(authenticate(&good, "other", "secret", false).is_err());
    }

    #[test]
    fn coalesced_json_lines_do_not_consume_next_request() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        server.set_nonblocking(true).unwrap();
        client.write_all(b"{\"id\":1}\n{\"id\":2}\n").unwrap();
        let state = Shared::default();
        assert_eq!(read_json(&mut server, IO_BUDGET, &state).unwrap()["id"], 1);
        assert_eq!(read_json(&mut server, IO_BUDGET, &state).unwrap()["id"], 2);
    }

    #[test]
    fn owner_loss_invalidates_epoch_and_requests_release_without_ui_queue() {
        let state = Shared::default();
        state.connected.store(true, Ordering::Release);
        state.epoch.store(4, Ordering::Release);
        {
            let _owner = Owner { state: &state, ctx: &egui::Context::default() };
        }
        assert!(!state.connected.load(Ordering::Acquire));
        assert_eq!(state.epoch.load(Ordering::Acquire), 5);
        assert!(state.reset.load(Ordering::Acquire));
    }
}
