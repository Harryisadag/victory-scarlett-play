//! SixM (github.com/rodyherrera/SixM, Apache-2.0): free-roam online play on VODKA. Its `SixM.asi` is a ViceHook
//! plugin, so it runs under VISE from `vodka\plugins` (VISE's ViceHook.dll exports every function it imports). The
//! plugin joins the server named in `plugins\SixM\connect.json`, which the launcher writes before Play. Server mod
//! downloads (SixM's own launcher feature) are left out: only the plugin built from source runs.

use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const PLUGIN: &str = "SixM.asi";
const MASTER: &str = "https://sixm.server.rodyherrera.com/listings";

/// `sixm\SixM.asi` beside the launcher (release zip), built from SixM's source.
pub fn bundled() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    Some(me.parent()?.join("sixm").join(PLUGIN)).filter(|p| p.is_file())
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
    let dir = vodka_dir.join("plugins").join("SixM");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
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
