//! Pictures in the thread pane: asked for once each, decoded and shrunk off the draw path, sized in cells
//! from the terminal's font, and drawn over rows the pane reserves for them.
use image::DynamicImage;
use image::imageops::FilterType;
use ratatui::layout::Size;
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::StatefulProtocol;
use std::collections::HashMap;
use std::fmt;

/// Widest a thumbnail gets, in cells; its height follows the picture, up to [`MAX_ROWS`].
const MAX_COLS: u16 = 60;
const MAX_ROWS: u16 = 14;
const MAX_PIXELS: u32 = 4096;
/// How many pictures stay in memory; past it, those the pane asked for longest ago go first.
const KEPT: usize = 24;

pub(crate) enum Thumb {
    Loading,
    /// The picture ready to draw, with its size in pixels to reserve rows for it.
    Ready(Box<StatefulProtocol>, (u32, u32)),
    Failed,
}

/// The most pixels a thumbnail can show: a picture is shrunk to fit them as it is decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bounds {
    width: u32,
    height: u32,
}

/// Whether the terminal can draw pictures, and each picture's state, by the link its note gave.
pub(crate) struct Thumbs {
    picker: Option<Picker>,
    slots: HashMap<String, Slot>,
    /// Counts every picture that changed state, so a layout made before it knows it is stale.
    changes: u64,
    /// Counts the pane's asks, so each slot knows how long ago it was last wanted.
    asks: u64,
}

struct Slot {
    thumb: Thumb,
    asked: u64,
}

impl fmt::Debug for Thumbs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Thumbs({} enabled, {} pictures)", self.enabled(), self.slots.len())
    }
}

impl Default for Thumbs {
    fn default() -> Self {
        Self::disabled()
    }
}

impl Thumbs {
    pub(crate) fn disabled() -> Self {
        Self { picker: None, slots: HashMap::new(), changes: 0, asks: 0 }
    }

    pub(super) fn with_picker(picker: Picker) -> Self {
        Self { picker: Some(picker), slots: HashMap::new(), changes: 0, asks: 0 }
    }

    pub(crate) fn enabled(&self) -> bool {
        self.picker.is_some()
    }

    /// The cells a ready picture takes within `max_cols`, never scaled past its own pixels.
    pub(crate) fn cells(&self, url: &str, max_cols: u16) -> Option<Size> {
        let picker = self.picker.as_ref()?;
        let Some(Thumb::Ready(_, (w, h))) = self.get(url) else { return None };
        let font = picker.font_size();
        let (fw, fh) = (f64::from(font.width.max(1)), f64::from(font.height.max(1)));
        let (w, h) = (f64::from((*w).max(1)), f64::from((*h).max(1)));
        let max_cols = f64::from(max_cols.clamp(1, MAX_COLS));
        let scale = (max_cols * fw / w).min(f64::from(MAX_ROWS) * fh / h).min(1.0);
        let cols = (w * scale / fw).ceil().max(1.0) as u16;
        let rows = (h * scale / fh).ceil().max(1.0) as u16;
        Some(Size::new(cols, rows))
    }

    /// The pixels a thumbnail can show with this terminal's font; `None` when it draws no pictures.
    pub(crate) fn bounds(&self) -> Option<Bounds> {
        let font = self.picker.as_ref()?.font_size();
        Some(Bounds {
            width: u32::from(MAX_COLS) * u32::from(font.width.max(1)),
            height: u32::from(MAX_ROWS) * u32::from(font.height.max(1)),
        })
    }

    /// Links not asked for yet, marked loading so each is fetched once, out of all the pane shows now.
    /// Pictures it no longer shows are dropped past [`KEPT`], the longest unseen first.
    pub(super) fn request_new(&mut self, urls: impl IntoIterator<Item = String>) -> Vec<String> {
        if !self.enabled() {
            return vec![];
        }
        self.asks += 1;
        let mut new = vec![];
        for url in urls {
            if let Some(slot) = self.slots.get_mut(&url) {
                slot.asked = self.asks;
            } else {
                self.slots.insert(url.clone(), Slot { thumb: Thumb::Loading, asked: self.asks });
                new.push(url);
            }
        }
        if !new.is_empty() {
            self.changes += 1;
        }
        self.forget_unseen();
        new
    }

