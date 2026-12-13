//! A mod browser over PortWatch's catalogue (portwatch-vi.xyz/data/mods.json): the mods testers marked as working on
//! VODKA, installed from their GitHub release into VISE's folders when the download plainly fits VISE (an .asi, a
//! .luau, or a zip of those), and otherwise left to the mod's own page. Mods are other people's native code: nothing
//! is installed without a click, a release's SHA256SUMS.txt is checked when it has one, files that would load
//! themselves into every program (proxy DLLs such as xinput1_4.dll) or programs (.exe) are refused, and every file
//! written is recorded so Remove takes exactly those away.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

const FEED: &str = "https://portwatch-vi.xyz/data/mods.json";
const RECORD: &str = "catalog-installed.json";
const MAX_BYTES: u64 = 200 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub category: String,
    pub repo: String,
    pub description: String,
    pub likes: u32,
    /// Testers who said it works on VODKA, of those who tried.
    pub vodka_yes: u32,
    pub vodka_of: u32,
}

/// The catalogue's mods that work on VODKA (most testers said yes), launchers and multiplayer left out, most liked first.
pub fn fetch() -> Result<Vec<Entry>, String> {
    let mut resp = crate::update::agent().get(FEED).call().map_err(|e| format!("catalogue: {e}"))?;
    let feed: serde_json::Value = resp.body_mut().read_json().map_err(|e| format!("catalogue: {e}"))?;
    Ok(entries(&feed))
}

fn entries(feed: &serde_json::Value) -> Vec<Entry> {
    let mut out: Vec<Entry> = feed["mods"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let category = m["category"].as_str()?.to_owned();
            if matches!(category.as_str(), "launchers" | "multiplayer") {
                return None;
            }
            let w = m["works"].as_array()?.iter().find(|w| w["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case("vodka")))?;
            let (yes, of) = (w["yes"].as_u64()? as u32, w["n"].as_u64()? as u32);
            (yes > 0 && yes * 2 >= of).then(|| Entry {
                name: m["name"].as_str().unwrap_or_default().to_owned(),
                category,
                repo: m["repo"].as_str().unwrap_or_default().to_owned(),
                description: m["gh"]["description"].as_str().unwrap_or_default().to_owned(),
                likes: m["likes"].as_u64().unwrap_or(0) as u32,
                vodka_yes: yes,
                vodka_of: of,
            })
        })
        // VISE has its own card; a repo is `owner/name`.
        .filter(|e| e.repo.split('/').count() == 2 && !e.repo.eq_ignore_ascii_case("letilav0/VISE"))
        .collect();
    out.sort_by_key(|e| std::cmp::Reverse(e.likes));
    out
}

#[derive(Clone, Debug, Deserialize)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    pub tag_name: String,
    pub assets: Vec<Asset>,
}

pub fn latest(repo: &str) -> Result<Release, String> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let mut resp = crate::update::agent().get(&url).header("Accept", "application/vnd.github+json").call().map_err(|e| format!("{repo}: no release ({e})"))?;
    resp.body_mut().read_json().map_err(|e| e.to_string())
}

