//! Streaming-first BitTorrent for kobload: an engine that fetches what a viewer needs next, and an
//! optional WireGuard tunnel that carries its traffic without touching the machine's routes.
//!
//! Both are vendored (see `UPSTREAM.md`). Private torrents are not for this engine: trackers
//! allow known clients only, and it announces as itself.

pub use torrentplayer_net as net;
pub use torrentplayer_swarm as swarm;
