//! Pictures inserted in the report: any usual format in, PNG or JPEG out.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use image::{codecs::jpeg::JpegEncoder, imageops::FilterType, DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use stataxis_core::{project::ImageEntry, t, tf, Result, StatError};
use std::io::Cursor;

/// Longest side kept: about 300 points per inch at the full width of a page.
const LONGEST: u32 = 2_000;
const MAX_BYTES: usize = 60 << 20;

/// Turns a photo the way it was taken, reduces it and stores it compactly.
pub fn picture(id: &str, name: &str, bytes: &[u8]) -> Result<ImageEntry> {
    if bytes.len() > MAX_BYTES {
        return Err(StatError::invalid(t!("La imagen es demasiado grande: el máximo son 60 MB.")));
    }
    let fail = |e: String| StatError::Parse(tf!("no se pudo leer la imagen: {}", e));
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| fail(e.to_string()))?;
    let format = reader.format();
    let mut decoder = reader.into_decoder().map_err(|e| fail(e.to_string()))?;
    let turn = decoder.orientation().map_err(|e| fail(e.to_string()))?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(|e| fail(e.to_string()))?;
    picture.apply_orientation(turn);
    if picture.width().max(picture.height()) > LONGEST {
        picture = picture.resize(LONGEST, LONGEST, FilterType::CatmullRom);
    }
    let mut out = Vec::new();
    // Photos are JPEG; drawings and what has transparency stay without loss.
    let photo = !picture.color().has_alpha() && !matches!(format, Some(ImageFormat::Png | ImageFormat::Gif | ImageFormat::Bmp));
    if photo {
        JpegEncoder::new_with_quality(&mut out, 88).encode_image(&picture.to_rgb8()).map_err(|e| fail(e.to_string()))?;
    } else {
        picture.write_to(&mut Cursor::new(&mut out), ImageFormat::Png).map_err(|e| fail(e.to_string()))?;
    }
    Ok(ImageEntry {
        id: id.into(),
        name: name.into(),
        mime: if photo { "image/jpeg" } else { "image/png" }.into(),
        width: picture.width(),
        height: picture.height(),
        data: BASE64.encode(out),
    })
}

pub(crate) fn bytes(e: &ImageEntry) -> Vec<u8> {
    BASE64.decode(&e.data).unwrap_or_default()
}

pub(crate) fn extension(e: &ImageEntry) -> &'static str {
    if e.mime == "image/jpeg" { "jpg" } else { "png" }
}

pub fn data_url(e: &ImageEntry) -> String {
    format!("data:{};base64,{}", e.mime, e.data)
}
