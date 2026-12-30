mod admission;
mod locks;
mod maintenance;
mod providers;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use quick_cache::sync::Cache;
use tokio::task::JoinHandle;

use crate::config::{EngineConfig, ServerConfig};
use crate::distrust::Distrust;
use crate::flight::Flights;
use crate::health::{self, HealthSample};
use crate::jobs::{JobSpec, JobStatus, Jobs};
use crate::providers::Shape;
use crate::reader::OutputReader;
use crate::release::{OutputInfo, Release, ReleaseKey};
use crate::spotcheck::{Spotcheck, spread};
use crate::stages::{self, StreamWaits};
use crate::store::{Layout, Store};
use crate::vendor::core::trace::{Causes, Trace};
use crate::vendor::nntp::{ProviderStats, Workload};
use crate::vendor::queue::import::{Error as ImportError, Imported, Progress, Rules, import};
use crate::vendor::queue::nzb;
use crate::vendor::stubs::repair::Committed;
use crate::{Error, ImportMode, Purpose, verify};
use admission::Admission;
use locks::KeyedLocks;
use providers::Providers;

const LAYOUTS: usize = 512;
const SPOTCHECKS: usize = 64;
/// Articles of one output a release's check must have asked about to speak for it.
const CHECKED_LEAST: usize = 16;
/// Not asked about by a release's check, which leaves them to the import.
const FILE_ENDS: usize = 2;

pub struct Engine {
    providers: Arc<Providers>,
    flights: Flights,
    layouts: Cache<ReleaseKey, Arc<Layout>>,
    spotchecks: Cache<ReleaseKey, Arc<Spotcheck>>,
    imports: Admission,
    importing: KeyedLocks,
    maintenance: JoinHandle<()>,
    jobs: Jobs,
    waits: Arc<StreamWaits>,
    distrust: Arc<Distrust>,
}

impl Engine {
    pub async fn new(config: EngineConfig) -> Result<Self, Error> {
        tracing::info!(
            memory_budget_bytes = config.memory_budget_bytes(),
            read_budget_bytes = config.read_budget_bytes,
            cache_read_ahead_bytes = config.cache_read_ahead_bytes,
            flight_cache_bytes = config.flight_cache_bytes,
            repair_memory_bytes = config.download.repair_memory_bytes,
            "engine memory budget"
        );
        let store = Arc::new(Store::open(
            &config.data_dir,
            config.nzb_cache_bytes,
            config.release_cache_bytes,
        )?);
        let shape = Shape {
            pipeline_depth: config.pipeline_depth,
            min_connections: config.min_connections,
            timeout: config.provider_timeout,
        };
        let providers = Arc::new(Providers::new(store, config.servers, shape)?);
        let maintenance = tokio::spawn(maintenance::run(
            Arc::clone(&providers),
            config.maintenance_interval,
        ));
        let jobs = Jobs::open(
            &config.data_dir,
            Arc::clone(&providers.client),
            config.download,
            config.pipeline_depth,
        )?;
        Ok(Self {
            providers,
            flights: Flights::new(
                config.read_ahead_bytes,
                config.cache_read_ahead_bytes,
                config.flight_cache_bytes,
                config.read_budget_bytes,
            ),
            layouts: Cache::new(LAYOUTS),
            spotchecks: Cache::new(SPOTCHECKS),
            imports: Admission::default(),
            importing: KeyedLocks::default(),
            maintenance,
            jobs,
            waits: Arc::default(),
            distrust: Arc::default(),
        })
    }

    pub fn reconfigure(&self, servers: Vec<ServerConfig>) -> Result<(), Error> {
        self.providers.reconfigure(servers)
    }

    pub async fn prewarm(&self) {
        self.providers.client.warm().await;
    }

