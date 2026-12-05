//! The launcher's Skin card: the account's skin, a new one picked from Photos or Files (iPhone),
//! uploaded to Mojang (`POST /minecraft/profile/skins`), and a spinning preview drawn texel by
//! texel (the launcher's atlas has no room for images).

use crate::ui_theme::Ui;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A skin's pixels: 64 wide, 64 tall (a 64×32 legacy skin is padded and `legacy`).
#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    pub rgba: Vec<u8>,
    pub legacy: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Idle,
    Loading,
    Uploading,
    Done,
    Failed(String),
}

#[derive(Default)]
pub struct State {
    /// The account's skin (once fetched).
    pub current: Option<Skin>,
    pub current_slim: bool,
    /// A picked skin waiting for Use this skin: pixels and the PNG.
    pub picked: Option<(Skin, Vec<u8>)>,
    /// The arms the picked skin goes up with.
    pub slim: bool,
    pub status: Status,
    fetched: bool,
}

pub type Shared = Arc<Mutex<State>>;

/// A PNG as a skin, or why it isn't one.
pub fn decode(png: &[u8]) -> Result<Skin, String> {
    let (w, h, mut rgba) =
        crate::hud::decode_bytes(png).map_err(|_| "that file isn't a PNG picture".to_owned())?;
    match (w, h) {
        (64, 64) => Ok(Skin {
            rgba,
            legacy: false,
        }),
        (64, 32) => {
            rgba.resize(64 * 64 * 4, 0);
            Ok(Skin { rgba, legacy: true })
        }
        _ => Err(format!(
            "skins are 64×64 pixels (or 64×32): this picture is {w}×{h}"
        )),
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(20))
        .user_agent(&format!("Horizon/{}", horizon_core::release::VERSION))
        .build()
}

/// Fetch the account's skin once (on a thread).
pub fn fetch_current(shared: &Shared) {
    {
        let mut s = shared.lock().unwrap();
        if s.fetched {
            return;
        }
        s.fetched = true;
        s.status = Status::Loading;
    }
    let shared = shared.clone();
    let _ = std::thread::Builder::new()
        .name("skin-fetch".into())
        .spawn(move || {
            let skin = (|| {
                let session = crate::msa::saved_session()?;
                let textures = crate::auth::own_textures(&session)?;
                let url = textures.skin?;
                let mut bytes = Vec::new();
                use std::io::Read;
                agent()
                    .get(&url)
                    .call()
                    .ok()?
                    .into_reader()
                    .take(1 << 20)
                    .read_to_end(&mut bytes)
                    .ok()?;
                Some((decode(&bytes).ok()?, textures.slim))
            })();
            let mut s = shared.lock().unwrap();
            if s.status == Status::Loading {
                s.status = Status::Idle;
            }
            if let Some((skin, slim)) = skin {
                s.current = Some(skin);
                s.current_slim = slim;
            }
        });
}

/// Forget the fetched skin (signed out, or another account).
pub fn forget(shared: &Shared) {
    *shared.lock().unwrap() = State::default();
}

/// A picker's result: the skin to show, or the reason.
pub fn picked(shared: &Shared, result: Result<Vec<u8>, String>) {
    let mut s = shared.lock().unwrap();
    match result.and_then(|png| decode(&png).map(|skin| (skin, png))) {
        Ok((skin, png)) => {
            // Slim arms leave the 4th arm column empty: guess from it.
            s.slim = looks_slim(&skin);
            s.picked = Some((skin, png));
            s.status = Status::Idle;
        }
        Err(e) => s.status = Status::Failed(e),
    }
}

/// Slim skins leave the right arm's outer front column (x 54..56, y 20..32) clear.
fn looks_slim(skin: &Skin) -> bool {
    !skin.legacy && (20..32).all(|y| (54..56).all(|x| skin.rgba[(y * 64 + x) * 4 + 3] == 0))
}

