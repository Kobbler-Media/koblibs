pub mod reader;

pub use reader::Reader;

/// Upstream's database-backed reader of files still importing; never built here.
pub mod live {
    use std::io::{self, SeekFrom};
    use std::pin::Pin;
    use std::task::{Context, Poll};

    use bytes::Bytes;
    use tokio::io::{AsyncRead, AsyncSeek, ReadBuf};

    pub enum LiveReader {}

    impl LiveReader {
        pub fn set_end(&mut self, _: u64) {
            match *self {}
        }

        pub fn poll_chunk(
            &mut self,
            _: &mut Context<'_>,
            _: usize,
        ) -> Poll<io::Result<Option<Bytes>>> {
            match *self {}
        }
    }

    impl AsyncRead for LiveReader {
        fn poll_read(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            match *self {}
        }
    }

    impl AsyncSeek for LiveReader {
        fn start_seek(self: Pin<&mut Self>, _: SeekFrom) -> io::Result<()> {
            match *self {}
        }

        fn poll_complete(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<u64>> {
            match *self {}
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("stored blob is unreadable")]
    Blob(#[from] crate::vendor::core::blob::Error),
    #[error("stored data is invalid: {0}")]
    Corrupt(&'static str),
}
