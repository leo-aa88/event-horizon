//! Lock-free transport between the audio thread and everything else.
//!
//! Only atomics are used, so nothing here can block, allocate or be left in
//! a torn state by a thread that stops at an arbitrary point.

use crate::engine::{FreezeStatus, Meter};
use crate::params::{ParamId, ParamValues, PARAM_COUNT};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};

/// Current parameter values (normalized), readable from any thread.
///
/// `epoch(id)` counts changes that did *not* come from the plugin editor
/// (host automation, host state restore). The editor uses it to tell its own
/// edits from external ones.
#[derive(Debug)]
pub struct SharedParams {
    values: [AtomicU64; PARAM_COUNT],
    epochs: [AtomicU32; PARAM_COUNT],
    /// Bumped on every full restore.
    restore_epoch: AtomicU32,
}

impl Default for SharedParams {
    fn default() -> Self {
        Self::new(&ParamValues::default())
    }
}

impl SharedParams {
    pub fn new(values: &ParamValues) -> Self {
        SharedParams {
            values: std::array::from_fn(|i| AtomicU64::new(values.0[i].to_bits())),
            epochs: std::array::from_fn(|_| AtomicU32::new(0)),
            restore_epoch: AtomicU32::new(0),
        }
    }

    #[inline]
    pub fn get(&self, id: ParamId) -> f64 {
        f64::from_bits(self.values[id.index()].load(Ordering::Relaxed))
    }

    /// Stores a value that originated in the plugin editor.
    #[inline]
    pub fn set_from_editor(&self, id: ParamId, normalized: f64) {
        self.values[id.index()].store(normalized.to_bits(), Ordering::Relaxed);
    }

    /// Stores a value that originated outside the editor and bumps the
    /// parameter's epoch.
    #[inline]
    pub fn set_from_host(&self, id: ParamId, normalized: f64) {
        self.values[id.index()].store(normalized.to_bits(), Ordering::Relaxed);
        self.epochs[id.index()].fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn epoch(&self, id: ParamId) -> u32 {
        self.epochs[id.index()].load(Ordering::Relaxed)
    }

    /// Replaces every value (state restore) and bumps the restore epoch.
    pub fn set_all_from_host(&self, values: &ParamValues) {
        for (slot, v) in self.values.iter().zip(values.0.iter()) {
            slot.store(v.to_bits(), Ordering::Relaxed);
        }
        self.restore_epoch.fetch_add(1, Ordering::Release);
    }

    #[inline]
    pub fn restore_epoch(&self) -> u32 {
        self.restore_epoch.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> ParamValues {
        ParamValues(std::array::from_fn(|i| {
            f64::from_bits(self.values[i].load(Ordering::Relaxed))
        }))
    }
}

/// Kind of an editor-to-audio message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum EditKind {
    Value = 0,
    Begin = 1,
    End = 2,
}

/// One editor-to-audio message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditEvent {
    pub kind: EditKind,
    pub id: ParamId,
    /// Normalized value (meaningful for [`EditKind::Value`]).
    pub value: f64,
}

const VALUE_BITS: u32 = 48;
const VALUE_MAX: u64 = (1 << VALUE_BITS) - 1;

impl EditEvent {
    /// Packs into one word. The value is quantized to 48 bits (about
    /// 3.6e-15), far below any audible or stepped resolution.
    pub fn pack(&self) -> u64 {
        let v = (self.value.clamp(0.0, 1.0) * VALUE_MAX as f64).round() as u64;
        ((self.kind as u64) << 56) | ((self.id.id() as u64) << 48) | v
    }

    pub fn unpack(word: u64) -> Option<EditEvent> {
        let kind = match word >> 56 {
            0 => EditKind::Value,
            1 => EditKind::Begin,
            2 => EditKind::End,
            _ => return None,
        };
        let id = ParamId::from_id(((word >> 48) & 0xff) as u32)?;
        let value = (word & VALUE_MAX) as f64 / VALUE_MAX as f64;
        Some(EditEvent { kind, id, value })
    }
}

