use std::io::{self, SeekFrom};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncSeek, ReadBuf};

use crate::Purpose;
use crate::distrust::Distrust;
use crate::release::ReleaseKey;
use crate::stages::{self, StreamWaits};
use crate::vendor::core::trace::Trace;
use crate::vendor::vfs::Reader;

pub struct OutputReader {
    pub(crate) inner: Reader,
    pub(crate) len: u64,
    pub(crate) key: ReleaseKey,
    pub(crate) purpose: Purpose,
    pub(crate) trace: Arc<Trace>,
    pub(crate) waits: Arc<StreamWaits>,
    pub(crate) distrust: Arc<Distrust>,
}

impl Drop for OutputReader {
    fn drop(&mut self) {
        self.waits.record(self.purpose, &self.trace);
    }
}

impl OutputReader {
    #[must_use]
    pub const fn len(&self) -> u64 {
        self.len
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Why a read has not been answered: what became of the requests it waits for.
    #[must_use]
    pub fn waiting_for(&self) -> String {
        stages::explain(&self.trace)
    }

    pub fn set_end(&mut self, end: u64) {
        self.inner.set_end(end);
    }
}

impl AsyncRead for OutputReader {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let read = Pin::new(&mut this.inner).poll_read(cx, buf);
        if matches!(read, Poll::Ready(Err(_))) {
            this.distrust.add(&this.key);
        }
        read
    }
}

impl AsyncSeek for OutputReader {
    fn start_seek(self: Pin<&mut Self>, position: SeekFrom) -> io::Result<()> {
        Pin::new(&mut self.get_mut().inner).start_seek(position)
    }

    fn poll_complete(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<u64>> {
        Pin::new(&mut self.get_mut().inner).poll_complete(cx)
    }
}
