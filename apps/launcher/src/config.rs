//! The launcher's settings, kept in `%LOCALAPPDATA%\victory-scarlett-play\launcher.json`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lighting {
    /// Ray tracing off, no stand-in light: fastest, dark shadows.
    Fast,
    /// Ray tracing off, a stand-in fill light in the shadows (`VICTORY_AMBIENT`).
    Balanced,
    /// The title's own ray tracing (`VICTORY_BVH_BUILDER=1`): right, much slower.
    RayTraced,
}

/// Which game layer runs the title.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Engine {
    /// The Scarlett build (`victory\victory.exe`): the launcher's own settings, setup and recording.
    Scarlett,
    /// Kemerd/VIctory-NVIDIA-RT (`victory-rt\victory.exe`, its `play` command): DLSS, frame generation, Reflex,
    /// HDR10, ultrawide; its own F1 menu in the game.
    NvidiaRt,
    /// The larp-line layer in `vodka\`: recompdev/tequila (`tequila.exe`, GPL-3) since 0.7.0, skuza-oss/vodka before
    /// (gone from GitHub 2026-12-22; the name stays so saved settings keep their choice). Its own F10 menu (DLSS,
    /// frame generation, controls), mods through VISE.
    Vodka,
}

/// What `victory play` of the NVIDIA-RT layer is started with (its `PLAY.cmd`'s ten choices).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RtSettings {
    /// `1440`, `1080to1440`, `4k`, `wide` (5120x1440), or `3440x1440` (21:9, `--res ultrawide`).
    pub res: String,
    pub windowed: bool,
    /// `off`, `dlaa`, `quality`, `balanced`, `performance`.
    pub dlss: String,
    /// 0: ready, switched on in F1; 1: not loaded; 2..=6: on from the start, that many frames shown per rendered one.
    pub framegen: u32,
    /// `boost`, `on`, `off`.
    pub reflex: String,
    pub hdr: bool,
    /// Frames a second at most; 1000: no cap.
    pub fps_cap: u32,
    /// Interface stretched on ultrawide screens instead of kept 16:9 in the middle.
    pub ui_stretch: bool,
    /// The fork's measured fast switches (its "fast" speed); off: the official release's settings.
    pub fast: bool,
    /// The title's own ray tracing on the RTX cores (`VICTORY_RT_NATIVE`, experimental, 5-8 fps).
    pub ray_tracing: bool,
    /// The Series S profile (1280x720 inside: faster, much softer); the layer's author: Series X is the one to use.
    pub series_s: bool,
    /// Light with ray tracing off: `both` (Scarlett's probes, `VICTORY_PROBE_RAYS`, plus the layer's fill light),
    /// `probes` (Scarlett's: probes only, fill light off), `fill` (the layer's own: fill light only).
    pub light: String,
    /// Fixes ported from the Scarlett build (engine-rt): depth planes given their twin before use
    /// (`VICTORY_PLANE_NOW`), storage workers per physical core (`VICTORY_DSTORAGE_WORKERS=physical`).
    pub scarlett_fixes: bool,
    /// The title waits at a scene change until the scene has loaded (`VICTORY_CUT_HOLD=wait`). Off by default: in
    /// the open world (Vice) the streaming bursts it watches come every few seconds, and one session waited 142
    /// times, 48 s in all, ten of them the full 3 s (2026-11-27).
    pub cut_hold: bool,
    /// Which frame generation: `auto` (DLSS where the card has it, else AMD FSR 3), `dlss`, `fsr`.
    pub fg_type: String,
    /// Fixes taken from other forks, newest and not yet measured here (engine-rt): the partial texture refresh
    /// (Ahmedx360, `VICTORY_TEXTURE_PARTS`).
    pub partial_textures: bool,
    /// A pipeline's first draw waits up to this long for it instead of being dropped (`VICTORY_PIPELINE_WAIT_FIRST_MS`,
    /// inkVI via gurvancampion): fewer missing objects on a fresh cache, more stutter. 0: off.
    pub first_wait_ms: u32,
    /// Textures are refreshed only once title memory holds still (`VICTORY_TEXTURE_NO_WAIT=0`): victory-sley-fork
    /// measured no more pixelated, noisy skin on characters. Off: the layer's own (=1).
    pub clean_skin: bool,
    /// Indoor floors' reflections held to the room's light, not the sky (`VICTORY_REFLECT_BOUND=0.15`): the
    /// frosted floors indoors. Off: outdoors it may dull cars' and windows' reflections (not tried yet).
    pub indoor_reflections: bool,
    /// The title's own motion blur (off by default): it blurs by one frame's movement, so at these frame rates its
    /// smears are twice the console's and break into blocks on camera turns (ProjectLeonida/mandy 504ea0e41).
    pub motion_blur: bool,
    /// The shader generation the last "build all shaders first" was done for (`crate::SHADER_GEN`): a launcher whose
    /// engine translates shaders differently ticks that box once by itself.
    pub shader_gen: u32,
    /// The game's own keyboard keys in its button prompts in place of Xbox buttons (`VICTORY_PROMPTS=keys`; trustno1
    /// fea7bb3c0). Off by default.
    pub keyboard_icons: bool,
    /// Mouse and keyboard mode with native mouse aiming (`VICTORY_MNK=1`; trustno1 after ItsMK1/VIctory-MnK-patches):
    /// keys and sensitivity in bindings.ini; controllers are not read while it is on. Off by default.
    pub native_mouse: bool,
    /// The Swave mod menu (GamingCommunityCC/VIctory-TUFF, GPL): `VICTORY_MOD_MENU=1` and its overlay
    /// (SwaveModMenu.exe beside the engine, Insert opens it); F8 saves the player's position for test spots
    /// (`VICTORY_POS_KEY=1`). Off by default.
    #[serde(default)]
    pub mod_menu: bool,
    /// With keyboard and mouse: the mouse turns the camera 1:1 through the game's own aiming
    /// (`VICTORY_NATIVE_MOUSE` on); off, through the right stick (always works). Off by default.
    #[serde(default)]
    pub mouse_1to1: bool,
    /// Vice-Tay's memory settings for 16 GB cards (TaynanGT/Vice-Tay scripts/play.ps1, `Get-AutoNvidiaSettings`): the
    /// title's small buffers and read windows in the card's memory, 4 GB of them through Resizable BAR, 3 pipeline
    /// workers. Measured there on an 8-core PC with an RTX 5080: 16 -> 27 fps in one scene. Off: not measured here.
    pub card_boost: bool,
    /// Large textures start this many levels down (`VICTORY_TEXTURE_MIP_DROP`, LightYearZh; 0..=3): for 8 GB cards.
    pub mip_drop: u32,
    /// Kemerd's pipelines made from the title's loose pieces (`VICTORY_PIPELINE_PIECES`, part of the fast set): more
    /// draws happen, but some vertex inputs are guessed; suspected of the meshes seen distorted in the plane
    /// (2026-11-27). Only with `fast`.
    pub pieces: bool,
}

