//! Test positions: where the player is, and a teleport for measuring runs; and
//! `VICTORY_OPT_RT_GATE=1`: the title's render flag that has it record its ray
//! traced passes cleared (bit 0x2000 of its two render flag words, which it sets
//! at start), so with no ray tracing of ours it does not record work that comes
//! to nothing (VIctory-TUFF optimizer.rs, 93efc24e9).
//!
//! `VICTORY_POSLOG=1`: the player's position every 10 s, and once (60 s after the
//! player exists) every map marker the title shows, with its sprite, so busy
//! places can be found by their coordinates.
//!
//! `VICTORY_POS_KEY=1`: F8 writes where the player stands to
//! `%LOCALAPPDATA%ictory	est-spots.txt` (and the log), to name places for
//! test runs.
//!
//! `VICTORY_TEST_GODMODE=1`: the player cannot be hurt (the trainer's god mode:
//! the health component's invincible flag, the damage component's two counters
//! zeroed), every half second, so a held test run is not ended by a fall or a fight.
//!
//! `VICTORY_TEST_TELEPORT=x,y,z`: that long after the player first exists
//! (`VICTORY_TEST_TELEPORT_AFTER`, seconds, default 45) the player (and the
//! vehicle they are in) is put there, three times over three seconds while the
//! area streams in. For test runs in busy places instead of the house.
//!
//! The title's layout (player pointer, entity position by 32 m sector, its
//! physics instance and collider, the marker manager) is from
//! GamingCommunityCC/VIctory-TUFF's Swave trainer (GPL-3.0), checked against the
//! image's link time and size before anything is read: another build of the
//! title is left alone. Reads and writes go through Read/WriteProcessMemory, so
//! a pointer not yet made fails instead of faulting.

use std::time::{Duration, Instant};

const PLAYER: usize = 0x0ab5_6e38;
const COMP_DMG: usize = 0x04e7_26b0;
const COMP_12: usize = 0x04e5_9150;
const CUR_VEH: usize = 0x0ab7_60c8;
const BLIP_MGR: usize = 0x0a95_1458;
const RENDER_FLAGS: [usize; 2] = [0x076b_8fe0, 0x076b_8fe4];
const RT_GATE_BIT: u32 = 0x2000;
const LINK_TIME: u32 = 1_794_606_036;
const IMAGE_SIZE: u32 = 0x0b06_d000;

fn peek<T: Copy + Default>(at: usize) -> Option<T> {
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    if at < 0x10000 {
        return None;
    }
    let mut out = T::default();
    let mut got = 0;
    // SAFETY: the system checks the range is readable before it copies.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), at as _, (&raw mut out).cast(), size_of::<T>(), &mut got) };
    (ok != 0 && got == size_of::<T>()).then_some(out)
}

fn poke<T: Copy>(at: usize, val: T) -> bool {
    use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    if at < 0x10000 {
        return false;
    }
    // SAFETY: the system checks the range is writable before it writes.
    unsafe { WriteProcessMemory(GetCurrentProcess(), at as _, (&raw const val).cast(), size_of::<T>(), std::ptr::null_mut()) != 0 }
}

fn fits_title(base: usize) -> bool {
    let Some(pe) = peek::<u32>(base + 0x3c).filter(|pe| *pe < 4096) else { return false };
    let pe = base + pe as usize;
    peek::<u32>(pe) == Some(0x4550) && peek::<u32>(pe + 8) == Some(LINK_TIME) && peek::<u32>(pe + 0x50) == Some(IMAGE_SIZE)
}

fn player(base: usize) -> Option<usize> {
    peek::<usize>(base + PLAYER).filter(|&p| p > 0x10000)
}

fn vehicle(base: usize) -> Option<usize> {
    peek::<usize>(base + CUR_VEH).filter(|&v| v > 0x10000)
}

