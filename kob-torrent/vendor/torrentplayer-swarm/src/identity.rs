// SPDX-License-Identifier: MIT OR Apache-2.0

//! How the engine names itself to peers and trackers. Never another client's name: trackers
//! and peers ban clients that pose as one they are not.

pub(crate) const USER_AGENT: &str = "kob-torrent/0.1.0";
/// Starts the peer id, in the Azureus style.
const PEER_ID_PREFIX: &[u8; 8] = b"-KB0100-";

/// The prefix followed by 12 random alphanumerics.
pub(crate) fn generate_peer_id() -> [u8; 20] {
    const ALPHABET: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let mut id = [b'0'; 20];
    id[..8].copy_from_slice(PEER_ID_PREFIX);
    let mut random = [0u8; 12];
    // Falling back to a fixed suffix only weakens peer-id uniqueness, not security.
    let _ = getrandom::fill(&mut random);
    for (slot, r) in id[8..].iter_mut().zip(random) {
        *slot = ALPHABET[usize::from(r) % ALPHABET.len()];
    }
    id
}
