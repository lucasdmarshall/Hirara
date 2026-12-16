//! QR generation (`qrcode`) and barcode decode (`rxing`). Module placement can
//! differ from segno; a generated code must still decode to the same payload.
use crate::text;
use image::{ImageBuffer, Luma, Rgb, RgbImage};
use qrcode::QrCode;
use qrcode::types::QrError;
use rxing::{
    BarcodeFormat, BinaryBitmap, DecodeHints, EncodeHints, MultiFormatReader, MultiFormatWriter,
    RGBLuminanceSource, Reader, Writer, common::HybridBinarizer,
};
use serde_json::{Value, json};
use std::path::Path;

pub fn run(action: &str, v: &Value) -> Result<Value, String> {
    match action {
        "qr_generate" => qr_generate(v),
        "barcode_read" => barcode_read(v),
        "barcode_generate" => barcode_generate(v),
        _ => Err("unknown native action".into()),
    }
}

fn kind_of(text: &str) -> &'static str {
    let low = text.to_ascii_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") {
        "url"
    } else if low.starts_with("wifi:") {
        "wifi"
    } else if low.starts_with("begin:vcard") {
        "vcard"
    } else if low.starts_with("mailto:") {
        "email"
    } else if low.starts_with("tel:") {
        "phone"
    } else if low.starts_with("begin:vevent") {
        "calendar"
    } else if low.starts_with("geo:") {
        "location"
    } else {
        "text"
    }
}

fn level(name: &str) -> Result<qrcode::EcLevel, String> {
    match name.to_ascii_uppercase().as_str() {
        "L" => Ok(qrcode::EcLevel::L),
        "M" => Ok(qrcode::EcLevel::M),
        "Q" => Ok(qrcode::EcLevel::Q),
        "H" => Ok(qrcode::EcLevel::H),
        _ => Err("error_correction must be L, M, Q or H".into()),
    }
}

fn qr_generate(v: &Value) -> Result<Value, String> {
    let data = v.get("data").and_then(Value::as_str).unwrap_or("");
    if data.is_empty() {
        return Ok(json!({"error": "data is required"}));
    }
    if data.len() > 4000 {
        return Ok(json!({"error": "data is longer than a QR code can hold (about 2,900 bytes)"}));
    }
    let ec = v
        .get("error_correction")
        .and_then(Value::as_str)
        .unwrap_or("M");
    let ec = match level(ec) {
        Ok(ec) => ec,
        Err(error) => return Ok(json!({"error": error})),
    };
    let fmt = v.get("format").and_then(Value::as_str).unwrap_or("png");
    if !matches!(fmt, "png" | "svg") {
        return Ok(json!({"error": "format must be png or svg"}));
    }
    let scale = v.get("scale").and_then(Value::as_u64).unwrap_or(8) as u32;
    let border = v.get("border").and_then(Value::as_u64).unwrap_or(4) as u32;
    if !(1..=50).contains(&scale) || border > 20 {
        return Ok(json!({"error": "scale must be 1..50 and border 0..20"}));
    }
    let code = match QrCode::with_error_correction_level(data, ec) {
        Ok(code) => code,
        Err(QrError::DataTooLong) => {
            return Ok(json!({"error": "cannot encode: data too long"}));
        }
        Err(e) => return Ok(json!({"error": format!("cannot encode: {e}")})),
    };
    let modules = code.width() as u32;
    let side = (modules + border * 2) * scale;
    let bytes = if fmt == "svg" {
        svg(&code, border, scale).into_bytes()
    } else {
        let image = render_png(&code, scale, border);
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut buf, image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        buf.into_inner()
    };
    Ok(json!({
        "bytes_b64": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes),
        "version": match code.version() {
            qrcode::Version::Normal(n) | qrcode::Version::Micro(n) => n.to_string(),
        },
        "error_correction": match ec {
            qrcode::EcLevel::L => "L",
            qrcode::EcLevel::M => "M",
            qrcode::EcLevel::Q => "Q",
            qrcode::EcLevel::H => "H",
        },
        "modules": modules,
        "width": side,
        "height": side,
        "kind": kind_of(data),
        "format": fmt,
        "error": null,
    }))
}

fn render_png(code: &QrCode, scale: u32, border: u32) -> RgbImage {
    let modules = code.width() as u32;
    let side = modules + border * 2;
    let mut img = RgbImage::from_pixel(side * scale, side * scale, Rgb([255, 255, 255]));
    let colors = code.to_colors();
    for y in 0..modules {
        for x in 0..modules {
            if colors[(y * modules + x) as usize] == qrcode::Color::Dark {
                for dy in 0..scale {
                    for dx in 0..scale {
                        img.put_pixel(
                            (x + border) * scale + dx,
                            (y + border) * scale + dy,
                            Rgb([0, 0, 0]),
                        );
                    }
                }
            }
        }
    }
    img
}

fn svg(code: &QrCode, border: u32, scale: u32) -> String {
    let modules = code.width() as u32;
    let side = (modules + border * 2) * scale;
    let mut body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{side}\" height=\"{side}\" viewBox=\"0 0 {side} {side}\">\n<rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/>\n"
    );
    let colors = code.to_colors();
    for y in 0..modules {
        for x in 0..modules {
            if colors[(y * modules + x) as usize] == qrcode::Color::Dark {
                let px = (x + border) * scale;
                let py = (y + border) * scale;
                body.push_str(&format!("<rect x=\"{px}\" y=\"{py}\" width=\"{scale}\" height=\"{scale}\" fill=\"#000000\"/>\n"));
            }
        }
    }
    body.push_str("</svg>\n");
    body
}

