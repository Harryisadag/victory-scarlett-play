//! The game layer: Tequila (github.com/recompdev/tequila, GPL-3, VODKA's successor in CNF's larp line; `tequila.exe`)
//! or, in installs from before 0.7.0, VODKA (`vodka.exe`, removed from GitHub in December 2026). Both take
//! `run <game> --execute` and the same `LARP_*` settings, so the rest of this file serves either.
//! Its picture, frame generation and control choices are its own F10 menu's (kept in `settings.ini` beside the
//! saves), so the launcher passes only where things live and which console. Its runtimes (Microsoft's D3D12 Agility
//! SDK, NVIDIA's DLSS and Streamline) come from their makers through VODKA's own `scripts\get-runtimes.ps1`, which
//! checks each file's pinned SHA-256; they are never shipped here.

use crate::config::{self, Config};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;

/// `vodka\tequila.exe` (or an older install's `vodka\vodka.exe`) beside the launcher, or `VSP_VODKA_EXE` (development).
pub fn exe() -> Option<PathBuf> {
    let named = std::env::var_os("VSP_VODKA_EXE").map(PathBuf::from);
    let beside = std::env::current_exe().ok().and_then(|me| me.parent().and_then(|d| engine_in(&d.join("vodka"))));
    named.into_iter().chain(beside).find(|p| p.is_file())
}

/// The engine in a folder: Tequila first, else VODKA.
fn engine_in(dir: &Path) -> Option<PathBuf> {
    ["tequila.exe", "vodka.exe"].iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

/// Tequila (not VODKA): its `prepare-shaders` takes no `--console`.
fn is_tequila(exe: &Path) -> bool {
    exe.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("tequila"))
}

/// The shader cache: each engine translates in its own way, so VR (still VODKA) and Whiskey keep their own beside
/// the main engine's. VR shared the main one while that was VODKA too.
fn cache_dir(exe: &Path, cfg: &Config) -> PathBuf {
    let main = config::vodka_cache_dir();
    if cfg.coop {
        main
    } else if cfg.vr {
        if is_tequila(exe) { main.with_file_name("cache-vr") } else { main }
    } else if cfg.whiskey {
        main.with_file_name("cache-whiskey")
    } else {
        main
    }
}

/// The co-op build (`vodka-coop\vodka.exe` beside the `vodka` folder): VODKA with vyksav/4PlayersCoop's host
/// changes, its ScriptHook VI core and co-op plugin in `vodka-coop\runtime\shvi`. Its own folder keeps VISE's
/// `xinput1_4.dll` out of co-op sessions.
pub fn coop_exe(exe: &Path) -> Option<PathBuf> {
    engine_in(&exe.parent()?.parent()?.join("vodka-coop"))
}

/// Whiskey (`vodka\whiskey.exe`, nerofrizzy/Whiskey: VODKA v0.7.0 plus sunlight-shadow and pipeline fixes) shares the
/// `vodka` folder, so VISE, mods, D3D12, DLSS and saves are the same; its replacement shaders are its own.
pub fn whiskey_exe(exe: &Path) -> Option<PathBuf> {
    Some(exe.parent()?.join("whiskey.exe")).filter(|p| p.is_file())
}

/// VR (`vodka\vodka-vr.exe`, BVRMods/vodka-vr merged with our VODKA) and Khronos' OpenXR loader it needs beside it.
/// The same replacement shaders (its own are in their `vr` subfolder) and the same cache as `vodka.exe`.
pub fn vr_exe(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    Some(dir.join("vodka-vr.exe")).filter(|p| p.is_file() && dir.join("openxr_loader.dll").is_file())
}

/// TrueKeys (github.com/FiveNine/truekeys, GPL-3, built from source): `truekeys\` beside the `vodka` folder.
pub fn truekeys_dir(exe: &Path) -> Option<PathBuf> {
    Some(exe.parent()?.parent()?.join("truekeys")).filter(|d| d.join("truekeys.dll").is_file())
}

