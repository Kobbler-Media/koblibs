//! How soon real torrents play, and how soon after a seek: `seek_bench <work dir> <torrent>...`.
//! Direct, or through the `wg-quick` file named by `WG`. Prints one JSON line per torrent.

use std::io::SeekFrom;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use kob_torrent::net::{Network, NetworkConfig, NetworkMode, NetworkOptions, WireGuardConfig};
use kob_torrent::swarm::{FileReader, Metainfo, Swarm, SwarmConfig};
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};
use tokio::time::timeout_at;

const PLAYABLE: usize = 8 << 20;
const LIMIT: Duration = Duration::from_secs(45);
const KEEP_READING: Duration = Duration::from_secs(5);

async fn measure(reader: &mut FileReader, at: u64) -> String {
    let started = Instant::now();
    let mut buf = vec![0; 1 << 18];
    let (mut first, mut playable, mut got) = (None, None, 0);
    reader.seek(SeekFrom::Start(at)).await.unwrap();
    let mut stop = started + LIMIT;
    while let Ok(Ok(n @ 1..)) = timeout_at(stop.into(), reader.read(&mut buf)).await {
        got += n;
        first.get_or_insert(started.elapsed().as_secs_f64());
        if got >= PLAYABLE && playable.is_none() {
            playable = Some(started.elapsed().as_secs_f64());
            stop = Instant::now() + KEEP_READING;
        }
    }
    let show = |v: Option<f64>| v.map_or("null".to_owned(), |v| format!("{v:.2}"));
    #[allow(clippy::cast_precision_loss)]
    let rate = got as f64 / 1e6 / started.elapsed().as_secs_f64();
    format!("[{},{},{rate:.2}]", show(first), show(playable))
}

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let work = PathBuf::from(args.next().expect("a work dir"));
    let mode = match std::env::var("WG") {
        Ok(path) => {
            let text = std::fs::read_to_string(path).unwrap();
            NetworkMode::WireGuard(WireGuardConfig::parse(&text).unwrap().0)
        }
        Err(_) => NetworkMode::Direct,
    };
    let config = NetworkConfig {
        mode,
        ..NetworkConfig::default()
    };
    let network = Network::start(config, NetworkOptions::default())
        .await
        .unwrap();
    network.settled(Duration::from_secs(10)).await;
    let mut config = SwarmConfig::new(work.join("swarm"));
    config.network = Some(network);
    config.enable_dht = true;
    config.enable_web_seeds = false;
    config.peer_limit = 80;
    config.max_connecting = 48;
    let swarm = Swarm::start(config).await.unwrap();
    for path in args {
        let meta = Metainfo::from_bytes(&std::fs::read(&path).unwrap()).unwrap();
        let files = meta.files.iter().enumerate();
        let (file, len) = files.map(|(i, f)| (i, f.len)).max_by_key(|f| f.1).unwrap();
        let torrent = swarm.add(meta, vec![]).unwrap();
        torrent.select_file(file).unwrap();
        let mut reader = torrent.reader(file).unwrap();
        let mut runs = Vec::new();
        for percent in [0, 55, 85, 30] {
            runs.push(measure(&mut reader, len * percent / 100).await);
        }
        let stats = torrent.stats();
        println!(
            "{{\"torrent\":{path:?},\"runs\":[{}],\"peers\":{},\"wasted_mb\":{}}}",
            runs.join(","),
            stats.peers_live,
            stats.wasted_bytes / 1_000_000
        );
        drop(reader);
        torrent.stop();
    }
}