impl Default for RtSettings {
    fn default() -> Self {
        Self {
            res: "1440".into(),
            // In a window by default: borderless fullscreen covered the whole screen (player's report, 2026-11-27).
            windowed: true,
            dlss: "quality".into(),
            framegen: 0,
            reflex: "boost".into(),
            hdr: false,
            fps_cap: 1000,
            ui_stretch: false,
            fast: true,
            ray_tracing: false,
            series_s: false,
            light: "both".into(),
            scarlett_fixes: true,
            cut_hold: false,
            fg_type: "auto".into(),
            partial_textures: false,
            first_wait_ms: 0,
            clean_skin: false,
            indoor_reflections: false,
            motion_blur: false,
            shader_gen: 0,
            keyboard_icons: false,
            native_mouse: false,
            mod_menu: false,
            mouse_1to1: false,
            card_boost: false,
            mip_drop: 0,
            pieces: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The folder holding `game_scarlett_master.exe`.
    pub game_dir: Option<PathBuf>,
    pub engine: Engine,
    pub rt: RtSettings,
    /// The launcher's window is minimised while the game runs and comes back when it ends.
    pub minimize_while_playing: bool,
    /// A preset name from `presets::ALL`, or `None` for the one picked from the hardware.
    pub preset: Option<String>,
    pub lighting: Lighting,
    /// `Some("series-x")` / `Some("series-s")`: the console the game is told it runs on; `None`: the preset's.
    /// Series S renders at a lower resolution with smaller memory budgets (helps the graphics card, not the CPU).
    pub console: Option<String>,
    /// The title's internal render scale: 1.0 (full), 0.75 or 0.5 (`VICTORY_RENDER_SCALE`; less work for the graphics
    /// card, softer picture).
    pub render_scale: f32,
    /// Scarlett's memory hooks (faster; a few small textures can show old contents for a moment).
    pub hooks: bool,
    /// Experimental: keep the last picture at a scene change while streaming catches up (`VICTORY_CUT_HOLD=1`).
    pub cut_hold: bool,
    /// Mouse and keyboard in a GTA V PC layout (`VICTORY_KBM_GTA=1`; F2 or ~ locks the mouse for looking).
    pub kbm: bool,
    pub mouse_sensitivity: f32,
    pub mouse_invert_y: bool,
    /// `None`: not answered yet - reports are on by default (the first-start notice says so); `Some(false)`: off.
    pub reports: Option<bool>,
    pub report_screenshots: bool,
    /// Random id of this install (no personal data): lets reports from one PC be told apart.
    pub install_id: String,
    /// The `victory.exe` build and game folder the first-run setup was done for.
    pub setup_done_for: Option<String>,
    pub check_updates: bool,
    /// The player's Discord shows the mode being played and for how long (`crate::discord`). Off by default.
    pub discord: bool,
    /// Every save is zipped into `save-backups` before each Play (the newest 10 kept).
    pub backup_saves: bool,
    /// VODKA only: 2-4 player local co-op (vyksav/4PlayersCoop, ported) from `vodka-coop\vodka.exe`; no VISE then.
    pub coop: bool,
    /// VODKA only: play with `vodka\whiskey.exe` (nerofrizzy/Whiskey, GPL-3, a VODKA fork) instead of `vodka.exe`.
    pub whiskey: bool,
    /// VODKA only: play in a PC VR headset with `vodka\vodka-vr.exe` (BVRMods/vodka-vr merged with our VODKA).
    pub vr: bool,
    /// VODKA only: FiveNine/truekeys keyboard and mouse (VODKA's own mode off), loaded from `%home%\truekeys`.
    pub truekeys: bool,
    /// VODKA only: the Kerosene story-mode menu on ViceHook, from `story-mods\`. Never online, hosting, co-op, VR or Whiskey.
    pub story_mods: bool,
    /// SixM online free-roam: `host:port` to join (empty: offline), the name shown to others, the server's password.
    pub sixm_server: String,
    pub sixm_name: String,
    pub sixm_password: String,
    /// How friends reach a server hosted here.
    pub host_via: crate::host::Via,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            game_dir: None,
            // VODKA first (about 2x NVIDIA-RT on the player's RTX 5070 Ti, 2026-12-12; falls back when not there); NVIDIA-RT ran 1.5-2x Scarlett's frame rate at the same draws
            // (2026-11-27). An AMD card is given Scarlett on a first start (main.rs).
            engine: Engine::Vodka,
            rt: RtSettings::default(),
            minimize_while_playing: true,
            preset: None,
            lighting: Lighting::Fast,
            console: None,
            render_scale: 1.0,
            hooks: true,
            cut_hold: true,
            kbm: true,
            mouse_sensitivity: 1.0,
            mouse_invert_y: false,
            reports: None,
            report_screenshots: true,
            install_id: new_id(),
            setup_done_for: None,
            check_updates: true,
            discord: false,
            backup_saves: true,
            coop: false,
            whiskey: false,
            vr: false,
            truekeys: false,
            story_mods: false,
            sixm_server: String::new(),
            sixm_name: String::new(),
            sixm_password: String::new(),
            host_via: crate::host::Via::Playit,
        }
    }
}

