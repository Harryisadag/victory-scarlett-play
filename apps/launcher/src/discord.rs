//! Discord Rich Presence (opt-in): while the game runs, the player's Discord shows "Story mode" or "Co-op" and for how
//! long, through Discord's local pipe. Online, SixM shows its own status ("Playing online"), so the launcher shows
//! none and only sets SixM's switch. Fixed words only: never a server, a name or a path.

use crate::config::{Config, Engine};
use serde_json::{Value, json};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

/// The launcher's own application ID from discord.com/developers/applications (public, not a secret; the
/// application's name is what Discord shows as the game). Empty: no status, and its setting is hidden.
const APP_ID: &str = "";

/// How often the status is sent again (notices a Discord that closed) and a missing Discord is looked for.
const EVERY: Duration = Duration::from_secs(15);
/// The longest reply read.
const MAX_REPLY: usize = 16 * 1024;

const HANDSHAKE: u32 = 0;
const FRAME: u32 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u32 = 4;

pub fn available() -> bool {
    !APP_ID.is_empty()
}

/// Shows the status until the returned sender is dropped. Called just before the game starts: all pipe work is on its
/// own thread, which nothing waits for.
pub fn start(cfg: &Config, exe: &Path) -> Option<Sender<()>> {
    if !available() {
        return None;
    }
    let sixm = crate::sixm::loads(cfg, exe);
    if sixm {
        // SixM's is on until told otherwise; a choice already made (here or in its own menu) stays.
        let _ = crate::sixm::set_discord(cfg.discord, true);
    }
    let text = text(cfg, sixm).filter(|_| cfg.discord)?;
    let since = std::time::UNIX_EPOCH.elapsed().ok()?.as_secs();
    let (playing, ended) = channel();
    std::thread::spawn(move || {
        loop {
            for i in 0..10 {
                if let Ok(mut pipe) = open(i)
                    && session(&mut pipe, APP_ID, text, since, &ended, EVERY).is_ok()
                {
                    return;
                }
            }
            if ended.recv_timeout(EVERY) != Err(RecvTimeoutError::Timeout) {
                return;
            }
        }
    });
    Some(playing)
}

/// What the launcher shows for this session; `None` when SixM is in it, which shows its own.
fn text(cfg: &Config, sixm: bool) -> Option<&'static str> {
    if cfg.engine == Engine::Vodka && cfg.coop {
        Some("Co-op")
    } else if sixm {
        None
    } else {
        Some("Story mode")
    }
}

fn open(i: u8) -> Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    // 0 is SECURITY_ANONYMOUS: whoever made the pipe cannot act as the player.
    std::fs::OpenOptions::new().read(true).write(true).security_qos_flags(0).open(format!(r"\\.\pipe\discord-ipc-{i}"))
}

/// One connection: shows `text` until `ended`'s sender is gone, then clears it. An error: Discord went away.
fn session(p: &mut (impl Read + Write), app: &str, text: &str, since: u64, ended: &Receiver<()>, every: Duration) -> Result<()> {
    send(p, HANDSHAKE, json!({"v": 1, "client_id": app}).to_string().as_bytes())?;
    reply(p)?;
    let mut nonce = 0;
    loop {
        set(p, json!({"details": text, "timestamps": {"start": since}}), &mut nonce)?;
        if ended.recv_timeout(every) != Err(RecvTimeoutError::Timeout) {
            return set(p, Value::Null, &mut nonce);
        }
    }
}

fn set(p: &mut (impl Read + Write), activity: Value, nonce: &mut u64) -> Result<()> {
    *nonce += 1;
    let msg = json!({"cmd": "SET_ACTIVITY", "args": {"pid": std::process::id(), "activity": activity}, "nonce": nonce.to_string()});
    send(p, FRAME, msg.to_string().as_bytes())?;
    reply(p)
}

/// A message: its kind and length (both little-endian u32), then its JSON.
fn send(p: &mut impl Write, op: u32, data: &[u8]) -> Result<()> {
    p.write_all(&[&op.to_le_bytes()[..], &(data.len() as u32).to_le_bytes(), data].concat())
}