/// Which download to install, or why it has to be done by hand.
pub fn pick(repo: &str, r: &Release) -> Result<Asset, String> {
    let low = |s: &str| s.to_ascii_lowercase();
    if low(repo).contains("kerosene") || r.assets.iter().any(|a| low(&a.name).contains("kerosene")) {
        return Err("needs the Kerosene loader, which cannot run beside VISE".into());
    }
    let skip = ["source", "src", "ps5", "linux", "sdk", "darner", "pdb", "debug", ".elf", ".tar"];
    let usable: Vec<&Asset> = r.assets.iter().filter(|a| !skip.iter().any(|s| low(&a.name).contains(s))).collect();
    let ends = |a: &&&Asset, ext: &str| low(&a.name).ends_with(ext);
    usable
        .iter()
        .find(|a| ends(a, ".zip") && low(&a.name).contains("vodka"))
        // A zip before a lone .asi: a plugin often needs the files packed beside it.
        .or_else(|| usable.iter().find(|a| ends(a, ".zip")))
        .or_else(|| usable.iter().find(|a| ends(a, ".asi")))
        .or_else(|| usable.iter().find(|a| ends(a, ".luau")))
        .map(|a| (*a).clone())
        .ok_or_else(|| "its release has no .asi, .luau or .zip to install".into())
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Where a file from a mod goes under VODKA's folder, or why the mod is refused.
fn place(path: &str) -> Result<Option<String>, String> {
    let low = path.to_ascii_lowercase();
    let file = low.rsplit('/').next().unwrap_or_default();
    let proxies = ["xinput", "dinput", "version.dll", "winmm.dll", "d3d", "dxgi", "dsound", "winhttp", "vicehook", "vise_core"];
    if file.ends_with(".exe") || file.ends_with(".bat") || file.ends_with(".cmd") || file.ends_with(".ps1") {
        return Err(format!("it holds a program ({path}); install it from its page"));
    }
    if file.ends_with(".dll") && proxies.iter().any(|p| file.starts_with(p)) {
        return Err(format!("it brings its own loader ({path}); install it from its page"));
    }
    if file.ends_with(".md") || file.ends_with(".txt") && (file.starts_with("readme") || file.starts_with("license") || file.starts_with("sha256")) {
        return Ok(None);
    }
    for root in ["plugins/", "scripts/", "mods/"] {
        if let Some(i) = low.find(root) {
            return Ok(Some(path[i..].to_owned()));
        }
    }
    let name = path.rsplit('/').next().unwrap_or_default();
    Ok(Some(if file.ends_with(".luau") { format!("scripts/{name}") } else { format!("plugins/{name}") }))
}

/// The files a download installs, path under VODKA's folder to bytes.
fn files_of(asset: &Asset, bytes: Vec<u8>) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut out = BTreeMap::new();
    if !asset.name.to_ascii_lowercase().ends_with(".zip") {
        if let Some(to) = place(&asset.name)? {
            out.insert(to, bytes);
        }
        return Ok(out);
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        if f.is_symlink() {
            return Err("the zip holds a link; nothing was installed".into());
        }
        let rel = f.enclosed_name().ok_or("the zip holds an unsafe path; nothing was installed")?;
        if f.is_dir() {
            continue;
        }
        let rel = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
        if let Some(to) = place(&rel)? {
            let mut b = Vec::new();
            f.read_to_end(&mut b).map_err(|e| e.to_string())?;
            out.insert(to, b);
        }
    }
    if !out.keys().any(|p| p.ends_with(".asi") || p.ends_with(".luau") || p.starts_with("mods/")) {
        return Err("the zip has no .asi, .luau or mods folder for VISE; install it from its page".into());
    }
    Ok(out)
}

type Record = BTreeMap<String, (String, Vec<String>)>;