/// The story-mode mod menu (ACDevkit/Kerosene on 0x000NULL/vicehook, both MIT, built from source): `story-mods\` beside
/// the `vodka` folder, apart from the online one. VODKA loads ViceHook.dll from it, and that loads Kerosene.asi.
pub fn story_mods_dir(exe: &Path) -> Option<PathBuf> {
    Some(exe.parent()?.parent()?.join("story-mods")).filter(|d| d.join("ViceHook.dll").is_file() && d.join("Kerosene.asi").is_file())
}

/// Offline on plain VODKA only: a server set (even `browse`) is an online session, and the menu is not made for VR or Whiskey.
pub fn story_mods_allowed(cfg: &Config) -> bool {
    !cfg.coop && !cfg.vr && !cfg.whiskey && cfg.sixm_server.trim().is_empty()
}

/// SHA-256 of the unedited `truekeys.ini` earlier releases shipped (0.4.4).
const OLD_TRUEKEYS_INIS: &[&str] = &[
    "400cb7e18cac8d86797aff75f64d0b38d813b620d363a28d7e878cfa68c5af84",
    #[cfg(test)]
    "cba06b5736faf67e54b07b561eae94395e774c517a7d910a54369e1263ccfbd4", // "old"
];

const FFX_LOADER: &str = "amd_fidelityfx_loader_xbox.dll";

/// TrueKeys' installer swaps the game's FidelityFX loader for itself; here that happens in `overlay` instead, which
/// our VODKA loads title DLLs from first (`LARP_TITLE_OVERLAY`), so the game folder is only read. The player's
/// `truekeys.ini` there is kept, unless it is an older release's default the player never edited.
pub fn prepare_truekeys(bundle: &Path, game_dir: &Path, overlay: &Path) -> Result<(), String> {
    let copy = |from: PathBuf, to: &str| std::fs::copy(&from, overlay.join(to)).map(drop).map_err(|e| format!("TrueKeys: {}: {e}", from.display()));
    std::fs::create_dir_all(overlay).map_err(|e| e.to_string())?;
    copy(game_dir.join(FFX_LOADER), "amd_fidelityfx_loader_xbox_original.dll")?;
    copy(bundle.join("truekeys.dll"), FFX_LOADER)?;
    copy(bundle.join("input_icons_truekeys.gfx"), "input_icons_truekeys.gfx")?;
    // (A file that is there but can't be read counts as the player's.)
    if std::fs::read(overlay.join("truekeys.ini")).map_or_else(|e| e.kind() == std::io::ErrorKind::NotFound, |b| OLD_TRUEKEYS_INIS.contains(&Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect::<String>().as_str())) {
        copy(bundle.join("truekeys.ini"), "truekeys.ini")?;
    }
    Ok(())
}

/// The D3D12 Agility SDK VODKA was built against is beside it (without it the game does not start).
pub fn has_d3d12(exe: &Path) -> bool {
    exe.parent().is_some_and(|d| d.join("D3D12").join("D3D12Core.dll").is_file())
}

/// NVIDIA's DLSS and Streamline are beside it (without them: the game's own upscaling, no frame generation).
pub fn has_dlss(exe: &Path) -> bool {
    exe.parent().is_some_and(|d| d.join("dlss").join("nvngx_dlss.dll").is_file() && d.join("streamline").is_dir())
}

/// VODKA's runtime downloader for what this PC needs (D3D12 always; DLSS and Streamline on NVIDIA cards).
pub fn get_runtimes_command(exe: &Path, nvidia: bool) -> Command {
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    // -Command, not -File: under -File "D3D12,DLSS,Streamline" reaches the script as one name and fails its check.
    let quote = |p: &Path| format!("'{}'", p.display().to_string().replace('\'', "''"));
    let line = format!(
        "& {} -Destination {} -Components {}",
        quote(&dir.join("scripts").join("get-runtimes.ps1")),
        quote(&dir),
        if nvidia { "D3D12,DLSS,Streamline" } else { "D3D12" }
    );
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &line]).current_dir(&dir);
    cmd
}

