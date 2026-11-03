//! The uniforms a shader pack's post-processing programs read once per frame (spec 5.2, class
//! F), from the renderer's `Frame` and the few values only the game knows (`PackInputs`).
//! Matrices follow GL's conventions (5.5): `gbufferProjection` maps view depth to clip z in
//! [-w, w], and the depth buffers packs read hold GL window depth.

use glam::{DMat4, DVec3, Mat4, Vec3, Vec4};
use horizon_shaders::Shadow;

use super::Frame;

/// What the game passes for the pack's uniforms, beyond what `Frame` carries.
#[derive(Clone, Copy, Debug, Default)]
pub struct PackInputs {
    /// `Level.getDayTime`.
    pub day_time: i64,
    /// The interpolated rain and thunder levels, 0..1.
    pub rain: f32,
    pub thunder: f32,
    /// The fluid at the camera: 0 none, 1 water, 2 lava, 3 powder snow.
    pub eye_in: i32,
    pub blindness: f32,
    /// Block and sky light at the camera, 0..15.
    pub eye_light: [i32; 2],
    pub hide_gui: bool,
    /// The brightness option, 0..1.
    pub brightness: f32,
    /// The biome at the camera (3.4): registry id, `CAT_*`, `PPT_*`, temperature, downfall.
    pub biome: i32,
    pub biome_category: i32,
    pub biome_precipitation: i32,
    pub temperature: f32,
    pub rainfall: f32,
    /// Whether the biome at the camera is known (its chunk is loaded).
    pub biome_known: bool,
    /// `heldItemId`, `heldItemId2` (item.properties, 5.3) and `heldBlockLightValue(2)`.
    pub held_items: [i32; 2],
    pub held_light: [i32; 2],
    /// The values native mods hand their packs (`frame.mods`, `native_shader_params`).
    pub mod_params: [[f32; 4]; 8],
    /// Iris's world info (`IrisExclusiveUniforms.WorldInfoUniforms`): the level's
    /// `DimensionType.minY` (`bedrockLevel`), `height` (`heightLimit`) and `logicalHeight`.
    pub bedrock_level: i32,
    pub height_limit: i32,
    pub logical_height_limit: i32,
    /// `cloudHeight`: the clouds' altitude (192.33 in the Overworld), NaN where the level draws
    /// none, as Iris reports it (packs test `isnan(cloudHeight)`).
    pub cloud_height: f32,
    /// `isRightHanded`: the `mainHand` option.
    pub right_handed: bool,
    /// `endFlashIntensity` and `previousEndFlashIntensity` (`EndFlashState.getIntensity`), and
    /// the flash's `(xAngle, yAngle)` in degrees for `endFlashPosition`; zero outside the End.
    pub end_flash: f32,
    pub previous_end_flash: f32,
    pub end_flash_angles: [f32; 2],
    /// `cloudTime`: (game time % (cloud texture width 256 * 400) + partial tick) * 0.03, as
    /// MixinLevelRenderer sets it.
    pub cloud_time: f32,
    /// The dimension's time is fixed (`DimensionType.hasFixedTime`): `worldTime` reads 0.
    pub fixed_time: bool,
    /// `LocalPlayer.getWaterVision`: the legacy water fog's density (`fogDensity`).
    pub water_vision: f32,
    /// The local player, for Iris's player uniforms (`CommonUniforms`, `IrisExclusiveUniforms`).
    pub player: PlayerState,
    /// `heldBlockLightColor(2)`: white, as Iris gives every item.
    pub held_light_color: [[f32; 3]; 2],
    /// `currentSelectedBlockId` (`block.properties`' id of the outlined block, 0 without one)
    /// and `currentSelectedBlockPos` (its centre from the camera; -256 without one).
    pub selected_block: i32,
    pub selected_block_pos: [f32; 3],
    /// `lightningBoltPosition`: a bolt's position from the camera with w = 1, else zero.
    pub lightning: [f32; 4],
    /// `heavyFog`: a boss bar creates world fog.
    pub heavy_fog: bool,
    /// The dimension type: `seaLevel`, `hasCeiling`, `hasSkylight`, `ambientLight`.
    pub sea_level: i32,
    pub has_ceiling: bool,
    pub has_skylight: bool,
    pub ambient_light: f32,
    /// `textureFilteringMode` (0 none, 1 RGSS, 2 anisotropic) and `anisotropicFiltering` (the
    /// anisotropy while anisotropic, else 0).
    pub texture_filtering: i32,
    pub anisotropy: i32,
    /// `chunkFadeTimeInv`: one over the chunk fade-in time in milliseconds.
    pub chunk_fade_time_inv: f32,
}