fn position(ent: usize) -> Option<[f32; 3]> {
    let lx = peek::<f32>(ent + 0x70)?;
    let ly = peek::<f32>(ent + 0x74)?;
    let lz = peek::<f32>(ent + 0x78)?;
    let sx = peek::<i16>(ent + 0x7c)?;
    let sy = peek::<i16>(ent + 0x7e)?;
    Some([f32::from(sx) * 32.0 + lx, f32::from(sy) * 32.0 + ly, lz])
}

fn write_sector(at: usize, l: [f32; 3], s: [i16; 2]) {
    poke(at, l[0]);
    poke(at + 4, l[1]);
    poke(at + 8, l[2]);
    poke(at + 12, s[0]);
    poke(at + 14, s[1]);
}

fn put(ent: usize, pos: [f32; 3]) {
    let sx = (pos[0] / 32.0).round().clamp(-32767.0, 32767.0) as i16;
    let sy = (pos[1] / 32.0).round().clamp(-32767.0, 32767.0) as i16;
    let l = [pos[0] - f32::from(sx) * 32.0, pos[1] - f32::from(sy) * 32.0, pos[2]];
    write_sector(ent + 0x70, l, [sx, sy]);
    if let Some(inst) = peek::<usize>(ent + 0x38).filter(|&p| p > 0x10000) {
        write_sector(inst + 0x80, l, [sx, sy]);
        if let Some(col) = peek::<usize>(inst + 0x28).filter(|&p| p > 0x10000) {
            write_sector(col + 0x30, l, [sx, sy]);
            write_sector(col + 0x70, l, [sx, sy]);
            poke(col + 0x80, [0.0f32; 4]);
            poke(col + 0x90, [0.0f32; 4]);
        }
    }
}

/// Every marker the title shows: (sprite, position).
fn markers(base: usize) -> Vec<(i32, [f32; 3])> {
    let mut out = Vec::new();
    let Some(mgr) = peek::<usize>(base + BLIP_MGR).filter(|&p| p > 0x10000) else { return out };
    let raw = peek::<i32>(mgr + 0x28c).unwrap_or(-1);
    let count = raw.clamp(0, 512) as usize;
    let mut why = [0u32; 4];
    tracing::info!(mgr, raw, "map markers: manager (VICTORY_POSLOG)");
    // (Also every slot of the table itself, should the list count be stale.)
    for slot in 0..2000usize {
        let blip = peek::<usize>(mgr + 0x10 + slot * 0x10).unwrap_or(0);
        if blip < 0x10000 {
            continue;
        }
        let vtable = peek::<usize>(blip).unwrap_or(0);
        let get = peek::<usize>(vtable + 0x240).unwrap_or(0);
        if get < base || get >= base + IMAGE_SIZE as usize {
            if why[0] < 4 {
                let words: Vec<usize> = (0..6).map(|k| peek::<usize>(blip + k * 8).unwrap_or(0)).collect();
                let pair = peek::<[usize; 2]>(mgr + 0x10 + slot * 0x10).unwrap_or([0; 2]);
                tracing::info!(slot, blip, vtable, get, base, ?words, ?pair, "map markers: a slot not taken (VICTORY_POSLOG)");
            }
            why[0] += 1;
            continue;
        }
        let mut p = [0.0f32; 4];
        // SAFETY: as below.
        unsafe {
            let f: extern "C" fn(usize, *mut [f32; 4]) = std::mem::transmute(get);
            f(blip, &mut p);
        }
        if p[0] == 0.0 && p[1] == 0.0 {
            why[1] += 1;
            continue;
        }
        why[2] += 1;
        let sprite = peek::<i32>(blip + 0x10c).unwrap_or(0);
        out.push((sprite, [p[0], p[1], p[2]]));
    }
    tracing::info!(not_title_code = why[0], at_zero = why[1], found = why[2], "map markers: table walked (VICTORY_POSLOG)");
    if !out.is_empty() {
        return out;
    }
    for i in 0..count {
        let slot = peek::<u16>(mgr + 0x24c + i * 2).unwrap_or(u16::MAX) as usize;
        if slot >= 2000 {
            continue;
        }
        let blip = peek::<usize>(mgr + 0x10 + slot * 0x10).unwrap_or(0);
        if blip < 0x10000 {
            continue;
        }
        let sprite = peek::<i32>(blip + 0x10c).unwrap_or(0);
        let vtable = peek::<usize>(blip).unwrap_or(0);
        let get = peek::<usize>(vtable + 0x240).unwrap_or(0);
        // (Only into the title's own image: a vtable read from a marker not yet made.)
        if get < base || get >= base + IMAGE_SIZE as usize {
            continue;
        }
        let mut p = [0.0f32; 4];
        // SAFETY: the marker's own virtual "position" call, four floats out (as the trainer calls it).
        unsafe {
            let f: extern "C" fn(usize, *mut [f32; 4]) = std::mem::transmute(get);
            f(blip, &mut p);
        }
        if p[0] != 0.0 || p[1] != 0.0 {
            out.push((sprite, [p[0], p[1], p[2]]));
        }
    }
    out
}