    /// Only ready pictures go: one loading would be asked for twice, and one that failed would be fetched again.
    fn forget_unseen(&mut self) {
        if self.slots.len() <= KEPT {
            return;
        }
        let mut unseen: Vec<(u64, String)> = self
            .slots
            .iter()
            .filter(|(_, slot)| slot.asked < self.asks && matches!(slot.thumb, Thumb::Ready(..)))
            .map(|(url, slot)| (slot.asked, url.clone()))
            .collect();
        unseen.sort_unstable();
        for (_, url) in unseen.into_iter().take(self.slots.len() - KEPT) {
            self.slots.remove(&url);
            self.changes += 1;
        }
    }

    pub(super) fn arrived(&mut self, url: &str, image: Option<DynamicImage>) {
        let thumb = match (image, &self.picker) {
            (Some(image), Some(picker)) => {
                let size = (image.width(), image.height());
                Thumb::Ready(Box::new(picker.new_resize_protocol(image)), size)
            }
            _ => Thumb::Failed,
        };
        self.slots.insert(url.to_owned(), Slot { thumb, asked: self.asks });
        self.changes += 1;
    }

    pub(crate) fn changes(&self) -> u64 {
        self.changes
    }

    pub(crate) fn get(&self, url: &str) -> Option<&Thumb> {
        self.slots.get(url).map(|slot| &slot.thumb)
    }

    pub(crate) fn get_mut(&mut self, url: &str) -> Option<&mut Thumb> {
        self.slots.get_mut(url).map(|slot| &mut slot.thumb)
    }
}

/// Asks the terminal what it can draw. Pixel protocols only: a half-block mosaic reads worse
/// than the `[image: …]` line, so those terminals get text.
pub(super) fn ask_terminal() -> Option<Picker> {
    Picker::from_query_stdio().ok().filter(|picker| picker.protocol_type() != ProtocolType::Halfblocks)
}

