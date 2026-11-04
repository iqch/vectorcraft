use image::{GrayImage, imageops::FilterType};
use ort::{
    execution_providers::{CUDAExecutionProvider, DirectMLExecutionProvider},
    session::Session,
    value::{Tensor, ValueType},
};
use serde::Deserialize;
use std::{error::Error, path::PathBuf};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
mod pose;
#[derive(Deserialize)]
struct Request {
    model: PathBuf,
    profile: String,
    #[serde(default = "auto")]
    activation: String,
    #[serde(default = "cpu")]
    device: String,
    #[serde(default = "threads")]
    threads: usize,
    items: Vec<Item>,
}
#[derive(Deserialize)]
struct Item {
    input: PathBuf,
    output: PathBuf,
}
fn cpu() -> String {
    "cpu".into()
}
fn threads() -> usize {
    6
}
fn auto() -> String {
    "auto".into()
}
fn mask_values(values: &[f32], profile: &str, activation: &str) -> Result<Vec<u8>> {
    if values.is_empty() || values.iter().any(|v| !v.is_finite()) {
        return Err("empty or non-finite model output".into());
    }
    if !matches!(activation, "auto" | "sigmoid" | "none") {
        return Err("activation must be auto, sigmoid or none".into());
    }
    let min = values.iter().copied().fold(f32::INFINITY, f32::min);
    let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let normalize = matches!(profile, "u2net" | "isnet");
    Ok(values
        .iter()
        .map(|v| {
            let alpha = if normalize && max - min > 1e-6 {
                (*v - min) / (max - min)
            } else if activation == "sigmoid" || (activation == "auto" && !normalize && (min < 0.0 || max > 1.0)) {
                1.0 / (1.0 + (-*v).exp())
            } else {
                *v
            };
            (alpha.clamp(0.0, 1.0) * 255.0).round() as u8
        })
        .collect())
}
fn combine_alpha(original: u8, mask: u8) -> u8 {
    ((u16::from(original) * u16::from(mask) + 127) / 255) as u8
}
fn main() {
    if let Err(error) = run() {
        eprintln!("ONNX worker: {error}");
        std::process::exit(1);
    }
}
fn run() -> Result<()> {
    let path = std::env::args_os().nth(1).ok_or("expected request.json")?;
    let value: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    if value.get("operation").and_then(|v| v.as_str()) == Some("pose") {
        return pose::run(value);
    }
    let request: Request = serde_json::from_value(value)?;
    if request.items.is_empty() || request.items.len() > 128 {
        return Err("invalid image count".into());
    }
    let mut builder = Session::builder()?.with_intra_threads(request.threads.clamp(1, 64))?;
    builder = match request.device.as_str() {
        "cpu" => builder,
        "cuda" => builder.with_execution_providers([CUDAExecutionProvider::default().build().error_on_failure()])?,
        "directml" => builder
            .with_memory_pattern(false)?
            .with_parallel_execution(false)?
            .with_execution_providers([DirectMLExecutionProvider::default().build().error_on_failure()])?,
        _ => return Err("VECTORCRAFT_MODELS_DEVICE must be cpu, cuda or directml".into()),
    };
    eprintln!("Loading {} ({})", request.model.display(), request.device);
    let mut session = builder.commit_from_file(&request.model)?;
    if session.inputs.len() != 1 {
        return Err("expected one RGB NCHW model input".into());
    }
    let input = session.inputs.first().ok_or("missing model input")?;
    let ValueType::Tensor { shape, .. } = &input.input_type else {
        return Err("model input is not a tensor".into());
    };
    if shape.len() != 4 || shape.get(1).is_some_and(|c| *c > 0 && *c != 3) {
        return Err("expected RGB NCHW input".into());
    }
    let fallback = if request.profile == "u2net" { 320 } else { 1024 };
    let dimension = |index| -> Result<u32> {
        let n = shape.get(index).copied().filter(|n| *n > 0).unwrap_or(fallback);
        if !(1..=4096).contains(&n) {
            return Err("unsupported model dimensions".into());
        }
        Ok(n as u32)
    };
    let (w, h) = (dimension(3)?, dimension(2)?);
    for (index, item) in request.items.iter().enumerate() {
        eprintln!("Image {}/{}", index + 1, request.items.len());
        let reader = image::ImageReader::open(&item.input)?.with_guessed_format()?;
        let (iw, ih) = image::ImageReader::open(&item.input)?.with_guessed_format()?.into_dimensions()?;
        if u64::from(iw) * u64::from(ih) > 16_000_000 {
            return Err("image exceeds 16 million pixels".into());
        }
        let mut original = reader.decode()?.into_rgba8();
        let resized = image::imageops::resize(&original, w, h, FilterType::Triangle);
        let maximum = if matches!(request.profile.as_str(), "u2net" | "isnet") {
            resized.pixels().flat_map(|p| p.0.into_iter().take(3)).max().unwrap_or(255).max(1) as f32
        } else {
            255.0
        };
        let plane = (w as usize) * (h as usize);
        let mut data = vec![0.0f32; plane * 3];
        for (i, p) in resized.pixels().enumerate() {
            for channel in 0..3 {
                let value = f32::from(p.0[channel]) / maximum;
                data[channel * plane + i] =
                    if request.profile == "isnet" { value - 0.5 } else { (value - [0.485, 0.456, 0.406][channel]) / [0.229, 0.224, 0.225][channel] };
            }
        }
        let tensor = Tensor::from_array(([1usize, 3, h as usize, w as usize], data))?;
        let outputs = session.run(ort::inputs![tensor])?;
        let output = outputs.iter().next().ok_or("missing mask output")?.1;
        let (shape, values) = output.try_extract_tensor::<f32>()?;
        let mw = *shape.last().ok_or("missing mask width")?;
        let mh = *shape.get(shape.len().saturating_sub(2)).ok_or("missing mask height")?;
        if !(1..=4096).contains(&mw) || !(1..=4096).contains(&mh) {
            return Err("invalid mask shape".into());
        }
        let count = (mw * mh) as usize;
        let values = values.get(..count).ok_or("incomplete mask")?;
        let mask = mask_values(values, &request.profile, &request.activation)?;
        let mask = GrayImage::from_raw(mw as u32, mh as u32, mask).ok_or("invalid mask buffer")?;
        let mask = image::imageops::resize(&mask, iw, ih, FilterType::Triangle);
        for (pixel, alpha) in original.pixels_mut().zip(mask.pixels()) {
            pixel.0[3] = combine_alpha(pixel.0[3], alpha.0[0]);
        }
        original.save(&item.output)?;
    }
    eprintln!("Completed; unloading model and runtime");
    Ok(())
}
#[cfg(test)]
mod tests {
    #[test]
    fn alpha_preserves_existing_transparency() {
        assert_eq!(super::combine_alpha(0, 255), 0);
        assert_eq!(super::combine_alpha(128, 128), 64);
        assert_eq!(super::combine_alpha(64, 255), 64);
    }
    #[test]
    fn masks_support_probabilities_logits_and_constant_outputs() {
        assert_eq!(super::mask_values(&[0.0, 0.5, 1.0], "imagenet", "auto").unwrap(), [0, 128, 255]);
        assert_eq!(super::mask_values(&[0.0], "imagenet", "sigmoid").unwrap(), [128]);
        assert_eq!(super::mask_values(&[0.0, 0.0], "u2net", "auto").unwrap(), [0, 0]);
        assert!(super::mask_values(&[f32::NAN], "imagenet", "auto").is_err());
    }
}
