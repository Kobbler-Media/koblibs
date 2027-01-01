// SPDX-License-Identifier: MIT OR Apache-2.0

//! Private torrents (BEP 27): peers come only from the torrent's tracker, which hears from us
//! once, and what it says when it turns us away can be read.

// Test code: panicking on failure is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use torrentplayer_swarm::{Metainfo, MetainfoError, Swarm, SwarmConfig};

const WELCOME: &str = "d8:intervali60e5:peers0:e";
const REFUSAL: &str = "d14:failure reason14:unknown cliente";

/// An HTTP tracker that gives everyone the same answer, and the request lines it got.
async fn tracker(answer: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = format!("http://{}/announce", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let requests = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let requests = Arc::clone(&requests);
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.ends_with(b"\r\n\r\n") {
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    request.extend_from_slice(&buf[..n]);
                }
                let request = String::from_utf8_lossy(&request).into_owned();
                let line = request.lines().next().unwrap_or_default().to_owned();
                requests.lock().unwrap().push(line);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    (url, seen)
}

fn private_torrent(trackers: &[String]) -> Vec<u8> {
    let list: String = trackers
        .iter()
        .map(|t| format!("l{}:{t}e", t.len()))
        .collect();
    let mut bytes = format!(
        "d13:announce-listl{list}e4:infod6:lengthi16384e4:name5:a.mp412:piece lengthi16384e6:pieces20:"
    )
    .into_bytes();
    bytes.extend_from_slice(&[7; 20]);
    bytes.extend_from_slice(b"7:privatei1eee");
    bytes
}

fn private_meta(trackers: &[String]) -> Metainfo {
    Metainfo::from_bytes_allowing_private(&private_torrent(trackers)).unwrap()
}

async fn swarm() -> (Swarm, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = SwarmConfig::new(dir.path().to_path_buf());
    cfg.allow_local_trackers = true;
    (Swarm::start(cfg).await.unwrap(), dir)
}

async fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while !ok() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting until {what}"));
}

#[test]
fn a_private_torrent_is_taken_only_when_asked_for() {
    let bytes = private_torrent(&[]);
    assert!(matches!(
        Metainfo::from_bytes(&bytes),
        Err(MetainfoError::Private)
    ));
    assert!(
        Metainfo::from_bytes_allowing_private(&bytes)
            .unwrap()
            .private
    );
}

#[tokio::test]
async fn only_the_first_tracker_that_answers_hears_from_us() {
    let (first, at_first) = tracker(WELCOME).await;
    let (second, at_second) = tracker(WELCOME).await;
    let (swarm, _dir) = swarm().await;
    let torrent = swarm
        .add(private_meta(&[first, second]), Vec::new())
        .unwrap();
    wait_until("the first tracker is told", || {
        !at_first.lock().unwrap().is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(at_second.lock().unwrap().is_empty());
    assert_eq!(torrent.tracker_error(), None);
    swarm.shutdown_async().await;
}

#[tokio::test]
async fn the_next_tracker_is_told_when_one_turns_us_away() {
    let (first, at_first) = tracker(REFUSAL).await;
    let (second, at_second) = tracker(WELCOME).await;
    let (swarm, _dir) = swarm().await;
    let torrent = swarm
        .add(private_meta(&[first, second]), Vec::new())
        .unwrap();
    wait_until("the second tracker is told", || {
        !at_second.lock().unwrap().is_empty()
    })
    .await;
    assert!(at_second.lock().unwrap()[0].contains("event=started"));
    assert_eq!(at_first.lock().unwrap().len(), 1);
    wait_until("the refusal is forgotten", || {
        torrent.tracker_error().is_none()
    })
    .await;
    swarm.shutdown_async().await;
}

#[tokio::test]
async fn a_refusal_by_every_tracker_can_be_read() {
    let (url, _) = tracker(REFUSAL).await;
    let (swarm, _dir) = swarm().await;
    let torrent = swarm.add(private_meta(&[url]), Vec::new()).unwrap();
    wait_until("the refusal is known", || torrent.tracker_error().is_some()).await;
    assert_eq!(
        torrent.tracker_error().as_deref(),
        Some("the tracker refused: unknown client")
    );
    swarm.shutdown_async().await;
}

async fn read_frame(stream: &mut TcpStream) -> Vec<u8> {
    let mut len = [0u8; 4];
    stream.read_exact(&mut len).await.unwrap();
    let mut frame = vec![0u8; u32::from_be_bytes(len) as usize];
    stream.read_exact(&mut frame).await.unwrap();
    frame
}

#[tokio::test]
async fn peer_exchange_is_neither_offered_nor_used() {
    let peer = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let named = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let SocketAddr::V4(named_addr) = named.local_addr().unwrap() else {
        panic!("bound to IPv4");
    };
    let (swarm, _dir) = swarm().await;
    let meta = private_meta(&[]);
    let info_hash = meta.info_hash;
    let torrent = swarm.add(meta, vec![peer.local_addr().unwrap()]).unwrap();

    let talk = async {
        let (mut stream, _) = peer.accept().await.unwrap();
        let mut theirs = [0u8; 68];
        stream.read_exact(&mut theirs).await.unwrap();
        let mut ours = [0u8; 68];
        ours[0] = 19;
        ours[1..20].copy_from_slice(b"BitTorrent protocol");
        ours[25] = 0x10;
        ours[28..48].copy_from_slice(&info_hash);
        ours[48..68].copy_from_slice(b"-XX0000-pexpeer00000");
        stream.write_all(&ours).await.unwrap();
        let hello = loop {
            let frame = read_frame(&mut stream).await;
            if frame.first() == Some(&20) {
                break frame;
            }
        };
        assert!(!hello.windows(6).any(|w| w == b"ut_pex"), "{hello:?}");

        let mut pex = vec![20, 1];
        pex.extend_from_slice(b"d5:added6:");
        pex.extend_from_slice(&named_addr.ip().octets());
        pex.extend_from_slice(&named_addr.port().to_be_bytes());
        pex.extend_from_slice(b"7:added.f1:\x02e");
        let len = u32::try_from(pex.len()).unwrap();
        stream.write_all(&len.to_be_bytes()).await.unwrap();
        stream.write_all(&pex).await.unwrap();
        tokio::time::timeout(Duration::from_secs(1), named.accept())
            .await
            .expect_err("a peer named through peer exchange was dialled");
    };
    tokio::time::timeout(Duration::from_secs(20), talk)
        .await
        .unwrap();
    assert_eq!(torrent.stats().peers_seen, 1);
    swarm.shutdown_async().await;
}
