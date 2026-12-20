//! Hosting a SixM server from this PC, so friends can join with one address and nothing else to install.
//! The server is SixM's own (`sixm\sixm-server.exe`, GPL-3.0, built from source), with our races and deathmatch as
//! its resources (`sixm\resources\`), private (not on SixM's public list). Friends reach it one of two ways:
//! - playit.gg (github.com/playit-cloud/playit-agent, BSD-2): `sixm\playitd.exe` relays a public UDP address to
//!   the server. The first time, the host approves this PC once in the browser (playit's claim flow, its own API).
//! - Tailscale: everyone is on the host's tailnet already; the address is the host's Tailscale IP.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use std::os::windows::process::CommandExt;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const PORT: u16 = 30120;
const PLAYIT_API: &str = "https://api.playit.gg";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Via {
    Playit,
    Tailscale,
}

/// What the host screen shows while hosting.
#[derive(Clone, Default)]
pub struct State {
    pub step: String,
    /// The address friends paste into their Server box.
    pub address: Option<String>,
    pub error: Option<String>,
}

/// The running server (and relay). Dropping it stops them.
pub struct Hosting {
    children: Arc<Mutex<Vec<Child>>>,
    pub state: Arc<Mutex<State>>,
}

impl Drop for Hosting {
    fn drop(&mut self) {
        for c in self.children.lock().unwrap().iter_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn beside(rel: &str) -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    Some(me.parent()?.join(rel)).filter(|p| p.exists())
}

pub fn server_exe() -> Option<PathBuf> {
    beside(r"sixm\sixm-server.exe")
}

/// Our resources (races, deathmatch, commands), copied over the server's own each start.
fn our_resources() -> Option<PathBuf> {
    beside(r"sixm\resources")
}

pub fn playitd() -> Option<PathBuf> {
    beside(r"sixm\playitd.exe")
}

fn tailscale_exe() -> Option<PathBuf> {
    let pf = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_else(|| r"C:\Program Files".into());
    Some(pf.join(r"Tailscale\tailscale.exe")).filter(|p| p.is_file())
}

pub fn has_tailscale() -> bool {
    tailscale_exe().is_some()
}

/// This PC's Tailscale IPv4 address (Tailscale running and signed in).
pub fn tailscale_ip() -> Result<String, String> {
    let exe = tailscale_exe().ok_or("Tailscale is not installed")?;
    let out = Command::new(exe).args(["ip", "-4"]).creation_flags(CREATE_NO_WINDOW).output().map_err(|e| e.to_string())?;
    let ip = String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or_default().trim().to_owned();
    if !out.status.success() || ip.is_empty() {
        return Err("Tailscale is not connected: open it and sign in".into());
    }
    Ok(ip)
}

/// `server.toml` as `sixm-server init` writes it, made private (anyone with the address, not listed, no UPnP: friends
/// come in through playit or Tailscale) and named.
fn private_toml(toml: &str, name: &str) -> String {
    let name = if name.trim().is_empty() { "FasterMP server".to_owned() } else { name.trim().replace(['"', '\\'], "") };
    toml.lines()
        .map(|l| match l.split('=').next().map(str::trim) {
            Some("who") => r#"who = "private""#.to_owned(),
            Some("open_port") => "open_port = false".to_owned(),
            Some("name") => format!("name = \"{name}\""),
            _ => l.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A SixM identity's public key, as admins.txt lists keys: SixM keeps ring's 83-byte Ed25519 PKCS#8 v2,
/// which ends with the public key.
fn public_key(identity: &[u8]) -> Option<String> {
    (identity.len() == 83).then(|| identity[51..].iter().map(|b| format!("{b:02x}")).collect())
}

/// `admins` with `key` added, or None when it is already there.
fn with_admin(admins: &str, key: &str) -> Option<String> {
    if admins.lines().any(|l| l.split('#').next().unwrap_or("").trim() == key) { return None; }
    let sep = if admins.is_empty() || admins.ends_with('\n') { "" } else { "\n" };
    Some(format!("{admins}{sep}{key} # the host (victory-scarlett-play)\n"))
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() { copy_dir(&src, &dst)? } else { std::fs::copy(&src, &dst).map(|_| ())? }
    }
    Ok(())
}

/// A friends' server: everyone may take weapons (deathmatch hands out pistols) and /fix or /flip their car,
/// which SixM's own resources allow only admins by default. `open` false puts SixM's own line back.
fn open_to_all(dir: &Path, open: bool) -> Result<(), String> {
    for (res, admin, all) in [("weapons", r#"local access = "admins""#, r#"local access = "everyone""#), ("car-tools", r#"local ACCESS = "admin""#, r#"local ACCESS = "all""#)] {
        let script = dir.join("resources").join(res).join("server.luau");
        if let Ok(text) = std::fs::read_to_string(&script) {
            let (from, to) = if open { (admin, all) } else { (all, admin) };
            let new = text.replacen(from, to, 1);
            if new != text {
                std::fs::write(&script, new).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

/// Starts the server, then the way in for friends; `state` fills in as it goes.
pub fn start(via: Via, name: &str) -> Result<Hosting, String> {
    let exe = server_exe().ok_or(r"sixm\sixm-server.exe is not in this folder")?;
    let dir = crate::config::home().join("sixm-server-p11");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let settings = dir.join("server.toml");
    // Every start, as SixM's hosting guide says: a newer server also updates its default resources (the races).
    // It keeps files that were edited, so our edits are undone first and made again below.
    open_to_all(&dir, false)?;
    {
        let out = Command::new(&exe).arg("init").current_dir(&dir).stdin(Stdio::null()).creation_flags(CREATE_NO_WINDOW).output();
        if !out.as_ref().is_ok_and(|o| o.status.success()) || !settings.is_file() {
            return Err(format!("FasterMP server init failed: {}", out.map(|o| String::from_utf8_lossy(&o.stderr).into_owned()).unwrap_or_else(|e| e.to_string())));
        }
    }
    // The host runs its own server's admin commands (/time, /weather, /race new): its key in admins.txt.
    if let Ok(identity) = std::fs::read(crate::sixm::data_dir().join("identity.key")) && let Some(key) = public_key(&identity) {
        let file = dir.join("admins.txt");
        let admins = std::fs::read_to_string(&file).unwrap_or_default();
        if let Some(more) = with_admin(&admins, &key) { std::fs::write(&file, more).map_err(|e| format!("admins.txt: {e}"))?; }
    }
    let toml = std::fs::read_to_string(&settings).map_err(|e| e.to_string())?;
    std::fs::write(&settings, private_toml(&toml, name)).map_err(|e| e.to_string())?;
    // Resources earlier versions shipped and this one does not: they would still start.
    for gone in ["vsp-race-fx", "vsp-online"] {
        let old = dir.join("resources").join(gone);
        if old.is_dir() { std::fs::remove_dir_all(&old).map_err(|e| format!("old resource {gone}: {e}"))?; }
    }
    if let Some(ours) = our_resources() {
        copy_dir(&ours, &dir.join("resources")).map_err(|e| format!("our resources: {e}"))?;
    }
    open_to_all(&dir, true)?;
    let log = std::fs::File::create(dir.join("server.log")).map_err(|e| e.to_string())?;
    let server = Command::new(&exe)
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("FasterMP server: {e}"))?;
    let hosting = Hosting { children: Arc::new(Mutex::new(vec![server])), state: Default::default() };
    match via {
        Via::Tailscale => {
            let ip = tailscale_ip()?;
            *hosting.state.lock().unwrap() = State { step: "Hosting over Tailscale".into(), address: Some(format!("{ip}:{PORT}")), error: None };
        }
        Via::Playit => {
            let (children, state) = (hosting.children.clone(), hosting.state.clone());
            std::thread::spawn(move || {
                if let Err(e) = playit(&children, &state) {
                    state.lock().unwrap().error = Some(e);
                }
            });
        }
    }
    Ok(hosting)
}

fn set_step(state: &Mutex<State>, step: &str) {
    state.lock().unwrap().step = step.into();
}

/// playit: approve once, start the relay, make sure a UDP tunnel points at the server, read its address.
fn playit(children: &Mutex<Vec<Child>>, state: &Mutex<State>) -> Result<(), String> {
    let exe = playitd().ok_or(r"sixm\playitd.exe is not in this folder")?;
    let secret_file = crate::config::home().join("playit-secret.txt");
    let secret = match std::fs::read_to_string(&secret_file).map(|s| s.trim().to_owned()) {
        Ok(s) if !s.is_empty() => s,
        _ => {
            let s = claim(state)?;
            std::fs::write(&secret_file, &s).map_err(|e| e.to_string())?;
            s
        }
    };
    set_step(state, "Starting the playit relay");
    let relay = Command::new(exe)
        .arg("--secret")
        .arg(&secret)
        .arg("--log-path")
        .arg(crate::config::home().join("sixm-server").join("playit.log"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("playit: {e}"))?;
    children.lock().unwrap().push(relay);
    set_step(state, "Getting your public address from playit");
    let mut created = false;
    let until = Instant::now() + Duration::from_secs(90);
    while Instant::now() < until {
        let run = api(Some(&secret), "/agents/rundata", serde_json::json!({}))?;
        if let Some(addr) = tunnel_address(&run) {
            let mut st = state.lock().unwrap();
            st.address = Some(addr);
            st.step = "Hosting over playit.gg".into();
            return Ok(());
        }
        if run["account_status"] == "email-not-verified" {
            let _ = Command::new("explorer").arg("https://playit.gg/account").spawn();
            return Err("playit needs your email verified before it gives an address: open the email playit sent you (or playit.gg/account), verify, then Start hosting again".into());
        }
        let pending = run["pending"].as_array().is_some_and(|p| !p.is_empty());
        if !created && !pending {
            let agent = run["agent_id"].as_str().ok_or("playit sent no agent id")?;
            api(Some(&secret), "/tunnels/create", tunnel_request(agent))?;
            created = true;
        }
        std::thread::sleep(Duration::from_secs(3));
    }
    Err("playit did not give an address in 90 s (see playit.log in the sixm-server folder)".into())
}

/// playit's claim: the host opens a link once and approves this PC; returns the agent's secret key.
fn claim(state: &Mutex<State>) -> Result<String, String> {
    use std::hash::{BuildHasher, Hasher};
    // 40 random bits from the OS-seeded hasher, as playit's own client makes (5 bytes, hex).
    let code = format!("{:010x}", std::collections::hash_map::RandomState::new().build_hasher().finish() & 0xff_ffff_ffff);
    let url = format!("https://playit.gg/claim/{code}");
    let mut opened = false;
    let until = Instant::now() + Duration::from_secs(600);
    while Instant::now() < until {
        let r = api(None, "/claim/setup", serde_json::json!({"code": code, "agent_type": "self-managed", "version": "playit 2.0.0"}))?;
        match r.as_str().unwrap_or_default() {
            "UserAccepted" => {
                let key = api(None, "/claim/exchange", serde_json::json!({"code": code}))?;
                return key["secret_key"].as_str().map(str::to_owned).ok_or_else(|| "playit sent no key".into());
            }
            "UserRejected" => return Err("playit: the link was declined".into()),
            _ => {
                if !opened {
                    let _ = Command::new("explorer").arg(&url).spawn();
                    opened = true;
                }
                set_step(state, &format!("First time only: approve this PC in your browser (opened {url})"));
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    Err("playit: not approved within 10 minutes".into())
}

fn tunnel_request(agent_id: &str) -> serde_json::Value {
    // playit refuses "default" origins for self-managed agents and a custom tunnel without a description.
    serde_json::json!({
        "name": "SixM",
        "tunnel_description": "SixM free-roam game server",
        "tunnel_type": null,
        "port_type": "udp",
        "port_count": 1,
        "origin": {"type": "agent", "data": {"agent_id": agent_id, "local_ip": "127.0.0.1", "local_port": PORT}},
        "enabled": true,
        "alloc": null,
        "firewall_id": null,
        "proxy_protocol": null,
    })
}

/// `domain:port` of the UDP tunnel to the server, from playit's run data.
fn tunnel_address(run: &serde_json::Value) -> Option<String> {
    run["tunnels"].as_array()?.iter().find_map(|t| {
        let ours = matches!(t["proto"].as_str(), Some("udp" | "both")) && t["local_port"].as_u64() == Some(PORT.into());
        let domain = t["custom_domain"].as_str().or(t["assigned_domain"].as_str()).filter(|d| !d.is_empty())?;
        let port = t["port"]["from"].as_u64()?;
        ours.then(|| format!("{domain}:{port}"))
    })
}

/// One call to playit's API: `{"status":"success","data":...}` gives the data, anything else an error.
fn api(secret: Option<&str>, path: &str, body: serde_json::Value) -> Result<serde_json::Value, String> {
    let mut req = crate::update::agent().post(format!("{PLAYIT_API}{path}"));
    if let Some(s) = secret {
        req = req.header("Authorization", format!("Agent-Key {s}"));
    }
    let mut resp = req.send_json(&body).map_err(|e| format!("playit {path}: {e}"))?;
    let v: serde_json::Value = resp.body_mut().read_json().map_err(|e| format!("playit {path}: {e}"))?;
    match v["status"].as_str() {
        Some("success") => Ok(v["data"].clone()),
        _ => Err(format!("playit {path}: {}", v["data"])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_is_added_to_admins_once() {
        let mut id = vec![0u8; 51];
        id.extend([0xab; 32]);
        let key = public_key(&id).unwrap();
        assert_eq!(key, "ab".repeat(32));
        assert_eq!(public_key(&id[1..]), None, "another format is left alone");
        let added = with_admin("# header\n", &key).unwrap();
        assert_eq!(added, format!("# header\n{key} # the host (victory-scarlett-play)\n"));
        assert_eq!(with_admin(&added, &key), None);
        assert!(with_admin("# header", &key).unwrap().starts_with("# header\n"));
    }

    #[test]
    fn finds_the_udp_tunnel_to_the_server() {
        let run = serde_json::json!({"tunnels": [
            {"proto": "tcp", "local_port": 25565, "assigned_domain": "mc.ply.gg", "custom_domain": null, "port": {"from": 1, "to": 1}},
            {"proto": "udp", "local_port": 30120, "assigned_domain": "abc.ply.gg", "custom_domain": null, "port": {"from": 41234, "to": 41234}}
        ]});
        assert_eq!(tunnel_address(&run).as_deref(), Some("abc.ply.gg:41234"));
        assert_eq!(tunnel_address(&serde_json::json!({"tunnels": []})), None);
    }

    #[test]
    fn requests_have_playits_shapes() {
        let t = tunnel_request("5c3cd149-7b97-45b0-af9a-dddaccc602a9");
        assert_eq!(t["origin"]["type"], "agent");
        assert_eq!(t["origin"]["data"]["agent_id"], "5c3cd149-7b97-45b0-af9a-dddaccc602a9");
        assert!(t["tunnel_description"].is_string());
        assert_eq!(t["origin"]["data"]["local_port"], 30120);
        assert_eq!(t["port_type"], "udp");
    }

    #[test]
    fn opening_to_all_is_undone_exactly() {
        let dir = std::env::temp_dir().join(format!("vsp-open-{}", std::process::id()));
        let file = dir.join("resources").join("weapons").join("server.luau");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let stock = "-- who\nlocal access = \"admins\"\n";
        std::fs::write(&file, stock).unwrap();
        open_to_all(&dir, true).unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("\"everyone\""));
        open_to_all(&dir, false).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), stock);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_server_is_private_and_named() {
        let toml = "who = \"home\"\nopen_port = true\nbind = \"0.0.0.0:30120\"\n[list]\nname = \"my sixm server\"\ntags = []";
        assert_eq!(private_toml(toml, " Harry\" "), "who = \"private\"\nopen_port = false\nbind = \"0.0.0.0:30120\"\n[list]\nname = \"Harry\"\ntags = []");
    }
}