fn target() -> Option<[f32; 3]> {
    let v = std::env::var("VICTORY_TEST_TELEPORT").ok()?;
    let n: Vec<f32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
    (n.len() == 3).then(|| [n[0], n[1], n[2]])
}

/// Starts the watcher once the title's image is mapped, if a switch asks for it.
pub fn start(base: usize) {
    let log = std::env::var_os("VICTORY_POSLOG").is_some_and(|v| v == "1");
    let to = target();
    let rt_gate = std::env::var_os("VICTORY_OPT_RT_GATE").is_some_and(|v| v == "1");
    let scanning = std::env::var_os("VICTORY_TEST_TELEPORT_SCAN").is_some();
    let key = std::env::var_os("VICTORY_POS_KEY").is_some_and(|v| v == "1");
    let god = std::env::var_os("VICTORY_TEST_GODMODE").is_some_and(|v| v == "1");
    if !log && to.is_none() && !rt_gate && !scanning && !key && !god {
        return;
    }
    let after = std::env::var("VICTORY_TEST_TELEPORT_AFTER")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(45);
    let _ = std::thread::Builder::new().name("victory-testpos".into()).spawn(move || {
        let hold = std::env::var_os("VICTORY_TEST_TELEPORT_HOLD").is_some_and(|v| v == "1");
        let scan: Option<Vec<(f32, f32)>> = std::env::var("VICTORY_TEST_TELEPORT_SCAN").ok().map(|v| {
            v.split(';')
                .filter_map(|p| {
                    let n: Vec<f32> = p.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                    (n.len() == 2).then(|| (n[0], n[1]))
                })
                .collect()
        });
        let every = std::env::var("VICTORY_TEST_TELEPORT_EVERY").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(40).max(5);
        let mut scanned: Option<u64> = None;
        let mut key_down = false;
        let mut first: Option<Instant> = None;
        let mut moved = 0u32;
        let mut told_markers = false;
        let markers_too = std::env::var_os("VICTORY_POSLOG_MARKERS").is_some_and(|v| v == "1");
        let mut last_log = Instant::now() - Duration::from_secs(60);
        loop {
            std::thread::sleep(Duration::from_millis(500));
            if !fits_title(base) {
                continue;
            }
            if rt_gate {
                for off in RENDER_FLAGS {
                    if let Some(flags) = peek::<u32>(base + off)
                        && flags & RT_GATE_BIT != 0
                    {
                        poke(base + off, flags & !RT_GATE_BIT);
                        tracing::info!(at = off, before = flags, "title's ray traced passes' flag cleared (VICTORY_OPT_RT_GATE)");
                    }
                }
            }
            let Some(ped) = player(base) else { continue };
            let Some(now) = position(ped) else { continue };
            if god && let Some(handle) = peek::<u32>(ped + 0x9c).filter(|&h| h != 0 && h != 0x1ffff) {
                // SAFETY: the title's own component lookups by entity handle (the trainer's
                // calls, image checked by `fits_title`); results checked before use.
                unsafe {
                    let health: extern "C" fn(u32) -> usize = std::mem::transmute(base + COMP_12);
                    let comp = health(handle);
                    if comp > 0x10000 && let Some(flags) = peek::<u32>(comp + 0x10) && flags & 2 == 0 {
                        poke(comp + 0x10, flags | 2);
                        tracing::info!("test god mode on (VICTORY_TEST_GODMODE)");
                    }
                    let damage: extern "C" fn(u32) -> usize = std::mem::transmute(base + COMP_DMG);
                    let dc = damage(handle);
                    if dc > 0x10000 {
                        poke(dc + 0x154, 0u32);
                        poke(dc + 0x158, 0u32);
                    }
                }
            }
            if key {
                use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F8};
                // SAFETY: a plain query of the key's state.
                // (Held now, or pressed since the last ask: a tap between two half-second looks.)
                let down = unsafe { GetAsyncKeyState(i32::from(VK_F8)) } as u16 & 0x8001 != 0;
                if down && !key_down {
                    let line = format!("{:.1},{:.1},{:.1}
", now[0], now[1], now[2]);
                    tracing::info!(x = now[0], y = now[1], z = now[2], "test spot saved (VICTORY_POS_KEY, F8)");
                    if let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("victory")) {
                        let _ = std::fs::create_dir_all(&dir);
                        use std::io::Write;
                        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("test-spots.txt")) {
                            let _ = f.write_all(line.as_bytes());
                        }
                    }
                }
                key_down = down;
            }
            let since = first.get_or_insert_with(Instant::now).elapsed();
            // `VICTORY_TEST_TELEPORT_HOLD=1`: put back there every half second for the
            // whole run (above the ground: a view over a district with nothing to stand on).
            // `VICTORY_TEST_TELEPORT_SCAN=x,y;x,y;...` (with a z of its own in the teleport):
            // the next point every `VICTORY_TEST_TELEPORT_EVERY` seconds (default 40).
            let scan_to = scan.as_ref().and_then(|points| {
                let at = since.as_secs().checked_sub(after)? / every;
                points.get(at as usize).map(|&(x, y)| ([x, y, to.map_or(300.0, |t| t[2])], at))
            });
            if let Some((point, at)) = scan_to {
                if scanned != Some(at) {
                    scanned = Some(at);
                    tracing::info!(x = point[0], y = point[1], z = point[2], at, "test scan point (VICTORY_TEST_TELEPORT_SCAN)");
                }
                if let Some(car) = vehicle(base) {
                    put(car, point);
                }
                put(ped, point);
                continue;
            }
            if let Some(to) = to
                && hold
                && since >= Duration::from_secs(after)
            {
                if let Some(car) = vehicle(base) {
                    put(car, to);
                }
                put(ped, to);
                if moved == 0 {
                    moved = 1;
                    tracing::info!(x = to[0], y = to[1], z = to[2], "test teleport held (VICTORY_TEST_TELEPORT_HOLD)");
                }
            } else if let Some(to) = to
                && moved < 3
                && since >= Duration::from_secs(after + u64::from(moved))
            {
                if let Some(car) = vehicle(base) {
                    put(car, to);
                }
                put(ped, to);
                moved += 1;
                tracing::info!(x = to[0], y = to[1], z = to[2], from = ?now, time = moved, "test teleport (VICTORY_TEST_TELEPORT)");
            }
            if log && last_log.elapsed() >= Duration::from_secs(10) {
                last_log = Instant::now();
                tracing::info!(x = now[0], y = now[1], z = now[2], "player position (VICTORY_POSLOG)");
            }
            // (Map markers only with `VICTORY_POSLOG_MARKERS=1`: calling a marker's own
            // position call crashed the title at times, 2026-11-29.)
            if log && markers_too && !told_markers && since >= Duration::from_secs(40) {
                told_markers = true;
                for (sprite, p) in markers(base) {
                    tracing::info!(sprite, x = p[0], y = p[1], z = p[2], "map marker (VICTORY_POSLOG)");
                }
            }
            if !log && !rt_gate && !hold && !scanning && !key && !god && moved >= 3 {
                return;
            }
        }
    });
}
