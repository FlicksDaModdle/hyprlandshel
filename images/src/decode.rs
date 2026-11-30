//! Pictures from disk to something GPUI can draw: turned the right way up
//! (EXIF), animated ones kept as their frames, SVG drawn at a good size.

use gpui::RenderImage;
use image::{
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
    AnimationDecoder, Delay, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, RgbaImage,
};
use smallvec::SmallVec;
use std::io::BufReader;
use std::path::Path;
use std::sync::Arc;

pub struct Loaded {
    pub image: Arc<RenderImage>,
    /// As shown: sideways photos already turned.
    pub w: u32,
    pub h: u32,
    pub animated: bool,
    pub format: String,
}

/// What a picture is, without drawing it: size as shown, format, and whether it moves.
pub struct Probe {
    pub w: u32,
    pub h: u32,
    pub format: String,
}

fn bgra(mut img: RgbaImage) -> RgbaImage {
    for px in img.pixels_mut() {
        px.0.swap(0, 2);
    }
    img
}

fn make(frames: Vec<Frame>, w: u32, h: u32, animated: bool, format: &str) -> Loaded {
    let v: SmallVec<[Frame; 1]> = frames.into_iter().collect();
    Loaded { image: Arc::new(RenderImage::new(v)), w, h, animated, format: format.into() }
}

fn is_svg(path: &Path) -> bool {
    matches!(path.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref(), Some("svg" | "svgz"))
}

fn svg_options() -> resvg::usvg::Options<'static> {
    let mut o = resvg::usvg::Options::default();
    o.fontdb_mut().load_system_fonts();
    o
}

pub fn probe(path: &Path) -> Option<Probe> {
    if is_svg(path) {
        let data = std::fs::read(path).ok()?;
        let tree = resvg::usvg::Tree::from_data(&data, &svg_options()).ok()?;
        let s = tree.size();
        return Some(Probe { w: s.width().round() as u32, h: s.height().round() as u32, format: "SVG".into() });
    }
    let reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let format = reader.format().map(|f| format!("{f:?}").to_uppercase()).unwrap_or_else(|| "?".into());
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    let o = decoder.orientation().ok();
    let sideways = matches!(o, Some(image::metadata::Orientation::Rotate90 | image::metadata::Orientation::Rotate270 | image::metadata::Orientation::Rotate90FlipH | image::metadata::Orientation::Rotate270FlipH));
    Some(if sideways { Probe { w: h, h: w, format } } else { Probe { w, h, format } })
}

fn load_svg(path: &Path) -> Option<Loaded> {
    let data = std::fs::read(path).ok()?;
    let tree = resvg::usvg::Tree::from_data(&data, &svg_options()).ok()?;
    let s = tree.size();
    // At least 1600 px on the long side, so zooming in stays sharp.
    let k = (1600.0 / s.width().max(s.height()).max(1.0)).max(1.0).min(8.0);
    let (w, h) = ((s.width() * k).ceil().max(1.0) as u32, (s.height() * k).ceil().max(1.0) as u32);
    let mut pm = resvg::tiny_skia::Pixmap::new(w, h)?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    // tiny-skia is premultiplied RGBA; GPUI wants straight BGRA.
    let mut out = RgbaImage::new(w, h);
    for (i, px) in pm.pixels().iter().enumerate() {
        let c = px.demultiply();
        out.pixels_mut().nth(i).map(|o| o.0 = [c.blue(), c.green(), c.red(), c.alpha()]);
    }
    Some(make(vec![Frame::new(out)], w, h, false, "SVG"))
}

fn frames_of(frames: image::Frames) -> Option<Vec<Frame>> {
    let list: Vec<Frame> = frames.filter_map(Result::ok).map(|f| {
        let delay = f.delay();
        let left = f.left();
        let top = f.top();
        Frame::from_parts(bgra(f.into_buffer()), left, top, delay)
    }).collect();
    if list.is_empty() { None } else { Some(list) }
}

pub fn load(path: &Path) -> Option<Loaded> {
    if is_svg(path) {
        return load_svg(path);
    }
    let reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let format = reader.format();
    let name = format.map(|f| format!("{f:?}").to_uppercase()).unwrap_or_else(|| "?".into());
    // Moving pictures keep their frames.
    let animated = match format {
        Some(ImageFormat::Gif) => {
            let d = GifDecoder::new(BufReader::new(std::fs::File::open(path).ok()?)).ok()?;
            frames_of(d.into_frames()).filter(|f| f.len() > 1)
        }
        Some(ImageFormat::WebP) => {
            let d = WebPDecoder::new(BufReader::new(std::fs::File::open(path).ok()?)).ok()?;
            if d.has_animation() { frames_of(d.into_frames()).filter(|f| f.len() > 1) } else { None }
        }
        Some(ImageFormat::Png) => {
            let d = PngDecoder::new(BufReader::new(std::fs::File::open(path).ok()?)).ok()?;
            if d.is_apng().unwrap_or(false) { d.apng().ok().and_then(|a| frames_of(a.into_frames())).filter(|f| f.len() > 1) } else { None }
        }
        _ => None,
    };
    if let Some(frames) = animated {
        let (w, h) = frames[0].buffer().dimensions();
        return Some(make(frames, w, h, true, &name));
    }
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Some(make(vec![Frame::from_parts(bgra(rgba), 0, 0, Delay::from_numer_denom_ms(100, 1))], w, h, false, &name))
}

/// A square-ish thumbnail no bigger than `side`.
pub fn thumb(path: &Path, side: u32) -> Option<Arc<RenderImage>> {
    let l = load(path)?;
    let first = l.image.as_bytes(0)?;
    let src = RgbaImage::from_raw(l.w, l.h, first.to_vec())?;
    let (w, h) = (l.w, l.h);
    // Centre-cropped to a square, as the strip shows it.
    let s = w.min(h);
    let crop = image::imageops::crop_imm(&src, (w - s) / 2, (h - s) / 2, s, s).to_image();
    let small = image::imageops::thumbnail(&crop, side, side);
    Some(Arc::new(RenderImage::new(SmallVec::from_elem(Frame::new(small), 1))))
}

/// A picture turned by `quarters` clockwise turns.
pub fn turned(l: &Loaded, quarters: i32) -> Option<Loaded> {
    let q = quarters.rem_euclid(4);
    if q == 0 || l.animated {
        return None;
    }
    let src = RgbaImage::from_raw(l.w, l.h, l.image.as_bytes(0)?.to_vec())?;
    let out = match q {
        1 => image::imageops::rotate90(&src),
        2 => image::imageops::rotate180(&src),
        _ => image::imageops::rotate270(&src),
    };
    let (w, h) = out.dimensions();
    Some(make(vec![Frame::new(out)], w, h, false, &l.format))
}
