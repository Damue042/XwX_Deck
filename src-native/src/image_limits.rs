//! Keep Anthropic Messages image blocks within the upstream size rules.
//!
//! Claude rejects a request whose history carries more than 20 images when any
//! of them is larger than 2000 px on a side. Codex resends the whole history on
//! every turn, so one oversized screenshot makes the conversation unusable.
//! Scale only the images that break the rule and leave every other byte alone.
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{imageops::FilterType, ImageFormat, ImageReader};
use serde_json::Value;
use std::io::Cursor;

const MANY_IMAGES: usize = 20;
const MANY_IMAGE_EDGE: u32 = 2000;

fn each_image(value: &mut Value, visit: &mut dyn FnMut(&mut Value)) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|v| each_image(v, visit)),
        Value::Object(map) => {
            if map.get("type").and_then(Value::as_str) == Some("image")
                && map["source"]["type"] == "base64"
            {
                visit(&mut map["source"]);
            } else if let Some(content) = map.get_mut("content") {
                each_image(content, visit);
            }
        }
        _ => {}
    }
}

fn count(body: &mut Value) -> usize {
    let mut count = 0;
    if let Some(messages) = body.get_mut("messages") {
        each_image(messages, &mut |_| count += 1);
    }
    count
}

fn shrink(source: &mut Value, edge: u32) -> Result<bool, String> {
    let data = source["data"].as_str().unwrap_or("");
    let bytes = STANDARD.decode(data.trim()).map_err(|e| e.to_string())?;
    let reader = ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let format = reader.format();
    let (width, height) = reader.into_dimensions().map_err(|e| e.to_string())?;
    if width <= edge && height <= edge {
        return Ok(false);
    }
    let image = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
    let image = image.resize(edge, edge, FilterType::Triangle);
    let (format, media) = if format == Some(ImageFormat::Jpeg) {
        (ImageFormat::Jpeg, "image/jpeg")
    } else {
        (ImageFormat::Png, "image/png")
    };
    let image = if format == ImageFormat::Jpeg {
        image::DynamicImage::ImageRgb8(image.to_rgb8())
    } else {
        image
    };
    let mut out = Cursor::new(Vec::new());
    image
        .write_to(&mut out, format)
        .map_err(|e| e.to_string())?;
    source["data"] = Value::String(STANDARD.encode(out.into_inner()));
    source["media_type"] = Value::String(media.into());
    Ok(true)
}

/// Scale oversized base64 images in place. Returns how many were scaled.
/// Only requests with more than 20 images are touched; an image that cannot be
/// decoded is left unchanged for the upstream to judge.
pub(super) fn fit(body: &mut Value) -> usize {
    if count(body) <= MANY_IMAGES {
        return 0;
    }
    let mut scaled = 0;
    if let Some(messages) = body.get_mut("messages") {
        each_image(messages, &mut |source| {
            if shrink(source, MANY_IMAGE_EDGE).unwrap_or(false) {
                scaled += 1;
            }
        });
    }
    scaled
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn png(width: u32, height: u32) -> String {
        let image = image::RgbImage::from_pixel(width, height, image::Rgb([200, 30, 30]));
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, ImageFormat::Png).unwrap();
        STANDARD.encode(out.into_inner())
    }

    fn block(data: &str) -> Value {
        json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":data}})
    }

    fn size(block: &Value) -> (u32, u32) {
        let bytes = STANDARD
            .decode(block["source"]["data"].as_str().unwrap())
            .unwrap();
        let image = image::load_from_memory(&bytes).unwrap();
        (image.width(), image.height())
    }

    #[test]
    fn many_images_scale_only_the_oversized_ones() {
        let small = png(8, 8);
        let mut content: Vec<Value> = (0..20).map(|_| block(&small)).collect();
        content.push(
            json!({"type":"tool_result","tool_use_id":"t","content":[block(&png(1178, 2556))]}),
        );
        content.push(block(&png(4144, 1524)));
        let mut body = json!({"messages":[{"role":"user","content":content}]});
        assert_eq!(fit(&mut body), 2);
        let parts = body["messages"][0]["content"].as_array().unwrap();
        assert_eq!(size(&parts[0]), (8, 8));
        assert_eq!(parts[0]["source"]["data"], small);
        let (w, h) = size(&parts[20]["content"][0]);
        assert!(w <= 2000 && h == 2000, "{w}x{h}");
        let (w, h) = size(&parts[21]);
        assert!(w == 2000 && h <= 2000, "{w}x{h}");
    }

    #[test]
    fn few_images_keep_their_original_size() {
        let large = png(2560, 1640);
        let mut body =
            json!({"messages":[{"role":"user","content":[block(&large), block(&png(8, 8))]}]});
        assert_eq!(fit(&mut body), 0);
        assert_eq!(body["messages"][0]["content"][0]["source"]["data"], large);
    }

    #[test]
    fn undecodable_images_and_url_sources_are_left_alone() {
        let mut content: Vec<Value> = (0..21).map(|_| block("bm90IGFuIGltYWdl")).collect();
        content.push(
            json!({"type":"image","source":{"type":"url","url":"https://example.com/a.png"}}),
        );
        let mut body = json!({"messages":[{"role":"user","content":content}]});
        let before = body.clone();
        assert_eq!(fit(&mut body), 0);
        assert_eq!(body, before);
    }
}
