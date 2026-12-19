//! The haze (HU #20 CA5): Talo's `.gradient-blur-background` drawn once into one image, off the
//! UI thread, for a given image, box size, scale factor and variant ([`Key`]).
//!
//! In Talo the haze is CSS: the image `cover`ed at `center calc(50% - clamp(48px, 14vh, 180px))`;
//! over it two blurred copies (`-soft`, blur 7 px, and `-strong`, blur 18 px) each under its own
//! vertical mask; over those (`::after`) the 1-px scanlines every 3 px and the
//! `--gradient-blur-overlay` gradient, both of `background`. That whole element is filtered
//! (`saturate(1.6) brightness(1.3)`, or `brightness(0.95)` in a conversation), masked by
//! `--gradient-blur-mask`, faded to the empty or session opacity, and shown over the card's
//! `background`. In a conversation, `.chat-page[data-has-transcript]::before` adds a `background`
//! gradient on top.
//!
//! [`render`] does those steps in sRGB, as browsers do, and composites the result over
//! `background` itself, so the image it returns is opaque: iced blends translucent images in
//! linear space, which would make the haze much brighter than in Talo.

use image::{Rgb, RgbImage, RgbaImage, imageops};

use crate::background::{Preference, Scope};

/// Where the haze is drawn: the central card, the Settings preview (`.gradient-blur-preview`:
/// offset 24 px, blurs 2 and 5 px), or the sidebar's glow ([`render_glow`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    Card,
    Preview,
    Sidebar,
}

/// Which haze: the empty-chat or the session variant (`[data-session-empty='false']`), with or
/// without the transcript gradient, at an opacity (0–70, %).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Layer {
    pub session: bool,
    pub transcript: bool,
    pub opacity: u8,
}

/// Everything a rendered haze depends on: a new key means a new [`render`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    /// The image file.
    pub image: String,
    pub target: Target,
    /// Size in physical pixels.
    pub width: u32,
    pub height: u32,
    /// Scale factor, in hundredths.
    pub scale: u32,
    pub layer: Layer,
    /// The card's `background`, sRGB.
    pub background: [u8; 3],
    /// Dark palette (the transcript gradient differs in light).
    pub dark: bool,
    /// Over the glass (the sidebar glow only): keep the alpha instead of compositing.
    pub translucent: bool,
}

impl Key {
    /// The key for a box of logical `size` at `scale`; `None` for an empty box.
    pub fn new(
        image: &str,
        target: Target,
        size: iced::Size,
        scale: f32,
        layer: Layer,
        background: iced::Color,
        dark: bool,
    ) -> Option<Key> {
        let width = (size.width * scale).round();
        let height = (size.height * scale).round();
        if width < 1.0 || height < 1.0 || scale <= 0.0 {
            return None;
        }
        let [r, g, b, _] = background.into_rgba8();
        Some(Key {
            image: image.to_owned(),
            target,
            width: width as u32,
            height: height as u32,
            scale: (scale * 100.0).round() as u32,
            layer,
            background: [r, g, b],
            dark,
            translucent: false,
        })
    }

    fn scale(&self) -> f32 {
        self.scale as f32 / 100.0
    }
}

/// The layer to draw, or none: no image, or scope `empty` in a chat with messages
/// (`.haze-pane[data-background-scope='empty'][data-session-empty='false']`). `transcript`: the
/// chat page shows messages (only in a session).
pub fn layer(
    preference: &Preference,
    has_image: bool,
    session_empty: bool,
    transcript: bool,
) -> Option<Layer> {
    if !has_image || (preference.scope == Scope::Empty && !session_empty) {
        return None;
    }
    Some(Layer {
        session: !session_empty,
        transcript: transcript && !session_empty,
        opacity: if session_empty {
            preference.empty_opacity
        } else {
            preference.session_opacity
        },
    })
}