/// Reads up to Discord's answer, whose content is not used; pings on the way are answered.
fn reply(p: &mut (impl Read + Write)) -> Result<()> {
    loop {
        let mut head = [0; 8];
        p.read_exact(&mut head)?;
        let [a, b, c, d, len @ ..] = head;
        let len = u32::from_le_bytes(len) as usize;
        if len > MAX_REPLY {
            return Err(Error::new(ErrorKind::InvalidData, "reply too long"));
        }
        let mut data = vec![0; len];
        p.read_exact(&mut data)?;
        match u32::from_le_bytes([a, b, c, d]) {
            FRAME => return Ok(()),
            PING => send(p, PONG, &data)?,
            CLOSE => return Err(ErrorKind::ConnectionAborted.into()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Discord's side: what it answers, and what it was sent.
    struct Fake(Cursor<Vec<u8>>, Vec<u8>);

    impl Read for Fake {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
            self.0.read(buf)
        }
    }

    impl Write for Fake {
        fn write(&mut self, buf: &[u8]) -> Result<usize> {
            self.1.write(buf)
        }
        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }

    fn fake(answers: &[(u32, &str)]) -> Fake {
        let mut bytes = Vec::new();
        for (op, data) in answers {
            send(&mut bytes, *op, data.as_bytes()).unwrap();
        }
        Fake(Cursor::new(bytes), Vec::new())
    }

    fn sent(mut b: &[u8]) -> Vec<(u32, Value)> {
        let mut out = Vec::new();
        while !b.is_empty() {
            let word = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
            let end = 8 + word(4) as usize;
            out.push((word(0), serde_json::from_slice(&b[8..end]).unwrap()));
            b = &b[end..];
        }
        out
    }

    #[test]
    fn shows_the_status_answers_a_ping_and_clears_at_the_end() {
        let mut p = fake(&[(FRAME, "{}"), (PING, "7"), (FRAME, "{}"), (FRAME, "{}")]);
        let (playing, ended) = channel();
        drop(playing);
        session(&mut p, "42", "Story mode", 1000, &ended, EVERY).unwrap();
        let sent = sent(&p.1);
        assert_eq!(sent[0], (HANDSHAKE, json!({"v": 1, "client_id": "42"})));
        assert_eq!(sent[1].0, FRAME);
        assert_eq!(sent[1].1["cmd"], "SET_ACTIVITY");
        // The whole activity: nothing else (a server, a name, a button) goes out.
        assert_eq!(sent[1].1["args"]["activity"], json!({"details": "Story mode", "timestamps": {"start": 1000}}));
        assert_eq!(sent[2], (PONG, json!(7)));
        assert_eq!(sent[3].1["args"]["activity"], Value::Null);
        assert_eq!(sent.len(), 4);
    }

    #[test]
    fn a_discord_that_closes_refuses_or_answers_too_much_ends_the_session() {
        let (_playing, ended) = channel();
        let run = |p: &mut Fake| session(p, "42", "Co-op", 0, &ended, Duration::ZERO).unwrap_err().kind();
        assert_eq!(run(&mut fake(&[(FRAME, "{}"), (FRAME, "{}")])), ErrorKind::UnexpectedEof, "closed mid-game");
        assert_eq!(run(&mut fake(&[(CLOSE, "{}")])), ErrorKind::ConnectionAborted);
        let mut huge = fake(&[]);
        huge.0 = Cursor::new([FRAME.to_le_bytes(), u32::MAX.to_le_bytes()].concat());
        assert_eq!(run(&mut huge), ErrorKind::InvalidData);
    }

    #[test]
    fn each_mode_has_its_words_and_sixm_keeps_its_own() {
        let cfg = |engine, coop| Config { engine, coop, sixm_server: "secret.example:1".into(), ..Config::default() };
        assert_eq!(text(&cfg(Engine::Vodka, false), false), Some("Story mode"));
        assert_eq!(text(&cfg(Engine::Vodka, false), true), None);
        assert_eq!(text(&cfg(Engine::Vodka, true), false), Some("Co-op"));
        assert_eq!(text(&cfg(Engine::NvidiaRt, true), false), Some("Story mode"), "co-op is VODKA's only");
        assert!(!Config::default().discord, "off until chosen");
    }
}
