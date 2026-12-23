// SPDX-License-Identifier: MIT OR Apache-2.0

//! Magnet links (BEP 9).

use std::net::SocketAddr;

use url::Url;

/// Most trackers and peers kept from a link, each.
const MAX_LISTED: usize = 64;

/// A magnet link to a v1 torrent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Magnet {
    /// The torrent's info hash.
    pub info_hash: [u8; 20],
    /// The display name it suggests.
    pub name: Option<String>,
    /// Announce URLs (http, https, udp), deduplicated.
    pub trackers: Vec<Url>,
    /// Peers it names (`x.pe`), as addresses.
    pub peers: Vec<SocketAddr>,
}

/// Why a magnet link cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MagnetError {
    /// Not a `magnet:` URL.
    #[error("not a magnet link")]
    NotMagnet,
    /// No (valid) `urn:btih:` topic: v2-only torrents are not supported.
    #[error("the magnet link has no usable info hash")]
    NoInfoHash,
}

impl Magnet {
    /// Parses a `magnet:` link.
    ///
    /// # Errors
    ///
    /// Returns an error if it is not one, or names no v1 torrent.
    pub fn parse(link: &str) -> Result<Self, MagnetError> {
        let url = Url::parse(link.trim()).map_err(|_| MagnetError::NotMagnet)?;
        if url.scheme() != "magnet" {
            return Err(MagnetError::NotMagnet);
        }
        let mut info_hash = None;
        let mut name = None;
        let mut trackers: Vec<Url> = Vec::new();
        let mut peers = Vec::new();
        for (key, value) in url.query_pairs() {
            // Repeated keys may be numbered: `tr.1`.
            match key.split_once('.').map_or(&*key, |(k, _)| k) {
                "xt" => {
                    let hash = value.strip_prefix("urn:btih:").and_then(parse_hash);
                    info_hash = info_hash.or(hash);
                }
                "dn" if !value.is_empty() => name = Some(value.into_owned()),
                "tr" => {
                    if let Ok(tracker) = Url::parse(&value)
                        && matches!(tracker.scheme(), "http" | "https" | "udp")
                        && trackers.len() < MAX_LISTED
                        && !trackers.contains(&tracker)
                    {
                        trackers.push(tracker);
                    }
                }
                "x" if key == "x.pe" && peers.len() < MAX_LISTED => {
                    peers.extend(value.parse::<SocketAddr>());
                }
                _ => {}
            }
        }
        Ok(Self {
            info_hash: info_hash.ok_or(MagnetError::NoInfoHash)?,
            name,
            trackers,
            peers,
        })
    }
}

/// 40 hex digits, or 32 base32 ones in old links.
fn parse_hash(text: &str) -> Option<[u8; 20]> {
    let bits = match text.len() {
        40 => 4,
        32 => 5,
        _ => return None,
    };
    let mut hash = [0; 20];
    let (mut pending, mut count, mut at) = (0_u32, 0, 0);
    for c in text.chars() {
        let digit = if bits == 4 {
            c.to_digit(16)?
        } else {
            match c.to_ascii_uppercase() {
                c @ 'A'..='Z' => u32::from(c) - u32::from('A'),
                c @ '2'..='7' => u32::from(c) - u32::from('2') + 26,
                _ => return None,
            }
        };
        pending = pending << bits | digit;
        count += bits;
        if count >= 8 {
            count -= 8;
            hash[at] = (pending >> count & 0xff) as u8;
            at += 1;
        }
    }
    Some(hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hashes_names_trackers_and_peers() {
        let hex = Magnet::parse(
            "magnet:?xt=urn:btih:0123456789ABCDEF0123456789abcdef01234567&dn=Big+Buck%20Bunny\
             &tr=udp%3A%2F%2Ft.example%3A6969&tr.1=http://h.example/announce&tr=wss://no.example\
             &tr=udp://t.example:6969&x.pe=8.8.8.8:51413&x.pe=host.example:1",
        )
        .unwrap();
        assert_eq!(hex.info_hash[..4], [0x01, 0x23, 0x45, 0x67]);
        assert_eq!(hex.info_hash[19], 0x67);
        assert_eq!(hex.name.as_deref(), Some("Big Buck Bunny"));
        let trackers: Vec<&str> = hex.trackers.iter().map(Url::as_str).collect();
        assert_eq!(
            trackers,
            ["udp://t.example:6969", "http://h.example/announce"]
        );
        assert_eq!(hex.peers, ["8.8.8.8:51413".parse().unwrap()]);

        let base32 = Magnet::parse("magnet:?xt=urn:btih:AERUKZ4JVPG66AJDIVTYTK6N54ASGRLH").unwrap();
        assert_eq!(base32.info_hash, hex.info_hash);
    }

    #[test]
    fn refuses_what_names_no_v1_torrent() {
        for (link, error) in [
            ("https://example.org/a.torrent", MagnetError::NotMagnet),
            ("nonsense", MagnetError::NotMagnet),
            ("magnet:?dn=x", MagnetError::NoInfoHash),
            ("magnet:?xt=urn:btih:zz", MagnetError::NoInfoHash),
            ("magnet:?xt=urn:btmh:1220aa", MagnetError::NoInfoHash),
        ] {
            assert_eq!(Magnet::parse(link), Err(error), "{link}");
        }
    }
}
