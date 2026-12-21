use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::oneshot;

use crate::vendor::nntp::stats::{RANKS, Workload};
use crate::vendor::nntp::viewers::Viewers;

/// Request slots shared by every provider pool. A freed slot goes to a waiting playback
/// request before any background (import, health) request, so imports never make a
/// stream wait behind them; requests already admitted run to completion. Background
/// waiters are served by [`Workload::rank`], each rank in order. Among playback
/// waiters it goes to the reader holding the fewest slots, oldest first, so one stream's
/// deep read-ahead cannot queue another stream's reads behind it.
#[derive(Debug)]
pub struct Downloads {
    lanes: Mutex<Lanes>,
    viewers: Arc<Viewers>,
}

const BORROW_DIVISOR: usize = 4;
/// Imports share rank 0 with cache readers, and take their turn as one reader among them.
const IMPORT_READER: u64 = u64::MAX;

/// Slots wanted, the reader asking (`0`: none of its own), and where to send the permit.
type Waiter = (usize, u64, oneshot::Sender<Permit>);

#[derive(Debug)]
struct Lanes {
    total: usize,
    free: usize,
    /// Playback hedges, ahead of every other lane.
    priority: VecDeque<Waiter>,
    urgent: VecDeque<Waiter>,
    background: [VecDeque<Waiter>; RANKS],
    /// Slots each reader's admitted playback requests hold.
    held: HashMap<u64, usize>,
    /// Slots held beyond the total, by a lowered total or playback borrowing; released
    /// slots pay this off first.
    owed: usize,
}

impl Lanes {
    fn hold(&mut self, reader: u64, weight: usize) {
        if reader != 0 {
            *self.held.entry(reader).or_default() += weight;
        }
    }

    fn unhold(&mut self, reader: u64, weight: usize) {
        if let Some(held) = self.held.get_mut(&reader) {
            *held = held.saturating_sub(weight);
            if *held == 0 {
                self.held.remove(&reader);
            }
        }
    }

    /// Whether a `workload` request must queue behind waiters ahead of it.
    fn queued(&self, workload: Workload) -> bool {
        !self.priority.is_empty()
            || !self.urgent.is_empty()
            || workload
                .rank()
                .is_some_and(|rank| self.background[..=rank].iter().any(|l| !l.is_empty()))
    }

    /// Background requests keep their slots while parked for a connection, so with every
    /// slot taken a seek would wait for a transfer to finish even with a connection idle.
    /// Playback may borrow up to a quarter of the total past it; connection limits still hold.
    const fn fits(&self, playback: bool, weight: usize) -> bool {
        self.free >= weight
            || playback && weight - self.free + self.owed <= self.total / BORROW_DIVISOR
    }

    const fn take(&mut self, weight: usize) {
        let paid = if weight < self.free {
            weight
        } else {
            self.free
        };
        self.free -= paid;
        self.owed += weight - paid;
    }

    /// The waiter in `lane` to admit next: the oldest of the reader holding fewest slots.
    fn next_in(&self, lane: &VecDeque<Waiter>) -> Option<usize> {
        lane.iter()
            .enumerate()
            .filter(|(_, (_, _, tx))| !tx.is_closed())
            .min_by_key(|&(i, &(_, reader, _))| {
                let held = if reader == 0 {
                    0
                } else {
                    self.held.get(&reader).copied().unwrap_or(0)
                };
                (held, i)
            })
            .map(|(i, _)| i)
    }
}

#[derive(Clone, Copy)]
enum Admission {
    /// A playback hedge.
    Priority,
    Work(Workload),
}

impl Admission {
    const fn playback(self) -> bool {
        match self {
            Self::Priority => true,
            Self::Work(workload) => workload.rank().is_none(),
        }
    }
}

/// One admitted request holding `.1` slots for reader `.2`; dropping it hands them to
/// the next waiters.
#[derive(Debug)]
pub(crate) struct Permit(Option<Arc<Downloads>>, usize, u64);