/// A CSS linear gradient's value at `t` (0 top – 1 bottom) between `stops` (position, value),
/// constant before the first and after the last.
fn gradient(t: f32, stops: &[(f32, f32)]) -> f32 {
    let (first, last) = (stops[0], stops[stops.len() - 1]);
    if t <= first.0 {
        return first.1;
    }
    for pair in stops.windows(2) {
        let ((p0, v0), (p1, v1)) = (pair[0], pair[1]);
        if t <= p1 {
            return if p1 > p0 {
                v0 + (v1 - v0) * (t - p0) / (p1 - p0)
            } else {
                v1
            };
        }
    }
    last.1
}

/// `--gradient-blur-mask`: the alpha of the whole haze at `t`.
pub fn mask(t: f32) -> f32 {
    gradient(
        t,
        &[
            (0.0, 1.0),
            (0.30, 1.0),
            (0.38, 0.94),
            (0.46, 0.72),
            (0.54, 0.42),
            (0.66, 0.16),
            (0.78, 0.04),
            (0.90, 0.0),
        ],
    )
}

/// `--gradient-blur-soft-mask`: transparent 18 %, #000 60 %.
pub fn soft_mask(t: f32) -> f32 {
    gradient(t, &[(0.18, 0.0), (0.60, 1.0)])
}

/// `--gradient-blur-strong-mask`: transparent 28 %, #000 76 %.
pub fn strong_mask(t: f32) -> f32 {
    gradient(t, &[(0.28, 0.0), (0.76, 1.0)])
}

/// `--gradient-blur-overlay`: how much `background` covers the image at `t`.
pub fn overlay(t: f32) -> f32 {
    gradient(
        t,
        &[(0.16, 0.0), (0.38, 0.12), (0.55, 0.48), (0.75, 0.78)],
    )
}

/// `.chat-page[data-has-transcript]::before` (`.dark` variant when `dark`): how much `background`
/// covers the haze at `t`.
pub fn transcript(t: f32, dark: bool) -> f32 {
    if dark {
        gradient(t, &[(0.0, 0.48), (0.55, 0.32), (1.0, 0.12)])
    } else {
        gradient(t, &[(0.0, 0.68), (0.55, 0.46), (1.0, 0.18)])
    }
}

/// Whether physical pixel row `row` is a scanline: `background` 18 % for 1 CSS px every 3 px.
pub fn scanline(row: u32, scale: f32) -> bool {
    ((row as f32 + 0.5) / scale).rem_euclid(3.0) < 1.0
}

/// Opacity of the scanlines.
const SCANLINE: f32 = 0.18;

/// `--haze-image-offset` of the card: `clamp(48px, 14vh, 180px)`, `viewport_height` in CSS px.
pub fn image_offset(viewport_height: f32) -> f32 {
    (viewport_height * 0.14).clamp(48.0, 180.0)
}

/// CSS `saturate(s) brightness(b)` on an sRGB color (0–1), with the Filter Effects matrix and a
/// clamp after each function.
pub fn filter(rgb: [f32; 3], saturate: f32, brightness: f32) -> [f32; 3] {
    let [r, g, b] = rgb;
    let s = saturate;
    let saturated = [
        (0.213 + 0.787 * s) * r + (0.715 - 0.715 * s) * g + (0.072 - 0.072 * s) * b,
        (0.213 - 0.213 * s) * r + (0.715 + 0.285 * s) * g + (0.072 - 0.072 * s) * b,
        (0.213 - 0.213 * s) * r + (0.715 - 0.715 * s) * g + (0.072 + 0.928 * s) * b,
    ];
    saturated.map(|c| (c.clamp(0.0, 1.0) * brightness).clamp(0.0, 1.0))
}

/// `background-size: cover` of a `source` image in a `target` box, positioned at
/// `center calc(50% - offset)`: its scale and its top-left corner in the box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cover {
    pub scale: f32,
    pub left: f32,
    pub top: f32,
}

pub fn cover(source: (u32, u32), target: (u32, u32), offset: f32) -> Cover {
    let (sw, sh) = (source.0 as f32, source.1 as f32);
    let (w, h) = (target.0 as f32, target.1 as f32);
    let scale = (w / sw).max(h / sh);
    Cover {
        scale,
        left: (w - sw * scale) * 0.5,
        top: (h - sh * scale) * 0.5 - offset,
    }
}

