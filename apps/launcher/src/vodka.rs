//! The VODKA game layer (github.com/skuza-oss/vodka, GPL-3, a fork of CNF's larp): `vodka.exe run <game> --execute`.
//! Its picture, frame generation and control choices are its own F10 menu's (kept in `settings.ini` beside the
//! saves), so the launcher passes only where things live and which console. Its runtimes (Microsoft's D3D12 Agility
//! SDK, NVIDIA's DLSS and Streamline) come from their makers through VODKA's own `scripts\get-runtimes.ps1`, which
//! checks each file's pinned SHA-256; they are never shipped here.

use crate::config::{self, Config};
use std::path::{Path, PathBuf};
use std::process::Command;

/// `vodka\vodka.exe` beside the launcher (release zip), or `VSP_VODKA_EXE` (development).
pub fn exe() -> Option<PathBuf> {
    let named = std::env::var_os("VSP_VODKA_EXE").map(PathBuf::from);
    let beside = std::env::current_exe().ok().and_then(|me| me.parent().map(|d| d.join("vodka").join("vodka.exe")));
    named.into_iter().chain(beside).find(|p| p.is_file())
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
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(dir.join("scripts").join("get-runtimes.ps1"))
        .arg("-Destination")
        .arg(&dir)
        .arg("-Components")
        .arg(if nvidia { "D3D12,DLSS,Streamline" } else { "D3D12" })
        .current_dir(&dir);
    cmd
}

/// The `vodka.exe run` command for the game in `cfg`. Any LARP_* the launcher was started with is dropped, so a stray
/// variable cannot change a session; saves go to the launcher's saves folder (shared with the other layers).
pub fn play_command(exe: &Path, cfg: &Config) -> Result<Command, String> {
    let game_dir = cfg.game_dir.as_ref().ok_or("no game folder")?;
    let dir = exe.parent().ok_or("vodka.exe has no folder")?;
    let mut cmd = Command::new(exe);
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().to_ascii_uppercase().starts_with("LARP_") {
            cmd.env_remove(k);
        }
    }
    cmd.arg("run").arg(crate::game::game_exe(game_dir)).arg("--execute");
    if cfg.rt.series_s {
        cmd.args(["--console", "series-s"]);
    }
    cmd.env("LARP_DATA_DIR", config::saves_dir()).env("LARP_CACHE_DIR", config::vodka_cache_dir());
    if has_dlss(exe) {
        cmd.env("LARP_DLSS_PATH", dir.join("dlss")).env("LARP_STREAMLINE_DIR", dir.join("streamline"));
    }
    cmd.current_dir(dir);
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