    pub async fn import(
        &self,
        nzb: Option<&[u8]>,
        cache_key: Option<&str>,
        name: &str,
        password: Option<&str>,
        mode: ImportMode,
    ) -> Result<Release, Error> {
        let store = &self.providers.store;
        let aliased = cache_key.and_then(|k| store.alias(k));
        if let Some(release) = aliased
            .as_ref()
            .map(|k| self.known(k))
            .transpose()?
            .flatten()
        {
            return Ok(release);
        }
        let xml = match nzb {
            Some(raw) => nzb::decompress(raw)?.into_owned(),
            None => aliased
                .and_then(|key| store.nzb(&key))
                .ok_or(Error::NotCached)?,
        };
        let parsed = nzb::parse(&xml)?;
        let key = ReleaseKey::of(&parsed);
        if let Some(cache_key) = cache_key {
            store.set_alias(cache_key, &key)?;
        }
        let _importing = self.importing.lock(key.as_str()).await;
        if let Some(release) = self.known(&key)? {
            return Ok(release);
        }
        store.put_nzb(&key, &xml)?;
        let posted = parsed.files.iter().filter_map(|f| f.date).max();
        if !self.providers.retains(posted) {
            return Err(Error::Retention);
        }
        let rules = Rules {
            check_percent: mode.check_percent(),
            concurrency: mode.concurrency(),
            workload: mode.workload(),
            read_ahead: true,
            ..Rules::default()
        };
        let password = password.or_else(|| parsed.meta("password").next());
        let imported = {
            let _slot = self.imports.enter(mode).await;
            if mode != ImportMode::Download {
                let client = &self.providers.client;
                let check = Spotcheck::of_release(client, &parsed, mode.workload());
                self.spotchecks.insert(key.clone(), check);
            }
            import(
                &self.providers.client,
                &parsed,
                name,
                "",
                &rules,
                password,
                Arc::new(Progress::default()),
                None,
                None,
                false,
                &Committed::default(),
            )
            .await
        };
        self.providers.save_usage();
        let Imported::Files { outputs, .. } = imported? else {
            return Err(Error::NestedNzb);
        };
        let mut outputs: Vec<_> = outputs
            .into_iter()
            .map(|o| (o.path.join("/"), o.meta))
            .collect();
        outputs.sort_by(|a, b| a.0.cmp(&b.0));
        let mut kept = Vec::with_capacity(outputs.len());
        let mut dropped = None;
        for (path, meta) in outputs {
            if !meta.encrypted() {
                kept.push((path, meta));
                continue;
            }
            let reader = self.flights.import_reader(&self.providers.client, &meta)?;
            match verify::decrypted(&path, reader, meta.size()).await {
                Ok(()) => kept.push((path, meta)),
                Err(Error::Import(ImportError::Unsupported(reason))) => {
                    tracing::info!(%path, "dropping an encrypted non-media output from a stream release");
                    dropped = Some(reason);
                }
                Err(error) => return Err(error),
            }
        }
        if let (true, Some(reason)) = (kept.is_empty(), dropped) {
            return Err(Error::Import(ImportError::Unsupported(reason)));
        }
        let layout = Layout { outputs: kept };
        store.put_layout(&key, &layout)?;
        let release = describe(&key, &layout);
        self.layouts.insert(key, Arc::new(layout));
        Ok(release)
    }

    pub fn release(&self, key: &ReleaseKey) -> Result<Release, Error> {
        self.known(key)?
            .ok_or_else(|| Error::UnknownRelease(key.clone()))
    }

    pub fn open(
        &self,
        key: &ReleaseKey,
        output: usize,
        purpose: Purpose,
    ) -> Result<OutputReader, Error> {
        let layout = self
            .layout(key)?
            .ok_or_else(|| Error::UnknownRelease(key.clone()))?;
        let (_, meta) = layout
            .outputs
            .get(output)
            .ok_or_else(|| Error::UnknownOutput {
                key: key.clone(),
                index: output,
            })?;
        let trace = Arc::new(Trace::new(stages::EVENTS));
        let early = purpose == Purpose::Play && !self.distrust.holds(key);
        let inner = self
            .flights
            .reader(&self.providers.client, meta, purpose, early, &trace)?;
        Ok(OutputReader {
            inner,
            len: meta.size(),
            key: key.clone(),
            purpose,
            trace,
            waits: Arc::clone(&self.waits),
            distrust: Arc::clone(&self.distrust),
        })
    }

    pub async fn sample_health(
        &self,
        key: &ReleaseKey,
        percent: u8,
        output: Option<usize>,
    ) -> Result<HealthSample, Error> {
        let layout = self.checkable(key, output)?;
        health::sample(&self.providers.client, &layout, percent, output).await
    }

