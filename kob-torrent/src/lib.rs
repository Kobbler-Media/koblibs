//! Streaming-first BitTorrent for kobload: an engine that fetches what a viewer needs next, and an
//! optional WireGuard tunnel that carries its traffic without touching the machine's routes.
//!
//! Both are vendored (see `UPSTREAM.md`). Many private trackers allow known clients only, and this
//! engine announces as itself, so a private torrent is refused unless the caller asks for it.

pub use torrentplayer_net as net;
pub use torrentplayer_swarm as swarm;
