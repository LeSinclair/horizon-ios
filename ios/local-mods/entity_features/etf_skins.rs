// Entity Texture Features' player skin features, from its skin guide: a skin with the 4x4
// marker at (0, 16) gets emissive pixels and blinking. The generated images go in the
// atlas beside the skin (`<skin>#etf_e`, `#etf_blink`, `#etf_blink2`), and the mob
// renderer finds them through `Emissive::overlay` and `Blinks::get`.

use std::collections::HashMap;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::blink::Blink;

pub const EMISSIVE: &str = "#etf_e";
pub const BLINK: &str = "#etf_blink";
pub const BLINK2: &str = "#etf_blink2";

const SIZE: usize = 64;

/// What a marked skin makes: 64x64 RGBA images.
#[derive(Debug, Default)]
pub struct Made {
    pub emissive: Option<Vec<u8>>,
    pub blink: Option<Vec<u8>>,
    pub blink2: Option<Vec<u8>>,
}

impl Made {
    /// The images with the suffix each one's sprite takes.
    pub fn images(&self) -> Vec<(&'static str, Vec<u8>)> {
        let mut out = Vec::new();
        if let Some(e) = &self.emissive {
            out.push((EMISSIVE, e.clone()));
        }
        if let Some(b) = &self.blink {
            out.push((BLINK, b.clone()));
        }
        if let Some(b) = &self.blink2 {
            out.push((BLINK2, b.clone()));
        }
        out
    }
}

#[derive(Clone, Copy, Default)]
struct Entry {
    overlay: Option<&'static str>,
    blink: Option<&'static Blink>,
}

static ANY: AtomicBool = AtomicBool::new(false);
static TABLE: RwLock<Option<HashMap<String, Entry>>> = RwLock::new(None);
/// Every name and blink handed out, kept for good: the tables return `&'static`s, and a skin
/// stored again (an atlas rebuild) takes its old ones back.
static KEPT: RwLock<Option<HashMap<String, (&'static str, &'static Blink)>>> = RwLock::new(None);

fn kept(skin: &str, half: bool) -> (&'static str, &'static Blink) {
    let key = format!("{skin}|{half}");
    if let Some(found) = KEPT
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .and_then(|k| k.get(&key).copied())
    {
        return found;
    }
    let overlay: &'static str = Box::leak(format!("{skin}{EMISSIVE}").into_boxed_str());
    let blink: &'static Blink = Box::leak(Box::new(Blink {
        shut: format!("{skin}{BLINK}"),
        half: half.then(|| format!("{skin}{BLINK2}")),
        length: crate::blink::LENGTH,
        frequency: crate::blink::FREQUENCY,
    }));
    KEPT.write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(key, (overlay, blink));
    (overlay, blink)
}

/// Remembers the sprites `made` gave the skin `skin`.
pub fn register(skin: &str, made: &Made) {
    let (overlay, blink) = kept(skin, made.blink2.is_some());
    let mut table = TABLE.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    let table = table.get_or_insert_with(HashMap::new);
    let entry = Entry {
        overlay: made.emissive.is_some().then_some(overlay),
        blink: made.blink.is_some().then_some(blink),
    };
    table.insert(skin.to_owned(), entry);
    // The blink frames glow like the skin.
    for frame in [BLINK, BLINK2] {
        table.insert(
            format!("{skin}{frame}"),
            Entry {
                overlay: entry.overlay,
                blink: None,
            },
        );
    }
    ANY.store(true, Ordering::Relaxed);
}

/// A skin stored again without the marker.
pub fn forget(skin: &str) {
    if !ANY.load(Ordering::Relaxed) {
        return;
    }
    let mut table = TABLE.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(t) = table.as_mut() {
        t.remove(skin);
        t.remove(&format!("{skin}{BLINK}"));
        t.remove(&format!("{skin}{BLINK2}"));
    }
}

/// Whether any skin has features (the renderer skips both tables while they're empty).
pub fn any() -> bool {
    ANY.load(Ordering::Relaxed)
}

fn entry(texture: &str) -> Option<Entry> {
    if !ANY.load(Ordering::Relaxed) || !texture.starts_with("skins/") {
        return None;
    }
    TABLE
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()?
        .get(texture)
        .copied()
}

/// The emissive overlay of a skin (or of its blink frame).
pub fn overlay(texture: &str) -> Option<&'static str> {
    entry(texture)?.overlay
}

/// The blink of a skin.
pub fn blink(texture: &str) -> Option<&'static Blink> {
    entry(texture)?.blink
}

thread_local! {
    static NOTED_OVERLAY: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
    static NOTED_BLINK: std::cell::Cell<Option<&'static Blink>> = const { std::cell::Cell::new(None) };
}

/// `Emissive::overlay`'s start: the skin's overlay, for its end to give.
pub fn note_overlay(texture: &str) {
    NOTED_OVERLAY.set(overlay(texture));
}

pub fn take_overlay() -> Option<&'static str> {
    NOTED_OVERLAY.take()
}

