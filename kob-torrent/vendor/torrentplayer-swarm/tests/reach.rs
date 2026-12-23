// SPDX-License-Identifier: MIT OR Apache-2.0

//! Peers that plain TCP does not reach: ones that insist on encryption, and ones only on uTP.

// Test code: panicking on failure is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use librqbit::spawn_utils::BlockingSpawner;
use librqbit::{
    AddTorrent, AddTorrentOptions, CreateTorrentOptions, ListenerMode, ListenerOptions, Session,
    SessionOptions, create_torrent,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use torrentplayer_net::{IncomingConfig, Network, NetworkConfig, NetworkOptions};
use torrentplayer_swarm::{Magnet, Metainfo, Swarm, SwarmConfig, Torrent};

const LEN: usize = 6 * 1024 * 1024;

struct Seeder {
    _session: Arc<Session>,
    _dir: tempfile::TempDir,
    addr: SocketAddr,
    data: Vec<u8>,
    torrent: Vec<u8>,
}

async fn seeder(mode: ListenerMode) -> Seeder {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
    let dir = tempfile::tempdir().unwrap();
    let mut data = vec![0; LEN];
    getrandom::fill(&mut data).unwrap();
    let file = dir.path().join("lecture.mp4");
    tokio::fs::write(&file, &data).await.unwrap();
    let options = CreateTorrentOptions {
        name: None,
        trackers: Vec::new(),
        piece_length: Some(64 * 1024),
    };
    let created = create_torrent(&file, options, &BlockingSpawner::new(2))
        .await
        .unwrap();
    let torrent = created.as_bytes().unwrap();
    let session = Session::new_with_opts(
        dir.path().to_path_buf(),
        SessionOptions {
            dht: None,
            disable_trackers: true,
            disable_local_service_discovery: true,
            listen: Some(ListenerOptions {
                mode,
                listen_addr: (Ipv4Addr::LOCALHOST, 0).into(),
                ..ListenerOptions::default()
            }),
            ..SessionOptions::default()
        },
    )
    .await
    .unwrap();
    let handle = session
        .add_torrent(
            AddTorrent::from_bytes(torrent.clone()),
            Some(AddTorrentOptions {
                overwrite: true,
                output_folder: Some(dir.path().to_string_lossy().into_owned()),
                ..AddTorrentOptions::default()
            }),
        )
        .await
        .unwrap()
        .into_handle()
        .unwrap();
    handle.wait_until_initialized().await.unwrap();
    Seeder {
        addr: session.listen_addr().unwrap(),
        _session: session,
        _dir: dir,
        data,
        torrent: torrent.to_vec(),
    }
}

async fn swarm(change: impl FnOnce(&mut SwarmConfig)) -> (Swarm, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = SwarmConfig::new(dir.path().to_path_buf());
    cfg.enable_trackers = false;
    change(&mut cfg);
    (Swarm::start(cfg).await.unwrap(), dir)
}

async fn read_whole(torrent: &Torrent, data: &[u8]) {
    let mut all = Vec::new();
    let read = torrent.reader(0).unwrap().read_to_end(&mut all).await;
    read.unwrap();
    assert!(all == data, "the bytes differ from the seeded file");
}

async fn network() -> Network {
    let options = NetworkOptions {
        loopback_only: true,
        ..NetworkOptions::default()
    };
    Network::start(NetworkConfig::default(), options)
        .await
        .unwrap()
}

/// Forwards to `peer`, but hangs up on whoever sends a plain handshake, counting them.
async fn only_encrypted(peer: SocketAddr) -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let refused = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&refused);
    tokio::spawn(async move {
        while let Ok((mut from, _)) = listener.accept().await {
            let mut first = [0; 20];
            if from.read_exact(&mut first).await.is_err() {
                continue;
            }
            if &first[1..] == b"BitTorrent protocol" {
                count.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let mut to = TcpStream::connect(peer).await.unwrap();
            to.write_all(&first).await.unwrap();
            tokio::spawn(async move { tokio::io::copy_bidirectional(&mut from, &mut to).await });
        }
    });
    (addr, refused)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_that_insists_on_encryption_is_reached_both_ways() {
    tokio::time::timeout(Duration::from_secs(60), async {
        let source = seeder(ListenerMode::TcpOnly).await;
        let meta = || Metainfo::from_bytes(&source.torrent).unwrap();
        let net = network().await;
        net.set_incoming(IncomingConfig {
            enabled: true,
            port: 0,
            upnp: false,
        });
        let (seeding, _seed_dir) = swarm(|cfg| {
            cfg.network = Some(net.clone());
            cfg.accept_incoming = true;
        })
        .await;
        let seeded = seeding.add(meta(), vec![source.addr]).unwrap();
        seeded.set_upload_enabled(true);
        read_whole(&seeded, &source.data).await;
        let port = loop {
            if let Some(port) = net.incoming_port() {
                break port;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };

        let (addr, refused) = only_encrypted((Ipv4Addr::LOCALHOST, port).into()).await;
        let (leeching, _dir) = swarm(|_| {}).await;
        let torrent = leeching.add(meta(), vec![addr]).unwrap();
        read_whole(&torrent, &source.data).await;
        assert_eq!(refused.load(Ordering::Relaxed), 1);
        leeching.shutdown();
        seeding.shutdown();
        net.shutdown();
    })
    .await
    .expect("timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_only_on_utp_is_reached_directly_and_through_the_network() {
    let source = seeder(ListenerMode::UtpOnly).await;
    let net = network().await;
    for (network, hangs_up_on_tcp) in [(None, false), (Some(net.clone()), false), (None, true)] {
        let _front = if hangs_up_on_tcp {
            let front = TcpListener::bind(source.addr).await.unwrap();
            Some(tokio::spawn(async move {
                while front.accept().await.is_ok() {}
            }))
        } else {
            None
        };
        tokio::time::timeout(Duration::from_secs(30), async {
            let (swarm, _dir) = swarm(|cfg| {
                cfg.enable_utp = true;
                cfg.network = network;
            })
            .await;
            let link = format!(
                "magnet:?xt=urn:btih:{}&x.pe={}",
                Metainfo::from_bytes(&source.torrent)
                    .unwrap()
                    .info_hash_hex(),
                source.addr
            );
            let magnet = Magnet::parse(&link).unwrap();
            let found = swarm
                .fetch_metadata(&magnet, Duration::from_secs(10))
                .await
                .unwrap();
            let torrent = swarm.add(found.meta, found.peers).unwrap();
            read_whole(&torrent, &source.data).await;
            swarm.shutdown();
        })
        .await
        .expect("timed out");
    }
    net.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn utp_stops_with_the_network() {
    let source = seeder(ListenerMode::UtpOnly).await;
    let net = network().await;
    let (swarm, _dir) = swarm(|cfg| {
        cfg.enable_utp = true;
        cfg.network = Some(net.clone());
    })
    .await;
    let meta = Metainfo::from_bytes(&source.torrent).unwrap();
    let torrent = swarm.add(meta, vec![source.addr]).unwrap();
    let wait = |want: usize| {
        let torrent = &torrent;
        async move {
            while torrent.stats().peers_live != want {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait(1))
        .await
        .expect("connects");
    net.apply(NetworkConfig {
        hold: Some("switching".into()),
        ..NetworkConfig::default()
    })
    .unwrap();
    tokio::time::timeout(Duration::from_secs(5), wait(0))
        .await
        .expect("a held network closes uTP peers");
    swarm.shutdown();
    net.shutdown();
}
