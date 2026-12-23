// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(missing_docs, clippy::unwrap_used)]

use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use torrentplayer_swarm::{Counts, Swarm, SwarmConfig};
use url::Url;

/// A tracker that knows `counts` (seeders, leechers) of a torrent by its hash's first byte.
async fn tracker(counts: fn(u8) -> (u32, u32)) -> Url {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let url = format!("udp://{}/announce", socket.local_addr().unwrap());
    tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        loop {
            let (n, from) = socket.recv_from(&mut buf).await.unwrap();
            let action = u32::from_be_bytes(buf[8..12].try_into().unwrap());
            let mut reply = action.to_be_bytes().to_vec();
            reply.extend_from_slice(&buf[12..16]);
            if action == 0 {
                reply.extend_from_slice(&7u64.to_be_bytes());
            } else {
                assert_eq!((action, &buf[..8]), (2, &7u64.to_be_bytes()[..]));
                assert!(n <= 1400, "fits a tunnel's packets: {n}");
                for hash in buf[16..n].chunks_exact(20) {
                    let (seeders, leechers) = counts(hash[0]);
                    for value in [seeders, 0, leechers] {
                        reply.extend_from_slice(&value.to_be_bytes());
                    }
                }
            }
            socket.send_to(&reply, from).await.unwrap();
        }
    });
    Url::parse(&url).unwrap()
}

#[tokio::test]
async fn scrapes_every_torrent_and_keeps_the_best_count() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = SwarmConfig::new(dir.path().to_path_buf());
    cfg.enable_dht = false;
    cfg.allow_local_trackers = true;
    let swarm = Swarm::start(cfg).await.unwrap();
    let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let trackers = [
        tracker(|b| (u32::from(b), 1)).await,
        tracker(|b| (if b == 3 { 900 } else { 0 }, 5)).await,
        Url::parse(&format!("udp://{}", silent.local_addr().unwrap())).unwrap(),
        Url::parse("http://127.0.0.1:1/announce").unwrap(),
    ];
    let hashes: Vec<[u8; 20]> = (0..150).map(|b| [b; 20]).collect();
    let begun = Instant::now();
    let found = swarm
        .scrape(&trackers, &hashes, Duration::from_millis(500))
        .await;
    assert!(begun.elapsed() < Duration::from_secs(2));
    assert_eq!(found.len(), 150);
    let counts = |seeders, leechers| Counts { seeders, leechers };
    assert_eq!(found[&[3; 20]], counts(900, 5));
    assert_eq!(found[&[149; 20]], counts(149, 5));

    let none = swarm
        .scrape(&trackers[2..], &hashes, Duration::from_millis(100))
        .await;
    assert!(none.is_empty(), "no answer is not zero seeders");
}