impl Permit {
    /// Slots this permit holds.
    pub(crate) const fn slots(&self) -> usize {
        self.1
    }
}

/// A parked request. If it leaves, the free slots it was too heavy for go to those behind it.
struct Waiting<'a> {
    downloads: &'a Arc<Downloads>,
    rx: Option<oneshot::Receiver<Permit>>,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if let Some(rx) = self.rx.take() {
            // Closed first, so the release sees this waiter as gone.
            drop(rx);
            Arc::clone(self.downloads).release(0, 0);
        }
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        if let Some(owner) = self.0.take() {
            owner.release(self.1, self.2);
        }
    }
}

impl Permit {
    /// Holds no slots: a STAT small enough to skip admission.
    pub(crate) const fn none() -> Self {
        Self(None, 0, 0)
    }
}

impl Downloads {
    #[must_use]
    pub fn new(permits: usize) -> Arc<Self> {
        Arc::new(Self {
            lanes: Mutex::new(Lanes {
                total: permits,
                free: permits,
                priority: VecDeque::new(),
                urgent: VecDeque::new(),
                background: Default::default(),
                held: HashMap::new(),
                owed: 0,
            }),
            viewers: Arc::default(),
        })
    }

    pub(crate) const fn viewers(&self) -> &Arc<Viewers> {
        &self.viewers
    }

    /// Changes the number of slots; requests holding slots keep them, and a lowered
    /// total takes effect as they finish.
    pub fn resize(self: &Arc<Self>, permits: usize) {
        let added = {
            let mut lanes = self.lock();
            let added = permits.saturating_sub(lanes.total);
            let removed = lanes.total.saturating_sub(permits);
            lanes.total = permits;
            let repaid = added.min(lanes.owed);
            lanes.owed -= repaid;
            let taken = removed.min(lanes.free);
            lanes.free -= taken;
            lanes.owed += removed - taken;
            added - repaid
        };
        if added > 0 {
            Arc::clone(self).release(added, 0);
        }
    }

    /// Slots nobody holds.
    #[must_use]
    pub fn available_permits(&self) -> usize {
        self.lock().free
    }

    /// Every slot, held or not.
    #[must_use]
    pub fn total_permits(&self) -> usize {
        self.lock().total
    }

    /// Live transfers waiting for global admission; abandoned waiters do not count.
    pub(crate) fn pressured(&self) -> bool {
        let lanes = self.lock();
        lanes
            .priority
            .iter()
            .chain(&lanes.urgent)
            .chain(lanes.background.iter().flatten())
            .any(|(_, _, tx)| !tx.is_closed())
    }

    /// Whether [`Self::acquire_priority`] would admit this request right now. A snapshot,
    /// not a reservation.
    pub(crate) fn can_acquire_priority(&self, weight: usize) -> bool {
        let lanes = self.lock();
        let weight = weight.clamp(1, lanes.total.max(1));
        lanes.priority.is_empty() && lanes.fits(true, weight)
    }

    #[cfg(test)]
    fn can_acquire(&self, workload: Workload, weight: usize) -> bool {
        let lanes = self.lock();
        !lanes.queued(workload) && lanes.fits(workload.rank().is_none(), weight)
    }

    /// Waits for `weight` slots (capped at the total); `urgent` waiters are served
    /// before every background one, each lane strictly in order.
    /// Cancel-safe: slots granted to a waiter that left are handed on.
    #[cfg(test)]
    pub(crate) async fn acquire(self: &Arc<Self>, urgent: bool, weight: usize) -> Option<Permit> {
        let workload = if urgent {
            Workload::Stream
        } else {
            Workload::Queue
        };
        self.acquire_for(workload, weight, 0).await
    }