/// `LARP_RESOLUTION` for a monitor of `w` x `h`: VODKA's own sizes only (an unlisted one would be refused).
fn resolution((w, h): (u32, u32)) -> Option<String> {
    const SIZES: [(u32, u32); 11] = [(3840, 2400), (3840, 2160), (3440, 1440), (2560, 1600), (2560, 1440), (1920, 1200), (1920, 1080), (1680, 1050), (1664, 936), (1280, 800), (1280, 720)];
    SIZES.contains(&(w, h)).then(|| format!("{w}x{h}"))
}

/// The `vodka.exe run` command for the game in `cfg`. Any LARP_* the launcher was started with is dropped, so a stray
/// variable cannot change a session; saves go to the launcher's saves folder (shared with the other layers).
pub fn play_command(exe: &Path, cfg: &Config) -> Result<Command, String> {
    command(exe, cfg, false)
}

/// `vodka.exe prepare-shaders` with the very environment a session gets (the shader cache is keyed by it, mods
/// folder included): rebuilds the translations and the pipelines earlier sessions drew ("balanced"), not every one.
pub fn prepare_command(exe: &Path, cfg: &Config) -> Result<Command, String> {
    command(exe, cfg, true)
}

/// Whether this VODKA build's shaders were prepared already (a marker per build, in its cache).
pub fn prepared_marker(exe: &Path, cfg: &Config) -> PathBuf {
    let vr = if !cfg.coop && cfg.vr { vr_exe(exe) } else { None };
    // By content: an update gives every file a new date, also a vodka.exe that did not change.
    let stamp = std::fs::read(vr.as_deref().unwrap_or(exe)).map(|b| Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect::<String>()).unwrap_or_default();
    cache_dir(exe, cfg).join(format!("prepared-{stamp}"))
}

