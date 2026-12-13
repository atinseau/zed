//! Decode on the storage worker. The UI receives only fully validated GPUI frames.
use anyhow::{Context as _, Result, ensure};
use image::{
    AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageFormat as Format, ImageReader,
};
use std::io::Cursor;

pub const MAX_FILE: u64 = 16 * 1024 * 1024;
pub const TOO_LARGE: &str = "Image supérieure à 16 Mio";
const SIDE: u32 = 4096;
const MAX_RGBA: u64 = 48 * 1024 * 1024;
const MAX_FRAMES: usize = 240;

pub struct Raster {
    pub frames: Vec<Frame>,
    pub dimensions: (u32, u32),
    pub format: &'static str,
    pub bytes: usize,
}

fn check((width, height): (u32, u32), count: usize) -> Result<()> {
    ensure!(
        (1..=SIDE).contains(&width) && (1..=SIDE).contains(&height),
        "Dimensions d’image hors limites (4096 px par côté)"
    );
    ensure!(
        count <= MAX_FRAMES && width as u64 * height as u64 * 4 * count as u64 <= MAX_RGBA,
        "Image trop volumineuse après décodage (48 Mio ou 240 images)"
    );
    Ok(())
}

fn limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(SIDE);
    limits.max_image_height = Some(SIDE);
    limits.max_alloc = Some(MAX_RGBA * 2);
    limits
}

fn animation<'a>(mut decoder: impl AnimationDecoder<'a> + ImageDecoder) -> Result<Vec<Frame>> {
    let dims = decoder.dimensions();
    check(dims, 1)?;
    decoder.set_limits(limits())?;
    let mut frames = Vec::new();
    for frame in decoder.into_frames() {
        let frame = frame?;
        check(dims, frames.len() + 1)?;
        ensure!(frame.buffer().dimensions() == dims, "Trame incohérente");
        frames.push(frame);
    }
    ensure!(!frames.is_empty(), "Animation vide");
    Ok(frames)
}

pub fn decode(bytes: &[u8]) -> Result<Raster> {
    ensure!(bytes.len() as u64 <= MAX_FILE, TOO_LARGE);
    let kind = image::guess_format(bytes).context("Image non reconnue")?;
    let format = match kind {
        Format::Png => "PNG",
        Format::Jpeg => "JPEG",
        Format::Gif => "GIF",
        Format::WebP => "WebP",
        Format::Bmp => "BMP",
        Format::Tiff => "TIFF",
        Format::Ico => "ICO",
        Format::Pnm => "PNM",
        _ => anyhow::bail!("Format d’image non pris en charge · {kind:?}"),
    };
    let mut frames = match kind {
        Format::Gif => animation(image::codecs::gif::GifDecoder::new(Cursor::new(bytes))?)?,
        Format::WebP => {
            let mut webp = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))?;
            if webp.has_animation() {
                webp.set_background_color(image::Rgba([0, 0, 0, 0]))?;
                animation(webp)?
            } else {
                still(webp)?
            }
        }
        _ => {
            let mut reader = ImageReader::with_format(Cursor::new(bytes), kind);
            reader.limits(limits());
            still(reader.into_decoder()?)?
        }
    };
    let dimensions = frames[0].buffer().dimensions();
    // GPUI's RenderImage stores BGRA, including transparent pixels.
    for frame in &mut frames {
        for pixel in frame.buffer_mut().chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
    }
    Ok(Raster {
        format,
        dimensions,
        frames,
        bytes: bytes.len(),
    })
}

fn still(decoder: impl ImageDecoder) -> Result<Vec<Frame>> {
    let dimensions = decoder.dimensions();
    check(dimensions, 1)?;
    ensure!(
        decoder.total_bytes() <= MAX_RGBA,
        "Image trop volumineuse après décodage"
    );
    let rgba = DynamicImage::from_decoder(decoder)?.into_rgba8();
    ensure!(
        rgba.dimensions() == dimensions,
        "Dimensions d’image incohérentes"
    );
    Ok(vec![Frame::new(rgba)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn supported_formats_and_bgra() -> Result<()> {
        for (kind, name) in [
            (Format::Png, "PNG"),
            (Format::WebP, "WebP"),
            (Format::Bmp, "BMP"),
            (Format::Ico, "ICO"),
            (Format::Tiff, "TIFF"),
            (Format::Jpeg, "JPEG"),
            (Format::Pnm, "PNM"),
        ] {
            let mut data = Cursor::new(Vec::new());
            let pixels =
                DynamicImage::ImageRgba8(RgbaImage::from_pixel(8, 8, Rgba([255, 32, 1, 128])));
            if matches!(kind, Format::Jpeg | Format::Pnm) {
                pixels.to_rgb8().write_to(&mut data, kind)?;
            } else {
                pixels.write_to(&mut data, kind)?;
            }
            let decoded = decode(data.get_ref())?;
            assert_eq!(decoded.format, name);
            assert_eq!(decoded.dimensions, (8, 8));
            assert_eq!(decoded.bytes, data.get_ref().len());
            assert_eq!(decoded.frames.len(), 1);
            if kind == Format::Png {
                assert_eq!(
                    decoded.frames[0].buffer().get_pixel(0, 0).0,
                    [1, 32, 255, 128]
                );
            }
        }
        Ok(())
    }

    #[test]
    fn gif_keeps_frames_and_delays() -> Result<()> {
        let mut bytes = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            for red in [1, 255] {
                encoder.encode_frame(Frame::from_parts(
                    RgbaImage::from_pixel(3, 3, Rgba([red, 0, 0, 255])),
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(90, 1),
                ))?;
            }
        }
        let decoded = decode(&bytes)?;
        assert_eq!(decoded.format, "GIF");
        assert_eq!(decoded.frames.len(), 2);
        assert_eq!(
            decoded.frames[1].delay(),
            image::Delay::from_numer_denom_ms(90, 1)
        );
        assert_eq!(
            decoded.frames[1].buffer().get_pixel(0, 0).0,
            [0, 0, 255, 255]
        );
        Ok(())
    }

    #[test]
    fn reject_invalid_or_oversized_images() {
        assert!(decode(b"not an image").is_err());
        assert!(decode(b"GIF89a").is_err());
        assert!(decode(b"P6\n4100 12\n255\n").is_err());
        assert!(decode(&vec![0; MAX_FILE as usize + 1]).is_err());
        assert!(check((1, 1), MAX_FRAMES + 1).is_err());
        assert!(check((4096, 4096), 1).is_err());
        assert!(check((1024, 1024), 13).is_err());
        assert!(check((4096, 1), 1).is_ok());
    }
}