/// A Gaussian blur of standard deviation `sigma` (CSS `blur()`), in place: three box blurs
/// (edges extended); for a large sigma on a copy reduced by an integer factor, sampled back.
pub fn gaussian_blur(pixels: &mut [[f32; 3]], width: usize, height: usize, sigma: f32) {
    let low = Reduced::new(pixels, width, height, sigma, Edges::Extend);
    for y in 0..height {
        let row = low.row(y);
        for (x, pixel) in pixels[y * width..(y + 1) * width].iter_mut().enumerate() {
            *pixel = low.sample(&row, x);
        }
    }
}

/// A blurred copy at `1 / factor` of the size.
struct Reduced {
    pixels: Vec<[f32; 3]>,
    width: usize,
    height: usize,
    factor: usize,
    columns: Vec<(usize, usize, f32)>,
}

/// What a blur sees past the edges: the edge pixels repeated, or transparency (CSS `filter: blur()`
/// on an element, whose outside is transparent).
#[derive(Clone, Copy, PartialEq)]
enum Edges {
    Extend,
    Transparent,
}

impl Reduced {
    fn new(pixels: &[[f32; 3]], width: usize, height: usize, sigma: f32, edges: Edges) -> Self {
        let factor = ((sigma / 3.0).floor() as usize).max(1);
        let (lw, lh) = (width.div_ceil(factor), height.div_ceil(factor));
        let mut low = vec![[0.0f32; 3]; lw * lh];
        let mut counts = vec![0u32; lw * lh];
        for y in 0..height {
            let row = (y / factor) * lw;
            for x in 0..width {
                let cell = row + x / factor;
                let p = pixels[y * width + x];
                for c in 0..3 {
                    low[cell][c] += p[c];
                }
                counts[cell] += 1;
            }
        }
        for (pixel, count) in low.iter_mut().zip(&counts) {
            *pixel = pixel.map(|c| c / *count as f32);
        }
        box_blur3(&mut low, lw, lh, sigma / factor as f32, edges);
        let columns = (0..width).map(|x| taps(x, factor, lw)).collect();
        Self {
            pixels: low,
            width: lw,
            height: lh,
            factor,
            columns,
        }
    }

    /// Bilinear taps of output row `y`.
    fn row(&self, y: usize) -> (usize, usize, f32) {
        taps(y, self.factor, self.height)
    }

    fn sample(&self, row: &(usize, usize, f32), x: usize) -> [f32; 3] {
        let (y0, y1, wy) = *row;
        let (x0, x1, wx) = self.columns[x];
        let at = |x: usize, y: usize| self.pixels[y * self.width + x];
        let top = lerp3(at(x0, y0), at(x1, y0), wx);
        let bottom = lerp3(at(x0, y1), at(x1, y1), wx);
        lerp3(top, bottom, wy)
    }
}

/// The two samples and weight for output coordinate `i` in a copy reduced by `factor` of `len`.
fn taps(i: usize, factor: usize, len: usize) -> (usize, usize, f32) {
    let position = ((i as f32 + 0.5) / factor as f32 - 0.5).clamp(0.0, (len - 1) as f32);
    let i0 = position.floor() as usize;
    (i0, (i0 + 1).min(len - 1), position - i0 as f32)
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|c| a[c] + (b[c] - a[c]) * t)
}