fn record(dir: &Path) -> Record {
    std::fs::read(dir.join(RECORD)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_record(dir: &Path, r: &Record) -> Result<(), String> {
    std::fs::write(dir.join(RECORD), serde_json::to_vec_pretty(r).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Installed mods: repo to release tag.
pub fn installed(dir: &Path) -> BTreeMap<String, String> {
    record(dir).into_iter().map(|(k, (tag, _))| (k, tag)).collect()
}

/// Downloads and installs `repo`'s newest release into `dir` (VODKA's folder). Nothing is written unless every
/// check passes.
pub fn install(dir: &Path, repo: &str) -> Result<String, String> {
    let rel = latest(repo)?;
    let asset = pick(repo, &rel)?;
    if asset.size > MAX_BYTES {
        return Err(format!("{} is {} MB; install it from its page", asset.name, asset.size >> 20));
    }
    let get = |url: &str| -> Result<Vec<u8>, String> {
        let mut resp = crate::update::agent().get(url).call().map_err(|e| e.to_string())?;
        resp.body_mut().with_config().limit(MAX_BYTES).read_to_vec().map_err(|e| e.to_string())
    };
    let bytes = get(&asset.browser_download_url)?;
    if let Some(sums) = rel.assets.iter().find(|a| a.name.to_ascii_lowercase().contains("sha256sums")) {
        let sums = String::from_utf8_lossy(&get(&sums.browser_download_url)?).into_owned();
        let want = sums.lines().find_map(|l| {
            let (h, n) = l.split_once(char::is_whitespace)?;
            (n.trim().trim_start_matches('*') == asset.name).then(|| h.trim().to_ascii_lowercase())
        });
        match want {
            Some(w) if w == hex(&bytes) => {}
            Some(_) => return Err(format!("{} does not match its SHA256SUMS.txt; nothing was installed", asset.name)),
            None => {}
        }
    }
    let files = files_of(&asset, bytes)?;
    remove(dir, repo)?;
    let mut written = Vec::new();
    for (path, b) in &files {
        let to: PathBuf = dir.join(path);
        if let Some(p) = to.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        std::fs::write(&to, b).map_err(|e| format!("{path}: {e}"))?;
        written.push(path.clone());
    }
    let mut r = record(dir);
    r.insert(repo.to_owned(), (rel.tag_name.clone(), written));
    save_record(dir, &r)?;
    Ok(format!("{repo} {} installed ({} files). Close the game first if it is running.", rel.tag_name, files.len()))
}

/// Takes away the files an install wrote.
pub fn remove(dir: &Path, repo: &str) -> Result<(), String> {
    let mut r = record(dir);
    if let Some((_, files)) = r.remove(repo) {
        for f in files {
            let _ = std::fs::remove_file(dir.join(&f));
            let _ = std::fs::remove_file(dir.join("plugins").join(".disabled").join(f.trim_start_matches("plugins/")));
        }
        save_record(dir, &r)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut z = zip::ZipWriter::new(&mut buf);
        for (n, b) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap();
        buf.into_inner()
    }

    fn asset(name: &str) -> Asset {
        Asset { name: name.into(), browser_download_url: String::new(), size: 1 }
    }

    #[test]
    fn keeps_vodka_mods_most_liked_first() {
        let feed = serde_json::json!({"mods": [
            {"name": "A", "category": "fun", "repo": "a/a", "likes": 2, "works": [{"name": "VODKA", "yes": 1, "n": 1}]},
            {"name": "B", "category": "menus", "repo": "b/b", "likes": 9, "works": [{"name": "VODKA", "yes": 2, "n": 2}]},
            {"name": "L", "category": "launchers", "repo": "l/l", "likes": 99, "works": [{"name": "VODKA", "yes": 1, "n": 1}]},
            {"name": "N", "category": "fun", "repo": "n/n", "likes": 5, "works": [{"name": "VODKA", "yes": 1, "n": 4}]},
            {"name": "X", "category": "fun", "repo": "x/x", "likes": 5, "works": [{"name": "LarpCity", "yes": 3, "n": 3}]}
        ]});
        let e = entries(&feed);
        assert_eq!(e.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["B", "A"]);
    }

    #[test]
    fn picks_the_vise_shaped_download() {
        let r = |names: &[&str]| Release { tag_name: "v1".into(), assets: names.iter().map(|n| asset(n)).collect() };
        assert_eq!(pick("x/y", &r(&["src.zip", "mod.asi", "mod.pdb"])).unwrap().name, "mod.asi");
        assert_eq!(pick("x/y", &r(&["vi_radio.asi", "vi_radio.dll", "vi_radio.zip"])).unwrap().name, "vi_radio.zip");
        assert_eq!(pick("x/y", &r(&["m-ps5.zip", "m-vodka.zip", "m.zip"])).unwrap().name, "m-vodka.zip");
        assert_eq!(pick("x/y", &r(&["lightbar.luau"])).unwrap().name, "lightbar.luau");
        assert!(pick("x/y", &r(&["Thing-Kerosene-addon.zip"])).is_err());
        assert!(pick("x/y", &r(&["tool.exe"])).is_err());
    }

    #[test]
    fn places_files_and_refuses_loaders_and_programs() {
        let f = files_of(&asset("m.zip"), zip_of(&[("M-1.0/m.asi", b"a"), ("M-1.0/m.ini", b"i"), ("M-1.0/README.md", b"r"), ("M-1.0/scripts/x.luau", b"l")])).unwrap();
        assert_eq!(f.keys().map(String::as_str).collect::<Vec<_>>(), ["plugins/m.asi", "plugins/m.ini", "scripts/x.luau"]);
        assert!(files_of(&asset("m.zip"), zip_of(&[("bin/xinput1_4.dll", b"x"), ("m.asi", b"a")])).is_err());
        assert!(files_of(&asset("m.zip"), zip_of(&[("setup.exe", b"x")])).is_err());
        assert!(files_of(&asset("m.zip"), zip_of(&[("notes.ini", b"x")])).is_err(), "nothing VISE loads");
        assert_eq!(files_of(&asset("lightbar.luau"), b"l".to_vec()).unwrap().keys().next().unwrap(), "scripts/lightbar.luau");
    }

    #[test]
    fn remove_takes_away_what_was_recorded() {
        let d = std::env::temp_dir().join(format!("vsp-catalog-{}", std::process::id()));
        std::fs::create_dir_all(d.join("plugins")).unwrap();
        std::fs::write(d.join("plugins/m.asi"), b"a").unwrap();
        std::fs::write(d.join("plugins/mine.asi"), b"keep").unwrap();
        let mut r = Record::new();
        r.insert("x/m".into(), ("v1".into(), vec!["plugins/m.asi".into()]));
        save_record(&d, &r).unwrap();
        assert_eq!(installed(&d).get("x/m").map(String::as_str), Some("v1"));
        remove(&d, "x/m").unwrap();
        assert!(!d.join("plugins/m.asi").exists() && d.join("plugins/mine.asi").exists());
        assert!(installed(&d).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }
}
