// Optional, anonymous "this copy is still installed" ping.
//
// It is off until the user agrees (first-run prompt or Settings). When on, the
// app sends one tiny request per day with three facts: a random install id,
// the app version and the operating system. Nothing about the hardware, games,
// files or the user is sent, and the id is deleted when the user turns it off.
// The server only keeps "last seen" per id to count active installs.

use anyhow::{Context, Result};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Where the ping goes (a Cloudflare Worker that stores `last_seen` per id).
pub const PING_URL: &str = "https://flat-sound-175f.gologah.workers.dev/ping";

/// At most one ping per this many seconds.
pub const INTERVAL_SECS: u64 = 24 * 60 * 60;

/// Seconds since the Unix epoch (0 if the clock is before it).
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Whether a ping is due. A `last` in the future (clock moved back) counts as due.
pub fn due(last: u64, now: u64) -> bool {
    last > now || now - last >= INTERVAL_SECS
}

/// A random version-4 UUID. It only has to be unique and unguessable enough to
/// tell installs apart, so std's randomly seeded hasher plus the clock and
/// process id are mixed through SHA-256 instead of adding a dependency.
pub fn new_install_id() -> String {
    let mut seed = Sha256::new();
    for _ in 0..4 {
        seed.update(RandomState::new().build_hasher().finish().to_le_bytes());
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    seed.update(nanos.to_le_bytes());
    seed.update(std::process::id().to_le_bytes());
    let digest = seed.finalize();
    let mut b = [0u8; 16];
    b.copy_from_slice(&digest[..16]);
    b[6] = (b[6] & 0x0f) | 0x40; // version 4
    b[8] = (b[8] & 0x3f) | 0x80; // RFC 4122 variant
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// Whether `id` has the shape the server accepts (a lowercase UUID).
pub fn is_valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(&c),
        })
}

/// The exact JSON that is sent. Kept in one place so it can be shown to users.
pub fn payload(id: &str) -> Value {
    json!({
        "id": id,
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
    })
}

/// Send one ping. Blocking; call it from a background thread.
pub fn send(id: &str) -> Result<()> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent(concat!("gologah/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    agent
        .post(PING_URL)
        .send_json(payload(id))
        .context("usage ping failed")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_valid_v4_uuids_and_differ() {
        let a = new_install_id();
        let b = new_install_id();
        assert!(is_valid_id(&a) && is_valid_id(&b));
        assert_ne!(a, b);
        assert_eq!(a.as_bytes()[14], b'4'); // version nibble
        assert!(matches!(a.as_bytes()[19], b'8' | b'9' | b'a' | b'b')); // variant
    }

    #[test]
    fn rejects_malformed_ids() {
        assert!(!is_valid_id(""));
        assert!(!is_valid_id("123e4567-e89b-12d3-a456-42661417400")); // short
        assert!(!is_valid_id("123E4567-E89B-12D3-A456-426614174000")); // upper case
        assert!(!is_valid_id("123e4567_e89b_12d3_a456_426614174000"));
        assert!(is_valid_id("123e4567-e89b-12d3-a456-426614174000"));
    }

    #[test]
    fn at_most_one_ping_a_day() {
        let day = INTERVAL_SECS;
        assert!(due(0, 1_000_000));
        assert!(!due(1_000_000, 1_000_000 + day - 1));
        assert!(due(1_000_000, 1_000_000 + day));
        assert!(due(2_000_000, 1_000_000)); // clock went backwards
    }

    #[test]
    fn payload_has_only_id_version_and_os() {
        let v = payload("123e4567-e89b-12d3-a456-426614174000");
        let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["id", "os", "version"]);
    }
}
