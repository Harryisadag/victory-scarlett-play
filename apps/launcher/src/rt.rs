//! The NVIDIA-RT game layer (Kemerd/VIctory-NVIDIA-RT, branch `engine-rt` of this repository): its `victory play`
//! command does what its `PLAY.cmd` does, from the choices in `Config::rt`. NVIDIA's DLSS and frame generation
//! files are NVIDIA's: `victory get-dlss` fetches them from NVIDIA's own GitHub into `%LOCALAPPDATA%\victory`;
//! they are never shipped here.

use crate::config::{self, Config, RtSettings};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The layer's `victory.exe`: `victory-rt\` beside the launcher (release zip), or `VSP_RT_EXE` (development).
pub fn exe() -> Option<PathBuf> {
    let named = std::env::var_os("VSP_RT_EXE").map(PathBuf::from);
    let beside = std::env::current_exe().ok().and_then(|me| me.parent().map(|d| d.join("victory-rt").join("victory.exe")));
    named.into_iter().chain(beside).find(|p| p.is_file())
}

/// `%LOCALAPPDATA%\victory`: where the layer keeps its F1 menu's settings, its logs and NVIDIA's files.
fn victory_home() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("victory")
}

/// NVIDIA's files are there (`victory get-dlss` has run).
pub fn has_dlss() -> bool {
    victory_home().join("nvidia-sdk").join("Streamline").join("bin").join("x64").join("sl.interposer.dll").is_file()
}

/// `victory get-dlss` (about 70 MB from github.com/NVIDIA-RTX/Streamline).
pub fn get_dlss_command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.arg("get-dlss");
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    cmd
}

/// The F1 menu's own copies of what the launcher sets: dropped before a start so the launcher's choices win (every
/// other F1 choice is kept), as `PLAY.cmd` does.
const LAUNCHER_OWNS: &[&str] = &[
    "VICTORY_MENU_RES=",
    "VICTORY_MENU_DLSS=",
    "VICTORY_MENU_FRAMEGEN=",
    "VICTORY_MENU_FPS=",
    "VICTORY_MENU_CONSOLE=",
    "VICTORY_HDR=",
    "VICTORY_DISPLAY_WIDE=",
    "VICTORY_RT_NATIVE=",
    "VICTORY_UI_LETTERBOX=",
    "VICTORY_FULLSCREEN=",
    "VICTORY_REFLEX=",
];

/// `keep_framegen`: the launcher's frame generation is "Off / as F1 saved it", so a choice saved in F1 (with its
/// "save and restart": a run starts with frame generation made ready only when it is on) stays for later starts.
fn drop_menu_overrides(keep_framegen: bool) {
    let file = victory_home().join("victory-settings.txt");
    let Ok(text) = std::fs::read_to_string(&file) else { return };
    let owned = |l: &str| {
        let l = l.trim_start().to_ascii_uppercase();
        LAUNCHER_OWNS.iter().any(|k| l.starts_with(k)) && !(keep_framegen && l.starts_with("VICTORY_MENU_FRAMEGEN="))
    };
    let kept: Vec<&str> = text.lines().filter(|l| !owned(l)).collect();
    if kept.len() != text.lines().count() {
        let _ = std::fs::write(&file, kept.join("\r\n") + "\r\n");
    }
}