/// Decodes with hard limits, so a hostile upload cannot balloon into gigabytes of pixels, then shrinks the
/// picture to `bounds`: only what the pane can show stays in memory, and drawing never scales a large one.
pub(crate) fn decode(bytes: &[u8], bounds: Bounds) -> Option<DynamicImage> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_PIXELS);
    limits.max_image_height = Some(MAX_PIXELS);
    limits.max_alloc = Some(64 * 1024 * 1024);
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let fits = image.width() <= bounds.width && image.height() <= bounds.height;
    Some(if fits { image } else { image.resize(bounds.width, bounds.height, FilterType::Triangle) })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        DynamicImage::new_rgb8(w, h).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    const ROOMY: Bounds = Bounds { width: 8192, height: 8192 };

    /// A half-block picker with a 10x20 font: it draws into a plain buffer, so tests can see it.
    pub(crate) fn test_thumbs() -> Thumbs {
        Thumbs::with_picker(Picker::halfblocks())
    }

    #[test]
    fn each_picture_is_asked_once_and_settles_ready_or_failed() {
        let mut thumbs = test_thumbs();
        let urls = || vec!["https://x/a.png".to_owned(), "https://x/b.png".to_owned()];
        assert_eq!(thumbs.request_new(urls()), urls());
        assert_eq!(thumbs.request_new(urls()), [] as [String; 0]);
        thumbs.arrived("https://x/a.png", decode(&png(8, 8), ROOMY));
        thumbs.arrived("https://x/b.png", None);
        assert!(matches!(thumbs.get("https://x/a.png"), Some(Thumb::Ready(_, (8, 8)))));
        assert!(matches!(thumbs.get("https://x/b.png"), Some(Thumb::Failed)));
        assert!(Thumbs::disabled().request_new(urls()).is_empty(), "a terminal without pictures asks for none");
    }

    #[test]
    fn cells_follow_the_aspect_and_never_upscale() {
        let mut thumbs = test_thumbs();
        let arrive = |thumbs: &mut Thumbs, url: &str, w, h| thumbs.arrived(url, Some(DynamicImage::new_rgb8(w, h)));
        arrive(&mut thumbs, "wide", 720, 480);
        arrive(&mut thumbs, "tiny", 16, 16);
        assert_eq!(thumbs.cells("wide", 80), Some(Size::new(42, 14)));
        assert_eq!(thumbs.cells("wide", 20), Some(Size::new(20, 7)));
        assert_eq!(thumbs.cells("tiny", 80), Some(Size::new(2, 1)));
        assert_eq!(thumbs.cells("missing", 80), None);
    }

    #[test]
    fn decode_refuses_garbage_and_oversized_pictures() {
        assert!(decode(b"not a picture", ROOMY).is_none());
        assert!(decode(&png(4, 4), ROOMY).is_some());
        assert!(decode(&png(MAX_PIXELS + 1, 1), ROOMY).is_none());
    }

    #[test]
    fn decode_shrinks_a_picture_larger_than_the_bounds_and_keeps_its_aspect() {
        let image = decode(&png(400, 100), Bounds { width: 100, height: 100 }).unwrap();
        assert_eq!((image.width(), image.height()), (100, 25));
    }

    #[test]
    fn decode_keeps_a_picture_inside_the_bounds_as_it_is() {
        let image = decode(&png(40, 10), Bounds { width: 100, height: 100 }).unwrap();
        assert_eq!((image.width(), image.height()), (40, 10));
    }

    #[test]
    fn bounds_are_the_widest_thumbnail_in_the_font_pixels() {
        let font = test_thumbs().picker.unwrap().font_size();
        let expected = Bounds { width: u32::from(MAX_COLS * font.width), height: u32::from(MAX_ROWS * font.height) };
        assert_eq!(test_thumbs().bounds(), Some(expected));
        assert_eq!(Thumbs::disabled().bounds(), None);
    }

    fn ready_pictures(count: usize) -> (Thumbs, Vec<String>) {
        let mut thumbs = test_thumbs();
        let urls: Vec<String> = (0..count).map(|n| format!("https://x/{n}.png")).collect();
        for url in &urls {
            thumbs.request_new([url.clone()]);
            thumbs.arrived(url, Some(DynamicImage::new_rgb8(4, 4)));
        }
        (thumbs, urls)
    }

    #[test]
    fn past_the_cap_the_picture_unseen_longest_is_dropped_first() {
        let (mut thumbs, urls) = ready_pictures(KEPT);
        thumbs.request_new([urls[0].clone()]);
        thumbs.request_new(["https://x/new.png".to_owned()]);
        assert!(thumbs.get(&urls[0]).is_some(), "asked again, so it is recent");
        assert!(thumbs.get(&urls[1]).is_none());
        assert_eq!(thumbs.slots.len(), KEPT);
    }

    #[test]
    fn pictures_the_pane_shows_now_are_kept_past_the_cap() {
        let mut thumbs = test_thumbs();
        let urls: Vec<String> = (0..KEPT + 4).map(|n| format!("https://x/{n}.png")).collect();
        thumbs.request_new(urls.clone());
        for url in &urls {
            thumbs.arrived(url, Some(DynamicImage::new_rgb8(4, 4)));
        }
        assert_eq!(thumbs.request_new(urls), [] as [String; 0]);
        assert_eq!(thumbs.slots.len(), KEPT + 4);
    }

    #[test]
    fn a_picture_that_failed_stays_so_it_is_not_fetched_again() {
        let mut thumbs = test_thumbs();
        thumbs.request_new(["https://x/broken.png".to_owned()]);
        thumbs.arrived("https://x/broken.png", None);
        for n in 0..=KEPT {
            let url = format!("https://x/{n}.png");
            thumbs.request_new([url.clone()]);
            thumbs.arrived(&url, Some(DynamicImage::new_rgb8(4, 4)));
        }
        assert!(matches!(thumbs.get("https://x/broken.png"), Some(Thumb::Failed)));
    }

    #[test]
    fn a_dropped_picture_is_asked_for_again_when_the_pane_shows_it() {
        let (mut thumbs, urls) = ready_pictures(KEPT + 1);
        assert!(thumbs.get(&urls[0]).is_none());
        assert_eq!(thumbs.request_new([urls[0].clone()]), [urls[0].clone()]);
    }
}