/// What Iris's uniforms read from the local player (`LocalPlayer`).
#[derive(Clone, Copy, Debug, Default)]
pub struct PlayerState {
    pub sneaking: bool,
    pub sprinting: bool,
    /// `hurtTime > 0`.
    pub hurt: bool,
    pub invisible: bool,
    pub burning: bool,
    pub on_ground: bool,
    pub elytra: bool,
    pub swimming: bool,
    /// `isInShallowWater`: in water, eyes above it.
    pub feet_in_water: bool,
    pub riding: bool,
    pub spectator: bool,
    /// The vehicle's `entity.properties` id, `isInShallowWater`, forward vector and its position
    /// from the camera's (camera minus vehicle); zero without one.
    pub vehicle_id: i32,
    pub vehicle_in_water: bool,
    pub vehicle_look: [f32; 3],
    pub relative_vehicle: [f32; 3],
    /// Survival or adventure: health, hunger (0..1), armour (of 50), air (0..1) and their
    /// maxima; else Iris's -1.
    pub survival: bool,
    pub health: f32,
    pub max_health: f32,
    pub hunger: f32,
    pub armor: f32,
    pub air: f32,
    pub max_air: f32,
    /// `playerMood` and `constantMood` (the ambient mood sounds' moodiness), 0..1.
    pub mood: f32,
    pub constant_mood: f32,
}

/// One uniform's value: up to 16 floats or 3 integers.
#[derive(Clone, Copy, Debug)]
pub enum Value {
    F([f32; 16]),
    I([i32; 3]),
}

impl Value {
    fn f(v: &[f32]) -> Self {
        let mut a = [0.0; 16];
        a[..v.len()].copy_from_slice(v);
        Value::F(a)
    }
    fn i(v: &[i32]) -> Self {
        let mut a = [0; 3];
        a[..v.len()].copy_from_slice(v);
        Value::I(a)
    }

    /// Writes the value as the type the pack declared, at `offset` of a std140 block.
    pub fn write(&self, ty: &str, out: &mut [u8], offset: usize) {
        let ints = matches!(ty, "int" | "bool" | "uint") || ty.starts_with(['i', 'u']);
        let (floats, integers): ([f32; 16], [i32; 16]) = match *self {
            Value::F(f) => (f, f.map(|v| v as i32)),
            Value::I(i) => {
                let mut f = [0.0; 16];
                let mut v = [0; 16];
                for k in 0..3 {
                    f[k] = i[k] as f32;
                    v[k] = i[k];
                }
                (f, v)
            }
        };
        let count = match ty {
            "mat4" => 16,
            "mat3" => {
                // std140: three columns, each padded to a vec4, from the mat4's upper left.
                for c in 0..3 {
                    let column: [f32; 3] = std::array::from_fn(|r| floats[c * 4 + r]);
                    put(out, offset + c * 16, bytemuck::cast_slice(&column));
                }
                return;
            }
            t => match t.as_bytes().last() {
                Some(n @ b'2'..=b'4') if t.contains("vec") => (n - b'0') as usize,
                _ => 1,
            },
        };
        if ints {
            put(out, offset, bytemuck::cast_slice(&integers[..count]));
        } else {
            put(out, offset, bytemuck::cast_slice(&floats[..count]));
        }
    }
}

fn put(out: &mut [u8], offset: usize, bytes: &[u8]) {
    if let Some(dst) = out.get_mut(offset..offset + bytes.len()) {
        dst.copy_from_slice(bytes);
    }
}

/// The uniforms provided, in the order of [`FrameUniforms::values`].
pub const NAMES: &[&str] = &[
    "cameraPosition",
    "previousCameraPosition",
    "eyeAltitude",
    "upPosition",
    "sunPosition",
    "moonPosition",
    "shadowLightPosition",
    "sunAngle",
    "shadowAngle",
    "worldTime",
    "worldDay",
    "moonPhase",
    "frameCounter",
    "frameTime",
    "frameTimeCounter",
    "viewWidth",
    "viewHeight",
    "aspectRatio",
    "near",
    "far",
    "rainStrength",
    "wetness",
    "thunderStrength",
    "fogColor",
    "skyColor",
    "fogMode",
    "fogStart",
    "fogEnd",
    "fogDensity",
    "fogShape",
    "isEyeInWater",
    "blindness",
    "nightVision",
    "darknessFactor",
    "darknessLightFactor",
    "screenBrightness",
    "hideGUI",
    "eyeBrightness",
    "eyeBrightnessSmooth",
    "heldItemId",
    "heldItemId2",
    "heldBlockLightValue",
    "heldBlockLightValue2",
    "renderStage",
    "biome",
    "biome_category",
    "biome_precipitation",
    "temperature",
    "rainfall",
    "gbufferModelView",
    "gbufferModelViewInverse",
    "gbufferProjection",
    "gbufferProjectionInverse",
    "gbufferPreviousModelView",
    "gbufferPreviousProjection",
    "atlasSize",
    "shadowModelView",
    "shadowModelViewInverse",
    "shadowProjection",
    "shadowProjectionInverse",
    "cameraPositionInt",
    "cameraPositionFract",
    "previousCameraPositionInt",
    "previousCameraPositionFract",
    "eyePosition",
    "relativeEyePosition",
    "playerLookVector",
    "playerBodyVector",
    "firstPersonCamera",
    "bedrockLevel",
    "heightLimit",
    "logicalHeightLimit",
    "cloudHeight",
    "isRightHanded",
    "endFlashIntensity",
    "previousEndFlashIntensity",
    "endFlashPosition",
    // Iris's other uniforms (CommonUniforms, IrisExclusiveUniforms, IdMapUniforms,
    // IrisTimeUniforms), in no particular order.
    "is_sneaking",
    "is_sprinting",
    "is_hurt",
    "is_invisible",
    "is_burning",
    "is_on_ground",
    "isElytraFlying",
    "inSwimmingAnimation",
    "feetInWater",
    "isRiding",
    "isSpectator",
    "vehicleId",
    "vehicleInWater",
    "vehicleLookVector",
    "relativeVehiclePosition",
    "currentPlayerHealth",
    "maxPlayerHealth",
    "currentPlayerHunger",
    "maxPlayerHunger",
    "currentPlayerArmor",
    "maxPlayerArmor",
    "currentPlayerAir",
    "maxPlayerAir",
    "playerMood",
    "constantMood",
    "heavyFog",
    "lightningBoltPosition",
    "currentSelectedBlockId",
    "currentSelectedBlockPos",
    "seaLevel",
    "hasCeiling",
    "hasSkylight",
    "ambientLight",
    "cloudTime",
    "currentColorSpace",
    "chunkFadeTimeInv",
    "textureFilteringMode",
    "anisotropicFiltering",
    "pi",
    "heldBlockLightColor",
    "heldBlockLightColor2",
    "entityColor",
    "blockEntityId",
    "currentRenderedItemId",
    "entityId",
    "currentDate",
    "currentTime",
    "currentYearTime",
    "dhFarPlane",
    "dhNearPlane",
    "dhRenderDistance",
    "blendFunc",
    "textureReloadCount",
    "gtextureSize",
    // Written on the GPU (pack_center.rs); the frame's value is a stand-in.
    "centerDepthSmooth",
];

