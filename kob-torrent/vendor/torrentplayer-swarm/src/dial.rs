// SPDX-License-Identifier: MIT OR Apache-2.0

//! Reaching a peer: TCP and uTP side by side, and encrypted if the peer insists on it.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::AsyncReadExt as _;
use tokio::net::TcpStream;
use torrentplayer_net::Lease;

use crate::mse;
use crate::peer::PeerError;
use crate::stream::PeerStream;
use crate::torrent::SwarmConfig;
use crate::utp::Utp;
use crate::wire::{self, HANDSHAKE_LEN};

/// TCP's head start: most peers take both, and it is the faster one.
const TCP_FIRST: Duration = Duration::from_millis(250);

type Opened = Result<(PeerStream, Option<Lease>), PeerError>;

/// A peer that completed the handshake.
pub(crate) struct Connected {
    pub(crate) stream: PeerStream,
    pub(crate) lease: Option<Lease>,
    pub(crate) peer_id: [u8; 20],
    /// Whether it supports the extension protocol.
    pub(crate) extensions: bool,
    pub(crate) encrypted: bool,
}

pub(crate) struct Dialer {
    pub(crate) cfg: Arc<SwarmConfig>,
    utp: Option<Utp>,
}

impl Dialer {
    pub(crate) fn new(cfg: Arc<SwarmConfig>) -> Self {
        let utp = cfg.enable_utp.then(|| Utp::new(cfg.network.clone()));
        Self { cfg, utp }
    }

    /// Connects to `addr` (each way of reaching it gets `timeout`) and exchanges handshakes,
    /// `encrypted` or not. A peer that hangs up on that is tried every other way at once. Calls
    /// `opened` when the first connection is made, or failed.
    pub(crate) async fn connect(
        &self,
        addr: SocketAddr,
        timeout: Duration,
        info_hash: &[u8; 20],
        our_id: &[u8; 20],
        encrypted: bool,
        opened: impl FnOnce(bool),
    ) -> Result<Connected, PeerError> {
        let first = self.open(addr, timeout).await;
        opened(first.is_ok());
        let shake = |stream, encrypted| self.handshake(stream, info_hash, our_id, encrypted);
        let shaken = shake(first?, encrypted).await;
        if !matches!(shaken, Err(PeerError::HungUp)) {
            return shaken;
        }
        let timeout = self.cfg.connect_timeout;
        let tcp = async { shake(self.open_tcp(addr, timeout).await?, !encrypted).await };
        // Clients that take only uTP often still accept TCP, to hang up.
        let utp = async {
            let shaken = shake(self.open_utp(addr, timeout).await?, encrypted).await;
            if !matches!(shaken, Err(PeerError::HungUp)) {
                return shaken;
            }
            shake(self.open_utp(addr, timeout).await?, !encrypted).await
        };
        // Rare, and too large to carry in every peer's task.
        Box::pin(either(tcp, utp)).await
    }

    async fn open(&self, addr: SocketAddr, timeout: Duration) -> Opened {
        let tcp = self.open_tcp(addr, timeout);
        if self.utp.is_none() {
            return tcp.await;
        }
        tokio::pin!(tcp);
        match tokio::time::timeout(TCP_FIRST, &mut tcp).await {
            Ok(Ok(opened)) => Ok(opened),
            Ok(Err(error)) => self.open_utp(addr, timeout).await.or(Err(error)),
            Err(_) => either(tcp, self.open_utp(addr, timeout)).await,
        }
    }

    async fn open_utp(&self, addr: SocketAddr, timeout: Duration) -> Opened {
        let utp = self.utp.as_ref().ok_or(PeerError::HungUp)?;
        Ok(tokio::time::timeout(timeout, utp.connect(addr))
            .await
            .map_err(|_| PeerError::Timeout)??)
    }

    async fn open_tcp(&self, addr: SocketAddr, timeout: Duration) -> Opened {
        let (tcp, lease) = if let Some(network) = &self.cfg.network {
            // A proxy makes its own connection to the peer after ours, so allow it twice as long.
            let limit = if network.policy().protected {
                timeout * 2
            } else {
                timeout
            };
            let (tcp, lease) = tokio::time::timeout(limit, network.connect(addr))
                .await
                .map_err(|_| PeerError::Timeout)??;
            (tcp, Some(lease))
        } else {
            let tcp = tokio::time::timeout(timeout, TcpStream::connect(addr))
                .await
                .map_err(|_| PeerError::Timeout)??;
            (tcp, None)
        };
        tcp.set_nodelay(true)?;
        Ok((tcp.into(), lease))
    }

    async fn handshake(
        &self,
        (stream, lease): (PeerStream, Option<Lease>),
        info_hash: &[u8; 20],
        our_id: &[u8; 20],
        encrypted: bool,
    ) -> Result<Connected, PeerError> {
        let exchange = exchange(stream, info_hash, our_id, encrypted);
        let (stream, theirs) = tokio::time::timeout(self.cfg.handshake_timeout, exchange)
            .await
            .map_err(|_| PeerError::Timeout)?
            .map_err(|error| match error.kind() {
                io::ErrorKind::UnexpectedEof
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::BrokenPipe => PeerError::HungUp,
                _ => PeerError::Io(error),
            })?;
        let peer_id = wire::check_handshake(&theirs, info_hash)?;
        if peer_id == *our_id {
            return Err(PeerError::SelfConnection);
        }
        Ok(Connected {
            stream,
            lease,
            peer_id,
            extensions: wire::supports_extensions(&theirs),
            encrypted,
        })
    }
}

/// Whichever succeeds first, or how `a` failed.
async fn either<T, E>(
    a: impl Future<Output = Result<T, E>>,
    b: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    tokio::pin!(a, b);
    tokio::select! {
        done = &mut a => match done {
            Ok(done) => Ok(done),
            Err(error) => b.await.or(Err(error)),
        },
        done = &mut b => match done {
            Ok(done) => Ok(done),
            Err(_) => a.await,
        },
    }
}

async fn exchange(
    mut stream: PeerStream,
    info_hash: &[u8; 20],
    our_id: &[u8; 20],
    encrypted: bool,
) -> io::Result<(PeerStream, [u8; HANDSHAKE_LEN])> {
    let mut ours = wire::handshake(info_hash, our_id);
    if encrypted {
        stream = mse::initiate(stream, info_hash, &ours).await?;
    } else {
        stream.write.send(&mut ours).await?;
    }
    let mut theirs = [0; HANDSHAKE_LEN];
    stream.read.read_exact(&mut theirs).await?;
    Ok((stream, theirs))
}