/// The fork's "fast" speed (`PLAY.cmd`'s `:fast`): the set that measured fastest.
const FAST: &[(&str, &str)] = &[
    ("VICTORY_PIPELINE_WAIT_ONCE", "1"),
    ("VICTORY_PIPELINE_WAIT_BACKLOG", "64"),
    ("VICTORY_PIPELINE_SLOW_WORKERS", "8"),
    ("VICTORY_TEXTURE_LOOK_ONCE", "1"),
    ("VICTORY_TEXTURE_READ_AHEAD", "1"),
    ("VICTORY_STAGING_NO_ZERO", "1"),
    ("VICTORY_SEND_COPIED_FIND", "1"),
    ("VICTORY_FILES_BUFFERED", "1"),
    ("VICTORY_MEMORY_FRESH", "1"),
    ("VICTORY_MEMORY_ARENAS_AHEAD", "1"),
    ("VICTORY_MEMORY_QUIET", "1"),
    ("VICTORY_MEMORY_LAND_SENT", "1"),
    ("VICTORY_MEMORY_ASK_RUNS", "1"),
    ("VICTORY_MEMORY_LEAN", "1"),
    ("VICTORY_MEMORY_DIRTY", "1"),
    ("VICTORY_MEMORY_BUFFER_FAULTS", "1"),
    ("VICTORY_MEMORY_FAULT_PAGES", "40000"),
    ("VICTORY_REFRESH_PROBE_US", "300"),
    ("VICTORY_DECLARE_ACROSS_LISTS", "1"),
    ("VICTORY_REFRESH_PROBE_TEXTURES", "1"),
    ("VICTORY_REFRESH_SPLIT", "1"),
    ("VICTORY_WAIT_SPLIT", "1"),
    ("VICTORY_DSTORAGE_STATS", "1"),
    ("VICTORY_PIPELINE_PIECES", "1"),
    ("VICTORY_PIPELINE_PIECES_REFUSE_UNTRANSLATED", "1"),
    ("VICTORY_PIPELINE_PIECES_ONLY", "graphics"),
    ("VICTORY_REFRESH_SET", "1"),
    ("VICTORY_TITLE_WRITE_RANGE", "1"),
    ("VICTORY_UNDER_PARTS", "1"),
    // Fills behind a copy at its place done on the card from the copy's source, and the steps in their order: fewer
    // submissions refused and waited for (+3-5 %, 2026-11-28 pl-* runs; the waits are the hitches of busy streets).
    ("VICTORY_PLACED_READS", "1"),
    ("VICTORY_PLACED_ORDER", "1"),
    // Helpers of the submitting thread at its priority (mandy df2b3a476 has it on; ICONIC-GDK-NVIDIA sets it): +2.0 %
    // in three 3-minute pairs on a Ryzen 7 3700X (2026-11-29), and +11 % on a six-core i5 in its source.
    ("VICTORY_HELPER_PRIORITY", "1"),
    // Views of placed textures kept across a thread's recordings (+6.3 % and +5.9 % in two 3-pair tests on a Ryzen 7
    // 3700X, 2026-11-29; engine 0.2.4).
    ("VICTORY_LIST_VIEWS_ACROSS", "1"),
    ("VICTORY_LIST_VIEWS_PLACED", "1"),
    ("VICTORY_SEND_THREAD", "1"),
];

/// `victory play`'s arguments for these choices (`series_s`: the console mode the launcher picked).
/// What in `rt` asks for more video memory than a card with `vram_gb` has (under 10 GB: 8 GB cards and the like).
pub fn too_heavy_for(rt: &RtSettings, vram_gb: f64) -> Vec<&'static str> {
    let mut out = Vec::new();
    if vram_gb <= 0.0 || vram_gb >= 10.0 {
        return out;
    }
    if rt.res == "4k" || rt.res == "wide" {
        out.push("this resolution");
    }
    if !rt.series_s {
        out.push("the Series X profile");
    }
    // Frame generation keeps 1.5-2 GB of the card for itself, even when it is only made ready.
    if rt.framegen != 1 {
        out.push("frame generation");
    }
    if rt.ray_tracing {
        out.push("ray tracing");
    }
    out
}

/// The settings for an 8-10 GB card.
pub fn fit_low_vram(rt: &mut RtSettings) {
    if rt.res == "4k" || rt.res == "wide" {
        rt.res = "1440".into();
    }
    rt.series_s = true;
    rt.framegen = 1;
    // Large textures one level down: frees texture blocks on an 8 GB card (LightYearZh).
    rt.mip_drop = rt.mip_drop.max(1);
    rt.ray_tracing = false;
    if rt.dlss == "quality" || rt.dlss == "dlaa" || rt.dlss == "balanced" {
        rt.dlss = "performance".into();
    }
}

/// List translation threads for this PC: a quarter of its logical processors, 2 to 8.
pub fn thin_threads() -> usize {
    (std::thread::available_parallelism().map_or(8, |n| n.get()) / 4).clamp(2, 8)
}