/// Iris's `SmoothedFloat`: moves toward its target exponentially, with half-lives in tenths of
/// a second (`halfLife * 0.1`), one going up and one going down, by the frame time; its first
/// value is the target itself.
#[derive(Clone, Copy, Debug, Default)]
struct Smoothed {
    value: Option<f32>,
}

impl Smoothed {
    fn update(&mut self, target: f32, up: f32, down: f32, dt: f32) -> f32 {
        let Some(value) = self.value else {
            self.value = Some(target);
            return target;
        };
        let half_life = if target > value { up } else { down } * 0.1;
        let decay = std::f32::consts::LN_2 / half_life;
        let factor = 1.0 - (-decay * dt).exp();
        let next = (1.0 - factor) * value + factor * target;
        self.value = Some(next);
        next
    }
}

/// Iris's `CameraPositionTracker`: `cameraPosition` and `previousCameraPosition` move by whole
/// 30000 blocks on X and Z once the camera is past 30000 or jumps more than 1000 blocks, so
/// packs keep their precision far from the origin.
#[derive(Clone, Copy, Debug, Default)]
struct CameraTracker {
    shift: DVec3,
    current: DVec3,
    previous: DVec3,
    current_unshifted: DVec3,
    previous_unshifted: DVec3,
}

impl CameraTracker {
    const WALK_RANGE: f64 = 30000.0;
    const TP_RANGE: f64 = 1000.0;

    fn update(&mut self, camera: DVec3) {
        self.previous = self.current;
        self.previous_unshifted = self.current_unshifted;
        self.current = camera + self.shift;
        self.current_unshifted = camera;
        let shift = |value: f64, previous: f64| {
            if value.abs() > Self::WALK_RANGE || (value - previous).abs() > Self::TP_RANGE {
                // Java's `%` keeps the dividend's sign.
                -(value - value % Self::WALK_RANGE)
            } else {
                0.0
            }
        };
        let dx = shift(self.current.x, self.previous.x);
        let dz = shift(self.current.z, self.previous.z);
        if dx != 0.0 || dz != 0.0 {
            for v in [&mut self.shift, &mut self.current, &mut self.previous] {
                v.x += dx;
                v.z += dz;
            }
        }
    }
}

/// Values carried from frame to frame.
pub struct FrameUniforms {
    pub values: Vec<Value>,
    /// The block atlas's size (`atlasSize`), 0 without one.
    pub atlas: [u32; 2],
    last: Option<std::time::Instant>,
    /// Iris's `SystemTimeUniforms`: the last frame's time in whole milliseconds, its running
    /// sum (back to 0 at 3600 s) and the frame counter.
    frame_time: f32,
    frame_time_counter: f32,
    frame: u32,
    camera: CameraTracker,
    previous: Option<(Mat4, Mat4)>,
    wetness: Smoothed,
    eye_smooth: [Smoothed; 2],
    /// The pack's shadow settings (7.1).
    pub shadow: Shadow,
    /// The pack's half-lives (`wetnessHalflife`...).
    pub smoothing: horizon_shaders::Smoothing,
}

impl Default for FrameUniforms {
    fn default() -> Self {
        Self {
            values: Vec::new(),
            atlas: [0; 2],
            last: None,
            frame_time: 0.0,
            frame_time_counter: 0.0,
            frame: 0,
            camera: CameraTracker::default(),
            previous: None,
            wetness: Smoothed::default(),
            eye_smooth: [Smoothed::default(); 2],
            shadow: Shadow::default(),
            smoothing: horizon_shaders::Smoothing::default(),
        }
    }
}