/// `Blinks::get`'s start: the skin's blink, for its end to give.
pub fn note_blink(texture: &str) {
    NOTED_BLINK.set(blink(texture));
}

pub fn take_blink() -> Option<&'static Blink> {
    NOTED_BLINK.take()
}

// ------------------------------------------------------------------ reading the skin

fn at(rgba: &[u8], x: usize, y: usize) -> [u8; 4] {
    let i = (y * SIZE + x) * 4;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

fn rgb(p: [u8; 4]) -> [u8; 3] {
    [p[0], p[1], p[2]]
}

/// The marker's frame (0..4, 16..20), row by row; `None` = one of the four choices.
const MARKER: [[Option<[u8; 3]>; 4]; 4] = [
    [Some([127, 0, 0]), Some([255, 0, 0]), Some([0, 255, 0]), Some([0, 127, 0])],
    [Some([255, 0, 0]), None, None, Some([0, 255, 0])],
    [Some([0, 0, 255]), None, None, Some([255, 255, 255])],
    [Some([0, 0, 127]), Some([0, 0, 255]), Some([255, 255, 255]), Some([127, 127, 127])],
];

/// The skin guide's colours for the choice box's values 1..=8.
const PALETTE: [[u8; 3]; 8] = [
    [255, 0, 255],
    [0, 255, 255],
    [255, 0, 0],
    [0, 255, 0],
    [127, 64, 0],
    [0, 0, 255],
    [255, 127, 0],
    [255, 255, 34],
];

const MAGENTA: [u8; 3] = [255, 0, 255];

/// The choice value (1..=8) a pixel's colour means, a few steps off allowed (some editors
/// round).
fn choice(p: [u8; 4]) -> Option<u8> {
    if p[3] < 128 {
        return None;
    }
    PALETTE
        .iter()
        .position(|c| (0..3).all(|i| c[i].abs_diff(p[i]) <= 8))
        .map(|i| i as u8 + 1)
}

/// The boxes (u, v, width, height, depth) of a 64x64 player skin, base and outer layers,
/// arms at the wide model's 4 (the slim model's 3 lies inside).
const BOXES: [(usize, usize, usize, usize, usize); 12] = [
    (0, 0, 8, 8, 8),
    (32, 0, 8, 8, 8),
    (16, 16, 8, 12, 4),
    (16, 32, 8, 12, 4),
    (40, 16, 4, 12, 4),
    (40, 32, 4, 12, 4),
    (32, 48, 4, 12, 4),
    (48, 48, 4, 12, 4),
    (0, 16, 4, 12, 4),
    (0, 32, 4, 12, 4),
    (16, 48, 4, 12, 4),
    (0, 48, 4, 12, 4),
];

/// Whether a skin pixel is drawn on the model (not the marker, the feature boxes or the
/// blink sources, which all lie in the unused corners).
fn drawn(x: usize, y: usize) -> bool {
    BOXES.iter().any(|&(u, v, w, h, d)| {
        let caps = y >= v && y < v + d && x >= u + d && x < u + d + 2 * w;
        let sides = y >= v + d && y < v + d + h && x >= u && x < u + 2 * (d + w);
        caps || sides
    })
}

/// The features of a skin with the marker; `None` without it (or not 64x64).
pub fn generate(rgba: &[u8]) -> Option<Made> {
    if rgba.len() != SIZE * SIZE * 4 {
        return None;
    }
    for (dy, row) in MARKER.iter().enumerate() {
        for (dx, want) in row.iter().enumerate() {
            if let Some(want) = want {
                let p = at(rgba, dx, 16 + dy);
                if p[3] < 128 || rgb(p) != *want {
                    return None;
                }
            }
        }
    }
    let mut made = Made {
        emissive: emissive(rgba),
        ..Made::default()
    };
    if let Some((shut, half)) = blinks(rgba) {
        made.blink = Some(shut);
        made.blink2 = half;
    }
    (made.emissive.is_some() || made.blink.is_some()).then_some(made)
}

/// The emissive overlay: the drawn pixels whose colour one of the emissive feature boxes
/// holds. The marker's choices #1..#4 at (1,17), (1,18), (2,17), (2,18) pick boxes 1..4
/// (56..64, 16 + 8(n-1)..), magenta = emissive.
fn emissive(rgba: &[u8]) -> Option<Vec<u8>> {
    let choices = [(1, 17), (1, 18), (2, 17), (2, 18)];
    let mut colours: Vec<[u8; 3]> = Vec::new();
    for (n, &(x, y)) in choices.iter().enumerate() {
        let p = at(rgba, x, y);
        if p[3] < 128 || rgb(p) != MAGENTA {
            continue;
        }
        let top = 16 + 8 * n;
        for by in top..top + 8 {
            for bx in 56..64 {
                let c = at(rgba, bx, by);
                if c[3] >= 128 && !colours.contains(&rgb(c)) {
                    colours.push(rgb(c));
                }
            }
        }
    }
    if colours.is_empty() {
        return None;
    }
    let mut out = vec![0u8; SIZE * SIZE * 4];
    let mut any = false;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let p = at(rgba, x, y);
            if p[3] >= 128 && drawn(x, y) && colours.contains(&rgb(p)) {
                let i = (y * SIZE + x) * 4;
                out[i..i + 4].copy_from_slice(&[p[0], p[1], p[2], 255]);
                any = true;
            }
        }
    }
    any.then_some(out)
}