/// `mouse`: mouse look (the pointer captured in the window, F2 or ~ frees it). `cut_hold`: the title waits at a
/// scene change until the scene has loaded (`VICTORY_CUT_HOLD=wait`, from the Scarlett build).
pub fn args(rt: &RtSettings, series_s: bool, mouse: bool, cut_hold: bool) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let mut set = |k: &str, v: &str| {
        a.push("--set".into());
        a.push(format!("{k}={v}"));
    };
    let (res, wide) = match rt.res.as_str() {
        "1080to1440" | "4k" | "wide" | "1440" => (rt.res.as_str(), None),
        // Kemerd 65e88194: 21:9 is a picture size of its own.
        "3440x1440" => ("ultrawide", None),
        other if other.contains('x') => ("1440", Some(other.to_owned())),
        _ => ("1440", None),
    };
    if let Some(w) = &wide {
        set("VICTORY_DISPLAY_WIDE", w);
    }
    set("VICTORY_HDR", if rt.hdr { "1" } else { "0" });
    if rt.ui_stretch {
        set("VICTORY_UI_LETTERBOX", "0");
    }
    if rt.reflex != "off" {
        set("VICTORY_REFLEX", &rt.reflex);
    }
    set("VICTORY_FULLSCREEN", if rt.windowed { "0" } else { "1" });
    if rt.ray_tracing {
        set("VICTORY_RT_NATIVE", "1");
    } else {
        // Scarlett's light probes (engine-rt 3c15c86b, from Op-lite/victory-scarlett 183ac80f): the probes trace
        // against empty structures instead of keeping stale memory (violet vegetation, wrong indoor light).
        if rt.light != "fill" {
            set("VICTORY_PROBE_RAYS", "1");
        }
        // An empty value turns the layer's fill light off.
        if rt.light == "probes" {
            set("VICTORY_AMBIENT", "");
        }
        // The white specks indoors: the title lights particles and dust from rays of its own, which without the
        // structures find the sky from everywhere. Their light held to 4 times the light around (engine-rt, after
        // KyleS98/VIctory-Neo a6e85c6; ProjectLeonida/mandy dc644c6ee: none left inside Jason's house, nothing else
        // changed). Outdoors the light around is the sky's and it changes nothing (tested 2026-11-28: same fps).
        set("VICTORY_AMBIENT_ALPHA", "4");
    }
    // The title reads the mouse device only while the pointer is captured (superboynick's capture, trustno1
    // 06afe633: off unless asked for); the toggle key is this repository's (engine-rt).
    // Not with mouse-and-keyboard mode, which hides, reads and recentres the pointer itself: both at once
    // cancelled every mouse movement.
    if mouse && !rt.native_mouse {
        set("VICTORY_MOUSE_CAPTURE", "1");
        set("VICTORY_MOUSE_TOGGLE", "1");
    }
    // The game's own keyboard keys in its prompts (engine-rt, from trustno1 fea7bb3c0).
    if rt.keyboard_icons {
        set("VICTORY_PROMPTS", "keys");
    }
    // Mouse and keyboard mode with native mouse aiming (engine-rt, from trustno1 2f0b541b5): bindings.ini in the
    // engine's own folder; controllers are not read while it is on.
    if rt.native_mouse {
        set("VICTORY_MNK", "1");
        // The camera from the mouse: 1:1 through the game's aiming, or as the right stick (works anywhere).
        set("VICTORY_NATIVE_MOUSE", if rt.mouse_1to1 { "1" } else { "0" });
    }
    // The Swave mod menu's command server (engine-rt, from GamingCommunityCC/VIctory-TUFF), and F8 saving
    // where the player stands (test spots).
    if rt.mod_menu {
        set("VICTORY_MOD_MENU", "1");
        set("VICTORY_POS_KEY", "1");
    }
    // The official release's loading fix, always (as PLAY.cmd).
    set("VICTORY_PIPELINE_SAMPLER_TABLE", "1");
    // The title's own watchdog ends the process when its main thread stands 30 s (a cold shader cache's first
    // menu, a long pipeline compile): patched out, only where the bytes of v1.0.2.1 match (engine-rt, from the
    // Scarlett build / megafork 382c129d).
    set("VICTORY_NO_WATCHDOG", "1");
    // The layer's own warm-up restart (trustno1 10862a6d) is the launcher's (jobs::play), which keeps the game it watches.
    set("VICTORY_WARMUP_RESTART", "0");
    // The audio decoding thread first in line (engine-rt): sound broke up in heavy scenes on an 8-core PC.
    set("VICTORY_AUDIO_PRIORITY", "1");
    // List translation on a quarter of the logical cores, 2 to 8 (kyokyotosh/VIctory-6700XT 6a772184: on an 8-core,
    // 16-thread CPU the default 8 threads fought the title's own; 4.6-6.5 -> 12.9-13.3 fps median in a heavy street).
    // Measured here (Ryzen 7 3700X + RTX 5070 Ti, the same free-roam save, 2026-11-27): 3,000-7,000 draws 14.5 ->
    // 18.8 fps median, the frame's preparing 54 -> 31-38 ms, 7,000+ draws unchanged (10.8 / 10.5).
    set("VICTORY_THIN_THREADS", &thin_threads().to_string());
    if rt.scarlett_fixes {
        set("VICTORY_PLANE_NOW", "1");
        set("VICTORY_DSTORAGE_WORKERS", "physical");
    }
    if cut_hold {
        set("VICTORY_CUT_HOLD", "wait");
    }
    if rt.partial_textures {
        set("VICTORY_TEXTURE_PARTS", "1");
    }
    if rt.first_wait_ms > 0 {
        set("VICTORY_PIPELINE_WAIT_FIRST_MS", &rt.first_wait_ms.min(2000).to_string());
    }
    if rt.mip_drop > 0 {
        set("VICTORY_TEXTURE_MIP_DROP", &rt.mip_drop.min(3).to_string());
    }
    if rt.fast {
        for (k, v) in FAST.iter().filter(|(k, _)| rt.pieces || !k.starts_with("VICTORY_PIPELINE_PIECES")) {
            set(k, v);
        }
    }
    if rt.clean_skin {
        set("VICTORY_TEXTURE_NO_WAIT", "0");
    }
    if rt.card_boost {
        for (k, v) in [
            ("VICTORY_CARD_BUFFERS_MIN_KB", "64"),
            ("VICTORY_CARD_BUFFERS_MB", "1536"),
            ("VICTORY_CARD_WINDOWS_MB", "1024"),
            ("VICTORY_WINDOWS_BAR_MB", "4096"),
            ("VICTORY_PIPELINE_WORKERS", "3"),
        ] {
            set(k, v);
        }
    }
    if !rt.motion_blur {
        // The motion blur's first pass, its downsample (CS_MotionBlurDownSample*, four programs), left out: the later
        // passes then find no movement and blur nothing. At 12-17 fps the blur's smears are twice the console's and
        // paste blocks of an older picture on camera turns; leaving out a later pass instead pastes stale tiles.
        // ProjectLeonida/mandy 504ea0e41 (after voidopcode/vilocity a0aa988, GPL-3.0): clean in 670 frames.
        set("VICTORY_SKIP_PIPELINES", "51e19585b4753814,aaabcd7a8ec90db8,9f3ecb8d133084bf,2a00e6082220d9a5");
    }
    if rt.indoor_reflections {
        // Reflections whose rays found nothing held to 0.15 of the light around (engine-rt 8b3e87b5, after kyokyotosh):
        // the frosted, blue-white floors indoors gone in a test from the player's save (1 was too weak).
        set("VICTORY_REFLECT_BOUND", "0.15");
    }
    // On the Series S profile a 1080 scene (DLAA) stops the title at
    // its start (0x80000003 at +0x2219650; KyleS98/VIctory-Neo 2b5601af4 found it, and our users hit it):
    // DLSS Quality there. DLSS off is the game's own 720, which runs.
    let dlss = if series_s && rt.dlss == "dlaa" { "quality".to_owned() } else { rt.dlss.clone() };
    let mut out = vec!["--res".to_owned(), res.to_owned(), "--dlss".to_owned(), dlss, "--fps".to_owned(), rt.fps_cap.clamp(1, 1000).to_string()];
    // Which frame generation (trustno1 29d8dbf7): DLSS's, AMD FSR 3's, or auto (DLSS where the card has it).
    if matches!(rt.fg_type.as_str(), "auto" | "dlss" | "fsr") {
        out.push("--fg-type".into());
        out.push(rt.fg_type.clone());
    }
    if series_s {
        out.push("--series-s".into());
    }
    match rt.framegen {
        0 => {}
        1 => out.push("--no-framegen-ready".into()),
        n => {
            out.push("--framegen".into());
            out.push(n.clamp(2, 6).to_string());
        }
    }
    out.extend(a);
    out
}