fn command(exe: &Path, cfg: &Config, prepare: bool) -> Result<Command, String> {
    let game_dir = cfg.game_dir.as_ref().ok_or("no game folder")?;
    let dir = exe.parent().ok_or("vodka.exe has no folder")?;
    let vr = !cfg.coop && cfg.vr;
    let whiskey = !cfg.coop && !vr && cfg.whiskey;
    let run = if cfg.coop {
        coop_exe(exe).ok_or("the co-op build (vodka-coop\\tequila.exe) is not in this folder")?
    } else if vr {
        vr_exe(exe).ok_or("VR (vodka\\vodka-vr.exe and openxr_loader.dll) is not in this folder")?
    } else if whiskey {
        whiskey_exe(exe).ok_or("Whiskey (vodka\\whiskey.exe) is not in this folder")?
    } else {
        exe.to_path_buf()
    };
    let mut cmd = Command::new(&run);
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().to_ascii_uppercase().starts_with("LARP_") {
            cmd.env_remove(k);
        }
    }
    if prepare {
        cmd.arg("prepare-shaders").arg(game_dir).args(["--prepare-mode", "balanced"]);
    } else {
        cmd.arg("run").arg(crate::game::game_exe(game_dir)).arg("--execute");
    }
    // (Whiskey, a 0.7.0 fork, and Tequila have no --console for prepare-shaders.)
    if cfg.rt.series_s && !(prepare && (whiskey || is_tequila(&run))) {
        cmd.args(["--console", "series-s"]);
    }
    cmd.env("LARP_DATA_DIR", config::saves_dir()).env("LARP_CACHE_DIR", cache_dir(exe, cfg));
    // The Series X title draws at 4K whatever the monitor: the monitor's own size, where VODKA offers it. Not in VR:
    // the headset shows the picture, and a monitor's size gives it fewer pixels or the wrong shape (vodka-vr 96b62a4).
    if !vr
        && let Some(size) = resolution(crate::hardware::screen())
    {
        cmd.env("LARP_RESOLUTION", size);
    }
    if vr {
        // vodka-vr is VODKA 0.8.1-based: Tequila's shader-replace files do not fit it.
        cmd.env("LARP_VR", "1").env("LARP_SHADER_REPLACE", dir.join("vr-shader-replace"));
    }
    if whiskey {
        cmd.env("LARP_SHADER_REPLACE", dir.join("whiskey-shader-replace"));
    }
    if has_dlss(exe) {
        cmd.env("LARP_DLSS_PATH", dir.join("dlss")).env("LARP_STREAMLINE_DIR", dir.join("streamline"));
    }
    let truekeys = if !cfg.coop && cfg.truekeys {
        let bundle = truekeys_dir(exe).ok_or("TrueKeys (truekeys\\truekeys.dll) is not in this folder")?;
        let overlay = config::home().join("truekeys");
        prepare_truekeys(&bundle, game_dir, &overlay)?;
        // VODKA's own keyboard mode off (TrueKeys drives the game's actions); mouse through the game window, as
        // VODKA's launcher does for TrueKeys. TrueKeys finds its ini in the current folder.
        cmd.env("LARP_TITLE_OVERLAY", &overlay).env("LARP_MNK", "0").env("LARP_MOUSE_RAW_THREAD", "0");
        Some(overlay)
    } else {
        None
    };
    let story = if cfg.story_mods && story_mods_allowed(cfg) {
        Some(story_mods_dir(exe).ok_or("the story mode mod menu (story-mods\\ViceHook.dll and Kerosene.asi) is not in this folder")?)
    } else {
        None
    };
    // Put back before SixM's own park of VISE and parked after it, so each undoes only its own.
    let vise_parked = dir.join("vise-parked-for-story-mods");
    if !cfg.coop && story.is_none() {
        crate::vise::park(dir, &vise_parked, false)?;
    }
    if !cfg.coop
        && crate::sixm::installed()
        && let Some(mods) = crate::sixm::online(dir, !cfg.sixm_server.trim().is_empty())?
    {
        crate::sixm::write_settings(&cfg.sixm_server, &cfg.sixm_name)?;
        // Tequila's trigger rumble hooks the game's script update first, and FasterMP's host then refuses to install
        // (2026-12-31: "the script update ... was not detoured"). Runtime-only: the shader cache is not keyed by it.
        cmd.env("LARP_MODS_DIR", mods).env("SIXM_CLIENT_DLL", crate::sixm::client_dll()).env("LARP_IMPULSE_TRIGGERS", "0");
    }
    if let Some(mods) = &story {
        // Two script hooks at once clash.
        crate::vise::park(dir, &vise_parked, true)?;
        cmd.env("LARP_MODS_DIR", mods);
    }
    if cfg.coop {
        let coop_dir = run.parent().ok_or("no co-op folder")?;
        // The Agility SDK loads from beside the exe only; shaders, DLSS and Streamline are shared with `vodka`.
        let d3d12 = coop_dir.join("D3D12");
        std::fs::create_dir_all(&d3d12).map_err(|e| e.to_string())?;
        for f in std::fs::read_dir(dir.join("D3D12")).map_err(|e| format!("D3D12 runtime: {e}"))?.flatten() {
            std::fs::copy(f.path(), d3d12.join(f.file_name())).map_err(|e| e.to_string())?;
        }
        cmd.env("VICTORY_SCRIPTHOOK", "1")
            .env("VICTORY_SCRIPTHOOK_DIR", coop_dir.join("runtime"))
            .env("LARP_NO_MODS", "1")
            .env("LARP_SHADER_REPLACE", dir.join("shader-replace"))
            .current_dir(coop_dir);
    } else {
        cmd.current_dir(truekeys.as_deref().unwrap_or(dir));
    }
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepare_runs_balanced_with_the_sessions_environment() {
        let cfg = Config { game_dir: Some(PathBuf::from(r"D:\Game")), ..Config::default() };
        let exe = Path::new(r"C:\x\vodka\vodka.exe");
        let (prepare, play) = (prepare_command(exe, &cfg).unwrap(), play_command(exe, &cfg).unwrap());
        let args: Vec<_> = prepare.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["prepare-shaders", r"D:\Game", "--prepare-mode", "balanced"]);
        let mut small = cfg.clone();
        small.rt.series_s = true;
        assert!(prepare_command(exe, &small).unwrap().get_args().any(|a| a == "series-s"), "the console played on");
        let envs = |c: &Command| c.get_envs().map(|(k, v)| (k.to_owned(), v.map(|v| v.to_owned()))).collect::<Vec<_>>();
        assert_eq!(envs(&prepare), envs(&play), "the shader cache is keyed by the environment");
    }

    #[test]
    fn the_monitor_sets_the_resolution() {
        assert_eq!(resolution((1920, 1080)).as_deref(), Some("1920x1080"));
        assert_eq!(resolution((3840, 2160)).as_deref(), Some("3840x2160"));
        assert_eq!(resolution((2560, 1080)), None, "not one of VODKA's");
        assert_eq!(resolution((0, 0)), None);
    }

    #[test]
    fn play_command_drops_stray_larp_variables_and_points_at_our_folders() {
        // SAFETY: tests in this module do not read this variable from other threads.
        unsafe { std::env::set_var("LARP_NO_MODS", "1") };
        let cfg = Config { game_dir: Some(PathBuf::from(r"D:\Game")), ..Config::default() };
        let cmd = play_command(Path::new(r"C:\x\vodka\vodka.exe"), &cfg).unwrap();
        let envs: Vec<_> = cmd.get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.is_some())).collect();
        assert!(envs.contains(&("LARP_NO_MODS".into(), false)), "removed: {envs:?}");
        assert!(envs.contains(&("LARP_DATA_DIR".into(), true)));
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args[0], "run");
        assert_eq!(args.last().unwrap(), "--execute");
    }

    #[test]
    fn coop_runs_the_coop_build_with_scripthook_and_its_own_d3d12() {
        let root = std::env::temp_dir().join(format!("vsp-coop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for f in [r"vodka\vodka.exe", r"vodka\D3D12\D3D12Core.dll", r"vodka-coop\vodka.exe"] {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            std::fs::write(root.join(f), b"x").unwrap();
        }
        let exe = root.join(r"vodka\vodka.exe");
        let cfg = Config { game_dir: Some(PathBuf::from(r"D:\Game")), coop: true, ..Config::default() };
        let cmd = play_command(&exe, &cfg).unwrap();
        assert_eq!(cmd.get_program(), root.join(r"vodka-coop\vodka.exe"));
        let env = |k: &str| cmd.get_envs().find(|(n, _)| *n == k).and_then(|(_, v)| v).map(PathBuf::from);
        assert_eq!(env("VICTORY_SCRIPTHOOK"), Some("1".into()));
        assert_eq!(env("VICTORY_SCRIPTHOOK_DIR"), Some(root.join(r"vodka-coop\runtime")));
        assert_eq!(env("LARP_SHADER_REPLACE"), Some(root.join(r"vodka\shader-replace")));
        assert!(root.join(r"vodka-coop\D3D12\D3D12Core.dll").is_file());
        std::fs::remove_file(root.join(r"vodka-coop\vodka.exe")).unwrap();
        assert!(play_command(&exe, &cfg).is_err(), "co-op on but its build missing");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn story_mods_load_offline_only_and_vise_comes_back() {
        let root = std::env::temp_dir().join(format!("vsp-story-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for f in [r"vodka\vodka.exe", r"vodka\whiskey.exe", r"vodka\vodka-vr.exe", r"vodka\openxr_loader.dll", r"vodka\xinput1_4.dll", r"vodka\D3D12\D3D12Core.dll", r"vodka-coop\vodka.exe", r"story-mods\ViceHook.dll", r"story-mods\Kerosene.asi"] {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            std::fs::write(root.join(f), b"x").unwrap();
        }
        let exe = root.join(r"vodka\vodka.exe");
        let vise = || crate::vise::enabled(&root.join("vodka"));
        let off = Config { game_dir: Some(PathBuf::from(r"D:\Game")), ..Config::default() };
        assert!(!off.story_mods, "off by default");
        let on = Config { story_mods: true, ..off.clone() };
        let mods = |cfg: &Config| play_command(&exe, cfg).unwrap().get_envs().find(|(k, _)| *k == "LARP_MODS_DIR").and_then(|(_, v)| v).map(PathBuf::from);
        let online = Config { sixm_server: "abc.ply.gg:41234".into(), ..on.clone() };
        let others = [
            off,
            online.clone(),
            Config { sixm_server: "browse".into(), ..on.clone() },
            // What Start hosting sets.
            Config { sixm_server: format!("127.0.0.1:{}", crate::host::PORT), ..on.clone() },
            Config { vr: true, ..on.clone() },
            Config { whiskey: true, ..on.clone() },
        ];
        for other in &others {
            assert_eq!(mods(&on), Some(root.join("story-mods")));
            assert!(!vise(), "VISE parked beside ViceHook");
            assert_ne!(mods(other), Some(root.join("story-mods")), "{other:?}");
            assert!(vise(), "VISE back on");
        }
        assert_eq!(mods(&Config { coop: true, ..on.clone() }), None);
        crate::vise::set_enabled(&root.join("vodka"), false).unwrap();
        mods(&on);
        mods(&others[0]);
        assert!(!vise(), "VISE the player turned off stays off");
        std::fs::remove_file(root.join(r"story-mods\ViceHook.dll")).unwrap();
        assert!(play_command(&exe, &on).is_err(), "on but missing");
        assert!(play_command(&exe, &online).is_ok(), "online does not need it");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn truekeys_stands_in_for_the_loader_in_the_overlay_and_keeps_the_players_ini() {
        let root = std::env::temp_dir().join(format!("vsp-truekeys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (bundle, game, overlay) = (root.join("truekeys"), root.join("game"), root.join("overlay"));
        for (d, f, b) in [(&bundle, "truekeys.dll", "tk"), (&bundle, "input_icons_truekeys.gfx", "gfx"), (&bundle, "truekeys.ini", "default"), (&game, FFX_LOADER, "ffx")] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join(f), b).unwrap();
        }
        std::fs::create_dir_all(&overlay).unwrap();
        std::fs::write(overlay.join("truekeys.ini"), "mine").unwrap();
        prepare_truekeys(&bundle, &game, &overlay).unwrap();
        let read = |f: &str| std::fs::read_to_string(overlay.join(f)).unwrap();
        assert_eq!((read(FFX_LOADER), read("amd_fidelityfx_loader_xbox_original.dll"), read("truekeys.ini")), ("tk".into(), "ffx".into(), "mine".into()));
        assert_eq!(std::fs::read_to_string(game.join(FFX_LOADER)).unwrap(), "ffx", "game folder untouched");
        for (before, after) in [(Some("old"), "default"), (Some("old "), "old "), (Some(""), ""), (None, "default")] {
            let ini = overlay.join("truekeys.ini");
            match before {
                Some(text) => std::fs::write(&ini, text).unwrap(),
                None => std::fs::remove_file(&ini).unwrap(),
            }
            prepare_truekeys(&bundle, &game, &overlay).unwrap();
            assert_eq!(read("truekeys.ini"), after, "{before:?}: only an unedited old default is replaced");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn vr_runs_its_own_build_with_vr_on_and_vodkas_cache() {
        let root = std::env::temp_dir().join(format!("vsp-vr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("vodka")).unwrap();
        let exe = root.join(r"vodka\vodka.exe");
        std::fs::write(&exe, b"x").unwrap();
        std::fs::write(root.join(r"vodka\vodka-vr.exe"), b"vr").unwrap();
        let flat = Config { game_dir: Some(PathBuf::from(r"D:\Game")), ..Config::default() };
        let cfg = Config { vr: true, whiskey: true, ..flat.clone() };
        assert!(play_command(&exe, &cfg).is_err(), "no OpenXR loader");
        std::fs::write(root.join(r"vodka\openxr_loader.dll"), b"x").unwrap();
        let cmd = play_command(&exe, &cfg).unwrap();
        assert_eq!(cmd.get_program(), root.join(r"vodka\vodka-vr.exe"), "VR wins over Whiskey");
        let env = |c: &Command, k: &str| c.get_envs().find(|(n, _)| *n == k).and_then(|(_, v)| v).map(PathBuf::from);
        assert_eq!(env(&cmd, "LARP_VR"), Some("1".into()));
        assert_eq!(env(&cmd, "LARP_SHADER_REPLACE"), Some(root.join(r"vodka\vr-shader-replace")));
        assert_eq!(env(&cmd, "LARP_RESOLUTION"), None, "the headset's picture, not the monitor's size");
        assert_eq!(env(&cmd, "LARP_CACHE_DIR"), Some(config::vodka_cache_dir()));
        assert_eq!(env(&play_command(&exe, &flat).unwrap(), "LARP_VR"), None, "never without the choice");
        assert_ne!(prepared_marker(&exe, &cfg), prepared_marker(&exe, &flat), "prepared once for each");
        let before = prepared_marker(&exe, &flat);
        std::fs::File::options().write(true).open(&exe).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
        assert_eq!(prepared_marker(&exe, &flat), before, "an update's new file date is not a new VODKA");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn whiskey_runs_from_the_vodka_folder_with_its_own_shaders_and_cache() {
        let root = std::env::temp_dir().join(format!("vsp-whiskey-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("vodka")).unwrap();
        let exe = root.join(r"vodka\vodka.exe");
        std::fs::write(&exe, b"x").unwrap();
        let cfg = Config { game_dir: Some(PathBuf::from(r"D:\Game")), whiskey: true, ..Config::default() };
        assert!(play_command(&exe, &cfg).is_err(), "Whiskey on but missing");
        std::fs::write(root.join(r"vodka\whiskey.exe"), b"x").unwrap();
        let cmd = play_command(&exe, &cfg).unwrap();
        assert_eq!(cmd.get_program(), root.join(r"vodka\whiskey.exe"));
        let env = |k: &str| cmd.get_envs().find(|(n, _)| *n == k).and_then(|(_, v)| v).map(PathBuf::from);
        assert_eq!(env("LARP_SHADER_REPLACE"), Some(root.join(r"vodka\whiskey-shader-replace")));
        assert_eq!(env("LARP_CACHE_DIR"), Some(config::home().join("cache-whiskey")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tequila_comes_first_prepares_without_a_console_and_vr_keeps_its_own_cache() {
        let root = std::env::temp_dir().join(format!("vsp-tequila-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for f in [r"vodka\vodka.exe", r"vodka\tequila.exe", r"vodka\vodka-vr.exe", r"vodka\openxr_loader.dll", r"vodka-coop\tequila.exe"] {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            std::fs::write(root.join(f), b"x").unwrap();
        }
        let exe = engine_in(&root.join("vodka")).unwrap();
        assert_eq!(exe, root.join(r"vodka\tequila.exe"), "Tequila over a leftover vodka.exe");
        assert_eq!(coop_exe(&exe), Some(root.join(r"vodka-coop\tequila.exe")));
        let mut cfg = Config { game_dir: Some(PathBuf::from(r"D:\Game")), ..Config::default() };
        cfg.rt.series_s = true;
        assert!(!prepare_command(&exe, &cfg).unwrap().get_args().any(|a| a == "--console"), "Tequila's prepare has no --console");
        assert!(play_command(&exe, &cfg).unwrap().get_args().any(|a| a == "series-s"), "but its run does");
        let cache = |c: &Config| play_command(&exe, c).unwrap().get_envs().find(|(k, _)| *k == "LARP_CACHE_DIR").and_then(|(_, v)| v).map(PathBuf::from);
        assert_eq!(cache(&cfg), Some(config::vodka_cache_dir()));
        let vr = Config { vr: true, ..cfg.clone() };
        assert_eq!(cache(&vr), Some(config::vodka_cache_dir().with_file_name("cache-vr")), "VR is VODKA: not Tequila's cache");
        assert!(prepare_command(&exe, &vr).unwrap().get_args().any(|a| a == "series-s"), "VODKA's prepare keeps --console");
        assert!(prepared_marker(&exe, &vr).starts_with(config::vodka_cache_dir().with_file_name("cache-vr")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