/// The multipart body Mojang's skin upload takes.
fn multipart(boundary: &str, slim: bool, png: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(png.len() + 400);
    let variant = if slim { "slim" } else { "classic" };
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"variant\"\r\n\r\n{variant}\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"skin.png\"\r\nContent-Type: image/png\r\n\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(png);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

/// Upload the picked skin (on a thread); it becomes the current one when Mojang takes it.
pub fn upload(shared: &Shared) {
    let (png, slim) = {
        let mut s = shared.lock().unwrap();
        let Some((_, png)) = &s.picked else {
            return;
        };
        let png = png.clone();
        s.status = Status::Uploading;
        (png, s.slim)
    };
    let shared = shared.clone();
    let _ = std::thread::Builder::new()
        .name("skin-upload".into())
        .spawn(move || {
            let result = (|| -> Result<(), String> {
                let session = crate::msa::saved_session().ok_or("sign in again in step 1")?;
                let boundary = format!(
                    "horizon{:x}",
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_nanos())
                        .unwrap_or(0)
                );
                let body = multipart(&boundary, slim, &png);
                crate::auth::upload_skin(
                    &session,
                    &format!("multipart/form-data; boundary={boundary}"),
                    &body,
                )
            })();
            let mut s = shared.lock().unwrap();
            match result {
                Ok(()) => {
                    if let Some((skin, _)) = s.picked.take() {
                        s.current = Some(skin);
                        s.current_slim = slim;
                    }
                    s.status = Status::Done;
                }
                Err(e) => s.status = Status::Failed(e),
            }
        });
}

/// One box of the player model: texture origin, size (w, h, d) and its place (x, y, z of its
/// least corner; y down, the player facing +z, their right arm at -x).
struct Part {
    uv: (usize, usize),
    size: (f32, f32, f32),
    at: (f32, f32, f32),
}

fn parts(skin: &Skin, slim: bool) -> [Vec<(Part, f32)>; 2] {
    let aw = if slim { 3.0 } else { 4.0 };
    // Legacy skins have no left limbs: they reuse the right ones.
    let (left_arm, left_leg) = if skin.legacy {
        ((40, 16), (0, 16))
    } else {
        ((32, 48), (16, 48))
    };
    let boxes = |head, body, ra, la, rl, ll| {
        vec![
            Part {
                uv: rl,
                size: (4.0, 12.0, 4.0),
                at: (-4.0, 20.0, -2.0),
            },
            Part {
                uv: ll,
                size: (4.0, 12.0, 4.0),
                at: (0.0, 20.0, -2.0),
            },
            Part {
                uv: body,
                size: (8.0, 12.0, 4.0),
                at: (-4.0, 8.0, -2.0),
            },
            Part {
                uv: ra,
                size: (aw, 12.0, 4.0),
                at: (-4.0 - aw, 8.0, -2.0),
            },
            Part {
                uv: la,
                size: (aw, 12.0, 4.0),
                at: (4.0, 8.0, -2.0),
            },
            Part {
                uv: head,
                size: (8.0, 8.0, 8.0),
                at: (-4.0, 0.0, -4.0),
            },
        ]
    };
    let base = boxes((0, 0), (16, 16), (40, 16), left_arm, (0, 16), left_leg);
    let mut layers = [
        base.into_iter().map(|p| (p, 0.0)).collect::<Vec<_>>(),
        Vec::new(),
    ];
    if !skin.legacy {
        layers[1] = boxes((32, 0), (16, 32), (40, 32), (48, 48), (0, 32), (0, 48))
            .into_iter()
            .map(|p| (p, 0.5))
            .collect();
    } else {
        layers[1] = vec![(
            Part {
                uv: (32, 0),
                size: (8.0, 8.0, 8.0),
                at: (-4.0, 0.0, -4.0),
            },
            0.5,
        )];
    }
    layers
}

