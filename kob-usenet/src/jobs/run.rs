use std::ops::Range;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::Arc;
use std::time::Instant;

use futures_util::future::{Either, select};
use tokio::sync::OwnedSemaphorePermit;

use crate::jobs::failure::Failure;
use crate::jobs::fetch::Fetcher;
use crate::jobs::finish::{finish, make_durable, moved};
use crate::jobs::plan::{self, Next};
use crate::jobs::settle::{Settled, settle};
use crate::jobs::store::{Phase, Plan, StoredSpec};
use crate::jobs::{JobFailure, JobState, Shared, probe, raw};
use crate::repair::recovery::Par2s;
use crate::unpack::Unpack;
use crate::vendor::queue::nzb::{self, Nzb};
use crate::writer::{Opened, Tally, Target, WriteError, Writer};

const NESTED: u32 = 3;

type Damage = Vec<Vec<Range<u64>>>;

pub enum Ended {
    Finished,
    Retry,
}

enum Planned {
    Before(Plan),
    Now(Next),
}

pub struct Job<'a> {
    pub shared: &'a Shared,
    pub spec: &'a StoredSpec,
    pub fetcher: &'a Fetcher,
    pub nzb: &'a Nzb,
    pub par2: &'a Par2s,
    pub staging: &'a Path,
    pub slot: &'a Arc<OwnedSemaphorePermit>,
}

pub async fn run(
    shared: &Shared,
    spec: &StoredSpec,
    last_try: bool,
    slot: &Arc<OwnedSemaphorePermit>,
) -> Ended {
    let outcome = execute(shared, spec, slot).await;
    let ended = match &outcome {
        Err(Failure::Infrastructure(_)) if !last_try => Ended::Retry,
        _ => Ended::Finished,
    };
    shared.set_state(&spec.id, |status| match outcome {
        Ok(path) => {
            status.state = JobState::Completed;
            status.path = path;
            status.error = None;
            status.failure = None;
        }
        Err(Failure::Infrastructure(reason)) if !last_try => {
            tracing::info!(job = %spec.id, %reason, "download waits to retry");
            status.state = JobState::Queued;
            status.error = Some(reason);
            status.failure = None;
        }
        Err(Failure::Infrastructure(reason)) => {
            tracing::warn!(job = %spec.id, %reason, "download gave up retrying");
            status.state = JobState::Failed;
            status.error = Some(reason);
            status.failure = Some(JobFailure::Infrastructure);
        }
        Err(Failure::Content(reason)) => {
            tracing::warn!(job = %spec.id, %reason, "download failed");
            status.state = JobState::Failed;
            status.error = Some(reason);
            status.failure = Some(JobFailure::Content);
        }
    });
    ended
}