/// Bounded single-producer single-consumer queue of [`EditEvent`]s.
///
/// `push` fails when full: the producer keeps the event and retries, so an
/// overload is never a silent loss. With more than one producer or consumer
/// the queue stays memory-safe but may drop or repeat events; callers that
/// have several producer threads serialize them with a lock on the
/// non-real-time side.
#[derive(Debug)]
pub struct EditQueue {
    slots: Box<[AtomicU64]>,
    mask: usize,
    head: AtomicUsize,
    tail: AtomicUsize,
}

impl EditQueue {
    /// `capacity` is rounded up to a power of two.
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(2).next_power_of_two();
        EditQueue {
            slots: (0..cap).map(|_| AtomicU64::new(0)).collect(),
            mask: cap - 1,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.mask + 1
    }

    /// Producer side. Returns `false` if the queue is full.
    pub fn push(&self, event: EditEvent) -> bool {
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if tail.wrapping_sub(head) > self.mask {
            return false;
        }
        self.slots[tail & self.mask].store(event.pack(), Ordering::Relaxed);
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        true
    }

    /// Consumer side. Wait-free.
    pub fn pop(&self) -> Option<EditEvent> {
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        if head == tail {
            return None;
        }
        let word = self.slots[head & self.mask].load(Ordering::Relaxed);
        self.head.store(head.wrapping_add(1), Ordering::Release);
        EditEvent::unpack(word)
    }

    pub fn is_empty(&self) -> bool {
        self.head.load(Ordering::Acquire) == self.tail.load(Ordering::Acquire)
    }
}

/// Mailbox for a complete parameter set (state restore) delivered to the
/// audio thread. A sequence lock makes the set atomic: the reader either
/// gets one complete post or nothing (and tries again next block).
#[derive(Debug)]
pub struct RestoreMailbox {
    seq: AtomicU32,
    values: [AtomicU64; PARAM_COUNT],
}

impl Default for RestoreMailbox {
    fn default() -> Self {
        RestoreMailbox {
            seq: AtomicU32::new(0),
            values: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }
}

impl RestoreMailbox {
    /// Posts a complete set. Callers serialize posts (single writer).
    pub fn post(&self, values: &ParamValues) {
        self.seq.fetch_add(1, Ordering::AcqRel); // odd: writing
        for (slot, v) in self.values.iter().zip(values.0.iter()) {
            slot.store(v.to_bits(), Ordering::Relaxed);
        }
        self.seq.fetch_add(1, Ordering::AcqRel); // even: complete
    }