    /// [`acquire`](Self::acquire) for playback `reader` (`0`: none), which shares the
    /// playback slots fairly with other readers.
    pub(crate) async fn acquire_for(
        self: &Arc<Self>,
        workload: Workload,
        weight: usize,
        reader: u64,
    ) -> Option<Permit> {
        let reader = match workload {
            Workload::Stream | Workload::Cache => reader,
            Workload::Import => IMPORT_READER,
            _ => 0,
        };
        self.admit(Admission::Work(workload), weight, reader).await
    }

    /// Admits a playback hedge ahead of every other lane, so a rescue for a stalled head
    /// does not queue behind read-ahead. Hedges are served in arrival order.
    pub(crate) async fn acquire_priority(self: &Arc<Self>, weight: usize) -> Option<Permit> {
        self.admit(Admission::Priority, weight, 0).await
    }

    async fn admit(
        self: &Arc<Self>,
        admission: Admission,
        weight: usize,
        reader: u64,
    ) -> Option<Permit> {
        let rx = {
            let mut lanes = self.lock();
            let weight = weight.clamp(1, lanes.total.max(1));
            let queued = match admission {
                Admission::Priority => !lanes.priority.is_empty(),
                Admission::Work(workload) => lanes.queued(workload),
            };
            if !queued && lanes.fits(admission.playback(), weight) {
                lanes.take(weight);
                lanes.hold(reader, weight);
                return Some(Permit(Some(Arc::clone(self)), weight, reader));
            }
            let (tx, rx) = oneshot::channel();
            let lane = match admission {
                Admission::Priority => &mut lanes.priority,
                Admission::Work(workload) => match workload.rank() {
                    None => &mut lanes.urgent,
                    Some(rank) => &mut lanes.background[rank],
                },
            };
            // Amortised sweep of waiters that gave up.
            if lane.len() >= 64 && lane.len().is_power_of_two() {
                lane.retain(|(_, _, w)| !w.is_closed());
            }
            lane.push_back((weight, reader, tx));
            rx
        };
        let mut waiting = Waiting {
            downloads: self,
            rx: Some(rx),
        };
        let permit = waiting.rx.as_mut()?.await.ok();
        waiting.rx = None;
        permit
    }

    fn release(self: Arc<Self>, weight: usize, reader: u64) {
        let mut returned = (weight, reader);
        loop {
            let mut guard = self.lock();
            let lanes = &mut *guard;
            let repaid = returned.0.min(lanes.owed);
            lanes.owed -= repaid;
            lanes.free += returned.0 - repaid;
            lanes.unhold(returned.1, returned.0);
            for lane in [&mut lanes.priority, &mut lanes.urgent]
                .into_iter()
                .chain(&mut lanes.background)
            {
                while lane.front().is_some_and(|(_, _, w)| w.is_closed()) {
                    lane.pop_front();
                }
            }
            let playback = !lanes.priority.is_empty() || !lanes.urgent.is_empty();
            let lane = if !lanes.priority.is_empty() {
                &lanes.priority
            } else if !lanes.urgent.is_empty() {
                &lanes.urgent
            } else if let Some(lane) = lanes.background.iter().find(|lane| !lane.is_empty()) {
                lane
            } else {
                return;
            };
            let Some(at) = lanes.next_in(lane) else {
                return;
            };
            let wanted = lane[at].0;
            if !lanes.fits(playback, wanted) {
                return;
            }
            lanes.take(wanted);
            let lane = if !lanes.priority.is_empty() {
                &mut lanes.priority
            } else if !lanes.urgent.is_empty() {
                &mut lanes.urgent
            } else {
                lanes
                    .background
                    .iter_mut()
                    .find(|lane| !lane.is_empty())
                    .expect("a waiter was just found")
            };
            let (next, waiter_reader, waiter) = lane.remove(at).expect("index was just checked");
            lanes.hold(waiter_reader, next);
            drop(guard);
            returned = match waiter.send(Permit(Some(Arc::clone(&self)), next, waiter_reader)) {
                Ok(()) => (0, 0),
                // That waiter left; disarm so its slots are handed on here, not recursively.
                Err(mut permit) => {
                    permit.0 = None;
                    (next, waiter_reader)
                }
            };
        }
    }

