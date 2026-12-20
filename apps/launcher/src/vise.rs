//! VISE (VI Script Extender, github.com/letilav0/VISE, MIT): the script hook and mod menu for the VODKA layer.
//! It loads through an `xinput1_4.dll` beside `vodka.exe`, runs `.asi` plugins from `plugins\` and Luau scripts from
//! `scripts\`, and brings its own trainer (`plugins\vise-menu.asi`, F4 or Insert in the game).
//!
//! Installed as its launcher guide asks (docs/launcher-integration.md): the newest release's Windows bundle, every
//! file checked against the bundle's `SHA256SUMS.txt` and nothing outside it accepted, the one top folder dropped,
//! the user's own files (`preserved_user_files`) never overwritten. VISE is switched off by renaming its
//! `xinput1_4.dll` to `.off`, a plugin by moving it into `plugins\.disabled\`, as VODKA's own launcher does.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

const REPO: &str = "letilav0/VISE";
const PROXY: &str = "xinput1_4.dll";
const PROXY_OFF: &str = "xinput1_4.dll.off";
const BUNDLE: &str = "vise-bundle.json";
const SUMS: &str = "SHA256SUMS.txt";
/// Parked on a first install: VISE's sample plugin, and its mouse & keyboard plugin (VODKA has its own; both at once
/// would move the camera twice).
const OFF_AT_FIRST: &[&str] = &["hello.asi", "vise-mnk.asi"];

pub struct Latest {
    pub version: String,
    url: String,
    size: u64,
}

/// The newest stable release's Windows bundle.
pub fn latest() -> Result<Latest, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let mut resp = crate::update::agent().get(&url).header("Accept", "application/vnd.github+json").call().map_err(|e| e.to_string())?;
    let v: serde_json::Value = resp.body_mut().read_json().map_err(|e| e.to_string())?;
    let assets = v["assets"].as_array().cloned().unwrap_or_default();
    let asset = assets
        .iter()
        .find(|a| a["name"].as_str().is_some_and(|n| n.starts_with("VISE-Runner-Bundle-") && n.ends_with("-windows-x64.zip")))
        .ok_or("the newest VISE release has no Windows bundle")?;
    Ok(Latest {
        version: v["tag_name"].as_str().unwrap_or_default().trim_start_matches('v').to_owned(),
        url: asset["browser_download_url"].as_str().unwrap_or_default().to_owned(),
        size: asset["size"].as_u64().unwrap_or(0),
    })
}

/// The installed bundle's version (its `vise-bundle.json`), if VISE is in `dir`.
pub fn installed(dir: &Path) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join(BUNDLE)).ok()?).ok()?;
    v["version"].as_str().map(str::to_owned)
}

/// Downloads `latest` and installs or updates it in `dir` (the folder of `vodka.exe`).
pub fn install(dir: &Path, latest: &Latest, progress: &dyn Fn(f32)) -> Result<(), String> {
    let mut resp = crate::update::agent().get(&latest.url).call().map_err(|e| e.to_string())?;
    let mut body = resp.body_mut().with_config().limit(512 << 20).reader();
    let (mut data, mut buf) = (Vec::with_capacity(latest.size as usize), vec![0u8; 1 << 16]);
    loop {
        let n = body.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        progress((data.len() as f64 / latest.size.max(1) as f64).min(1.0) as f32 * 0.9);
    }
    install_zip(dir, &data)?;
    progress(1.0);
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The bundle's files by their path inside it (top folder dropped), refused whole if any entry is unsafe, missing from
/// `SHA256SUMS.txt`, or does not match it.
fn checked_files(zip_bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).map_err(|e| e.to_string())?;
    let mut files = BTreeMap::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        if f.is_symlink() {
            return Err(format!("the VISE bundle holds a link ({}); nothing was installed", f.name().unwrap_or_default()));
        }
        let rel = f.enclosed_name().ok_or_else(|| format!("the VISE bundle holds an unsafe path ({}); nothing was installed", f.name().unwrap_or_default()))?;
        let rel: Vec<String> = rel.components().skip(1).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        if f.is_dir() || rel.is_empty() {
            continue;
        }
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        files.insert(rel.join("/"), bytes);
    }
    let sums = String::from_utf8(files.remove(SUMS).ok_or("the VISE bundle has no SHA256SUMS.txt; nothing was installed")?).map_err(|e| e.to_string())?;
    let listed: BTreeMap<&str, &str> = sums.lines().filter_map(|l| l.split_once("  ")).map(|(h, p)| (p.trim(), h.trim())).collect();
    for (path, bytes) in &files {
        match listed.get(path.as_str()) {
            Some(want) if want.eq_ignore_ascii_case(&hex(bytes)) => {}
            Some(_) => return Err(format!("{path} in the VISE bundle does not match its checksum; nothing was installed")),
            None => return Err(format!("{path} in the VISE bundle is not in its SHA256SUMS.txt; nothing was installed")),
        }
    }
    if let Some(gone) = listed.keys().find(|p| !files.contains_key(**p)) {
        return Err(format!("{gone} is listed in the VISE bundle's SHA256SUMS.txt but missing; nothing was installed"));
    }
    Ok(files)
}