/// `(0, 100, 0)` on the frame the sky draws a body on: Y -90°, then X by its angle in degrees;
/// `sunPathRotation` (`tilt`, degrees) then turns the path about the world's X axis (7.1, OQ-6).
fn body(angle: f32, tilt: f32) -> Vec3 {
    (tilt_matrix(tilt)
        * Mat4::from_rotation_y((-90.0f32).to_radians())
        * Mat4::from_rotation_x(angle.to_radians()))
    .transform_vector3(Vec3::new(0.0, 100.0, 0.0))
}

/// `sunPathRotation`'s turn of the sky's bodies: `tilt` degrees about the world's X axis, so a
/// positive angle moves the noon sun toward -Z (north), as Iris does.
pub fn tilt_matrix(tilt: f32) -> Mat4 {
    Mat4::from_rotation_x(-tilt.to_radians())
}

/// The world direction of the shadow light (7.1): the sun by day, the moon by night.
pub fn shadow_light(frame: &Frame, shadow: &Shadow) -> Vec3 {
    let sun_angle = (frame.sky.sun_angle / 360.0 + 0.25).rem_euclid(1.0);
    let angle = if sun_angle < 0.5 {
        frame.sky.sun_angle
    } else {
        frame.sky.moon_angle
    };
    body(angle, shadow.sun_path_rotation).normalize()
}

/// `shadow_camera`'s view and projection in wgpu's clip space (depth 0..1), for culling.
pub fn shadow_culling(frame: &Frame, shadow: &Shadow) -> Mat4 {
    let (view, gl) = shadow_camera(shadow_light(frame, shadow), frame.camera, shadow);
    // GL's depth -w..w to wgpu's 0..w.
    let depth = Mat4::from_cols(
        Vec4::X,
        Vec4::Y,
        Vec4::new(0.0, 0.0, 0.5, 0.0),
        Vec4::new(0.0, 0.0, 0.5, 1.0),
    );
    depth * gl * view
}

/// How far toward the light the shadow projection starts, in blocks: part of the projection,
/// not of `shadowModelView` (Iris's matrices, measured).
pub const SHADOW_EYE: f32 = 100.0;

/// The shadow camera as Iris places it (7.1; measured from the outside): its view (player
/// space to shadow view space) and GL projection. The view undoes `sunPathRotation`, turns the
/// light's path about Z by the light's angle from the zenith, then X by 90 degrees, so the
/// light lies on the view's +Z. Its origin is `shadowIntervalSize / 2 - camera % interval`
/// (the remainder takes the camera's sign) from the player on each world axis, so the map moves
/// in whole steps. The orthographic projection covers `shadowDistance` each side and depths
/// from `-near` to `far`, counted from `SHADOW_EYE` blocks toward the light; or perspective
/// with `shadowMapFov`.
pub fn shadow_camera(light: Vec3, camera: DVec3, shadow: &Shadow) -> (Mat4, Mat4) {
    let tilt = f64::from(shadow.sun_path_rotation).to_radians();
    let untilted = DMat4::from_rotation_x(tilt).transform_vector3(light.as_dvec3());
    let zenith = untilted.x.atan2(untilted.y);
    let rotation = DMat4::from_rotation_x(std::f64::consts::FRAC_PI_2)
        * DMat4::from_rotation_z(zenith)
        * DMat4::from_rotation_x(tilt);
    let step = f64::from(shadow.interval);
    let origin = if step > 0.0 {
        let remainder = if shadow.euclidean_snap {
            camera.rem_euclid(DVec3::splat(step))
        } else {
            camera % step
        };
        DVec3::splat(step / 2.0) - remainder
    } else {
        DVec3::ZERO
    };
    let view = (rotation * DMat4::from_translation(-origin)).as_mat4();
    let (near, far) = (shadow.near, shadow.far);
    let eye = Mat4::from_translation(Vec3::new(0.0, 0.0, -SHADOW_EYE));
    let projection = match shadow.fov {
        Some(fov) => Mat4::perspective_rh_gl(fov.to_radians(), 1.0, near, far) * eye,
        None => {
            let d = shadow.distance;
            Mat4::orthographic_rh_gl(-d, d, -d, d, -near, far) * eye
        }
    };
    (view, projection)
}

/// The local date and time (`IrisTimeUniforms`): year, month, day; hour, minute, second; the
/// seconds since the year began and those left in it.
fn local_time() -> ([i32; 3], [i32; 3], [i32; 2]) {
    use chrono::{Datelike, Timelike};
    let now = chrono::Local::now();
    let into_year = (now.ordinal0() * 86400 + now.num_seconds_from_midnight()) as i32;
    let leap = chrono::NaiveDate::from_ymd_opt(now.year(), 2, 29).is_some();
    let year_length = if leap { 366 } else { 365 } * 86400;
    (
        [now.year(), now.month() as i32, now.day() as i32],
        [now.hour() as i32, now.minute() as i32, now.second() as i32],
        [into_year, year_length - into_year],
    )
}