/// Draw `skin` turned `angle` radians about its upright axis: `top` its head's top, `cx` its
/// middle, `scale` dp per skin pixel (the model is 32 pixels tall).
pub fn draw(ui: &mut Ui, skin: &Skin, slim: bool, cx: f32, top: f32, scale: f32, angle: f32) {
    let (sin, cos) = angle.sin_cos();
    let screen_x = |x: f32, z: f32| cx + (x * cos + z * sin) * scale;
    let depth = |x: f32, z: f32| -x * sin + z * cos;
    for layer in parts(skin, slim) {
        // Faces: (normal, start corner (x, z), texel step along u, texture region, columns, depth).
        let mut faces = Vec::new();
        for (part, grow) in &layer {
            let (w, h, d) = part.size;
            let (x0, y0, z0) = (part.at.0 - grow, part.at.1 - grow, part.at.2 - grow);
            let (x1, z1) = (part.at.0 + w + grow, part.at.2 + d + grow);
            let (u, v) = part.uv;
            let (wi, di) = (w as usize, d as usize);
            let (hi, height) = (h as usize, h + 2.0 * grow);
            // (normal, corner, step, texture x, columns)
            let list = [
                ((0.0, 1.0), (x0, z1), ((x1 - x0) / w, 0.0), u + di, wi),
                (
                    (0.0, -1.0),
                    (x1, z0),
                    (-(x1 - x0) / w, 0.0),
                    u + 2 * di + wi,
                    wi,
                ),
                ((-1.0, 0.0), (x0, z0), (0.0, (z1 - z0) / d), u, di),
                ((1.0, 0.0), (x1, z1), (0.0, -(z1 - z0) / d), u + di + wi, di),
            ];
            for (n, corner, step, tx, cols) in list {
                let facing = depth(n.0, n.1);
                if facing <= 0.01 {
                    continue;
                }
                let mid = (
                    corner.0 + step.0 * cols as f32 / 2.0,
                    corner.1 + step.1 * cols as f32 / 2.0,
                );
                faces.push((
                    depth(mid.0, mid.1),
                    facing,
                    corner,
                    step,
                    tx,
                    v + di,
                    cols,
                    hi,
                    y0,
                    height,
                ));
            }
        }
        faces.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, facing, corner, step, tx, ty, cols, rows, y0, height) in faces {
            let shade = 0.62 + 0.38 * facing;
            let row_h = height / rows as f32 * scale;
            for i in 0..cols {
                let (ax, az) = (corner.0 + step.0 * i as f32, corner.1 + step.1 * i as f32);
                let (sa, sb) = (screen_x(ax, az), screen_x(ax + step.0, az + step.1));
                let (left, width) = (sa.min(sb), (sa - sb).abs());
                if width < 0.05 {
                    continue;
                }
                for j in 0..rows {
                    let at = ((ty + j) * 64 + tx + i) * 4;
                    let Some(p) = skin.rgba.get(at..at + 4) else {
                        continue;
                    };
                    if p[3] < 16 {
                        continue;
                    }
                    let c = |k: usize| ((p[k] as f32 * shade) as u32).min(255);
                    let colour = (p[3] as u32) << 24 | c(2) << 16 | c(1) << 8 | c(0);
                    // A hair of overlap hides seams between texels.
                    let y = top + y0 * scale + j as f32 * row_h;
                    ui.rounded(left, y, width + 0.35, row_h + 0.35, 0.0, colour);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_upload_body_is_multipart_with_variant_and_file() {
        let body = multipart("B", true, b"PNG");
        let text = String::from_utf8(body).unwrap();
        assert!(text.starts_with(
            "--B\r\nContent-Disposition: form-data; name=\"variant\"\r\n\r\nslim\r\n"
        ));
        assert!(text.contains("name=\"file\"; filename=\"skin.png\"\r\nContent-Type: image/png\r\n\r\nPNG\r\n--B--\r\n"));
    }

    #[test]
    fn slim_is_guessed_from_the_empty_arm_column() {
        let mut skin = Skin {
            rgba: vec![255; 64 * 64 * 4],
            legacy: false,
        };
        assert!(!looks_slim(&skin));
        for y in 20..32 {
            for x in 54..56 {
                skin.rgba[(y * 64 + x) * 4 + 3] = 0;
            }
        }
        assert!(looks_slim(&skin));
    }
}