/// Three box blurs approximating a Gaussian of `sigma` (W. Jarosz / I. Kutskir's box sizes).
fn box_blur3(pixels: &mut [[f32; 3]], width: usize, height: usize, sigma: f32, edges: Edges) {
    if sigma < 0.3 {
        return;
    }
    let n = 3.0;
    let ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut lower = ideal.floor() as i64;
    if lower % 2 == 0 {
        lower -= 1;
    }
    let lower_f = lower as f32;
    let m = ((12.0 * sigma * sigma - n * lower_f * lower_f - 4.0 * n * lower_f - 3.0 * n)
        / (-4.0 * lower_f - 4.0))
        .round() as i64;
    let mut scratch = vec![[0.0f32; 3]; pixels.len()];
    for pass in 0..3 {
        let size = if pass < m { lower } else { lower + 2 };
        let radius = ((size - 1) / 2).max(0) as usize;
        if radius == 0 {
            continue;
        }
        box_pass(pixels, &mut scratch, width, height, radius, true, edges);
        box_pass(&scratch, pixels, width, height, radius, false, edges);
    }
}

/// One box blur of `radius` along rows (`horizontal`) or columns.
fn box_pass(
    from: &[[f32; 3]],
    to: &mut [[f32; 3]],
    width: usize,
    height: usize,
    radius: usize,
    horizontal: bool,
    edges: Edges,
) {
    let (lines, len, step, stride) = if horizontal {
        (height, width, 1, width)
    } else {
        (width, height, width, 1)
    };
    let scale = 1.0 / (2 * radius + 1) as f32;
    for line in 0..lines {
        let base = line * stride;
        let at = |i: isize| {
            if edges == Edges::Transparent && (i < 0 || i >= len as isize) {
                [0.0; 3]
            } else {
                from[base + (i.clamp(0, len as isize - 1) as usize) * step]
            }
        };
        let mut sum = [0.0f32; 3];
        for i in -(radius as isize)..=(radius as isize) {
            let p = at(i);
            for c in 0..3 {
                sum[c] += p[c];
            }
        }
        for i in 0..len {
            to[base + i * step] = sum.map(|c| c * scale);
            let (add, remove) = (at(i as isize + radius as isize + 1), at(i as isize - radius as isize));
            for c in 0..3 {
                sum[c] += add[c] - remove[c];
            }
        }
    }
}

/// Talo's numbers for `target`: the image offset, then the soft and strong blurs, in CSS px.
fn params(key: &Key) -> (f32, f32, f32) {
    match key.target {
        // 14vh of the window: the card plus its 8 + 12 px margins and its 1-px borders.
        Target::Card => (
            image_offset(key.height as f32 / key.scale() + 22.0),
            7.0,
            18.0,
        ),
        Target::Preview | Target::Sidebar => (24.0, 2.0, 5.0), // Sidebar: see `render_glow`
    }
}

/// The haze for `key` from the decoded `source`: opaque, `key.width` × `key.height`, composited
/// over `key.background` (see the module docs). Blocking: run it off the UI thread.
/// The sidebar glow's opacity (`.talo-sidebar[data-has-haze]::before`):
/// `min(0.42, empty opacity × 1.25)`.
pub fn glow_opacity(empty_opacity: u8) -> f32 {
    (f32::from(empty_opacity) / 100.0 * 1.25).min(0.42)
}

/// Width of the glow's box (`22rem`), in CSS px; the sidebar shows its left part.
const GLOW_WIDTH: f32 = 352.0;