impl FrameUniforms {
    /// This frame's values for a render size of `size` pixels.
    pub fn update(&mut self, frame: &Frame, inputs: &PackInputs, size: [u32; 2]) {
        let now = std::time::Instant::now();
        // Iris's Timer: whole milliseconds since the last frame began, summed, and the sum
        // back to zero once it reaches an hour.
        let dt = self
            .last
            .map_or(0.0, |l| (now - l).as_millis() as f32 / 1000.0);
        self.last = Some(now);
        self.frame_time = dt;
        self.frame_time_counter += dt;
        if self.frame_time_counter >= 3600.0 {
            self.frame_time_counter = 0.0;
        }
        // Counted before the frame is drawn: the first frame reads 1.
        self.frame = (self.frame + 1) % 720_720;
        let aspect = size[0] as f32 / size[1].max(1) as f32;
        // Packs take gbufferProjection for a plain perspective (they invert only its perspective
        // terms): the view bob and the nausea spin belong to the model-view, as GL drew them.
        let view = frame.bob * frame.spin * crate::camera::view_matrix(frame.yaw, frame.pitch);
        let projection = Mat4::perspective_rh_gl(
            frame.fov_degrees.to_radians(),
            aspect,
            0.05,
            frame.depth_far,
        );
        self.camera.update(frame.camera);
        let tracker = self.camera;
        let camera = tracker.current.as_vec3();
        let previous_camera = tracker.previous.as_vec3();
        let (previous_view, previous_projection) =
            self.previous.unwrap_or((Mat4::IDENTITY, Mat4::IDENTITY));
        self.previous = Some((view, projection));
        // The camera's whole blocks and the rest, exact however far from the origin.
        let whole = |p: glam::DVec3| p.floor();
        let int = |p: glam::DVec3| Value::i(&whole(p).as_ivec3().to_array());
        let fract = |p: glam::DVec3| Value::f(&(p - whole(p)).as_vec3().to_array());
        // The player's, not the camera's: in a third-person view the camera is behind (or in
        // front of, turned around) the eye the pack lights from.
        let [yaw, pitch] = frame.eye_rotation.map(f32::to_radians);
        let look = Vec3::new(
            -yaw.sin() * pitch.cos(),
            -pitch.sin(),
            yaw.cos() * pitch.cos(),
        );

        let to_view = |v: Vec3| view.transform_vector3(v);
        // Iris transforms the bodies as points (w = 1), so the view bob's offset is in them.
        let point_to_view = |v: Vec3| view.transform_point3(v);
        let sun_angle = (frame.sky.sun_angle / 360.0 + 0.25).rem_euclid(1.0);
        let day = sun_angle < 0.5;
        let tilt = self.shadow.sun_path_rotation;
        let sun = point_to_view(body(frame.sky.sun_angle, tilt));
        let moon = point_to_view(body(frame.sky.moon_angle, tilt));
        let smoothing = self.smoothing;
        let wetness = self
            .wetness
            .update(inputs.rain, smoothing.wetness, smoothing.dryness, dt);
        let eye = inputs.eye_light.map(|l| (l * 16) as f32);
        let mut eye_smooth = [0.0; 2];
        for (k, smoothed) in self.eye_smooth.iter_mut().enumerate() {
            let h = smoothing.eye_brightness;
            eye_smooth[k] = smoothed.update(eye[k], h, h, dt);
        }
        // Sodium's fog parameters: the environmental fog's start and end (`fogStart`,
        // `fogEnd`), whatever the render distance's fog does.
        let (fog_color, fog_start, fog_end) = match &frame.fog {
            Some(f) => (
                [f.color[0], f.color[1], f.color[2]],
                f.environmental_start,
                f.environmental_end,
            ),
            None => (frame.sky.fog_color, frame.distance * 0.9, frame.distance),
        };
        // MixinFogRenderer: under water a legacy density (exponential fog), else -1 (linear).
        let fog_density = if inputs.eye_in == 1 {
            Some(0.05 - inputs.water_vision * inputs.water_vision * 0.03)
        } else {
            None
        };
        let light = shadow_light(frame, &self.shadow);
        let (shadow_view, shadow_projection) = shadow_camera(light, frame.camera, &self.shadow);
        // WorldTimeUniforms: Java's remainder and division.
        let day_time = if inputs.fixed_time {
            0
        } else {
            (inputs.day_time % 24000) as i32
        };
        let world_day = (inputs.day_time / 24000) as i32;
        let frame_counter = self.frame;
        let (seconds, frame_time) = (self.frame_time_counter, self.frame_time);
        let (date, time, year_time) = local_time();
        let player = inputs.player;
        // IrisExclusiveUniforms: -1 outside survival and adventure.
        let survival = |v: f32| if player.survival { v } else { -1.0 };

        let value = |name: &str| -> Value {
            let v3 = |v: Vec3| Value::f(&v.to_array());
            let m4 = |m: Mat4| Value::f(&m.to_cols_array());
            let b = |v: bool| Value::i(&[i32::from(v)]);
            let f = |v: f32| Value::f(&[v]);
            match name {
                "cameraPosition" => v3(camera),
                "previousCameraPosition" => v3(previous_camera),
                "cameraPositionInt" => int(tracker.current_unshifted),
                "cameraPositionFract" => fract(tracker.current_unshifted),
                "previousCameraPositionInt" => int(tracker.previous_unshifted),
                "previousCameraPositionFract" => fract(tracker.previous_unshifted),
                // The camera is the eye in first person.
                "eyePosition" => v3(frame.eye.as_vec3()),
                "relativeEyePosition" => v3((frame.camera - frame.eye).as_vec3()),
                "playerLookVector" | "playerBodyVector" => v3(look),
                "firstPersonCamera" => b(frame.first_person),
                "bedrockLevel" => Value::i(&[inputs.bedrock_level]),
                "heightLimit" => Value::i(&[inputs.height_limit]),
                "logicalHeightLimit" => Value::i(&[inputs.logical_height_limit]),
                "cloudHeight" => f(inputs.cloud_height),
                "isRightHanded" => b(inputs.right_handed),
                "endFlashIntensity" => f(inputs.end_flash),
                "previousEndFlashIntensity" => f(inputs.previous_end_flash),
                // CelestialUniforms.getEndFlashPosition: (0, 100, 0) turned as
                // SkyRenderer.renderEndFlash turns the sprite, into view space; zero without one.
                "endFlashPosition" => {
                    if inputs.end_flash > 0.0 {
                        let [x_angle, y_angle] = inputs.end_flash_angles;
                        let pose = Mat4::from_rotation_y((180.0 - y_angle).to_radians())
                            * Mat4::from_rotation_x((-90.0 - x_angle).to_radians());
                        v3(to_view(pose.transform_vector3(Vec3::new(0.0, 100.0, 0.0))))
                    } else {
                        v3(Vec3::ZERO)
                    }
                }
                "eyeAltitude" => f(tracker.current.y as f32),
                "upPosition" => v3(to_view(Vec3::new(0.0, 100.0, 0.0))),
                "sunPosition" => v3(sun),
                "moonPosition" => v3(moon),
                "shadowLightPosition" => v3(if day { sun } else { moon }),
                "sunAngle" => f(sun_angle),
                "shadowAngle" => f(if day { sun_angle } else { sun_angle - 0.5 }),
                "worldTime" => Value::i(&[day_time]),
                "worldDay" => Value::i(&[world_day]),
                "moonPhase" => Value::i(&[inputs.day_time.div_euclid(24000).rem_euclid(8) as i32]),
                "frameCounter" => Value::i(&[frame_counter as i32]),
                "shadowModelView" => m4(shadow_view),
                "shadowModelViewInverse" => m4(shadow_view.inverse()),
                "shadowProjection" => m4(shadow_projection),
                "shadowProjectionInverse" => m4(shadow_projection.inverse()),
                "atlasSize" => Value::i(&[self.atlas[0] as i32, self.atlas[1] as i32]),
                "frameTime" => f(frame_time),
                "frameTimeCounter" => f(seconds),
                "viewWidth" => f(size[0] as f32),
                "viewHeight" => f(size[1] as f32),
                "aspectRatio" => f(aspect),
                "near" => f(0.05),
                // The chunk render distance, not the distant terrain's reach.
                "far" => f(frame.detail_distance),
                "rainStrength" => f(inputs.rain),
                "wetness" => f(wetness),
                "thunderStrength" => f(inputs.thunder),
                "fogColor" => Value::f(&fog_color),
                "skyColor" => Value::f(&frame.sky.sky_color),
                // FogUniforms: GL_EXP2 under water's density, else GL_LINEAR (composite-style
                // programs read 0 and -1 instead: `bind`).
                "fogMode" => Value::i(&[if fog_density.is_some() { 2049 } else { 9729 }]),
                "fogStart" => f(fog_start),
                "fogEnd" => f(fog_end),
                "fogDensity" => f(fog_density.unwrap_or(0.0).max(0.0)),
                "fogShape" => Value::i(&[1]),
                "isEyeInWater" => Value::i(&[inputs.eye_in]),
                "blindness" => f(inputs.blindness),
                "nightVision" => f(frame.night_vision),
                "darknessFactor" => f(frame.darkness.0),
                "darknessLightFactor" => f(frame.darkness.1),
                "screenBrightness" => f(inputs.brightness),
                "hideGUI" => b(inputs.hide_gui),
                "eyeBrightness" => Value::i(&eye.map(|v| v as i32)),
                "biome" => Value::i(&[inputs.biome]),
                "biome_category" => Value::i(&[inputs.biome_category]),
                "biome_precipitation" => Value::i(&[inputs.biome_precipitation]),
                "temperature" => f(inputs.temperature),
                "rainfall" => f(inputs.rainfall),
                // Iris casts the smoothed values to int: they truncate.
                "eyeBrightnessSmooth" => Value::i(&eye_smooth.map(|v| v as i32)),
                "gbufferModelView" => m4(view),
                "gbufferModelViewInverse" => m4(view.inverse()),
                "gbufferProjection" => m4(projection),
                "gbufferProjectionInverse" => m4(projection.inverse()),
                "gbufferPreviousModelView" => m4(previous_view),
                "gbufferPreviousProjection" => m4(previous_projection),
                "heldItemId" => Value::i(&[inputs.held_items[0]]),
                "heldItemId2" => Value::i(&[inputs.held_items[1]]),
                "heldBlockLightValue" => Value::i(&[inputs.held_light[0]]),
                "heldBlockLightValue2" => Value::i(&[inputs.held_light[1]]),
                "heldBlockLightColor" => Value::f(&inputs.held_light_color[0]),
                "heldBlockLightColor2" => Value::f(&inputs.held_light_color[1]),
                "is_sneaking" => b(player.sneaking),
                "is_sprinting" => b(player.sprinting),
                "is_hurt" => b(player.hurt),
                "is_invisible" => b(player.invisible),
                "is_burning" => b(player.burning),
                "is_on_ground" => b(player.on_ground),
                "isElytraFlying" => b(player.elytra),
                "inSwimmingAnimation" => b(player.swimming),
                "feetInWater" => b(player.feet_in_water),
                "isRiding" => b(player.riding),
                "isSpectator" => b(player.spectator),
                "vehicleId" => Value::i(&[player.vehicle_id]),
                "vehicleInWater" => b(player.vehicle_in_water),
                "vehicleLookVector" => Value::f(&player.vehicle_look),
                "relativeVehiclePosition" => Value::f(&player.relative_vehicle),
                "currentPlayerHealth" => f(survival(player.health)),
                "maxPlayerHealth" => f(survival(player.max_health)),
                "currentPlayerHunger" => f(survival(player.hunger)),
                "maxPlayerHunger" => f(20.0),
                "currentPlayerArmor" => f(survival(player.armor)),
                "maxPlayerArmor" => f(50.0),
                "currentPlayerAir" => f(survival(player.air)),
                "maxPlayerAir" => f(survival(player.max_air)),
                "playerMood" => f(player.mood.clamp(0.0, 1.0)),
                "constantMood" => f(player.constant_mood.clamp(0.0, 1.0)),
                "heavyFog" => b(inputs.heavy_fog),
                "lightningBoltPosition" => Value::f(&inputs.lightning),
                "currentSelectedBlockId" => Value::i(&[inputs.selected_block]),
                "currentSelectedBlockPos" => Value::f(&inputs.selected_block_pos),
                "seaLevel" => Value::i(&[inputs.sea_level]),
                "hasCeiling" => b(inputs.has_ceiling),
                "hasSkylight" => b(inputs.has_skylight),
                "ambientLight" => f(inputs.ambient_light),
                "cloudTime" => f(inputs.cloud_time),
                // sRGB: Horizon converts no colour space.
                "currentColorSpace" => Value::i(&[0]),
                "chunkFadeTimeInv" => f(inputs.chunk_fade_time_inv),
                "textureFilteringMode" => Value::i(&[inputs.texture_filtering]),
                "anisotropicFiltering" => Value::i(&[inputs.anisotropy]),
                "pi" => f(std::f32::consts::PI),
                // CommonUniforms' stand-ins outside the draws that set them.
                "entityColor" => Value::f(&[0.0; 4]),
                "blockEntityId" | "currentRenderedItemId" | "entityId" => Value::i(&[-1]),
                "currentDate" => Value::i(&date),
                "currentTime" => Value::i(&time),
                "currentYearTime" => Value::i(&year_time),
                // No Distant Horizons: its planes are zero (DHCompat).
                "dhFarPlane" | "dhNearPlane" => f(0.0),
                "dhRenderDistance" => Value::i(&[0]),
                // renderStage is NONE outside gbuffers draws; blendFunc zero (blending off), as
                // are textureReloadCount and gtextureSize outside them.
                _ => Value::i(&[0]),
            }
        };
        self.values.clear();
        self.values.extend(NAMES.iter().map(|n| value(n)));
    }