async fn execute(
    shared: &Shared,
    spec: &StoredSpec,
    slot: &Arc<OwnedSemaphorePermit>,
) -> Result<PathBuf, Failure> {
    let staging = spec.staging();
    let phase = stored(shared.store.phase(&spec.id))?;
    if let Phase::Moving(target) = &phase {
        return moved(shared, spec, &staging, target).await;
    }
    let mut nested = 0;
    let (nzb, mut plan, par2) = loop {
        let nzb = stored_nzb(shared, spec)?;
        let fetcher = Fetcher::new(&shared.client);
        let known = stored(shared.store.plan(&spec.id))?;
        let passwords = passwords(spec, &nzb);
        let started = Instant::now();
        let discover = async {
            if phase != Phase::Downloading {
                return Ok(Par2s::default());
            }
            shared.set_state(&spec.id, |s| s.state = JobState::Downloading);
            let client = Arc::clone(&shared.client);
            tokio::spawn(async move { client.prewarm(client.max_connections()).await });
            let par2 = Par2s::discover(&fetcher, &nzb)
                .await
                .map_err(|e| Failure::providers(&e))?;
            tracing::debug!(job = %spec.id, took = ?started.elapsed(), "found the PAR2 files");
            Ok(par2)
        };
        let planning = async {
            match known {
                Some(plan) => Planned::Before(plan),
                None => Planned::Now(plan::direct(&fetcher, &nzb, &spec.name, &passwords).await),
            }
        };
        let (par2, planned) = tokio::try_join!(discover, async { Ok(planning.await) })?;
        tracing::debug!(job = %spec.id, took = ?started.elapsed(), "planned the download");
        let job = Job {
            shared,
            spec,
            fetcher: &fetcher,
            nzb: &nzb,
            par2: &par2,
            staging: &staging,
            slot,
        };
        let plan = match planned {
            Planned::Before(plan) => plan,
            Planned::Now(next) => match next {
                Next::Plan(plan) => save(shared, spec, plan)?,
                Next::Raw => go_raw(&job).await?,
                Next::Incomplete(reason) if par2.is_empty() => {
                    return Err(Failure::Content(reason));
                }
                Next::Incomplete(reason) => {
                    tracing::info!(%reason, "downloading whole volumes to repair them");
                    go_raw(&job).await?
                }
                Next::Nested(_) if nested >= NESTED => {
                    return Err(Failure::Content(
                        "The download holds NZBs nested too deep.".to_owned(),
                    ));
                }
                Next::Nested(inner) => {
                    nested += 1;
                    shared
                        .store
                        .put_nzb(&spec.id, &inner)
                        .map_err(|e| Failure::io("saving the inner NZB", e))?;
                    continue;
                }
                Next::Fail(failure) => return Err(failure),
            },
        };
        break (nzb, plan, par2);
    };
    let passwords = passwords(spec, &nzb);
    let fetcher = Fetcher::new(&shared.client);
    let job = Job {
        shared,
        spec,
        fetcher: &fetcher,
        nzb: &nzb,
        par2: &par2,
        staging: &staging,
        slot,
    };
    let extracted = match phase {
        Phase::Downloading => {
            download(&job, &mut plan).await?;
            Vec::new()
        }
        Phase::Unpacking { extracted } => extracted,
        Phase::Downloaded | Phase::Moving(_) => Vec::new(),
    };
    shared.set_state(&spec.id, |s| s.state = JobState::Unpacking);
    let unpack = Unpack {
        unrar: &shared.config.unrar,
        sevenzip: &shared.config.sevenzip,
        passwords: &passwords,
        space: &shared.gate,
        stall: shared.config.unpack_stall,
        disk: &shared.config.disk,
    };
    let record = |extracted: &[String]| {
        stored(shared.store.put_phase(
            &spec.id,
            &Phase::Unpacking {
                extracted: extracted.to_vec(),
            },
        ))
    };
    record(&extracted)?;
    unpack.run(&staging, extracted, &record).await?;
    finish(shared, spec, &staging).await
}

async fn download(job: &Job<'_>, plan: &mut Plan) -> Result<(), Failure> {
    let (shared, spec) = (job.shared, job.spec);
    loop {
        shared.set_state(&spec.id, |s| s.state = JobState::Downloading);
        let writer = writer(job, plan);
        let opened = open(job, &writer, plan).await?;
        let damage = if plan.probed {
            write(job, &writer, opened).await?
        } else {
            let Some(damage) = write_sampled(job, &writer, plan, opened).await? else {
                *plan = go_raw(job).await?;
                continue;
            };
            damage
        };
        shared.set_state(&spec.id, |s| s.state = JobState::Verifying);
        match settle(job, plan, damage).await? {
            Settled::Clean => break,
            Settled::Raw => *plan = go_raw(job).await?,
        }
    }
    std::fs::create_dir_all(job.staging)
        .map_err(|e| Failure::io(&format!("creating {}", job.staging.display()), e))?;
    make_durable(shared, job.staging).await?;
    stored(shared.store.put_phase(&spec.id, &Phase::Downloaded))
}