/// Installs a downloaded bundle into `dir`: checked first, then written, keeping the player's files and choices
/// (VISE switched off stays off; a parked plugin is updated where it is parked).
pub fn install_zip(dir: &Path, zip_bytes: &[u8]) -> Result<(), String> {
    let files = checked_files(zip_bytes)?;
    let manifest: serde_json::Value = files.get(BUNDLE).and_then(|b| serde_json::from_slice(b).ok()).ok_or("the VISE bundle has no vise-bundle.json")?;
    let keep: Vec<&str> = manifest["preserved_user_files"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).collect();
    let first = installed(dir).is_none();
    for (path, bytes) in &files {
        let mut to = dir.join(path);
        if keep.contains(&path.as_str()) && to.exists() {
            continue;
        }
        if path == PROXY && dir.join(PROXY_OFF).exists() {
            to = dir.join(PROXY_OFF);
        }
        if let Some(name) = path.strip_prefix("plugins/").filter(|n| !n.contains('/')) {
            let parked = dir.join("plugins").join(".disabled").join(name);
            if parked.exists() || (first && OFF_AT_FIRST.contains(&name)) {
                to = parked;
            }
        }
        if let Some(p) = to.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        std::fs::write(&to, bytes).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    Ok(())
}

/// VISE loads with the game (its `xinput1_4.dll` is in place, not parked as `.off`).
pub fn enabled(dir: &Path) -> bool {
    dir.join(PROXY).is_file()
}

pub fn set_enabled(dir: &Path, on: bool) -> Result<(), String> {
    let (from, to) = if on { (PROXY_OFF, PROXY) } else { (PROXY, PROXY_OFF) };
    std::fs::rename(dir.join(from), dir.join(to)).map_err(|e| e.to_string())
}

/// Turns VISE off for a session it must stay out of, noting it in `marker`; `park` false undoes only a park of ours.
pub fn park(dir: &Path, marker: &Path, park: bool) -> Result<(), String> {
    if park {
        if enabled(dir) {
            set_enabled(dir, false).map_err(|e| format!("turning VISE off for this session: {e}"))?;
            std::fs::write(marker, "").map_err(|e| e.to_string())?;
        }
    } else if marker.is_file() {
        if !enabled(dir) {
            set_enabled(dir, true).map_err(|e| format!("turning VISE back on: {e}"))?;
        }
        std::fs::remove_file(marker).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// `plugins\` (on) and `plugins\.disabled\` (off): every `.asi`, by name.
pub fn plugins(dir: &Path) -> Vec<(String, bool)> {
    listed(&dir.join("plugins"), ".asi")
}

/// `scripts\` (on) and `scripts\.disabled\` (off): every `.luau`, by name.
pub fn scripts(dir: &Path) -> Vec<(String, bool)> {
    listed(&dir.join("scripts"), ".luau")
}

// shortcut: a script in both folders (on, then shipped again by an update) counts as on and keeps the player's copy; replace unedited copies once a shipped script needs an update.
fn listed(at: &Path, ext: &str) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    for (folder, on) in [(at.to_path_buf(), true), (at.join(".disabled"), false)] {
        for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if e.path().is_file() && name.to_ascii_lowercase().ends_with(ext) && !out.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                out.push((name, on));
            }
        }
    }
    out.sort_by_key(|(n, _)| n.to_ascii_lowercase());
    out
}

pub fn set_plugin(dir: &Path, name: &str, on: bool) -> Result<(), String> {
    switch(&dir.join("plugins"), name, on)
}

pub fn set_script(dir: &Path, name: &str, on: bool) -> Result<(), String> {
    switch(&dir.join("scripts"), name, on)
}

