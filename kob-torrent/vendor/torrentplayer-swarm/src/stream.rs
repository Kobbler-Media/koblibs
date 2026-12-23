// SPDX-License-Identifier: MIT OR Apache-2.0

//! One connection to a peer, whatever carries it (TCP or uTP) and whether or not it is
//! encrypted.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use bytes::{Buf as _, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, ReadBuf};
use tokio::net::TcpStream;

use crate::mse::Rc4;

pub(crate) type BoxRead = Box<dyn AsyncRead + Send + Unpin>;
pub(crate) type BoxWrite = Box<dyn AsyncWrite + Send + Unpin>;

pub(crate) struct PeerStream {
    pub(crate) read: Reader,
    pub(crate) write: Writer,
    /// What carries it, for the log.
    pub(crate) over: &'static str,
}

impl PeerStream {
    pub(crate) fn new(over: &'static str, read: BoxRead, write: BoxWrite) -> Self {
        Self {
            read: Reader {
                inner: read,
                ahead: BytesMut::new(),
                cipher: None,
            },
            write: Writer {
                inner: write,
                cipher: None,
            },
            over,
        }
    }
}

impl From<TcpStream> for PeerStream {
    fn from(tcp: TcpStream) -> Self {
        let (read, write) = tcp.into_split();
        Self::new("tcp", Box::new(read), Box::new(write))
    }
}

pub(crate) struct Reader {
    inner: BoxRead,
    /// Read from the peer already; plain by the time a cipher is set.
    ahead: BytesMut,
    cipher: Option<Rc4>,
}

impl Reader {
    /// Waits until `len` bytes are ahead, and looks at them.
    pub(crate) async fn peek(&mut self, len: usize) -> io::Result<&mut BytesMut> {
        while self.ahead.len() < len {
            if self.inner.read_buf(&mut self.ahead).await? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
        Ok(&mut self.ahead)
    }

    /// Everything from here on, starting with what is ahead, is encrypted.
    pub(crate) fn decrypt(&mut self, mut cipher: Rc4) {
        cipher.apply(&mut self.ahead);
        self.cipher = Some(cipher);
    }

    /// Puts `plain` before what is read next.
    pub(crate) fn unread(&mut self, mut plain: BytesMut) {
        plain.extend_from_slice(&self.ahead);
        self.ahead = plain;
    }
}

impl AsyncRead for Reader {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if !self.ahead.is_empty() {
            let len = self.ahead.len().min(buf.remaining());
            buf.put_slice(&self.ahead[..len]);
            self.ahead.advance(len);
            return Poll::Ready(Ok(()));
        }
        let before = buf.filled().len();
        ready!(Pin::new(&mut self.inner).poll_read(cx, buf))?;
        if let Some(cipher) = &mut self.cipher {
            cipher.apply(&mut buf.filled_mut()[before..]);
        }
        Poll::Ready(Ok(()))
    }
}

pub(crate) struct Writer {
    inner: BoxWrite,
    cipher: Option<Rc4>,
}

impl Writer {
    pub(crate) fn encrypt(&mut self, cipher: Rc4) {
        self.cipher = Some(cipher);
    }

    /// Sends all of `bytes`, which are scrambled in place on an encrypted connection. After a
    /// cancelled call the connection is unusable.
    pub(crate) async fn send(&mut self, bytes: &mut [u8]) -> io::Result<()> {
        if let Some(cipher) = &mut self.cipher {
            cipher.apply(bytes);
        }
        self.inner.write_all(bytes).await
    }
}