/// Writes while a sample of the articles is checked, so the check costs no time. `None` when
/// archive members miss articles: only whole volumes can be repaired.
async fn write_sampled(
    job: &Job<'_>,
    writer: &Writer<'_>,
    plan: &mut Plan,
    opened: Opened,
) -> Result<Option<Damage>, Failure> {
    let (shared, spec) = (job.shared, job.spec);
    let started = Instant::now();
    let writing = pin!(write(job, writer, opened));
    let sampled = {
        let sampling = pin!(probe::hopeless(job.fetcher, job.nzb, job.par2, plan));
        match select(sampling, writing).await {
            Either::Left((missed, writing)) => missed.map(|missed| (missed, writing)),
            // Every article has now been asked for, which says more than a sample.
            Either::Right((damage, _)) => return damage.map(Some),
        }
    };
    tracing::debug!(job = %spec.id, took = ?started.elapsed(), "sampled the articles");
    let (missed, writing) = match sampled {
        Ok(sampled) => sampled,
        Err(failure) => {
            if matches!(failure, Failure::Content(_)) {
                discard(job.staging)?;
            }
            return Err(failure);
        }
    };
    if missed.members && !job.par2.is_empty() {
        tracing::info!(job = %spec.id, "archive members miss articles; downloading whole volumes to repair");
        return Ok(None);
    }
    plan.probed = true;
    save(shared, spec, plan.clone())?;
    writing.await.map(Some)
}

fn stored_nzb(shared: &Shared, spec: &StoredSpec) -> Result<Nzb, Failure> {
    let raw = shared
        .store
        .nzb(&spec.id)
        .map_err(|e| Failure::io("reading the stored NZB", e))?;
    let invalid = |e: String| Failure::Content(format!("invalid NZB: {e}"));
    let xml = nzb::decompress(&raw).map_err(|e| invalid(e.to_string()))?;
    nzb::parse(&xml).map_err(|e| invalid(e.to_string()))
}

fn passwords(spec: &StoredSpec, nzb: &Nzb) -> Vec<String> {
    let mut all: Vec<String> = nzb.meta("password").map(str::to_owned).collect();
    all.extend(spec.password.clone());
    let mut seen = std::collections::HashSet::new();
    all.retain(|p| seen.insert(p.clone()));
    all
}

async fn go_raw(job: &Job<'_>) -> Result<Plan, Failure> {
    let plan = raw::raw(job.fetcher, job.nzb, job.par2).await?;
    job.shared
        .store
        .clear_maps(&job.spec.id)
        .map_err(|e| Failure::io("resetting the job", e))?;
    discard(job.staging)?;
    save(job.shared, job.spec, plan)
}

fn discard(staging: &Path) -> Result<(), Failure> {
    match std::fs::remove_dir_all(staging) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(Failure::io(&format!("resetting {}", staging.display()), e))
        }
        _ => Ok(()),
    }
}

fn save(shared: &Shared, spec: &StoredSpec, plan: Plan) -> Result<Plan, Failure> {
    stored(shared.store.put_plan(&spec.id, &plan))?;
    Ok(plan)
}

pub fn stored<T>(result: Result<T, crate::Error>) -> Result<T, Failure> {
    result.map_err(|e| Failure::io("job state", e))
}

fn writer<'a>(job: &Job<'a>, plan: &Plan) -> Writer<'a> {
    let shared = job.shared;
    let connections = shared.client.max_connections().max(1);
    Writer {
        fetcher: job.fetcher,
        gate: &shared.gate,
        disk: &shared.config.disk,
        window: connections * shared.pipeline_depth.max(1),
        tail: connections,
        straggler_after: shared.config.straggler_after,
        numbered: plan.raw,
    }
}

async fn open(job: &Job<'_>, writer: &Writer<'_>, plan: &Plan) -> Result<Opened, Failure> {
    let targets = plan
        .outputs
        .iter()
        .enumerate()
        .map(|(i, o)| {
            Ok(Target {
                file: o.under(job.staging)?,
                meta: &o.meta,
                map: job.shared.store.map(&job.spec.id, i),
            })
        })
        .collect::<Result<Vec<Target<'_>>, Failure>>()?;
    writer.open(&targets).await.map_err(unwritten)
}

async fn write(job: &Job<'_>, writer: &Writer<'_>, opened: Opened) -> Result<Damage, Failure> {
    let progress = |tally: Tally| {
        job.shared.update(&job.spec.id, |s| {
            s.bytes_total = tally.bytes_total;
            s.bytes_done = tally.bytes_done;
            s.segments_total = tally.segments_total;
            s.segments_done = tally.segments_done;
        });
    };
    writer.write(opened, &progress).await.map_err(unwritten)
}

fn unwritten(error: WriteError) -> Failure {
    match error {
        WriteError::Providers(error) => Failure::providers(&error),
        WriteError::Io(error) => Failure::io("writing to disk", error),
    }
}