/// Copies the `w`x`h` rectangle at (sx, sy) of `from` to (dx, dy) of `to`.
#[allow(clippy::too_many_arguments)]
fn copy(from: &[u8], to: &mut [u8], sx: usize, sy: usize, dx: usize, dy: usize, w: usize, h: usize) {
    for y in 0..h {
        for x in 0..w {
            let s = ((sy + y) * SIZE + sx + x) * 4;
            let d = ((dy + y) * SIZE + dx + x) * 4;
            to[d..d + 4].copy_from_slice(&from[s..s + 4]);
        }
    }
}

/// The blink frames (shut, half shut) by the choice box's #1 at (52,16):
/// 1 = the whole face, one frame; 2 = the whole face, two frames; 3/4/5 = the eyes 1, 2 or 4
/// pixels high at the face row #4 at (52,19) picks.
fn blinks(rgba: &[u8]) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    let kind = choice(at(rgba, 52, 16))?;
    let face = |sx: usize, hat_sx: usize| {
        let mut out = rgba.to_vec();
        copy(rgba, &mut out, sx, 0, 8, 8, 8, 8);
        copy(rgba, &mut out, hat_sx, 0, 40, 8, 8, 8);
        out
    };
    // Eye rows from the face's top: height h puts the eyes on face row h - 1.
    let row = || choice(at(rgba, 52, 19)).map(|h| 8 + h as usize - 1);
    let eyes = |sx: usize, sy: usize, rows: usize, at_row: usize| {
        let mut out = rgba.to_vec();
        let rows = rows.min(16 - at_row);
        copy(rgba, &mut out, sx, sy, 8, at_row, 8, rows);
        out
    };
    match kind {
        1 => Some((face(0, 32), None)),
        2 => Some((face(0, 32), Some(face(24, 56)))),
        3 => Some((eyes(12, 16, 1, row()?), None)),
        4 => {
            let r = row()?;
            Some((eyes(12, 16, 2, r), Some(eyes(12, 18, 2, r))))
        }
        5 => {
            let r = row()?;
            Some((eyes(12, 16, 4, r), Some(eyes(36, 16, 4, r))))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(rgba: &mut [u8], x: usize, y: usize, c: [u8; 3]) {
        let i = (y * SIZE + x) * 4;
        rgba[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
    }

    fn marked() -> Vec<u8> {
        let mut s = vec![0u8; SIZE * SIZE * 4];
        for (dy, row) in MARKER.iter().enumerate() {
            for (dx, c) in row.iter().enumerate() {
                if let Some(c) = c {
                    put(&mut s, dx, 16 + dy, *c);
                }
            }
        }
        s
    }

    #[test]
    fn no_marker_no_features() {
        assert!(generate(&vec![255; SIZE * SIZE * 4]).is_none());
    }

    #[test]
    fn emissive_pixels_match_the_box_colours() {
        let mut s = marked();
        put(&mut s, 1, 17, MAGENTA);
        put(&mut s, 56, 16, [10, 200, 30]);
        // A face pixel in that colour glows, another doesn't.
        put(&mut s, 10, 10, [10, 200, 30]);
        put(&mut s, 11, 10, [10, 201, 30]);
        let e = generate(&s).unwrap().emissive.unwrap();
        assert_eq!(at(&e, 10, 10), [10, 200, 30, 255]);
        assert_eq!(at(&e, 11, 10)[3], 0);
        // The feature box itself isn't drawn on the model.
        assert_eq!(at(&e, 56, 16)[3], 0);
    }

    #[test]
    fn whole_face_blink_copies_the_closed_face() {
        let mut s = marked();
        put(&mut s, 52, 16, PALETTE[1]);
        put(&mut s, 3, 4, [1, 2, 3]);
        put(&mut s, 27, 4, [4, 5, 6]);
        let made = generate(&s).unwrap();
        assert_eq!(at(made.blink.as_ref().unwrap(), 11, 12), [1, 2, 3, 255]);
        assert_eq!(at(made.blink2.as_ref().unwrap(), 11, 12), [4, 5, 6, 255]);
    }

    #[test]
    fn eye_line_blink_goes_on_the_chosen_row() {
        let mut s = marked();
        put(&mut s, 52, 16, PALETTE[2]);
        put(&mut s, 52, 19, PALETTE[3]);
        put(&mut s, 14, 16, [9, 9, 9]);
        let made = generate(&s).unwrap();
        // Height 4: face row 8 + 3.
        assert_eq!(at(made.blink.as_ref().unwrap(), 10, 11), [9, 9, 9, 255]);
        assert!(made.blink2.is_none());
    }
}
