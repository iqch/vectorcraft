//! CPU pose extraction: deployed YOLOX detections followed by RTMPose/DWPose SimCC.
use super::{Result, cpu, threads};
use image::{RgbImage, imageops::FilterType};
use ort::{
    execution_providers::{CUDAExecutionProvider, DirectMLExecutionProvider},
    session::Session,
    value::Tensor,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct Request {
    model: PathBuf,
    detector: Option<PathBuf>,
    input: PathBuf,
    output: PathBuf,
    #[serde(default = "cpu")]
    device: String,
    #[serde(default = "threads")]
    threads: usize,
    #[serde(default = "score")]
    detection_threshold: f32,
    #[serde(default)]
    whole_image: bool,
}
fn score() -> f32 {
    0.3
}
fn session(path: &Path, request: &Request) -> Result<Session> {
    let mut builder = Session::builder()?.with_intra_threads(request.threads.clamp(1, 64))?;
    builder = match request.device.as_str() {
        "cpu" => builder,
        "cuda" => builder.with_execution_providers([CUDAExecutionProvider::default().build().error_on_failure()])?,
        "directml" => builder
            .with_memory_pattern(false)?
            .with_parallel_execution(false)?
            .with_execution_providers([DirectMLExecutionProvider::default().build().error_on_failure()])?,
        _ => return Err("unknown inference device".into()),
    };
    eprintln!("Loading {} ({})", path.display(), request.device);
    Ok(builder.commit_from_file(path)?)
}

fn detect(image: &RgbImage, request: &Request) -> Result<Vec<[f32; 4]>> {
    if request.whole_image {
        return Ok(vec![[0., 0., image.width() as f32, image.height() as f32]]);
    }
    let path = request.detector.as_deref().ok_or("person detector missing")?;
    let mut model = session(path, request)?;
    let ratio = (416. / image.width() as f32).min(416. / image.height() as f32);
    let width = (image.width() as f32 * ratio).round().max(1.) as u32;
    let height = (image.height() as f32 * ratio).round().max(1.) as u32;
    let resized = image::imageops::resize(image, width, height, FilterType::Triangle);
    let mut input = vec![114.0f32; 3 * 416 * 416];
    for (y, row) in resized.rows().enumerate() {
        for (x, pixel) in row.enumerate() {
            for c in 0..3 {
                input[c * 416 * 416 + y * 416 + x] = pixel.0[2 - c] as f32;
            }
        }
    }
    let tensor = Tensor::from_array(([1usize, 3, 416, 416], input))?;
    let outputs = model.run(ort::inputs![tensor])?;
    let dets = outputs.get("dets").ok_or("detector must expose dets (deployed YOLOX)")?;
    let labels = outputs.get("labels").ok_or("detector must expose labels")?;
    let (shape, boxes) = dets.try_extract_tensor::<f32>()?;
    let (_, labels) = labels.try_extract_tensor::<i64>()?;
    if shape.last().copied() != Some(5) {
        return Err("expected detector [1,N,5] boxes".into());
    }
    let mut result = vec![];
    for (i, row) in boxes.chunks_exact(5).enumerate() {
        if labels.get(i).copied() != Some(0) || !row.iter().all(|v| v.is_finite()) || row[4] < request.detection_threshold {
            continue;
        }
        let b = [
            (row[0] / ratio).clamp(0., image.width() as f32),
            (row[1] / ratio).clamp(0., image.height() as f32),
            (row[2] / ratio).clamp(0., image.width() as f32),
            (row[3] / ratio).clamp(0., image.height() as f32),
        ];
        if b[2] - b[0] > 2. && b[3] - b[1] > 2. {
            result.push((row[4], b));
        }
    }
    result.sort_by(|a, b| b.0.total_cmp(&a.0));
    result.truncate(64);
    Ok(result.into_iter().map(|(_, b)| b).collect())
}

fn sample(image: &RgbImage, x: f32, y: f32, c: usize) -> f32 {
    let ix = x.floor() as i64;
    let iy = y.floor() as i64;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let mut value = 0.;
    for (dy, wy) in [(0, 1. - fy), (1, fy)] {
        for (dx, wx) in [(0, 1. - fx), (1, fx)] {
            let px = ix + dx;
            let py = iy + dy;
            if px >= 0 && py >= 0 && px < i64::from(image.width()) && py < i64::from(image.height()) {
                value += image.get_pixel(px as u32, py as u32).0[c] as f32 * wx * wy;
            }
        }
    }
    value
}
fn metadata(model: &Path) -> Result<(usize, usize, f32)> {
    let pipeline: Value = serde_json::from_slice(&std::fs::read(model.parent().ok_or("model directory missing")?.join("pipeline.json"))?)?;
    let tasks = pipeline["pipeline"]["tasks"].as_array().ok_or("pipeline tasks missing")?;
    let params = tasks.iter().find_map(|task| task.get("params").filter(|v| v.get("simcc_split_ratio").is_some())).ok_or("SimCC metadata missing")?;
    let w = params["input_size"][0].as_u64().filter(|v| *v > 0 && *v <= 1024).ok_or("invalid pose input width")? as usize;
    let h = params["input_size"][1].as_u64().filter(|v| *v > 0 && *v <= 1024).ok_or("invalid pose input height")? as usize;
    let split = params["simcc_split_ratio"].as_f64().filter(|v| v.is_finite() && *v > 0. && *v <= 8.).ok_or("invalid SimCC split")? as f32;
    Ok((w, h, split))
}
fn estimate(model: &mut Session, image: &RgbImage, b: [f32; 4], w: usize, h: usize, split: f32) -> Result<Vec<[f32; 3]>> {
    let cx = (b[0] + b[2]) * 0.5;
    let cy = (b[1] + b[3]) * 0.5;
    let aspect = w as f32 / h as f32;
    let mut sw = (b[2] - b[0]) * 1.25;
    let mut sh = (b[3] - b[1]) * 1.25;
    if sw > sh * aspect {
        sh = sw / aspect;
    } else {
        sw = sh * aspect;
    }
    let mut input = vec![0.0f32; 3 * w * h];
    for y in 0..h {
        for x in 0..w {
            let sx = cx - sw * 0.5 + x as f32 * sw / w as f32;
            let sy = cy - sh * 0.5 + y as f32 * sh / h as f32;
            for c in 0..3 {
                input[c * w * h + y * w + x] = (sample(image, sx, sy, c) - [123.675, 116.28, 103.53][c]) / [58.395, 57.12, 57.375][c];
            }
        }
    }
    let tensor = Tensor::from_array(([1usize, 3, h, w], input))?;
    let outputs = model.run(ort::inputs![tensor])?;
    let (xs, x) = outputs.get("simcc_x").ok_or("simcc_x missing")?.try_extract_tensor::<f32>()?;
    let (ys, y) = outputs.get("simcc_y").ok_or("simcc_y missing")?.try_extract_tensor::<f32>()?;
    if xs.len() != 3 || ys.len() != 3 || xs[0] != 1 || ys[0] != 1 || xs[1] != ys[1] || !matches!(xs[1], 17 | 133) || xs[2] <= 0 || ys[2] <= 0 {
        return Err("unsupported SimCC output (expected 17 or 133 joints)".into());
    }
    let mut joints = vec![];
    for i in 0..xs[1] as usize {
        let xx = x.get(i * xs[2] as usize..(i + 1) * xs[2] as usize).ok_or("incomplete X output")?;
        let yy = y.get(i * ys[2] as usize..(i + 1) * ys[2] as usize).ok_or("incomplete Y output")?;
        let peak = |values: &[f32]| values.iter().copied().enumerate().filter(|(_, v)| v.is_finite()).max_by(|a, b| a.1.total_cmp(&b.1));
        let (Some((px, score_x)), Some((py, score_y))) = (peak(xx), peak(yy)) else {
            return Err("invalid SimCC output".into());
        };
        joints.push([
            cx - sw * 0.5 + px as f32 / split * sw / w as f32,
            cy - sh * 0.5 + py as f32 / split * sh / h as f32,
            score_x.min(score_y).clamp(0., 1.),
        ]);
    }
    Ok(joints)
}
fn person(joints: &[[f32; 3]], scale_x: f32, scale_y: f32) -> Value {
    let point = |i: usize| -> [f32; 3] { joints.get(i).map(|p| [p[0] * scale_x, p[1] * scale_y, p[2]]).unwrap_or([0.; 3]) };
    let mean = |a: usize, b: usize| {
        let a = point(a);
        let b = point(b);
        if a[2] <= 0. || b[2] <= 0. { [0.; 3] } else { [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5, a[2].min(b[2])] }
    };
    let mut body = vec![[0.; 3]; 25];
    for (index, source) in [
        (0, 0),
        (2, 6),
        (3, 8),
        (4, 10),
        (5, 5),
        (6, 7),
        (7, 9),
        (9, 12),
        (10, 14),
        (11, 16),
        (12, 11),
        (13, 13),
        (14, 15),
        (15, 2),
        (16, 1),
        (17, 4),
        (18, 3),
    ] {
        body[index] = point(source);
    }
    body[1] = mean(5, 6);
    body[8] = mean(11, 12);
    if joints.len() == 133 {
        for (index, source) in [(19, 17), (20, 18), (21, 19), (22, 20), (23, 21), (24, 22)] {
            body[index] = point(source);
        }
    }
    let range = |start: usize, end: usize| -> Vec<f32> { if joints.len() == 133 { (start..end).flat_map(point).collect() } else { vec![] } };
    json!({"person_id":[-1],"pose_keypoints_2d":body.into_iter().flatten().collect::<Vec<_>>(),"face_keypoints_2d":range(23,91),"hand_left_keypoints_2d":range(91,112),"hand_right_keypoints_2d":range(112,133)})
}
pub(super) fn run(value: Value) -> Result<()> {
    let request: Request = serde_json::from_value(value)?;
    if !request.detection_threshold.is_finite() || !(0.0..=1.0).contains(&request.detection_threshold) {
        return Err("invalid detector threshold".into());
    }
    let reader = image::ImageReader::open(&request.input)?.with_guessed_format()?;
    let (iw, ih) = image::ImageReader::open(&request.input)?.with_guessed_format()?.into_dimensions()?;
    if iw == 0 || ih == 0 || u64::from(iw) * u64::from(ih) > 128_000_000 {
        return Err("image exceeds 128 million pixels".into());
    }
    let image = {
        let decoded = reader.decode()?;
        let original = if decoded.color().has_alpha() {
            let rgba = decoded.into_rgba8();
            RgbImage::from_fn(iw, ih, |x, y| {
                let p = rgba.get_pixel(x, y).0;
                let a = u32::from(p[3]);
                image::Rgb(std::array::from_fn(|c| ((u32::from(p[c]) * a + 255 * (255 - a) + 127) / 255) as u8))
            })
        } else {
            decoded.into_rgb8()
        };
        let factor = (2048. / iw.max(ih) as f32).min(1.);
        if factor < 1. {
            image::imageops::resize(
                &original,
                (iw as f32 * factor).round().max(1.) as u32,
                (ih as f32 * factor).round().max(1.) as u32,
                FilterType::Triangle,
            )
        } else {
            original
        }
    };
    let boxes = detect(&image, &request)?;
    eprintln!("Detected {} people", boxes.len());
    let mut people = vec![];
    if !boxes.is_empty() {
        let (w, h, split) = metadata(&request.model)?;
        let mut model = session(&request.model, &request)?;
        for (index, b) in boxes.into_iter().enumerate() {
            eprintln!("Pose {}", index + 1);
            let joints = estimate(&mut model, &image, b, w, h, split)?;
            people.push(person(&joints, iw as f32 / image.width() as f32, ih as f32 / image.height() as f32));
        }
    }
    std::fs::write(&request.output, serde_json::to_vec(&json!({"version":1.3,"canvas_width":iw,"canvas_height":ih,"people":people}))?)?;
    eprintln!("Completed; unloading models and runtime");
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn wholebody_indices_map_to_openpose_without_losing_hands_or_feet() {
        let joints: Vec<_> = (0..133).map(|i| [i as f32, i as f32 * 2., 0.8]).collect();
        let value = super::person(&joints, 2., 3.);
        assert_eq!(value["pose_keypoints_2d"].as_array().unwrap().len(), 75);
        assert_eq!(value["pose_keypoints_2d"][19 * 3], 34.);
        assert_eq!(value["face_keypoints_2d"][0], 46.);
        assert_eq!(value["hand_left_keypoints_2d"][0], 182.);
        assert_eq!(value["hand_right_keypoints_2d"][0], 224.);
        assert_eq!(value["face_keypoints_2d"].as_array().unwrap().len(), 68 * 3);
    }
    #[test]
    fn body_only_does_not_invent_face_or_fingers() {
        let joints = vec![[10., 20., 0.9]; 17];
        let value = super::person(&joints, 1., 1.);
        assert!(value["face_keypoints_2d"].as_array().unwrap().is_empty());
        assert!(value["hand_left_keypoints_2d"].as_array().unwrap().is_empty());
        assert_eq!(value["pose_keypoints_2d"][19 * 3 + 2], 0.);
    }
}
