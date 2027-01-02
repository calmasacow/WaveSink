//! Minimal lock-free SPSC ring buffer for f32 samples, connecting the mic
//! capture callback (producer) to the virtual-source playback callback
//! (consumer). Both run on PipeWire data threads; no locks, no allocation.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

pub struct Ring {
    buf: Box<[AtomicU32]>,
    /// Next write position (producer-owned).
    write: AtomicUsize,
    /// Next read position (consumer-owned).
    read: AtomicUsize,
    /// Most samples kept unread; also the most delay a stall can leave.
    window: AtomicUsize,
}

/// Samples kept unread at ordinary quanta (~85 ms of stereo at 48 kHz).
const WINDOW: usize = 8192;
/// Room for two cycles of PipeWire's largest quantum, 8192 stereo frames.
const CAPACITY: usize = 4 * WINDOW;
/// Samples the audio callbacks process at a time: whole stereo frames, and
/// the size their scratch buffers are allocated at.
pub const CHUNK: usize = 8192;

impl Ring {
    /// Capacity is rounded up to a power of two; effective capacity is
    /// `capacity - 1` (one slot distinguishes full from empty).
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.next_power_of_two().max(2);
        let buf = (0..cap).map(|_| AtomicU32::new(0)).collect::<Vec<_>>();
        Self {
            buf: buf.into_boxed_slice(),
            write: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            window: AtomicUsize::new(cap),
        }
    }

    /// A ring between the capture and playback sides of an insert.
    pub fn for_stereo_insert() -> Self {
        let ring = Self::new(CAPACITY);
        ring.window.store(WINDOW, Ordering::Relaxed);
        ring
    }

    /// Announce a cycle of `samples` before pushing it in chunks. A cycle
    /// too large for the window widens it, so none of it is overwritten
    /// unread; ordinary quanta keep the short delay.
    pub fn expect(&self, samples: usize) {
        self.window
            .fetch_max((samples * 2).min(self.buf.len()), Ordering::Relaxed);
    }

    fn mask(&self) -> usize {
        self.buf.len() - 1
    }

    /// Push samples; drops the oldest unread data on overflow (live audio -
    /// stale samples are worthless).
    pub fn push(&self, samples: &[f32]) {
        let mask = self.mask();
        let mut w = self.write.load(Ordering::Relaxed);
        for &s in samples {
            self.buf[w & mask].store(s.to_bits(), Ordering::Relaxed);
            w = w.wrapping_add(1);
        }
        self.write.store(w, Ordering::Release);
        // If the producer lapped the consumer, advance the read cursor so
        // the consumer only ever sees the freshest window.
        let r = self.read.load(Ordering::Acquire);
        let window = self.window.load(Ordering::Relaxed);
        if w.wrapping_sub(r) > window {
            self.read.store(w.wrapping_sub(window), Ordering::Release);
        }
    }

    /// Pop up to `out.len()` samples; unfilled tail is zeroed (underrun).
    /// Returns the number of real samples written.
    pub fn pop(&self, out: &mut [f32]) -> usize {
        let mask = self.mask();
        let w = self.write.load(Ordering::Acquire);
        let mut r = self.read.load(Ordering::Relaxed);
        let avail = w.wrapping_sub(r).min(out.len());
        for slot in out.iter_mut().take(avail) {
            *slot = f32::from_bits(self.buf[r & mask].load(Ordering::Relaxed));
            r = r.wrapping_add(1);
        }
        self.read.store(r, Ordering::Release);
        for slot in out.iter_mut().skip(avail) {
            *slot = 0.0;
        }
        avail
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_quantum_survives_in_order_and_small_ones_stay_short() {
        let ring = Ring::for_stereo_insert();
        ring.push(&vec![0.0; 3 * WINDOW]);
        assert_eq!(ring.pop(&mut vec![0.0; CAPACITY]), WINDOW);

        // 8192 numbered stereo frames, as the callbacks push them.
        let cycle: Vec<f32> = (0..2 * 8192).map(|i| i as f32).collect();
        for _ in 0..3 {
            ring.expect(cycle.len());
            for chunk in cycle.chunks(CHUNK) {
                ring.push(chunk);
            }
            let mut out = vec![0.0; cycle.len()];
            assert_eq!(ring.pop(&mut out), cycle.len());
            assert_eq!(out, cycle);
        }
    }

    #[test]
    fn roundtrip_and_underrun() {
        let ring = Ring::new(8);
        ring.push(&[1.0, 2.0, 3.0]);
        let mut out = [0.0f32; 5];
        let n = ring.pop(&mut out);
        assert_eq!(n, 3);
        assert_eq!(&out[..3], &[1.0, 2.0, 3.0]);
        assert_eq!(&out[3..], &[0.0, 0.0]); // underrun zero-fill
    }

    #[test]
    fn overflow_keeps_freshest_window(// producer overruns consumer
    ) {
        let ring = Ring::new(4); // effective window of 4
        let data: Vec<f32> = (0..10).map(|i| i as f32).collect();
        ring.push(&data);
        let mut out = [0.0f32; 4];
        let n = ring.pop(&mut out);
        assert_eq!(n, 4);
        assert_eq!(out, [6.0, 7.0, 8.0, 9.0]); // freshest 4 survive
    }
}
