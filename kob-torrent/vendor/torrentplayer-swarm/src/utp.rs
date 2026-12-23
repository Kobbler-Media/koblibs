// SPDX-License-Identifier: MIT OR Apache-2.0

//! uTP connections (BEP 29) to peers, over UDP on the engine's network path. Many peers behind
//! a router can be reached this way and not by TCP.

use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use futures_util::future::BoxFuture;
use librqbit_dualstack_sockets::PollSendToVectored;
use librqbit_utp::{SocketOpts, Transport, UtpSocket, UtpSocketUdp};
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::{CancellationToken, DropGuard};
use torrentplayer_net::{DatagramSocket, Lease, NetError, Network};
use tracing::debug;

use crate::stream::PeerStream;

/// The library sends its connection request once; a lost one is repeated after this long.
const RESEND: Duration = Duration::from_millis(600);
/// Fits a WireGuard tunnel, whose own headers take up to 80 bytes of 1500.
const MTU: usize = 1400;
const MAX_CONNECTIONS: usize = 1024;
/// Datagrams waiting each way. More are dropped, as a full socket buffer would.
const QUEUE: usize = 1024;

type Dial = Arc<dyn Fn(SocketAddr) -> BoxFuture<'static, io::Result<PeerStream>> + Send + Sync>;

struct Socket {
    dial: Dial,
    lease: Option<Lease>,
    _open: DropGuard,
}

/// Dials peers from one UDP socket per address family, opened on first use and again whenever
/// the network changes.
pub(crate) struct Utp {
    network: Option<Network>,
    sockets: [Mutex<Option<Socket>>; 2],
}

impl Utp {
    pub(crate) fn new(network: Option<Network>) -> Self {
        Self {
            network,
            sockets: Default::default(),
        }
    }

    /// Connects to `addr`, however long that takes.
    pub(crate) async fn connect(
        &self,
        addr: SocketAddr,
    ) -> Result<(PeerStream, Option<Lease>), NetError> {
        let (dial, lease) = self.socket(addr).await?;
        loop {
            if let Ok(done) = tokio::time::timeout(RESEND, dial(addr)).await {
                return Ok((done?, lease));
            }
        }
    }

    async fn socket(&self, addr: SocketAddr) -> Result<(Dial, Option<Lease>), NetError> {
        let mut slot = self.sockets[usize::from(addr.is_ipv6())].lock().await;
        if let Some(socket) = slot.as_ref()
            && socket.lease.as_ref().is_none_or(Lease::is_valid)
        {
            return Ok((Arc::clone(&socket.dial), socket.lease.clone()));
        }
        let (udp, lease) = if let Some(network) = &self.network {
            if !network.policy().bound_udp_allowed {
                return Err(NetError::Unsupported("uTP needs UDP".into()));
            }
            let (udp, lease) = network.udp_socket(addr).await?;
            (udp, Some(lease))
        } else {
            let any = if addr.is_ipv6() {
                IpAddr::V6(Ipv6Addr::UNSPECIFIED)
            } else {
                IpAddr::V4(Ipv4Addr::UNSPECIFIED)
            };
            let udp = tokio::net::UdpSocket::bind((any, 0)).await?;
            (DatagramSocket::from(udp), None)
        };
        let (dial, open) = start(udp, lease.clone())?;
        *slot = Some(Socket {
            dial: Arc::clone(&dial),
            lease: lease.clone(),
            _open: open,
        });
        Ok((dial, lease))
    }
}