    fn lock(&self) -> MutexGuard<'_, Lanes> {
        self.lanes.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn playback_borrows_a_quarter_past_a_full_total_and_repays_it_first() {
        let downloads = Downloads::new(8);
        let mut queue = Vec::new();
        for _ in 0..8 {
            queue.push(downloads.acquire(false, 1).await.unwrap());
        }
        let first = downloads.acquire(true, 1).await.unwrap();
        let second = downloads.acquire(true, 1).await.unwrap();
        assert!(!downloads.can_acquire(Workload::Stream, 1));
        assert!(!downloads.can_acquire(Workload::Cache, 1));
        drop((first, second));
        assert_eq!(downloads.available_permits(), 0);
        assert!(downloads.can_acquire(Workload::Stream, 2));
        assert!(!downloads.can_acquire(Workload::Queue, 1));
        queue.pop();
        assert_eq!(downloads.available_permits(), 1);
    }

    #[tokio::test]
    async fn a_new_cache_reader_is_admitted_ahead_of_another_readers_backlog() {
        let downloads = Downloads::new(2);
        let first = downloads.acquire_for(Workload::Cache, 1, 1).await;
        let second = downloads.acquire_for(Workload::Cache, 1, 1).await;
        let order = Arc::new(Mutex::new(Vec::new()));
        let mut waiters = Vec::new();
        for reader in [1, 1, 1, 2] {
            let (downloads, order) = (Arc::clone(&downloads), Arc::clone(&order));
            waiters.push(tokio::spawn(async move {
                let permit = downloads.acquire_for(Workload::Cache, 1, reader).await;
                order.lock().unwrap().push(reader);
                drop(permit);
            }));
            tokio::task::yield_now().await;
        }
        tokio::task::yield_now().await;
        drop(first);
        drop(second);
        for waiter in waiters {
            waiter.await.unwrap();
        }
        let order = order.lock().unwrap().clone();
        assert_eq!(order[0], 2, "{order:?}");
    }

    #[tokio::test]
    async fn an_import_keeps_its_turn_beside_cache_readers() {
        let downloads = Downloads::new(1);
        let held = downloads.acquire_for(Workload::Cache, 1, 1).await;
        let order = Arc::new(Mutex::new(Vec::new()));
        let mut waiters = Vec::new();
        for (workload, reader) in [(Workload::Import, 0), (Workload::Cache, 1)] {
            let (downloads, order) = (Arc::clone(&downloads), Arc::clone(&order));
            waiters.push(tokio::spawn(async move {
                let permit = downloads.acquire_for(workload, 1, reader).await;
                order.lock().unwrap().push(workload);
                drop(permit);
            }));
            tokio::task::yield_now().await;
        }
        drop(held);
        for waiter in waiters {
            waiter.await.unwrap();
        }
        assert_eq!(*order.lock().unwrap(), [Workload::Import, Workload::Cache]);
    }

    #[tokio::test]
    async fn background_waiters_are_served_by_rank() {
        let downloads = Downloads::new(1);
        let held = downloads.acquire(false, 1).await;
        let order = Arc::new(Mutex::new(Vec::new()));
        let mut waiters = Vec::new();
        for workload in [
            Workload::Health,
            Workload::Warm,
            Workload::Queue,
            Workload::Cache,
        ] {
            let (downloads, order) = (Arc::clone(&downloads), Arc::clone(&order));
            waiters.push(tokio::spawn(async move {
                let permit = downloads.acquire_for(workload, 1, 0).await;
                order.lock().unwrap().push(workload);
                drop(permit);
            }));
            tokio::task::yield_now().await;
        }
        drop(held);
        for waiter in waiters {
            waiter.await.unwrap();
        }
        assert_eq!(
            *order.lock().unwrap(),
            [
                Workload::Cache,
                Workload::Queue,
                Workload::Warm,
                Workload::Health
            ]
        );
    }