    /// Takes the latest complete post that `last_seen` has not consumed.
    /// Wait-free.
    pub fn take(&self, last_seen: &mut u32) -> Option<ParamValues> {
        let s1 = self.seq.load(Ordering::Acquire);
        if s1 & 1 == 1 || s1 == *last_seen {
            return None;
        }
        let v = ParamValues(std::array::from_fn(|i| {
            f64::from_bits(self.values[i].load(Ordering::Relaxed))
        }));
        if self.seq.load(Ordering::Acquire) != s1 {
            return None;
        }
        *last_seen = s1;
        Some(v)
    }
}

/// Real meter values published by the audio thread for the editor.
#[derive(Debug)]
pub struct SharedMeter {
    peak_l: AtomicU32,
    peak_r: AtomicU32,
    wet_gain: AtomicU32,
    loop_gain: AtomicU32,
    grains: AtomicU32,
    grains_skipped: AtomicU32,
    poison: AtomicU32,
    freeze: AtomicU8,
    /// Incremented on every publish; a reader that sees no change knows the
    /// audio thread is not running and must not present stale data as live.
    seq: AtomicU32,
}

impl Default for SharedMeter {
    fn default() -> Self {
        SharedMeter {
            peak_l: AtomicU32::new(0f32.to_bits()),
            peak_r: AtomicU32::new(0f32.to_bits()),
            wet_gain: AtomicU32::new(1f32.to_bits()),
            loop_gain: AtomicU32::new(1f32.to_bits()),
            grains: AtomicU32::new(0),
            grains_skipped: AtomicU32::new(0),
            poison: AtomicU32::new(0),
            freeze: AtomicU8::new(0),
            seq: AtomicU32::new(0),
        }
    }
}

impl SharedMeter {
    /// Audio thread: publishes one measurement window. Peaks and minimum
    /// gains accumulate until the reader takes them.
    pub fn publish(&self, m: &Meter) {
        let max = |a: &AtomicU32, v: f32| {
            let cur = f32::from_bits(a.load(Ordering::Relaxed));
            if v > cur {
                a.store(v.to_bits(), Ordering::Relaxed);
            }
        };
        let min = |a: &AtomicU32, v: f32| {
            let cur = f32::from_bits(a.load(Ordering::Relaxed));
            if v < cur {
                a.store(v.to_bits(), Ordering::Relaxed);
            }
        };
        max(&self.peak_l, m.peak_l);
        max(&self.peak_r, m.peak_r);
        min(&self.wet_gain, m.wet_gain_min);
        min(&self.loop_gain, m.loop_gain_min);
        self.grains.store(m.grains, Ordering::Relaxed);
        self.grains_skipped
            .store(m.grains_skipped, Ordering::Relaxed);
        self.poison.store(m.poison_resets, Ordering::Relaxed);
        self.freeze.store(m.freeze as u8, Ordering::Relaxed);
        self.seq.fetch_add(1, Ordering::Release);
    }

    /// Editor: reads the accumulated window and starts a new one.
    pub fn take(&self) -> (Meter, u32) {
        let m = Meter {
            peak_l: f32::from_bits(self.peak_l.swap(0f32.to_bits(), Ordering::Relaxed)),
            peak_r: f32::from_bits(self.peak_r.swap(0f32.to_bits(), Ordering::Relaxed)),
            wet_gain_min: f32::from_bits(self.wet_gain.swap(1f32.to_bits(), Ordering::Relaxed)),
            loop_gain_min: f32::from_bits(self.loop_gain.swap(1f32.to_bits(), Ordering::Relaxed)),
            grains: self.grains.load(Ordering::Relaxed),
            grains_skipped: self.grains_skipped.load(Ordering::Relaxed),
            poison_resets: self.poison.load(Ordering::Relaxed),
            freeze: FreezeStatus::from_u8(self.freeze.load(Ordering::Relaxed)),
        };
        (m, self.seq.load(Ordering::Acquire))
    }

    /// Freeze status without consuming the window.
    pub fn freeze(&self) -> FreezeStatus {
        FreezeStatus::from_u8(self.freeze.load(Ordering::Relaxed))
    }