fn switch(at: &Path, name: &str, on: bool) -> Result<(), String> {
    if name.contains(['/', '\\']) || name.contains("..") {
        return Err("not a plugin or script name".into());
    }
    let (live, parked) = (at.join(name), at.join(".disabled").join(name));
    let (from, to): (PathBuf, PathBuf) = if on { (parked, live) } else { (live, parked) };
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    std::fs::rename(from, to).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn bundle(files: &[(&str, &[u8])], sums_for: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let o = zip::write::SimpleFileOptions::default();
        let mut sums = String::new();
        for (p, b) in sums_for {
            sums += &format!("{}  {p}\n", hex(b));
        }
        for (p, b) in files.iter().chain([&("SHA256SUMS.txt", sums.as_bytes())]) {
            w.start_file(format!("VISE-Runner-Bundle-0.5.0-windows-x64/{p}"), o).unwrap();
            w.write_all(b).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    const MANIFEST: &[u8] = br#"{"version":"0.5.0","preserved_user_files":["vise.ini"]}"#;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vsp-vise-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn installs_keeps_user_files_parks_samples_and_switches() {
        let dir = tmp("ok");
        std::fs::write(dir.join("vise.ini"), "mine").unwrap();
        let files: &[(&str, &[u8])] = &[
            ("xinput1_4.dll", b"proxy"),
            ("vise.ini", b"theirs"),
            ("vise-bundle.json", MANIFEST),
            ("plugins/vise-menu.asi", b"menu"),
            ("plugins/vise-mnk.asi", b"mnk"),
        ];
        install_zip(&dir, &bundle(files, files)).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("vise.ini")).unwrap(), "mine");
        assert_eq!(installed(&dir).as_deref(), Some("0.5.0"));
        assert_eq!(plugins(&dir), vec![("vise-menu.asi".into(), true), ("vise-mnk.asi".into(), false)]);
        set_enabled(&dir, false).unwrap();
        assert!(!enabled(&dir));
        // An update keeps VISE off and the parked plugin parked.
        install_zip(&dir, &bundle(files, files)).unwrap();
        assert!(!enabled(&dir) && dir.join(PROXY_OFF).is_file());
        set_plugin(&dir, "vise-mnk.asi", true).unwrap();
        install_zip(&dir, &bundle(files, files)).unwrap();
        assert_eq!(plugins(&dir), vec![("vise-menu.asi".into(), true), ("vise-mnk.asi".into(), true)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The real newest release (network): `cargo test -p launcher -- --ignored real_bundle`.
    #[test]
    #[ignore]
    fn real_bundle_installs() {
        let dir = tmp("real");
        let l = latest().unwrap();
        install(&dir, &l, &|_| {}).unwrap();
        assert_eq!(installed(&dir).as_deref(), Some(l.version.as_str()));
        assert!(enabled(&dir) && dir.join("vise_core.dll").is_file());
        assert!(plugins(&dir).contains(&("vise-menu.asi".into(), true)), "{:?}", plugins(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_a_bundle_that_does_not_match_its_sums() {
        let dir = tmp("bad");
        let bad = bundle(&[("xinput1_4.dll", b"changed"), ("vise-bundle.json", MANIFEST)], &[("xinput1_4.dll", b"proxy"), ("vise-bundle.json", MANIFEST)]);
        assert!(install_zip(&dir, &bad).unwrap_err().contains("checksum"));
        let extra = bundle(&[("xinput1_4.dll", b"proxy"), ("vise-bundle.json", MANIFEST), ("evil.dll", b"x")], &[("xinput1_4.dll", b"proxy"), ("vise-bundle.json", MANIFEST)]);
        assert!(install_zip(&dir, &extra).unwrap_err().contains("not in its SHA256SUMS"));
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "nothing written");
        assert!(set_plugin(&dir, "..\\x.asi", true).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_shipped_script_is_off_until_switched_on_and_an_update_keeps_the_players_copy() {
        let dir = tmp("scripts");
        let parked = dir.join("scripts").join(".disabled");
        std::fs::create_dir_all(&parked).unwrap();
        std::fs::write(parked.join("nofilter.luau"), "shipped").unwrap();
        assert_eq!(scripts(&dir), vec![("nofilter.luau".into(), false)]);
        set_script(&dir, "nofilter.luau", true).unwrap();
        std::fs::write(dir.join("scripts").join("nofilter.luau"), "edited").unwrap();
        std::fs::write(parked.join("nofilter.luau"), "newer").unwrap();
        assert_eq!(scripts(&dir), vec![("nofilter.luau".into(), true)]);
        set_script(&dir, "nofilter.luau", false).unwrap();
        assert_eq!(scripts(&dir), vec![("nofilter.luau".into(), false)]);
        assert_eq!(std::fs::read_to_string(parked.join("nofilter.luau")).unwrap(), "edited");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
