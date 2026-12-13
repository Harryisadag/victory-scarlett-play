//! SixM (github.com/rodyherrera/SixM, Apache-2.0): free-roam online play on VODKA. Its `SixM.asi` is a ViceHook
//! plugin, so it runs under VISE from `vodka\plugins` (VISE's ViceHook.dll exports every function it imports). The
//! plugin joins the server named in `plugins\SixM\connect.json`, which the launcher writes before Play. Server mod
//! downloads (SixM's own launcher feature) are left out: only the plugin built from source runs.
//!
//! Online sessions run SixM under ViceHook itself (github.com/0x000NULL/vicehook, MIT, built from source), not VISE:
//! VISE's ViceHook `spawnPed` only queues a ped and hands back no handle, so SixM could not show other players.
//! [`online`] puts ViceHook.dll and SixM.asi in their own mods folder (`LARP_MODS_DIR`) and parks VISE for the session.

use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const PLUGIN: &str = "SixM.asi";
const MASTER: &str = "https://sixm.server.rodyherrera.com/listings";

/// `sixm\SixM.asi` beside the launcher (release zip), built from SixM's source.
pub fn bundled() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    Some(me.parent()?.join("sixm").join(PLUGIN)).filter(|p| p.is_file())
}

/// `sixm\vicehook\ViceHook.dll` beside the launcher.
fn vicehook() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    Some(me.parent()?.join("sixm").join("vicehook").join("ViceHook.dll")).filter(|p| p.is_file())
}

/// The mods folder online sessions load (ViceHook.dll, SixM.asi, and SixM's files in `SixM\`).
pub fn online_dir() -> PathBuf {
    crate::config::home().join("sixm-mods")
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
    let hook = vicehook().ok_or("online play needs sixm\\vicehook\\ViceHook.dll beside the launcher")?;
    // The launcher's own copy first: an update replaces it, while `plugins\\` keeps whatever was installed first.
    let plugin = bundled()
        .into_iter()
        .chain([vodka_dir.join("plugins").join(PLUGIN), vodka_dir.join("plugins").join(".disabled").join(PLUGIN)])
        .find(|p| p.is_file())
        .ok_or("SixM.asi is not installed")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::copy(&hook, dir.join("ViceHook.dll")).map_err(|e| format!("ViceHook: {e}"))?;
    std::fs::copy(&plugin, dir.join(PLUGIN)).map_err(|e| format!("SixM: {e}"))?;
    if crate::vise::enabled(vodka_dir) {
        crate::vise::set_enabled(vodka_dir, false).map_err(|e| format!("turning VISE off for online play: {e}"))?;
        std::fs::write(parked_marker(), "").map_err(|e| e.to_string())?;
    }
    Ok(Some(dir))
}

/// In VODKA's plugins folder (on or parked by VISE's plugin switches).
pub fn installed(vodka_dir: &Path) -> bool {
    crate::vise::plugins(vodka_dir).iter().any(|(n, _)| n.eq_ignore_ascii_case(PLUGIN))
}

pub fn install(vodka_dir: &Path, from: &Path) -> Result<(), String> {
    let plugins = vodka_dir.join("plugins");
    std::fs::create_dir_all(&plugins).map_err(|e| e.to_string())?;
    std::fs::copy(from, plugins.join(PLUGIN)).map(|_| ()).map_err(|e| format!("SixM: {e}"))
}

#[derive(Clone, Debug, Deserialize)]
pub struct Server {
    pub address: String,
    pub name: String,
    #[serde(default)]
    pub players: u32,
    #[serde(default)]
    pub max: u32,
    #[serde(default)]
    pub locked: bool,
}

/// The public servers SixM's master list knows.
pub fn listings() -> Result<Vec<Server>, String> {
    #[derive(Deserialize)]
    struct List {
        data: Vec<Server>,
    }
    let mut resp = crate::update::agent().get(MASTER).call().map_err(|e| e.to_string())?;
    let list: List = resp.body_mut().read_json().map_err(|e| e.to_string())?;
    Ok(list.data)
}

/// Writes the plugin's `connect.json` (`server` empty: stay offline). Replaced whole, so the plugin never reads half.
pub fn write_connect(vodka_dir: &Path, server: &str, name: &str, password: &str) -> Result<(), String> {
    write_connect_in(&vodka_dir.join("plugins").join("SixM"), server, name, password)?;
    // The online folder's copy only when it exists: the plugin there reads it live as well.
    let online = online_dir().join("SixM");
    if online_dir().is_dir() {
        write_connect_in(&online, server, name, password)?;
    }
    Ok(())
}

fn write_connect_in(dir: &Path, server: &str, name: &str, password: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let some = |s: &str| (!s.trim().is_empty()).then(|| s.trim().to_owned());
    let json = serde_json::json!({
        "server": some(server),
        "name": name.trim(),
        "password": some(password),
        "nametags": true,
    });
    let tmp = dir.join("connect.json.tmp");
    std::fs::write(&tmp, json.to_string()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dir.join("connect.json")).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_json_has_the_fields_the_plugin_reads() {
        let d = std::env::temp_dir().join(format!("vsp-sixm-{}", std::process::id()));
        write_connect(&d, " friend.example:7788 ", "Player", "").unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(d.join(r"plugins\SixM\connect.json")).unwrap()).unwrap();
        assert_eq!(v["server"], "friend.example:7788");
        assert_eq!(v["name"], "Player");
        assert!(v["password"].is_null());
        write_connect(&d, "", "Player", "").unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(d.join(r"plugins\SixM\connect.json")).unwrap()).unwrap();
        assert!(v["server"].is_null(), "offline");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn master_list_parses() {
        let s: Server = serde_json::from_str(r#"{"address":"a:7788","name":"n","desc":"","players":1,"max":2000,"version":"0.8.1","locked":false,"seenAt":"x"}"#).unwrap();
        assert_eq!((s.address.as_str(), s.players, s.max), ("a:7788", 1, 2000));
    }
}