    /// `hz_fog_color` and `hz_fog` of the translator's block (the compatibility `gl_Fog`):
    /// Iris's `iris_FogColor`, `iris_FogDensity`, `iris_FogStart` and `iris_FogEnd`.
    pub fn fog(&self) -> [Vec4; 2] {
        let get = |name| match index(name).and_then(|i| self.values.get(i)) {
            Some(Value::F(f)) => *f,
            _ => [0.0; 16],
        };
        let (color, start, end) = (get("fogColor"), get("fogStart")[0], get("fogEnd")[0]);
        let density = get("fogDensity")[0];
        [
            Vec4::new(color[0], color[1], color[2], 1.0),
            Vec4::new(density, start, end, 1.0 / (end - start).max(1e-3)),
        ]
    }
}

impl FrameUniforms {
    /// Evaluates the pack's custom uniforms with this frame's values and puts them after
    /// `NAMES`' values, in `custom.uniforms()` order.
    pub fn eval_custom(&mut self, custom: &mut horizon_shaders::Custom) {
        self.values.truncate(NAMES.len());
        let values = &self.values;
        let builtin = |name: &str| {
            let v = values.get(index(name)?)?;
            let n = components(name);
            Some(match *v {
                Value::F(f) => horizon_shaders::Val::vector(&f.map(f64::from)[..n]),
                Value::I(i) => horizon_shaders::Val::vector(&i.map(f64::from)[..n.min(3)]),
            })
        };
        let dt = match index("frameTime").and_then(|i| values.get(i)) {
            Some(Value::F(f)) => f64::from(f[0]),
            _ => 0.0,
        };
        let out = custom.eval(dt, &builtin);
        self.values
            .extend(out.iter().map(|v| Value::f(&v.v.map(|x| x as f32)[..v.n])));
    }
}