    #[tokio::test]
    async fn a_resize_keeps_held_slots_and_lowers_the_total_as_they_finish() {
        let downloads = Downloads::new(2);
        let a = downloads.acquire(false, 1).await;
        let b = downloads.acquire(false, 1).await;
        downloads.resize(1);
        assert_eq!(downloads.available_permits(), 0);
        drop(a);
        assert_eq!(downloads.available_permits(), 0);
        drop(b);
        assert_eq!(downloads.available_permits(), 1);
        let waiting = tokio::spawn({
            let downloads = Arc::clone(&downloads);
            let held = downloads.acquire(false, 1).await;
            async move {
                let next = downloads.acquire(false, 1).await;
                drop(held);
                next.is_some()
            }
        });
        tokio::task::yield_now().await;
        downloads.resize(3);
        assert!(waiting.await.unwrap());
        assert_eq!(downloads.available_permits(), 3);
    }

    #[tokio::test]
    async fn streams_overtake_waiting_background_requests() {
        let downloads = Downloads::new(1);
        let held = downloads.acquire(false, 1).await;
        let background = tokio::spawn({
            let d = Arc::clone(&downloads);
            async move { d.acquire(false, 1).await }
        });
        tokio::task::yield_now().await;
        let abandoned = {
            let d = Arc::clone(&downloads);
            tokio::spawn(async move { d.acquire(true, 1).await })
        };
        tokio::task::yield_now().await;
        abandoned.abort();
        let _ = abandoned.await;
        let stream = tokio::spawn({
            let d = Arc::clone(&downloads);
            async move { d.acquire(true, 1).await }
        });
        tokio::task::yield_now().await;

        drop(held);
        let stream = stream.await.unwrap();
        assert!(stream.is_some(), "the stream is served first");
        assert!(!background.is_finished());
        drop(stream);
        drop(background.await.unwrap());
        assert_eq!(downloads.available_permits(), 1, "no slot leaked");
    }

    #[tokio::test]
    async fn a_freed_slot_goes_to_the_stream_holding_fewest() {
        let downloads = Downloads::new(2);
        let first = downloads.acquire_for(Workload::Stream, 1, 1).await.unwrap();
        let _second = downloads.acquire_for(Workload::Stream, 1, 1).await.unwrap();
        let waiter = |reader| {
            let d = Arc::clone(&downloads);
            tokio::spawn(async move { d.acquire_for(Workload::Stream, 1, reader).await })
        };
        let deep = waiter(1);
        tokio::task::yield_now().await;
        let late = waiter(2);
        tokio::task::yield_now().await;

        drop(first);
        let late = late.await.unwrap();
        assert!(late.is_some(), "the reader holding nothing goes first");
        assert!(
            !deep.is_finished(),
            "the older waiter of the deep reader waits"
        );
        drop(late);
        drop(deep.await.unwrap());
    }

    #[tokio::test]
    async fn a_heavy_waiter_is_not_overtaken_by_lighter_ones() {
        let downloads = Downloads::new(4);
        let held = downloads.acquire(true, 2).await;
        assert!(downloads.can_acquire_priority(1));
        assert!(!downloads.can_acquire_priority(4));
        let heavy = tokio::spawn({
            let d = Arc::clone(&downloads);
            async move { d.acquire(true, 9).await }
        });
        tokio::task::yield_now().await;
        let light = tokio::spawn({
            let d = Arc::clone(&downloads);
            async move { d.acquire(true, 1).await }
        });
        tokio::task::yield_now().await;
        assert!(
            !light.is_finished(),
            "free slots wait for the older heavy request"
        );

        drop(held);
        let heavy = heavy.await.unwrap();
        assert_eq!(
            downloads.available_permits(),
            0,
            "weight is capped at the total"
        );
        drop(heavy);
        drop(light.await.unwrap());
        assert_eq!(downloads.available_permits(), 4, "no slot leaked");
        assert!(downloads.can_acquire_priority(9));
    }