/// A `victory play` command for the game in `cfg` (any VICTORY_* the launcher was started with is dropped: the layer
/// sets its own; only the paths are given).
pub fn play_command(exe: &Path, cfg: &Config) -> Result<Command, String> {
    let game_dir = cfg.game_dir.as_ref().ok_or("no game folder")?;
    drop_menu_overrides(cfg.rt.framegen == 0);
    let mut cmd = Command::new(exe);
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("VICTORY_") {
            cmd.env_remove(&k);
        }
    }
    cmd.env("VICTORY_GAME_DIR", game_dir);
    cmd.env("VICTORY_CACHE_DIR", config::rt_cache_dir());
    cmd.env("VICTORY_DATA_DIR", config::saves_dir());
    // Plain log lines: the colour codes it writes otherwise hid the frame-rate lines from the launcher.
    cmd.env("NO_COLOR", "1");
    // AMD's FidelityFX DLLs for FSR 3 frame generation, where the launcher fetched them.
    cmd.env("VICTORY_FIDELITYFX_DIR", crate::fsr::dir());
    cmd.arg("play").arg(crate::game::game_exe(game_dir)).args(args(&cfg.rt, cfg.rt.series_s, cfg.kbm, cfg.rt.cut_hold));
    cmd.args(low_vram_args(crate::hardware::vram_gb(), cfg.rt.mip_drop));
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    Ok(cmd)
}