/// How many components the uniform `name` has (16 for a matrix).
fn components(name: &str) -> usize {
    match name {
        "cameraPosition"
        | "previousCameraPosition"
        | "cameraPositionInt"
        | "cameraPositionFract"
        | "previousCameraPositionInt"
        | "previousCameraPositionFract"
        | "eyePosition"
        | "relativeEyePosition"
        | "playerLookVector"
        | "playerBodyVector"
        | "upPosition"
        | "sunPosition"
        | "moonPosition"
        | "shadowLightPosition"
        | "endFlashPosition"
        | "fogColor"
        | "skyColor" => 3,
        "eyeBrightness" | "eyeBrightnessSmooth" | "atlasSize" => 2,
        n if n.starts_with("gbuffer") || n.starts_with("shadow") && n != "shadowAngle" => 16,
        _ => 1,
    }
}

/// The position of `name` in [`NAMES`].
pub fn index(name: &str) -> Option<usize> {
    NAMES.iter().position(|n| *n == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_follow_the_declared_type() {
        let mut out = vec![0u8; 64];
        Value::i(&[7]).write("float", &mut out, 0);
        assert_eq!(f32::from_ne_bytes(out[0..4].try_into().unwrap()), 7.0);
        Value::f(&[1.5, 2.5]).write("ivec2", &mut out, 4);
        assert_eq!(i32::from_ne_bytes(out[8..12].try_into().unwrap()), 2);
        Value::i(&[1]).write("bool", &mut out, 16);
        assert_eq!(i32::from_ne_bytes(out[16..20].try_into().unwrap()), 1);
        Value::f(&[1.0; 16]).write("mat4", &mut out, 60);
        assert_eq!(out[60..64], [0; 4], "a value past the block is dropped");
    }

    #[test]
    fn noon_is_straight_up_and_the_sun_sets_in_the_west() {
        assert!(body(0.0, 0.0).abs_diff_eq(Vec3::new(0.0, 100.0, 0.0), 1e-3));
        assert!(body(90.0, 0.0).abs_diff_eq(Vec3::new(-100.0, 0.0, 0.0), 1e-3));
        // sunPathRotation tilts noon toward -Z and leaves sunset on the horizon.
        assert!(body(0.0, 30.0).abs_diff_eq(Vec3::new(0.0, 86.60254, -50.0), 1e-3));
        assert!(body(90.0, 30.0).abs_diff_eq(Vec3::new(-100.0, 0.0, 0.0), 1e-3));
    }

    #[test]
    fn the_shadow_camera_looks_down_from_the_light_in_steps() {
        let shadow = Shadow::default();
        let mut camera = DVec3::new(1000.3, 70.0, -20.7);
        // Noon: the light is straight up.
        let (view, projection) = shadow_camera(Vec3::Y, camera, &shadow);
        let at = |p: Vec3| view.transform_point3(p);
        // Straight down: a block below the player is farther from the light.
        assert!(at(Vec3::new(0.0, -1.0, 0.0)).z < at(Vec3::ZERO).z);
        // The view's origin is interval / 2 - camera % interval from the player on each axis,
        // the remainder with the camera's sign: up to a step and a half on negative axes.
        let origin = view.inverse().w_axis.truncate();
        assert!(
            origin.abs_diff_eq(Vec3::new(0.7, 1.0, 1.7), 1e-3),
            "{origin}"
        );
        // Moving within a step keeps the world where it was in the map.
        camera.x = 1000.6;
        let (moved, _) = shadow_camera(Vec3::Y, camera, &shadow);
        let world = Vec3::new(5.0, -3.0, 9.0);
        let shift = Vec3::new(0.3, 0.0, 0.0);
        assert!(
            moved
                .transform_point3(world - shift)
                .abs_diff_eq(at(world), 1e-3)
        );
        // shadowDistance blocks reach the map's edge.
        let edge = projection.project_point3(Vec3::new(160.0, 0.0, 0.0));
        assert!((edge.x.abs() - 1.0).abs() < 1e-4, "{edge}");
    }

    /// Iris's matrices at 3000 ticks with `sunPathRotation = 30` and the camera at
    /// (0.5, -58.38, 0.5), read from its uniforms by a probe pack.
    #[test]
    fn the_shadow_camera_matches_iris() {
        let shadow = Shadow {
            sun_path_rotation: 30.0,
            ..Shadow::default()
        };
        let light = Vec3::new(0.56782, 0.71287, -0.41158).normalize();
        let (view, projection) = shadow_camera(light, DVec3::new(0.5, -58.38, 0.5), &shadow);
        let iris_view = Mat4::from_cols_array_2d(&[
            [0.82315, 0.0, 0.56782, 0.0],
            [-0.49175, -0.5, 0.71287, 0.0],
            [0.28391, -0.86603, -0.41158, 0.0],
            [0.12508, 1.12301, -1.06188, 1.0],
        ]);
        assert!(view.abs_diff_eq(iris_view, 2e-4), "{view}");
        assert!(
            (projection.z_axis.z + 0.0078110).abs() < 1e-6,
            "{projection}"
        );
        assert!((projection.w_axis.z + 0.21851).abs() < 1e-4, "{projection}");
        // Elsewhere the origin keeps to the steps: Iris put it at (-0.5, 1.38, 2.5) here.
        let (view, _) = shadow_camera(light, DVec3::new(3.5, -58.38, -1.5), &shadow);
        let origin = view.inverse().w_axis.truncate();
        assert!(
            origin.abs_diff_eq(Vec3::new(-0.5, 1.38, 2.5), 1e-3),
            "{origin}"
        );
    }
}