    #[tokio::test]
    async fn priority_waiters_overtake_urgent_and_background_in_fifo_order() {
        let downloads = Downloads::new(1);
        let held = downloads.acquire(false, 1).await;

        let background = tokio::spawn({
            let d = Arc::clone(&downloads);
            async move { d.acquire(false, 1).await }
        });
        tokio::task::yield_now().await;
        let urgent = tokio::spawn({
            let d = Arc::clone(&downloads);
            async move { d.acquire(true, 1).await }
        });
        tokio::task::yield_now().await;
        let first_priority = tokio::spawn({
            let d = Arc::clone(&downloads);
            async move { d.acquire_priority(1).await }
        });
        tokio::task::yield_now().await;
        let second_priority = tokio::spawn({
            let d = Arc::clone(&downloads);
            async move { d.acquire_priority(1).await }
        });
        tokio::task::yield_now().await;

        assert!(!downloads.can_acquire_priority(1));
        drop(held);

        let p1 = first_priority.await.unwrap();
        assert!(p1.is_some(), "oldest priority waiter runs first");
        assert!(!second_priority.is_finished());
        assert!(!urgent.is_finished());
        assert!(!background.is_finished());

        drop(p1);
        let p2 = second_priority.await.unwrap();
        assert!(p2.is_some(), "priority waiters are served in arrival order");
        assert!(!urgent.is_finished());
        assert!(!background.is_finished());

        drop(p2);
        let u = urgent.await.unwrap();
        assert!(u.is_some(), "urgent runs after priority");
        assert!(!background.is_finished());

        drop(u);
        drop(background.await.unwrap());
        assert_eq!(downloads.available_permits(), 1, "no slot leaked");
    }

    #[tokio::test]
    async fn priority_waiter_bypasses_queued_heavy_urgent_waiter() {
        let downloads = Downloads::new(4);
        let held = downloads.acquire(true, 2).await;

        let heavy = tokio::spawn({
            let d = Arc::clone(&downloads);
            async move { d.acquire(true, 4).await }
        });
        tokio::task::yield_now().await;
        let regular = tokio::spawn({
            let d = Arc::clone(&downloads);
            async move { d.acquire(true, 1).await }
        });
        tokio::task::yield_now().await;
        assert!(!regular.is_finished());
        assert!(
            downloads.can_acquire_priority(1),
            "priority hedges see the free slot ahead of queued urgent waiters"
        );

        let hedge = downloads.acquire_priority(1).await;
        assert!(
            hedge.is_some(),
            "priority hedge takes a free slot ahead of queued urgent waiters"
        );
        assert_eq!(downloads.available_permits(), 1);
        assert!(!heavy.is_finished());

        drop(hedge);
        drop(held);
        let heavy = heavy.await.unwrap();
        assert!(heavy.is_some());
        drop(heavy);
        drop(regular.await.unwrap());
        assert_eq!(downloads.available_permits(), 4, "no slot leaked");
    }

    #[tokio::test]
    async fn a_cancelled_heavy_waiter_hands_free_slots_to_those_behind_it() {
        let downloads = Downloads::new(8);
        let _held = downloads.acquire(false, 6).await.unwrap();
        for hedge in [false, true] {
            let heavy = tokio::spawn({
                let d = Arc::clone(&downloads);
                async move {
                    if hedge {
                        d.acquire_priority(8).await
                    } else {
                        d.acquire(false, 4).await
                    }
                }
            });
            tokio::task::yield_now().await;
            let light = tokio::spawn({
                let d = Arc::clone(&downloads);
                async move { d.acquire(false, 1).await }
            });
            tokio::task::yield_now().await;
            assert!(!light.is_finished());
            heavy.abort();
            tokio::time::timeout(std::time::Duration::from_secs(1), light)
                .await
                .expect("the free slots go to the next waiter")
                .unwrap();
        }
    }
}
