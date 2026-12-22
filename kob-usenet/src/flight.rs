use std::sync::Arc;

use crate::Purpose;
use crate::vendor::core::FileMeta;
use crate::vendor::core::trace::Trace;
use crate::vendor::nntp::Client;
use crate::vendor::stream::{Budget, Cache, Rank};
use crate::vendor::vfs::{self, Reader};

/// From this size, playback gets an article's bytes as they arrive instead of once its
/// checksum is known. The article's last byte always waits for the checksum.
const EARLY: u32 = 3 << 19;

/// Warming shares the connections with downloads by how much each has asked for.
const WARM_AHEAD: u64 = 4 << 20;

pub struct Flights {
    cache: Arc<Cache>,
    budget: Budget,
    read_ahead: u64,
    cache_read_ahead: u64,
}

impl Flights {
    pub fn new(read_ahead: u64, cache_read_ahead: u64, cache: u64, budget: usize) -> Self {
        Self {
            cache: Arc::new(Cache::new(true, cache)),
            budget: Budget::new(budget),
            read_ahead,
            cache_read_ahead: cache_read_ahead.min(budget as u64),
        }
    }

    pub fn reader(
        &self,
        client: &Arc<Client>,
        meta: &FileMeta,
        purpose: Purpose,
        early: bool,
        trace: &Arc<Trace>,
    ) -> Result<Reader, vfs::Error> {
        let read_ahead = match purpose {
            Purpose::Cache => self.cache_read_ahead,
            Purpose::Play => self.read_ahead,
            Purpose::Warm => self.read_ahead.min(WARM_AHEAD),
        };
        let reader = self.open(client, meta, read_ahead, Some(trace))?;
        let reader = if early && largest(meta) >= EARLY {
            reader
        } else {
            reader.with_whole_articles()
        };
        Ok(match purpose {
            Purpose::Play => reader.with_exact(Rank::Playback),
            Purpose::Cache => reader.with_exact(Rank::Ahead),
            Purpose::Warm => reader.into_strict(),
        })
    }

    pub fn import_reader(
        &self,
        client: &Arc<Client>,
        meta: &FileMeta,
    ) -> Result<Reader, vfs::Error> {
        Ok(self
            .open(client, meta, self.read_ahead, None)?
            .with_whole_articles()
            .with_exact(Rank::Playback))
    }

    fn open(
        &self,
        client: &Arc<Client>,
        meta: &FileMeta,
        read_ahead: u64,
        trace: Option<&Arc<Trace>>,
    ) -> Result<Reader, vfs::Error> {
        Reader::new(
            meta,
            None,
            client,
            &self.budget,
            Some(&self.cache),
            read_ahead,
            trace,
            None,
        )
    }
}

fn largest(meta: &FileMeta) -> u32 {
    meta.segment_lists()
        .iter()
        .flat_map(|s| s.items.iter().map(|s| s.size))
        .max()
        .unwrap_or(0)
}