/// The glow's mask at (`x`, `y`) CSS px in its box of `height`: Talo's three radial gradients
/// (`ellipse 13rem 18rem at 3rem 12rem, #000`, `ellipse 14rem 19rem at 16rem 53%, 45 %`,
/// `ellipse 12rem 14rem at 2rem 92%, 18 %`, each fading to transparent at its edge), added as
/// mask layers are (source-over).
pub fn glow_mask(x: f32, y: f32, height: f32) -> f32 {
    let ellipse = |cx: f32, cy: f32, rx: f32, ry: f32, alpha: f32| {
        let d = (((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt();
        alpha * (1.0 - d).max(0.0)
    };
    let layers = [
        ellipse(48.0, 192.0, 208.0, 288.0, 1.0),
        ellipse(256.0, 0.53 * height, 224.0, 304.0, 0.45),
        ellipse(32.0, 0.92 * height, 192.0, 224.0, 0.18),
    ];
    1.0 - layers.iter().map(|a| 1.0 - a).product::<f32>()
}

/// The welcome's accent letters with a haze: Talo clips a 165deg gradient of `foreground` 98 %
/// (at 10 %) to 65 % (at 90 %) to each letter. iced text has no gradient fill, so each letter
/// takes the gradient's middle.
pub fn welcome_accent_alpha() -> f32 {
    gradient(0.5, &[(0.1, 0.98), (0.9, 0.65)])
}

/// The opacity that, blended in linear space as iced does, darkens a light color over a dark one
/// about as much as `a` does in CSS (sRGB): `1 − (1 − a)^2.2`.
pub fn linear_alpha(a: f32) -> f32 {
    1.0 - (1.0 - a).powf(2.2)
}

fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// The sidebar glow: the image at `auto 100%` placed `18% center` in a 22rem box, `blur(80px)` with
/// transparent edges, `saturate(1.6) brightness(0.85)`, under [`glow_mask`] at [`glow_opacity`];
/// the sidebar shows the box's left `key.width`. Over the solid sidebar (`key.background`) it is
/// composited and opaque. Over the glass (`key.translucent`) it keeps its alpha, with colors
/// chosen so iced's linear blending over `key.background` (the glass tint) gives the sRGB mix.
fn render_glow(source: &RgbImage, key: &Key) -> RgbaImage {
    let scale = key.scale();
    let (width, height) = (key.width as usize, key.height as usize);
    let box_width = ((GLOW_WIDTH * scale).round() as usize).max(width);
    let (sw, sh) = source.dimensions();
    let fit = height as f32 / sh as f32;
    let left = (box_width as f32 - sw as f32 * fit) * 0.18;
    let axis = |i: usize, start: f32, len: u32| {
        let position = ((i as f32 + 0.5 - start) / fit - 0.5).clamp(0.0, (len - 1) as f32);
        let i0 = position.floor() as u32;
        (i0, (i0 + 1).min(len - 1), position - i0 as f32)
    };
    let columns: Vec<_> = (0..box_width).map(|x| axis(x, left, sw)).collect();
    let pixel = |x: u32, y: u32| {
        let Rgb(p) = *source.get_pixel(x, y);
        p.map(|c| f32::from(c) / 255.0)
    };
    let mut base = Vec::with_capacity(box_width * height);
    for y in 0..height {
        let (y0, y1, wy) = axis(y, 0.0, sh);
        for &(x0, x1, wx) in &columns {
            let top = lerp3(pixel(x0, y0), pixel(x1, y0), wx);
            let bottom = lerp3(pixel(x0, y1), pixel(x1, y1), wx);
            base.push(lerp3(top, bottom, wy));
        }
    }
    let sigma = 80.0 * scale;
    let color = Reduced::new(&base, box_width, height, sigma, Edges::Transparent);
    // How much of the blurred box is covered: transparency comes in from its edges.
    base.fill([1.0; 3]);
    let coverage = Reduced::new(&base, box_width, height, sigma, Edges::Transparent);

    let backdrop = key.background.map(|c| f32::from(c) / 255.0);
    let opacity = glow_opacity(key.layer.opacity);
    let box_height = height as f32 / scale;
    let mut output = RgbaImage::new(key.width, key.height);
    for (y, row) in output.rows_mut().enumerate() {
        let (color_row, coverage_row) = (color.row(y), coverage.row(y));
        for (x, out) in row.enumerate() {
            let covered = coverage.sample(&coverage_row, x)[0];
            let mask = glow_mask((x as f32 + 0.5) / scale, (y as f32 + 0.5) / scale, box_height);
            let alpha = (covered * mask * opacity).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                *out = if key.translucent {
                    image::Rgba([0, 0, 0, 0])
                } else {
                    let [r, g, b] = key.background;
                    image::Rgba([r, g, b, 255])
                };
                continue;
            }
            let premultiplied = color.sample(&color_row, x);
            let glow = filter(premultiplied.map(|c| c / covered.max(1e-6)), 1.6, 0.85);
            let wanted = lerp3(backdrop, glow, alpha);
            let (shown, a) = if key.translucent {
                let shown = [0, 1, 2].map(|c| {
                    let linear = (to_linear(wanted[c]) - to_linear(backdrop[c]) * (1.0 - alpha))
                        / alpha;
                    to_srgb(linear.clamp(0.0, 1.0))
                });
                (shown, alpha)
            } else {
                (wanted, 1.0)
            };
            let [r, g, b] = shown.map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8);
            *out = image::Rgba([r, g, b, (a * 255.0).round() as u8]);
        }
    }
    output
}

pub fn render(source: &RgbImage, key: &Key) -> RgbaImage {
    if key.target == Target::Sidebar {
        return render_glow(source, key);
    }
    let (width, height) = (key.width as usize, key.height as usize);
    let scale = key.scale();
    let (offset, soft, strong) = params(key);
    let mut fit = cover(source.dimensions(), (key.width, key.height), offset * scale);
    // Reduce a much larger image first, so the bilinear samples below do not alias.
    let reduced;
    let image = if fit.scale < 1.0 {
        let (sw, sh) = source.dimensions();
        let w = ((sw as f32 * fit.scale).round() as u32).max(1);
        let h = ((sh as f32 * fit.scale).round() as u32).max(1);
        reduced = imageops::thumbnail(source, w, h);
        fit = cover((w, h), (key.width, key.height), offset * scale);
        &reduced
    } else {
        source
    };

    // The `cover`ed image, sRGB 0–1.
    let (sw, sh) = image.dimensions();
    let axis = |i: usize, start: f32, len: u32| {
        let position = ((i as f32 + 0.5 - start) / fit.scale - 0.5).clamp(0.0, (len - 1) as f32);
        let i0 = position.floor() as u32;
        (i0, (i0 + 1).min(len - 1), position - i0 as f32)
    };
    let columns: Vec<_> = (0..width).map(|x| axis(x, fit.left, sw)).collect();
    let pixel = |x: u32, y: u32| {
        let Rgb(p) = *image.get_pixel(x, y);
        p.map(|c| f32::from(c) / 255.0)
    };
    let mut base = Vec::with_capacity(width * height);
    for y in 0..height {
        let (y0, y1, wy) = axis(y, fit.top, sh);
        for &(x0, x1, wx) in &columns {
            let top = lerp3(pixel(x0, y0), pixel(x1, y0), wx);
            let bottom = lerp3(pixel(x0, y1), pixel(x1, y1), wx);
            base.push(lerp3(top, bottom, wy));
        }
    }
    let soft = Reduced::new(&base, width, height, soft * scale, Edges::Extend);
    let strong = Reduced::new(&base, width, height, strong * scale, Edges::Extend);

    let background = key.background.map(|c| f32::from(c) / 255.0);
    let brightness = if key.layer.session { 0.95 } else { 1.3 };
    let opacity = f32::from(key.layer.opacity) / 100.0;
    let mut output = RgbaImage::new(key.width, key.height);
    for (y, row) in output.rows_mut().enumerate() {
        let t = (y as f32 + 0.5) / height as f32;
        let (soft_row, strong_row) = (soft.row(y), strong.row(y));
        let (soft_mask, strong_mask, overlay) = (soft_mask(t), strong_mask(t), overlay(t));
        let lined = scanline(y as u32, scale);
        let alpha = mask(t) * opacity;
        let cover = if key.layer.transcript {
            transcript(t, key.dark)
        } else {
            0.0
        };
        for (x, out) in row.enumerate() {
            let mut color = base[y * width + x];
            color = lerp3(color, soft.sample(&soft_row, x), soft_mask);
            color = lerp3(color, strong.sample(&strong_row, x), strong_mask);
            color = lerp3(color, background, overlay);
            if lined {
                color = lerp3(color, background, SCANLINE);
            }
            color = filter(color, 1.6, brightness);
            let shown = lerp3(lerp3(background, color, alpha), background, cover);
            let [r, g, b] = shown.map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8);
            *out = image::Rgba([r, g, b, 255]);
        }
    }
    output
}