/// For cards under 10 GB, a safe mode: the layer takes no more than the card's memory less 1.5 GB as its budget
/// (`VICTORY_VRAM_BUDGET_MB`: the texture line, the card copies of title buffers and the targets' reserve are all
/// sized from it), and large textures one level down (unless the player chose a level). On an RTX 3060 Ti the game
/// held 6.4 GB of the card and 11 GB of the PC's memory shared with it (a 16 GB card: 11.2 and 5), the system moved
/// the card's budget dozens of times a second, and the whole PC hung (a player's friend, 2026-11-28).
///
/// Measured with that friend's settings, the budget held to 6,656 MB (2026-11-28): the cap alone, 16.0 fps (none:
/// 15.9) with 6.3 GB of textures on the card (none: 12.2 GB). With textures at 65 % and card buffer copies at 768 MB
/// as well (RAZDA4A XEN's 8 GB Safe Mode), 9.2 fps: new textures waited for room for good, 75,000 waits for new memory
/// (152 s), and copying back went from 6 to 27 ms a frame. So the cap alone.
fn low_vram_args(vram_gb: f64, mip_drop: u32) -> Vec<String> {
    if !(vram_gb > 0.0 && vram_gb < 10.0) {
        return Vec::new();
    }
    let budget_mb = ((vram_gb * 1024.0) as u64).saturating_sub(1536).max(4096);
    let mut out = Vec::new();
    let mut set = |kv: String| {
        out.push("--set".to_owned());
        out.push(kv);
    };
    set(format!("VICTORY_VRAM_BUDGET_MB={budget_mb}"));
    if mip_drop == 0 {
        set("VICTORY_TEXTURE_MIP_DROP=1".into());
    }
    out
}

