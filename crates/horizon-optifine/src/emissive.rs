//! Emissive textures: a texture's overlay that draws at full brightness, named after it with
//! the pack's emissive suffix (`zombie.png` and `zombie_e.png`).
//!
//! The suffix is `suffix.emissive` in the first of `assets/minecraft/optifine/emissive.properties`,
//! ETF's `assets/minecraft/etf/emissive.properties` and `assets/minecraft/textures/emissive.properties`,
//! and `_e` without one (as ETF reads it). An overlay sits beside its texture, so a random
//! variant's is beside the variant: `optifine/random/entity/zombie/zombie3_e.png` glows over
//! `zombie3`, never over `zombie`.
//!
//! This pairs entity textures, those under `textures/entity/` (mobs' and block entities'), by
//! the entity atlas's names ([`crate::random_textures`]), and through [`Emissive::pair_beside`]
//! random variants and their blink frames wherever they are. A blink frame glows with its own
//! overlay only: the texture's would paint its open eyes over the shut ones. Blocks and items
//! have their own atlas.
//!
//! Written from OptiFine's `emissive.properties` and ETF's `EMISSIVE_GUIDE.md` and
//! `emissive.properties`; no mod's source was read.
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use crate::paths::files_under;
use crate::properties::Properties;
use crate::random_textures::{MAX_PROPERTIES, RandomTextures, atlas_name, decode};
/// The pack's emissive overlays, by the atlas name of the texture they glow over.
#[derive(Debug, Default)]
pub struct Emissive {
    pub suffix: String,
    overlays: HashMap<String, String>,
    /// Overlays outside `textures/` (of random variants): file and atlas name.
    files: Vec<(String, String)>,
}
/// Where the suffix is read, first found first.
const PROPERTIES: [&str; 3] = [
    "assets/minecraft/optifine/emissive.properties",
    "assets/minecraft/etf/emissive.properties",
    "assets/minecraft/textures/emissive.properties",
];
impl Emissive {
    pub fn scan(root: &Path, random: &RandomTextures) -> Self {
        let suffix = suffix(root);
        let mut out = Self { suffix, ..Self::default() };
        let Ok(namespaces) = fs::read_dir(root.join("assets")) else {
            return out;
        };
        let png = format!("{}.png", out.suffix);
        for ns in namespaces.flatten() {
            let ns = ns.file_name().to_string_lossy().into_owned();
            let prefix = format!("assets/{ns}/");
            for file in files_under(
                root,
                &format!("{prefix}textures/entity"),
                &[png.as_str()],
            ) {
                let overlay = &file[prefix.len()..file.len() - ".png".len()];
                let base = &overlay[..overlay.len() - out.suffix.len()];
                if root.join(format!("{prefix}{base}.png")).is_file() {
                    out.overlays.insert(atlas_name(&ns, base), atlas_name(&ns, overlay));
                }
            }
        }
        out.pair_beside(root, random.files());
        out
    }
    /// Pairs each of `files` (file from the root, atlas name: random variants, blink frames)
    /// with an overlay beside it, and lists those outside `textures/` for the atlas.
    pub fn pair_beside<'a>(
        &mut self,
        root: &Path,
        files: impl Iterator<Item = (&'a str, &'a str)>,
    ) {
        let png = format!("{}.png", self.suffix);
        for (file, name) in files {
            let Some(stem) = file.strip_suffix(".png") else {
                continue;
            };
            let overlay = format!("{stem}{png}");
            if root.join(&overlay).is_file() {
                let overlay_name = format!("{name}{}", self.suffix);
                self.overlays.insert(name.to_owned(), overlay_name.clone());
                if !overlay.contains("/textures/") {
                    self.files.push((overlay, overlay_name));
                }
            }
        }
    }
    pub fn is_empty(&self) -> bool {
        if let ::core::ops::ControlFlow::Break(__horizon_mixins_return) = {
            fn any() -> std::ops::ControlFlow<bool> {
                if crate::emissive::etf_skins::any() {
                    std::ops::ControlFlow::Break(false)
                } else {
                    std::ops::ControlFlow::Continue(())
                }
            }
            any()
        } {
            return __horizon_mixins_return;
        }
        if let ::core::ops::ControlFlow::Break(__horizon_mixins_return) = {
            fn any_overlay() -> std::ops::ControlFlow<bool> {
                if hz_moremcmeta_overlays::any() {
                    std::ops::ControlFlow::Break(false)
                } else {
                    std::ops::ControlFlow::Continue(())
                }
            }
            any_overlay()
        } {
            return __horizon_mixins_return;
        }
        self.overlays.is_empty()
    }
    /// The atlas name of the overlay that glows over `texture`.
    pub fn overlay(&self, texture: &str) -> Option<&str> {
        {
            fn overlay_note(texture: &str) {
                etf_skins::note_overlay(texture);
            }
            overlay_note(texture)
        };
        {
            fn remember(texture: &str) {
                hz_moremcmeta_overlays::remember(texture);
            }
            remember(texture)
        };
        if let ::core::ops::ControlFlow::Break(__horizon_mixins_return) = {
            fn lookup(emissive: &Emissive) -> std::ops::ControlFlow<Option<&str>> {
                match hz_moremcmeta_overlays::recalled(&emissive.overlays) {
                    Some(overlay) => std::ops::ControlFlow::Break(Some(overlay)),
                    None => std::ops::ControlFlow::Continue(()),
                }
            }
            lookup(&*self)
        } {
            return ({
                fn overlay(value: Option<&str>) -> Option<&str> {
                    let noted = etf_skins::take_overlay();
                    value.or(noted)
                }
                overlay
            })(__horizon_mixins_return);
        }
        ({
            fn overlay(value: Option<&str>) -> Option<&str> {
                let noted = etf_skins::take_overlay();
                value.or(noted)
            }
            overlay
        })(self.overlays.get(texture).map(String::as_str))
    }
    /// The overlays of random variants: file (from the resource root) and atlas name, for the
    /// entity atlas to pack (it walks `textures/` itself).
    pub fn files(&self) -> impl Iterator<Item = (&str, &str)> {
        self.files.iter().map(|(f, n)| (f.as_str(), n.as_str()))
    }
}
/// The pack's emissive suffix: `suffix.emissive` from the first of [`PROPERTIES`] that sets it,
/// `_e` without one.
pub fn suffix(root: &Path) -> String {
    {
        fn scan_overlays(root: &Path) {
            hz_moremcmeta_overlays::scan(root);
        }
        scan_overlays(root)
    };
    PROPERTIES
        .iter()
        .find_map(|p| {
            let path = root.join(p);
            if fs::metadata(&path).ok()?.len() > MAX_PROPERTIES {
                return None;
            }
            let text = decode(fs::read(path).ok()?);
            Properties::parse(&text).get("suffix.emissive").map(str::to_owned)
        })
        .filter(|s| !s.is_empty() && !s.contains(['/', '\\']) && !s.contains(".."))
        .unwrap_or_else(|| "_e".to_owned())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn pack(
        name: &str,
        files: &[&str],
        suffix: Option<&str>,
    ) -> (std::path::PathBuf, Emissive) {
        let root = std::env::temp_dir()
            .join(format!("horizon-emissive-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for path in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        if let Some(suffix) = suffix {
            let path = root.join(PROPERTIES[0]);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("suffix.emissive={suffix}\n")).unwrap();
        }
        let e = Emissive::scan(&root, &RandomTextures::scan(&root));
        (root, e)
    }
    const ENTITY: &str = "assets/minecraft/textures/entity";
    const RANDOM: &str = "assets/minecraft/optifine/random/entity";
    #[test]
    fn overlays_beside_their_texture() {
        let (root, e) = pack(
            "beside",
            &[
                &format!("{ENTITY}/zombie/zombie.png"),
                &format!("{ENTITY}/zombie/zombie_e.png"),
                &format!("{ENTITY}/zombie/husk_e.png"),
                &format!("{ENTITY}/chest/normal.png"),
                &format!("{ENTITY}/chest/normal_e.png"),
                "assets/mymod/textures/entity/bug/bug.png",
                "assets/mymod/textures/entity/bug/bug_e.png",
                &format!("{RANDOM}/zombie/zombie3.png"),
                &format!("{RANDOM}/zombie/zombie3_e.png"),
                &format!("{RANDOM}/zombie/zombie2.png"),
            ],
            None,
        );
        assert_eq!(e.suffix, "_e");
        assert_eq!(e.overlay("entity/zombie/zombie"), Some("entity/zombie/zombie_e"));
        assert_eq!(e.overlay("entity/zombie/husk"), None);
        assert_eq!(e.overlay("entity/chest/normal"), Some("entity/chest/normal_e"));
        assert_eq!(e.overlay("mymod:entity/bug/bug"), Some("mymod:entity/bug/bug_e"));
        let variant = "minecraft:optifine/random/entity/zombie/zombie3";
        assert_eq!(e.overlay(variant), Some(format!("{variant}_e") .as_str()));
        assert_eq!(e.overlay("minecraft:optifine/random/entity/zombie/zombie2"), None);
        assert_eq!(
            e.files().collect::< Vec < _ >> (),
            [("assets/minecraft/optifine/random/entity/zombie/zombie3_e.png",
            "minecraft:optifine/random/entity/zombie/zombie3_e")]
        );
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn the_packs_suffix() {
        let (root, e) = pack(
            "suffix",
            &[
                &format!("{ENTITY}/zombie/zombie.png"),
                &format!("{ENTITY}/zombie/zombie_e.png"),
                &format!("{ENTITY}/zombie/zombie_glow.png"),
            ],
            Some("_glow"),
        );
        assert_eq!(e.overlay("entity/zombie/zombie"), Some("entity/zombie/zombie_glow"));
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn where_the_suffix_is_read() {
        let suffix = |files: &[(&str, &[u8])]| {
            let root = std::env::temp_dir()
                .join(
                    format!(
                        "horizon-emissive-where-{}-{}", std::process::id(), files.len()
                    ),
                );
            let _ = fs::remove_dir_all(&root);
            for (path, bytes) in files {
                let path = root.join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, bytes).unwrap();
            }
            let e = Emissive::scan(&root, &RandomTextures::default());
            let _ = fs::remove_dir_all(root);
            e.suffix
        };
        assert_eq!(suffix(& [(PROPERTIES[1], b"suffix.emissive=_lit")]), "_lit");
        assert_eq!(
            suffix(& [(PROPERTIES[0], b"# trims only"), (PROPERTIES[2],
            b"suffix.emissive=_lit")]), "_lit"
        );
        assert_eq!(
            suffix(& [(PROPERTIES[0], b"# cr\xe9\xe9\nsuffix.emissive=_glow"),
            (PROPERTIES[1], b"x=1"), (PROPERTIES[2], b"x=1")]), "_glow"
        );
        for bad in [
            &b"suffix.emissive=_a\\\\b"[..],
            b"suffix.emissive=/x",
            b"suffix.emissive=..",
        ] {
            assert_eq!(suffix(& [(PROPERTIES[0], bad)]), "_e");
        }
    }
    #[test]
    fn blink_frames_glow_with_their_own_overlay_only() {
        let (root, mut e) = pack(
            "blink",
            &[
                &format!("{RANDOM}/zombie/zombie3.png"),
                &format!("{RANDOM}/zombie/zombie3_e.png"),
                &format!("{RANDOM}/zombie/zombie3_blink.png"),
                &format!("{RANDOM}/zombie/zombie3_blink_e.png"),
                &format!("{ENTITY}/pig/pig.png"),
                &format!("{ENTITY}/pig/pig_e.png"),
                &format!("{ENTITY}/pig/pig_blink.png"),
            ],
            None,
        );
        let blinks = crate::blink::Blinks::scan(&root, &RandomTextures::scan(&root));
        e.pair_beside(&root, blinks.files());
        let frame = "minecraft:optifine/random/entity/zombie/zombie3_blink";
        assert_eq!(e.overlay(frame), Some(format!("{frame}_e") .as_str()));
        assert!(e.files().any(| (_, name) | name == format!("{frame}_e")));
        assert_eq!(e.overlay("entity/pig/pig_blink"), None);
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn no_overlays_no_entries() {
        let (root, e) = pack("none", &[&format!("{ENTITY}/zombie/zombie.png")], None);
        assert!(e.is_empty());
        let _ = fs::remove_dir_all(root);
    }
}
pub mod etf_skins {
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
    static KEPT: RwLock<Option<HashMap<String, (&'static str, &'static Blink)>>> = RwLock::new(
        None,
    );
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
        let overlay: &'static str = Box::leak(
            format!("{skin}{EMISSIVE}").into_boxed_str(),
        );
        let blink: &'static Blink = Box::leak(
            Box::new(Blink {
                shut: format!("{skin}{BLINK}"),
                half: half.then(|| format!("{skin}{BLINK2}")),
                length: crate::blink::LENGTH,
                frequency: crate::blink::FREQUENCY,
            }),
        );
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
        for frame in [BLINK, BLINK2] {
            table
                .insert(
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
        static NOTED_OVERLAY : std::cell::Cell < Option <&'static str >> = const {
        std::cell::Cell::new(None) }; static NOTED_BLINK : std::cell::Cell < Option
        <&'static Blink >> = const { std::cell::Cell::new(None) };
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
        [
            Some([0, 0, 127]),
            Some([0, 0, 255]),
            Some([255, 255, 255]),
            Some([127, 127, 127]),
        ],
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
        BOXES
            .iter()
            .any(|&(u, v, w, h, d)| {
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
    fn copy(
        from: &[u8],
        to: &mut [u8],
        sx: usize,
        sy: usize,
        dx: usize,
        dy: usize,
        w: usize,
        h: usize,
    ) {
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
            assert!(generate(& vec![255; SIZE * SIZE * 4]).is_none());
        }
        #[test]
        fn emissive_pixels_match_the_box_colours() {
            let mut s = marked();
            put(&mut s, 1, 17, MAGENTA);
            put(&mut s, 56, 16, [10, 200, 30]);
            put(&mut s, 10, 10, [10, 200, 30]);
            put(&mut s, 11, 10, [10, 201, 30]);
            let e = generate(&s).unwrap().emissive.unwrap();
            assert_eq!(at(& e, 10, 10), [10, 200, 30, 255]);
            assert_eq!(at(& e, 11, 10) [3], 0);
            assert_eq!(at(& e, 56, 16) [3], 0);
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
            assert_eq!(at(made.blink.as_ref().unwrap(), 10, 11), [9, 9, 9, 255]);
            assert!(made.blink2.is_none());
        }
    }
}
pub mod hz_moremcmeta_overlays {
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::Mutex;
    /// The quoted string after `"key"` and its colon, or the bare word (`true`).
    fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
        let at = text.find(&format!("\"{key}\""))? + key.len() + 2;
        let rest = text[at..].trim_start().strip_prefix(':')?.trim_start();
        match rest.strip_prefix('"') {
            Some(quoted) => Some(&quoted[..quoted.find('"')?]),
            None => Some(rest.split(|c: char| !c.is_ascii_alphanumeric()).next()?),
        }
    }
    /// The emissive overlay a `.moremcmeta` file names: (namespace, path from the namespace,
    /// without `.png`).
    fn overlay_of(file: &Path) -> Option<(String, String)> {
        let text = std::fs::read_to_string(file).ok()?;
        let section = &text[text.find("\"overlay\"")?..];
        if value(section, "emissive")? != "true" {
            return None;
        }
        let texture = value(section, "texture")?;
        let (ns, path) = texture.split_once(':').unwrap_or(("minecraft", texture));
        Some((ns.to_owned(), path.strip_suffix(".png").unwrap_or(path).to_owned()))
    }
    /// Mobs' and block entities' overlays by texture atlas name, of the last root scanned (names
    /// kept for the game's whole run: a few per pack).
    static ENTITY: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);
    fn entities() -> std::sync::MutexGuard<
        'static,
        Option<HashMap<String, &'static str>>,
    > {
        ENTITY.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    /// The root last scanned.
    static ROOT: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);
    /// Whether the mod is on for this load (Horizon iOS switches mods off without rebuilding; the
    /// render crate's gated scan turns it on).
    static ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    pub fn switch(on: bool) {
        ON.store(on, std::sync::atomic::Ordering::Relaxed);
        if !on {
            *ROOT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            *entities() = None;
        }
    }
    /// Read the root's entity overlays (once per root: the suffix is asked for again and again).
    pub fn scan(root: &Path) {
        if !ON.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let mut last = ROOT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if last.as_deref() == Some(root) {
            return;
        }
        *last = Some(root.to_owned());
        let mut found = HashMap::new();
        if let Ok(namespaces) = std::fs::read_dir(root.join("assets")) {
            for ns in namespaces.flatten() {
                let ns = ns.file_name().to_string_lossy().into_owned();
                let prefix = format!("assets/{ns}/");
                let dir = format!("{prefix}textures/entity");
                for file in crate::paths::files_under(root, &dir, &[".png.moremcmeta"]) {
                    let Some((o_ns, o_path)) = overlay_of(&root.join(&file)) else {
                        continue;
                    };
                    let Some(o_inner) = o_path.strip_prefix("textures/") else {
                        continue;
                    };
                    let base = &file[prefix.len()..file.len() - ".png.moremcmeta".len()];
                    let overlay = super::atlas_name(
                        &o_ns,
                        &format!("textures/{o_inner}"),
                    );
                    found
                        .insert(
                            super::atlas_name(&ns, base),
                            &*Box::leak(overlay.into_boxed_str()),
                        );
                }
            }
        }
        *entities() = Some(found);
    }
    /// The overlay of the entity texture `texture` (an atlas name).
    pub fn entity(texture: &str) -> Option<&'static str> {
        entities().as_ref()?.get(texture).copied()
    }
    thread_local! {
        #[doc =
        " The texture `Emissive::overlay` was just asked about (set first in that function)."]
        static ASKED : std::cell::RefCell < String > = const {
        std::cell::RefCell::new(String::new()) };
    }
    pub fn remember(texture: &str) {
        if any() {
            ASKED
                .with(|a| {
                    let mut a = a.borrow_mut();
                    a.clear();
                    a.push_str(texture);
                });
        }
    }
    /// The overlay of the texture just asked about, when the pack's OptiFine ones (`own`) have none.
    pub fn recalled(own: &HashMap<String, String>) -> Option<&'static str> {
        if !any() {
            return None;
        }
        ASKED
            .with(|a| {
                let a = a.borrow();
                if own.contains_key(a.as_str()) { None } else { entity(&a) }
            })
    }
    pub fn any() -> bool {
        entities().as_ref().is_some_and(|e| !e.is_empty())
    }
    /// Blocks' overlays: (block sprite, overlay sprite) for those of `blocks` (`<ns>:block/...`)
    /// with one.
    pub fn blocks(root: &Path, blocks: &[String]) -> Vec<(String, String)> {
        blocks
            .iter()
            .filter_map(|name| {
                let (ns, path) = name.split_once(':')?;
                let file = root
                    .join(format!("assets/{ns}/textures/{path}.png.moremcmeta"));
                let (o_ns, o_path) = overlay_of(&file)?;
                let inner = o_path.strip_prefix("textures/")?;
                Some((name.clone(), format!("{o_ns}:{inner}")))
            })
            .collect()
    }
}