    pub fn seq(&self) -> u32 {
        self.seq.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn edit_event_packs_exactly_enough() {
        for id in ParamId::ALL {
            for kind in [EditKind::Value, EditKind::Begin, EditKind::End] {
                for k in 0..=1000 {
                    let value = k as f64 / 1000.0;
                    let e = EditEvent { kind, id, value };
                    let back = EditEvent::unpack(e.pack()).unwrap();
                    assert_eq!((back.kind, back.id), (kind, id));
                    assert!((back.value - value).abs() < 1e-13);
                    // Stepped values survive canonicalization exactly.
                    if id.desc().is_stepped() {
                        assert_eq!(id.desc().sanitize(back.value), id.desc().sanitize(value));
                    }
                }
            }
        }
        assert_eq!(EditEvent::unpack(0xff << 56), None);
        assert_eq!(EditEvent::unpack(0), None); // id 0 does not exist
    }

    #[test]
    fn queue_is_fifo_bounded_and_reports_full() {
        let q = EditQueue::new(8);
        assert_eq!(q.capacity(), 8);
        let ev = |i: usize| EditEvent {
            kind: EditKind::Value,
            id: ParamId::Mix,
            value: i as f64 / 100.0,
        };
        for i in 0..8 {
            assert!(q.push(ev(i)));
        }
        assert!(!q.push(ev(99)), "full queue must refuse, not overwrite");
        for i in 0..8 {
            assert!((q.pop().unwrap().value - i as f64 / 100.0).abs() < 1e-12);
        }
        assert!(q.pop().is_none() && q.is_empty());
    }

    #[test]
    fn queue_survives_a_real_producer_and_consumer() {
        let q = Arc::new(EditQueue::new(64));
        let total = 200_000usize;
        let producer = {
            let q = q.clone();
            std::thread::spawn(move || {
                for i in 0..total {
                    let e = EditEvent {
                        kind: EditKind::Value,
                        id: ParamId::Decay,
                        value: (i % 1000) as f64 / 1000.0,
                    };
                    while !q.push(e) {
                        std::thread::yield_now();
                    }
                }
            })
        };
        let mut got = 0usize;
        while got < total {
            if let Some(e) = q.pop() {
                assert!(
                    (e.value - (got % 1000) as f64 / 1000.0).abs() < 1e-12,
                    "order broken at {got}"
                );
                got += 1;
            } else {
                std::thread::yield_now();
            }
        }
        producer.join().unwrap();
        assert!(q.is_empty());
    }

    #[test]
    fn mailbox_delivers_whole_sets_once() {
        let mb = Arc::new(RestoreMailbox::default());
        let mut seen = 0;
        assert!(mb.take(&mut seen).is_none());
        let a = ParamValues::default().with(ParamId::Decay, 77.0);
        mb.post(&a);
        assert_eq!(mb.take(&mut seen), Some(a));
        assert!(mb.take(&mut seen).is_none());

        // A writer hammering alternate sets must never produce a mixed read.
        let all = |x: f64| ParamValues([x; PARAM_COUNT]);
        let writer = {
            let mb = mb.clone();
            std::thread::spawn(move || {
                for i in 0..50_000 {
                    mb.post(&all(if i % 2 == 0 { 0.25 } else { 0.75 }));
                }
            })
        };
        let mut reads = 0;
        while !writer.is_finished() {
            if let Some(v) = mb.take(&mut seen) {
                assert!(v.0.iter().all(|x| *x == v.0[0]), "torn read");
                reads += 1;
            }
        }
        writer.join().unwrap();
        let _ = reads;
    }

    #[test]
    fn shared_params_track_external_changes_only() {
        let p = SharedParams::default();
        p.set_from_editor(ParamId::Mix, 0.8);
        assert_eq!(p.get(ParamId::Mix), 0.8);
        assert_eq!(p.epoch(ParamId::Mix), 0);
        p.set_from_host(ParamId::Mix, 0.2);
        assert_eq!(p.epoch(ParamId::Mix), 1);
        assert_eq!(p.epoch(ParamId::Decay), 0);
        let r = p.restore_epoch();
        p.set_all_from_host(&ParamValues::default());
        assert_eq!(p.restore_epoch(), r + 1);
        assert_eq!(p.snapshot(), ParamValues::default());
    }

    #[test]
    fn meter_accumulates_until_taken() {
        let m = SharedMeter::default();
        let a = Meter {
            peak_l: 0.5,
            wet_gain_min: 0.7,
            freeze: FreezeStatus::Frozen,
            ..Default::default()
        };
        m.publish(&a);
        let b = Meter {
            peak_l: 0.2,
            peak_r: 0.9,
            freeze: FreezeStatus::Frozen,
            ..Default::default()
        };
        m.publish(&b);
        let (got, seq) = m.take();
        assert_eq!((got.peak_l, got.peak_r, got.wet_gain_min), (0.5, 0.9, 0.7));
        assert_eq!(got.freeze, FreezeStatus::Frozen);
        assert_eq!(seq, 2);
        let (again, seq2) = m.take();
        assert_eq!((again.peak_l, again.wet_gain_min, seq2), (0.0, 1.0, 2));
    }
}