/// The crash files the layer leaves beside its exe (`crash-<run>.log`, `crash-<run>.dmp`) written after `since`.
pub fn crash_files_since(exe: &Path, since: std::time::SystemTime) -> Vec<PathBuf> {
    let Some(dir) = exe.parent() else { return Vec::new() };
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| { let n = n.to_string_lossy(); (n.starts_with("crash-") || n.contains("-crash-")) && (n.ends_with(".log") || n.ends_with(".dmp")) }))
        .filter(|p| std::fs::metadata(p).and_then(|m| m.modified()).is_ok_and(|t| t >= since))
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_play_cmd() {
        let a = args(&RtSettings::default(), false, true, true);
        assert!(a.contains(&"VICTORY_AUDIO_PRIORITY=1".to_owned()) && a.contains(&"VICTORY_NO_WATCHDOG=1".to_owned()) && a.contains(&"VICTORY_PLANE_NOW=1".to_owned()) && a.contains(&"VICTORY_CUT_HOLD=wait".to_owned()));
        assert!(a.contains(&"VICTORY_MOUSE_CAPTURE=1".to_owned()) && a.contains(&"VICTORY_MOUSE_TOGGLE=1".to_owned()));
        assert_eq!(&a[..6], ["--res", "1440", "--dlss", "quality", "--fps", "1000"]);
        assert!(a.contains(&"VICTORY_REFLEX=boost".to_owned()));
        assert!(a.contains(&"VICTORY_FULLSCREEN=0".to_owned()));
        assert!(a.contains(&"VICTORY_SEND_THREAD=1".to_owned()) && a.contains(&"VICTORY_PIPELINE_PIECES=1".to_owned()));
        let no_pieces = args(&RtSettings { pieces: false, ..Default::default() }, false, false, false);
        assert!(no_pieces.contains(&"VICTORY_SEND_THREAD=1".to_owned()) && !no_pieces.iter().any(|x| x.starts_with("VICTORY_PIPELINE_PIECES")));
        assert!(!a.iter().any(|x| x == "--framegen" || x == "--no-framegen-ready" || x == "--series-s"));
        assert!(a.contains(&"VICTORY_PROBE_RAYS=1".to_owned()) && !a.iter().any(|x| x.starts_with("VICTORY_AMBIENT=")));
        assert!(a.contains(&"VICTORY_AMBIENT_ALPHA=4".to_owned()));
        let fill = args(&RtSettings { light: "fill".into(), ..Default::default() }, false, false, false);
        assert!(!fill.iter().any(|x| x.starts_with("VICTORY_PROBE_RAYS")));
        let probes = args(&RtSettings { light: "probes".into(), ..Default::default() }, false, false, false);
        assert!(probes.contains(&"VICTORY_AMBIENT=".to_owned()));
    }

    #[test]
    fn an_8_gb_card_at_4k_with_frame_generation_is_told_and_fixed() {
        let mut rt = RtSettings { res: "4k".into(), framegen: 2, ..Default::default() };
        assert_eq!(too_heavy_for(&rt, 7.8), ["this resolution", "the Series X profile", "frame generation"]);
        assert!(too_heavy_for(&rt, 16.0).is_empty());
        fit_low_vram(&mut rt);
        assert!(too_heavy_for(&rt, 7.8).is_empty());
        assert_eq!((rt.res.as_str(), rt.dlss.as_str(), rt.framegen, rt.series_s, rt.mip_drop), ("1440", "performance", 1, true, 1));
        assert!(args(&rt, true, false, false).contains(&"VICTORY_TEXTURE_MIP_DROP=1".to_owned()));
    }

    #[test]
    fn only_small_cards_get_a_lower_texture_line() {
        let a = super::low_vram_args(8.0, 0);
        assert!(a.iter().any(|x| x == "VICTORY_VRAM_BUDGET_MB=6656") && a.iter().any(|x| x == "VICTORY_TEXTURE_MIP_DROP=1"));
        assert!(!a.iter().any(|x| x.starts_with("VICTORY_TEXTURE_ROOM_PERCENT") || x.starts_with("VICTORY_CARD_BUFFERS_MB")));
        assert!(!super::low_vram_args(8.0, 2).iter().any(|x| x.starts_with("VICTORY_TEXTURE_MIP_DROP")));
        assert!(super::low_vram_args(16.0, 0).is_empty() && super::low_vram_args(0.0, 0).is_empty());
    }

    #[test]
    fn ultrawide_and_framegen() {
        let rt = RtSettings { res: "3440x1440".into(), framegen: 4, reflex: "off".into(), fast: false, ..Default::default() };
        let a = args(&RtSettings { scarlett_fixes: false, ..rt }, true, false, false);
        assert!(!a.iter().any(|x| x.starts_with("VICTORY_PLANE_NOW") || x.starts_with("VICTORY_CUT_HOLD")));
        assert!(!a.iter().any(|x| x.starts_with("VICTORY_MOUSE")));
        assert_eq!(&a[..2], ["--res", "ultrawide"]);
        assert!(a.windows(2).any(|w| w == ["--framegen", "4"]));
        assert!(a.contains(&"--series-s".to_owned()));
        assert!(!a.iter().any(|x| x.starts_with("VICTORY_REFLEX") || x.starts_with("VICTORY_SEND_THREAD")));
    }
}
