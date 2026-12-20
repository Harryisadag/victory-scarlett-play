//! SixM (github.com/traidy2222/sixm, GPL-3.0-or-later, built from source): online play on VODKA. Its client is a Larp
//! mod: `sixm_host.dll` is the mod API bridge for runners that only `LoadLibrary` their mods folder (VODKA does just
//! that from `LARP_MODS_DIR`), and it starts `sixm\sixm.dll` beside it. In game, F8 opens SixM's server browser and
//! F9 its console. ViceHook and VISE stay out of online sessions: ViceHook hooks the keyboard and pad SixM reads.

use crate::config::{Config, Engine};
use std::path::{Path, PathBuf};

const HOST: &str = "sixm_host.dll";
const CLIENT: &str = "sixm.dll";

/// `sixm\` beside the launcher (release zip), holding the two DLLs built from SixM's source.
fn bundle() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    Some(me.parent()?.join("sixm")).filter(|d| d.join(HOST).is_file() && d.join(CLIENT).is_file())
}

pub fn installed() -> bool {
    bundle().is_some()
}

/// The mods folder online sessions load: only the bridge at the top, the client in `sixm\`.
pub fn online_dir() -> PathBuf {
    crate::config::home().join("sixm-mods")
}

/// SixM's own data folder (fixed by SixM): name, last server, update switch.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("larp").join("mods-data").join("sixm")
}

/// Whether SixM will be in this session: online from here, or put in VODKA's own mods folder by hand.
pub fn loads(cfg: &Config, exe: &Path) -> bool {
    cfg.engine == Engine::Vodka
        && !cfg.coop
        && (installed() && !cfg.sixm_server.trim().is_empty() || exe.parent().is_some_and(|d| d.join("mods").join(HOST).is_file()))
}

/// SixM's own Discord status (its `discord.txt`, read when it starts; on when there is none). `keep`: a choice already
/// there stays.
pub fn set_discord(on: bool, keep: bool) -> std::io::Result<()> {
    set_discord_in(&data_dir(), on, keep)
}

fn set_discord_in(dir: &Path, on: bool, keep: bool) -> std::io::Result<()> {
    let file = dir.join("discord.txt");
    if keep && file.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    std::fs::write(file, if on { "on" } else { "off" })
}

/// Marks VISE as parked by [`online`], so only a park of ours is undone.
fn parked_marker() -> PathBuf {
    online_dir().join("vise-parked")
}

/// `on`: fills [`online_dir`] and parks VISE, returning the folder for `LARP_MODS_DIR`. Off: puts VISE back if we parked it.
pub fn online(vodka_dir: &Path, on: bool) -> Result<Option<PathBuf>, String> {
    let dir = online_dir();
    if !on {
        if parked_marker().is_file() {
            if !crate::vise::enabled(vodka_dir) {
                crate::vise::set_enabled(vodka_dir, true).map_err(|e| format!("turning VISE back on: {e}"))?;
            }
            std::fs::remove_file(parked_marker()).map_err(|e| e.to_string())?;
        }
        return Ok(None);
    }
    let from = bundle().ok_or("online play needs sixm\\sixm_host.dll and sixm\\sixm.dll beside the launcher")?;
    std::fs::create_dir_all(dir.join("sixm")).map_err(|e| e.to_string())?;
    // The old SixM (ViceHook + SixM.asi) must not load beside the new one.
    for old in ["ViceHook.dll", "SixM.asi"] {
        let _ = std::fs::remove_file(dir.join(old));
    }
    std::fs::copy(from.join(HOST), dir.join(HOST)).map_err(|e| format!("SixM host: {e}"))?;
    std::fs::copy(from.join(CLIENT), dir.join("sixm").join(CLIENT)).map_err(|e| format!("SixM: {e}"))?;
    if crate::vise::enabled(vodka_dir) {
        crate::vise::set_enabled(vodka_dir, false).map_err(|e| format!("turning VISE off for online play: {e}"))?;
        std::fs::write(parked_marker(), "").map_err(|e| e.to_string())?;
    }
    Ok(Some(dir))
}

/// The client DLL the bridge must start (absolute, so it never picks another copy).
pub fn client_dll() -> PathBuf {
    online_dir().join("sixm").join(CLIENT)
}

/// SixM's files for this session: our name, the server to join (empty or "browse": none, use F8), and no
/// self-update, so the build stays the one made from source.
pub fn write_settings(server: &str, name: &str) -> Result<(), String> {
    write_settings_in(&data_dir(), server, name)
}

fn write_settings_in(dir: &Path, server: &str, name: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let put = |file: &str, text: &str| std::fs::write(dir.join(file), text).map_err(|e| format!("{file}: {e}"));
    put("no-update.txt", "")?;
    if !name.trim().is_empty() {
        put("name.txt", name.trim())?;
    }
    let server = server.trim();
    if server.is_empty() || server.eq_ignore_ascii_case("browse") {
        return put("no-autojoin.txt", "");
    }
    put("last-server.txt", server)?;
    put("last-server-mode.txt", "free")?;
    match std::fs::remove_file(dir.join("no-autojoin.txt")) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_is_joined_once_in_the_world_and_browse_joins_none() {
        let dir = std::env::temp_dir().join(format!("vsp-sixm-{}", std::process::id()));
        write_settings_in(&dir, " abc.ply.gg:41234 ", "Harry").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("last-server.txt")).unwrap(), "abc.ply.gg:41234");
        assert_eq!(std::fs::read_to_string(dir.join("last-server-mode.txt")).unwrap(), "free");
        assert_eq!(std::fs::read_to_string(dir.join("name.txt")).unwrap(), "Harry");
        assert!(dir.join("no-update.txt").is_file() && !dir.join("no-autojoin.txt").exists());
        write_settings_in(&dir, "browse", "").unwrap();
        assert!(dir.join("no-autojoin.txt").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn discord_is_off_until_chosen_and_a_choice_in_game_stays() {
        let dir = std::env::temp_dir().join(format!("vsp-sixm-discord-{}", std::process::id()));
        let read = || std::fs::read_to_string(dir.join("discord.txt")).unwrap();
        set_discord_in(&dir, false, true).unwrap();
        assert_eq!(read(), "off");
        set_discord_in(&dir, true, true).unwrap();
        assert_eq!(read(), "off", "kept");
        set_discord_in(&dir, true, false).unwrap();
        assert_eq!(read(), "on", "the launcher's setting was changed");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
