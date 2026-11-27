//! One FFmpeg process per stream geometry. Pipe I/O stays off the socket thread.
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::Duration;

use super::FRAME_BYTES;

pub(super) struct Encoder {
    child: Child,
    input: SyncSender<Vec<u8>>,
    output: Receiver<Result<Vec<u8>, String>>,
}

impl Encoder {
    pub(super) fn start(path: &Path, width: u32, height: u32) -> Result<Self, String> {
        let mut command = Command::new(path);
        command
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-f", "rawvideo", "-pixel_format", "rgba", "-video_size"])
            .arg(format!("{width}x{height}"))
            .args([
                "-framerate",
                "15",
                "-i",
                "pipe:0",
                "-an",
                "-c:v",
                "libvpx-vp9",
                "-pix_fmt",
                "yuv420p",
                "-profile:v",
                "0",
                "-deadline",
                "realtime",
                "-cpu-used",
                "6",
                "-tune-content",
                "screen",
                "-lag-in-frames",
                "0",
                "-auto-alt-ref",
                "0",
                "-g",
                "30",
                "-threads",
                "4",
                "-b:v",
                "0",
                "-crf",
                "28",
                "-flush_packets",
                "1",
                "-f",
                "ivf",
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        let child = command.spawn().map_err(|e| format!("Could not start VP9 encoder: {e}"))?;
        let (input, frames) = sync_channel::<Vec<u8>>(1);
        let (packets, output) = sync_channel(1);
        let mut encoder = Self { child, input, output };
        let mut stdin = encoder.child.stdin.take().ok_or("Missing FFmpeg stdin")?;
        let stdout = encoder.child.stdout.take().ok_or("Missing FFmpeg stdout")?;
        std::thread::Builder::new()
            .name("vp9-input".into())
            .spawn(move || {
                while let Ok(frame) = frames.recv() {
                    if stdin.write_all(&frame).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        std::thread::Builder::new()
            .name("vp9-output".into())
            .spawn(move || {
                let mut reader = std::io::BufReader::new(stdout);
                let result = (|| {
                    let mut header = [0; 32];
                    reader.read_exact(&mut header)?;
                    if !header.starts_with(b"DKIF") || header.get(8..12) != Some(b"VP90") {
                        return Err(std::io::Error::other("Invalid VP9 IVF header"));
                    }
                    loop {
                        let mut prefix = [0; 12];
                        reader.read_exact(&mut prefix)?;
                        let size = u32::from_le_bytes([prefix[0], prefix[1], prefix[2], prefix[3]]) as usize;
                        if size == 0 || size > FRAME_BYTES {
                            return Err(std::io::Error::other("Invalid VP9 packet size"));
                        }
                        let mut packet = vec![0; size];
                        reader.read_exact(&mut packet)?;
                        if packets.send(Ok(packet)).is_err() {
                            return Ok(());
                        }
                    }
                })();
                if let Err(e) = result {
                    let _ = packets.send(Err(e.to_string()));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(encoder)
    }

    pub(super) fn encode(&self, rgba: Vec<u8>) -> Result<Vec<u8>, String> {
        self.input.try_send(rgba).map_err(|e| format!("VP9 input unavailable: {e}"))?;
        self.output.recv_timeout(Duration::from_secs(2)).map_err(|e| format!("VP9 output unavailable: {e}"))?
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // A normally exited encoder may already be gone. Always reap it.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Profile 0: two marker bits, two profile bits, show-existing and frame-type.
pub(super) fn is_key(packet: &[u8]) -> bool {
    packet.first().is_some_and(|byte| byte & 0xfc == 0x80)
}