    pub async fn quick_check(
        &self,
        key: &ReleaseKey,
        articles: usize,
        output: Option<usize>,
    ) -> Result<HealthSample, Error> {
        let layout = self.checkable(key, output)?;
        let ids = health::article_ids(&layout, output);
        let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let least = CHECKED_LEAST.min(wanted.len().saturating_sub(FILE_ENDS));
        let running = self.spotchecks.get(key);
        let check = running
            .filter(|c| c.covers(&wanted) >= least)
            .unwrap_or_else(|| {
                let picked = spread(ids.len(), articles).map(|i| ids[i].clone());
                let client = &self.providers.client;
                Spotcheck::start(client, picked.collect(), Workload::Stream, articles)
            });
        Ok(check.verdict(&self.providers.client, &wanted).await)
    }

    fn checkable(&self, key: &ReleaseKey, output: Option<usize>) -> Result<Arc<Layout>, Error> {
        let layout = self
            .layout(key)?
            .ok_or_else(|| Error::UnknownRelease(key.clone()))?;
        if let Some(index) = output
            && index >= layout.outputs.len()
        {
            return Err(Error::UnknownOutput {
                key: key.clone(),
                index,
            });
        }
        Ok(layout)
    }

    pub async fn add_job(&self, spec: JobSpec) -> Result<JobStatus, Error> {
        self.jobs.add(spec)
    }

    /// Bytes each account (by server id) has used of its allowance, kept across restarts.
    #[must_use]
    pub fn provider_usage(&self) -> HashMap<String, u64> {
        self.providers.used()
    }

    #[must_use]
    pub fn jobs(&self) -> Vec<JobStatus> {
        self.jobs.list()
    }

    #[must_use]
    pub fn job(&self, id: &str) -> Option<JobStatus> {
        self.jobs.get(id)
    }

    pub async fn remove_job(&self, id: &str, delete_files: bool) -> Result<(), Error> {
        self.jobs.remove(id, delete_files).await
    }

    pub async fn pause_job(&self, id: &str) -> Result<JobStatus, Error> {
        self.jobs.pause(id).await
    }

    pub async fn resume_job(&self, id: &str) -> Result<JobStatus, Error> {
        self.jobs.resume(id).await
    }

    /// Pauses every job, and jobs added afterwards start paused, until `resume_jobs`.
    /// Streams never pass through jobs, so they keep playing.
    pub async fn pause_jobs(&self) {
        self.jobs.pause_all().await;
    }

    pub async fn resume_jobs(&self) {
        self.jobs.resume_all().await;
    }

    #[must_use]
    pub fn jobs_paused(&self) -> bool {
        self.jobs.all_paused()
    }

    #[must_use]
    #[cfg(feature = "testkit")]
    pub fn repairs_running(&self) -> usize {
        self.jobs.repairs_running()
    }

    pub fn paused_for_space(&self) -> bool {
        self.jobs.paused_for_space()
    }

    #[must_use]
    pub fn stats(&self) -> Vec<ProviderStats> {
        self.providers.client.stats()
    }

    /// Time the article requests of finished readers spent, by what they waited on.
    #[must_use]
    pub fn stream_waits(&self, purpose: Purpose) -> Causes {
        self.waits.total(purpose)
    }

    fn known(&self, key: &ReleaseKey) -> Result<Option<Release>, Error> {
        Ok(self.layout(key)?.map(|layout| describe(key, &layout)))
    }

    fn layout(&self, key: &ReleaseKey) -> Result<Option<Arc<Layout>>, Error> {
        if let Some(layout) = self.layouts.get(key) {
            self.providers.store.used_layout(key);
            return Ok(Some(layout));
        }
        let Some(layout) = self.providers.store.layout(key)?.map(Arc::new) else {
            return Ok(None);
        };
        self.layouts.insert(key.clone(), Arc::clone(&layout));
        Ok(Some(layout))
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.maintenance.abort();
        self.providers.save_usage();
    }
}

fn describe(key: &ReleaseKey, layout: &Layout) -> Release {
    Release {
        key: key.clone(),
        outputs: layout
            .outputs
            .iter()
            .enumerate()
            .map(|(index, (path, meta))| OutputInfo {
                index,
                path: path.clone(),
                size: meta.size(),
            })
            .collect(),
    }
}