fn barcode_read(v: &Value) -> Result<Value, String> {
    let path = text(v, "path")?;
    let image = image::open(path).map_err(|e| format!("not a readable image: {e}"))?;
    let rgb = image.to_rgb8();
    let attempts: Vec<(String, RgbImage, u32)> = {
        let mut out = vec![("original".into(), rgb.clone(), 1u32)];
        let grey = autocontrast(&image.to_luma8());
        out.push(("greyscale".into(), grey_to_rgb(&grey), 1));
        let max = rgb.width().max(rgb.height());
        if max < 1600 {
            let big = image::imageops::resize(
                &grey,
                grey.width() * 2,
                grey.height() * 2,
                image::imageops::FilterType::Lanczos3,
            );
            out.push(("upscaled".into(), grey_to_rgb(&autocontrast(&big)), 2));
        }
        out
    };
    for (name, candidate, scale) in attempts {
        if let Some(found) = decode_rgb(&candidate) {
            let codes: Vec<Value> = found
                .into_iter()
                .map(|(format, data, rect)| {
                    let (text, binary) = match String::from_utf8(data.clone()) {
                        Ok(text) => (text, false),
                        Err(_) => (
                            base64::Engine::encode(
                                &base64::engine::general_purpose::STANDARD,
                                data,
                            ),
                            true,
                        ),
                    };
                    json!({
                        "type": format,
                        "data": text,
                        "binary": binary,
                        "kind": if binary { "binary" } else { kind_of(&text) },
                        "rect": {
                            "x": rect.0 / scale,
                            "y": rect.1 / scale,
                            "width": rect.2 / scale,
                            "height": rect.3 / scale,
                        },
                        "orientation": null,
                        "quality": null,
                    })
                })
                .collect();
            let count = codes.len();
            return Ok(json!({"codes": codes, "count": count, "pass": name, "error": null}));
        }
    }
    Ok(json!({"codes": [], "count": 0, "pass": null, "error": null}))
}

type CodeHit = (String, Vec<u8>, (u32, u32, u32, u32));

fn decode_rgb(image: &RgbImage) -> Option<Vec<CodeHit>> {
    let pixels: Vec<u32> = image
        .pixels()
        .map(|pixel| ((pixel[0] as u32) << 16) | ((pixel[1] as u32) << 8) | pixel[2] as u32)
        .collect();
    let source = RGBLuminanceSource::new_with_width_height_pixels(
        image.width() as usize,
        image.height() as usize,
        &pixels,
    );
    let mut bitmap = BinaryBitmap::new(HybridBinarizer::new(source));
    let hints = DecodeHints {
        TryHarder: Some(true),
        ..DecodeHints::default()
    };
    let mut reader = MultiFormatReader::default();
    let result = reader.decode_with_hints(&mut bitmap, &hints).ok()?;
    let points = result.getPoints();
    let (min_x, min_y, max_x, max_y) = points.iter().fold(
        (f32::MAX, f32::MAX, 0.0f32, 0.0f32),
        |(x0, y0, x1, y1), p| (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)),
    );
    let rect = (
        min_x.max(0.0) as u32,
        min_y.max(0.0) as u32,
        (max_x - min_x).max(1.0) as u32,
        (max_y - min_y).max(1.0) as u32,
    );
    let format = format!("{:?}", result.getBarcodeFormat())
        .to_ascii_uppercase()
        .replace('_', "");
    let data = result.getText().as_bytes().to_vec();
    Some(vec![(format, data, rect)])
}

fn grey_to_rgb(image: &ImageBuffer<Luma<u8>, Vec<u8>>) -> RgbImage {
    RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let v = image.get_pixel(x, y)[0];
        Rgb([v, v, v])
    })
}

fn autocontrast(image: &ImageBuffer<Luma<u8>, Vec<u8>>) -> ImageBuffer<Luma<u8>, Vec<u8>> {
    let mut lo = 255u8;
    let mut hi = 0u8;
    for p in image.pixels() {
        lo = lo.min(p[0]);
        hi = hi.max(p[0]);
    }
    if hi <= lo {
        return image.clone();
    }
    ImageBuffer::from_fn(image.width(), image.height(), |x, y| {
        let v = image.get_pixel(x, y)[0];
        Luma([((v - lo) as u16 * 255 / (hi - lo) as u16) as u8])
    })
}

fn barcode_generate(v: &Value) -> Result<Value, String> {
    let data = text(v, "data")?;
    let format = match v
        .get("format")
        .and_then(Value::as_str)
        .unwrap_or("CODE_128")
    {
        "CODE128" | "CODE_128" => BarcodeFormat::CODE_128,
        "CODE39" | "CODE_39" => BarcodeFormat::CODE_39,
        "QR" | "QR_CODE" => BarcodeFormat::QR_CODE,
        other => return Ok(json!({"error": format!("unsupported barcode format {other}")})),
    };
    let path = text(v, "path")?;
    let writer = MultiFormatWriter;
    let hints = EncodeHints::default();
    let matrix = writer
        .encode_with_hints(data, &format, 400, 160, &hints)
        .map_err(|e| format!("cannot encode: {e}"))?;
    let width = matrix.width();
    let height = matrix.height();
    let scale = 4u32;
    let mut img = RgbImage::from_pixel(width * scale, height * scale, Rgb([255, 255, 255]));
    for y in 0..height {
        for x in 0..width {
            if matrix.get(x, y) {
                for dy in 0..scale {
                    for dx in 0..scale {
                        img.put_pixel(x * scale + dx, y * scale + dy, Rgb([0, 0, 0]));
                    }
                }
            }
        }
    }
    img.save(Path::new(path)).map_err(|e| e.to_string())?;
    Ok(json!({"path": path, "error": null}))
}
