//! Offline SVG preview. Never let a project choose files to read from the host.
use anyhow::{Context as _, Result, ensure};
use resvg::{tiny_skia, usvg};
use std::sync::{Arc, OnceLock};

fn fonts() -> Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            for bytes in [
                include_bytes!("../../../assets/fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf")
                    .as_slice(),
                include_bytes!("../../../assets/fonts/ibm-plex-sans/IBMPlexSans-SemiBold.ttf")
                    .as_slice(),
            ] {
                db.load_font_data(bytes.to_vec());
            }
            db.set_sans_serif_family("IBM Plex Sans");
            db.set_serif_family("IBM Plex Sans");
            db.set_monospace_family("IBM Plex Sans");
            Arc::new(db)
        })
        .clone()
}

fn rasterize(source: &str) -> Result<image::Frame> {
    let doc = usvg::roxmltree::Document::parse_with_options(
        source,
        usvg::roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 50_000,
            ..Default::default()
        },
    )
    .context("SVG non valide")?;
    for node in doc.descendants().filter(|n| n.is_element()) {
        ensure!(
            !matches!(
                node.tag_name().name(),
                "image" | "feImage" | "script" | "foreignObject"
            ),
            "Aperçu SVG autonome uniquement · élément {} non pris en charge",
            node.tag_name().name()
        );
    }
    let opts = usvg::Options {
        fontdb: fonts(),
        font_family: "IBM Plex Sans".into(),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_xmltree(&doc, &opts)?;
    let size = tree.size();
    let (width, height) = (size.width(), size.height());
    let scale = (2048. / width.max(height)).min(2.);
    let w = (width * scale).round().clamp(1., 2048.) as u32;
    let h = (height * scale).round().clamp(1., 2048.) as u32;
    let mut pixels = tiny_skia::Pixmap::new(w, h).context("Dimensions SVG non valides")?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    let mut data = pixels.take();
    for px in data.chunks_exact_mut(4) {
        px.swap(0, 2);
        let alpha = px[3] as u32;
        if alpha != 0 && alpha != 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    Ok(image::Frame::new(
        image::RgbaImage::from_raw(w, h, data).context("Tampon SVG non valide")?,
    ))
}

#[cfg(target_os = "ios")]
pub fn render(source: &str) -> Result<Arc<gpui::RenderImage>, gpui::SharedString> {
    rasterize(source)
        .map(|frame| Arc::new(gpui::RenderImage::new(vec![frame])))
        .map_err(|error| format!("{error:#}").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inline_symbols_transparency_and_text() -> Result<()> {
        let frame = rasterize(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="32"><defs><rect id="a" width="12" height="16" fill="red" opacity=".5"/></defs><use href="#a"/><text x="20" y="24">Duo</text></svg>"##,
        )?;
        let pixels = frame.buffer();
        assert_eq!(pixels.dimensions(), (200, 64));
        assert_eq!(pixels.get_pixel(4, 4).0, [0, 0, 255, 128]);
        assert!(
            pixels
                .enumerate_pixels()
                .any(|(x, _, p)| x > 40 && p[3] != 0)
        );
        Ok(())
    }
    #[test]
    fn no_external_images_or_scripts() {
        for elem in [
            r#"<image href="/tmp/test.svg"/>"#,
            r#"<image href="https://example.invalid/test.png"/>"#,
            r#"<feImage href="data:image/png;base64,AA=="/>"#,
            "<script/>",
            "<foreignObject/>",
        ] {
            assert!(
                rasterize(&format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg">{elem}</svg>"#
                ))
                .is_err()
            );
        }
        assert!(rasterize("<svg>").is_err());
        assert!(rasterize(r#"<!DOCTYPE svg [<!ENTITY x "x">]><svg>&x;</svg>"#).is_err());
    }
    #[test]
    fn scale_to_mobile_budget() -> Result<()> {
        let frame = rasterize(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="200000" height="10000"/>"#,
        )?;
        assert_eq!(frame.buffer().dimensions(), (2048, 102));
        Ok(())
    }
}