fn start(udp: DatagramSocket, lease: Option<Lease>) -> io::Result<(Dial, DropGuard)> {
    let cancel = CancellationToken::new();
    let local = udp.local_addr()?;
    let udp = Arc::new(udp);
    let (out, outgoing) = mpsc::channel(QUEUE);
    let (into, incoming) = mpsc::channel(QUEUE);
    tokio::spawn(
        cancel
            .clone()
            .run_until_cancelled_owned(send(Arc::clone(&udp), outgoing)),
    );
    tokio::spawn(
        cancel
            .clone()
            .run_until_cancelled_owned(receive(udp, lease, into)),
    );
    let opts = SocketOpts {
        link_mtu: NonZeroUsize::new(MTU),
        disable_nagle: true,
        max_live_vsocks: NonZeroUsize::new(MAX_CONNECTIONS),
        cancellation_token: cancel.clone(),
        ..SocketOpts::default()
    };
    let datagrams = Datagrams {
        local,
        out,
        incoming: Mutex::new(incoming),
    };
    let environment = default_environment(UtpSocketUdp::new_with_opts);
    let socket =
        UtpSocket::new_with_opts(datagrams, environment, opts).map_err(io::Error::other)?;
    let dial = move |addr| -> BoxFuture<'static, io::Result<PeerStream>> {
        let socket = Arc::clone(&socket);
        Box::pin(async move {
            let stream = socket.connect(addr).await.map_err(io::Error::other)?;
            let (read, write) = stream.split();
            Ok(PeerStream::new("utp", Box::new(read), Box::new(write)))
        })
    };
    Ok((Arc::new(dial), cancel.drop_guard()))
}

/// The library's environment, whose type it does not export: named by the constructor taking it.
fn default_environment<T, E: Default, R>(_: impl Fn(T, E, SocketOpts) -> R) -> E {
    E::default()
}

async fn send(udp: Arc<DatagramSocket>, mut outgoing: mpsc::Receiver<(Vec<u8>, SocketAddr)>) {
    while let Some((bytes, to)) = outgoing.recv().await {
        if let Err(error) = udp.send_to(&bytes, to).await {
            debug!(%to, %error, "could not send a uTP datagram");
        }
    }
}

async fn receive(
    udp: Arc<DatagramSocket>,
    lease: Option<Lease>,
    into: mpsc::Sender<(Vec<u8>, SocketAddr)>,
) {
    let mut buf = vec![0; 2048];
    loop {
        match udp.recv_from(&mut buf).await {
            Ok((len, from)) => {
                if into.send((buf[..len].to_vec(), from)).await.is_err() {
                    return;
                }
            }
            Err(_) if lease.as_ref().is_some_and(|l| !l.is_valid()) => return,
            // Some systems report a peer's refusal here; the socket still works.
            Err(error) => {
                debug!(%error, "could not receive a uTP datagram");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

struct Datagrams {
    local: SocketAddr,
    out: mpsc::Sender<(Vec<u8>, SocketAddr)>,
    incoming: Mutex<mpsc::Receiver<(Vec<u8>, SocketAddr)>>,
}

impl Datagrams {
    fn queue(&self, bytes: Vec<u8>, to: SocketAddr) -> usize {
        let len = bytes.len();
        // Dropped when full: uTP notices and slows down.
        let _ = self.out.try_send((bytes, to));
        len
    }
}

impl PollSendToVectored for Datagrams {
    fn poll_send_to_vectored(
        &self,
        _: &mut Context<'_>,
        parts: &[io::IoSlice<'_>],
        to: SocketAddr,
    ) -> Poll<io::Result<usize>> {
        let bytes = parts.iter().flat_map(|p| p.iter().copied()).collect();
        Poll::Ready(Ok(self.queue(bytes, to)))
    }
}

impl Transport for Datagrams {
    // An async fn would not promise the future is Sync.
    #[allow(clippy::manual_async_fn)]
    fn recv_from<'a>(
        &'a self,
        buf: &'a mut [u8],
    ) -> impl Future<Output = io::Result<(usize, SocketAddr)>> + Send + Sync + 'a {
        async move {
            let received = self.incoming.lock().await.recv().await;
            let (bytes, from) = received.ok_or(io::ErrorKind::ConnectionAborted)?;
            let len = bytes.len().min(buf.len());
            buf[..len].copy_from_slice(&bytes[..len]);
            Ok((len, from))
        }
    }

    fn send_to<'a>(
        &'a self,
        buf: &'a [u8],
        to: SocketAddr,
    ) -> impl Future<Output = io::Result<usize>> + Send + Sync + 'a {
        std::future::ready(Ok(self.queue(buf.to_vec(), to)))
    }

    fn poll_send_to(
        &self,
        _: &mut Context<'_>,
        buf: &[u8],
        to: SocketAddr,
    ) -> Poll<io::Result<usize>> {
        Poll::Ready(Ok(self.queue(buf.to_vec(), to)))
    }

    fn bind_addr(&self) -> SocketAddr {
        self.local
    }
}
