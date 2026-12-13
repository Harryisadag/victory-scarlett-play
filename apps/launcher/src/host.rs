//! Hosting a SixM server from this PC, so friends can join with one address and nothing else to install.
//! The server is SixM's own (`sixm\server\server.js`, Apache-2.0) on the host's Node.js, private (not on SixM's
//! public list). Friends reach it one of two ways:
//! - playit.gg (github.com/playit-cloud/playit-agent, BSD-2): `sixm\playitd.exe` relays a public UDP address to
//!   the server. The first time, the host approves this PC once in the browser (playit's claim flow, its own API).
//! - Tailscale: everyone is on the host's tailnet already; the address is the host's Tailscale IP.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use std::os::windows::process::CommandExt;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const PORT: u16 = 7788;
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

pub fn server_js() -> Option<PathBuf> {
    beside(r"sixm\server\server.js")
}

pub fn playitd() -> Option<PathBuf> {
    beside(r"sixm\playitd.exe")
}

/// Node.js on PATH (the server's runtime; the host installs it once).
pub fn has_node() -> bool {
    Command::new("node").arg("--version").creation_flags(CREATE_NO_WINDOW).output().is_ok_and(|o| o.status.success())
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

fn server_json(name: &str, password: &str) -> serde_json::Value {
    serde_json::json!({
        "name": if name.trim().is_empty() { "SixM server" } else { name.trim() },
        "desc": "",
        "motd": "",
        "port": PORT,
        "max": 16,
        "password": password,
        // Private: not announced on SixM's public list.
        "masters": [],
        // One clock and weather for everyone (SixM's plugin holds them while connected); 30 is the game's own pace.
        "world": { "time": "12:00", "speed": 30, "weather": "sunny" },
        // Shared traffic (SixM): the first player's game sends its nearby cars, the others show copies of them.
        "traffic": true,
        // Real damage between players (SixM).
        "pvp": true,
        // Races made in game with /race new, kept next to server.json.
        "races": "races.json",
    })
}

/// Starts the server, then the way in for friends; `state` fills in as it goes.
pub fn start(via: Via, name: &str, password: &str) -> Result<Hosting, String> {
    let js = server_js().ok_or(r"sixm\server\server.js is not in this folder")?;
    if !has_node() {
        return Err("Hosting needs Node.js: install it from nodejs.org (LTS), then try again".into());
    }
    let dir = crate::config::home().join("sixm-server");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let settings = dir.join("server.json");
    std::fs::write(&settings, server_json(name, password).to_string()).map_err(|e| e.to_string())?;
    let log = std::fs::File::create(dir.join("server.log")).map_err(|e| e.to_string())?;
    let server = Command::new("node")
        .arg(js)
        .env("SERVER_SETTINGS", &settings)
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("SixM server: {e}"))?;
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
    fn finds_the_udp_tunnel_to_the_server() {
        let run = serde_json::json!({"tunnels": [
            {"proto": "tcp", "local_port": 25565, "assigned_domain": "mc.ply.gg", "custom_domain": null, "port": {"from": 1, "to": 1}},
            {"proto": "udp", "local_port": 7788, "assigned_domain": "abc.ply.gg", "custom_domain": null, "port": {"from": 41234, "to": 41234}}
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
        assert_eq!(t["origin"]["data"]["local_port"], 7788);
        assert_eq!(t["port_type"], "udp");
        let s = server_json(" ", "pw");
        assert_eq!((s["name"].as_str(), s["port"].as_u64(), s["masters"].as_array().map(Vec::len)), (Some("SixM server"), Some(7788), Some(0)));
    }
}