/// `%LOCALAPPDATA%\victory`: the NVIDIA-RT engine's own folder (its F1 settings, `bindings.ini`).
pub fn engine_home() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("victory")
}

/// `%LOCALAPPDATA%\victory-scarlett-play`: settings, caches, saves, logs.
pub fn home() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("victory-scarlett-play")
}

pub fn cache_dir() -> PathBuf {
    home().join("cache")
}

/// The NVIDIA-RT layer's caches: its translator differs from Scarlett's, so they are kept apart.
pub fn rt_cache_dir() -> PathBuf {
    home().join("cache-rt")
}

/// VODKA's caches (its translated shaders and pipelines; about 2.5 GB after the first start).
pub fn vodka_cache_dir() -> PathBuf {
    home().join("cache-vodka")
}

/// Saves are the title's own and shared by every layer.
pub fn saves_dir() -> PathBuf {
    home().join("saves")
}

pub fn logs_dir() -> PathBuf {
    home().join("logs")
}

fn file() -> PathBuf {
    home().join("launcher.json")
}

impl Config {
    pub fn load() -> Self {
        let c: Config = std::fs::read_to_string(file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        if c.install_id.len() < 16 {
            let c = Config { install_id: new_id(), ..c };
            c.save();
            return c;
        }
        c
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(home());
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let tmp = file().with_extension("json.tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, file());
            }
        }
    }
}

/// 128 random bits as hex, from the OS's random source (through the std hasher's random keys and the clock).
fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for i in 0..2u64 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(i);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}
