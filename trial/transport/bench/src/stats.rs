use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const SIZE: usize = 64;
pub const HZ: u64 = 60;

#[derive(Clone)]
pub struct Rec {
    pub t0: Instant,
    pub rtt: Arc<Mutex<Vec<Option<f64>>>>,
}

impl Rec {
    pub fn new(n: usize) -> Self {
        Rec { t0: Instant::now(), rtt: Arc::new(Mutex::new(vec![None; n])) }
    }
    pub fn msg(&self, seq: u64) -> [u8; SIZE] {
        let mut m = [0u8; SIZE];
        m[..8].copy_from_slice(&seq.to_le_bytes());
        m[8..16].copy_from_slice(&(self.t0.elapsed().as_nanos() as u64).to_le_bytes());
        m
    }
    pub fn got(&self, m: &[u8]) {
        let seq = u64::from_le_bytes(m[..8].try_into().unwrap()) as usize;
        let sent = u64::from_le_bytes(m[8..16].try_into().unwrap());
        let ms = (self.t0.elapsed().as_nanos() as u64 - sent) as f64 / 1e6;
        let mut r = self.rtt.lock().unwrap();
        if seq < r.len() && r[seq].is_none() {
            r[seq] = Some(ms);
        }
    }
    pub fn report(&self, name: &str, base_ms: f64) {
        let r = self.rtt.lock().unwrap();
        let n = r.len();
        let mut v: Vec<f64> = r.iter().flatten().copied().collect();
        let lost = n - v.len();
        // Jitter as in RFC 3550: the mean change between consecutive arrivals.
        let seqd: Vec<f64> = r.iter().flatten().copied().collect();
        let jitter = seqd.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>() / (seqd.len().max(2) - 1) as f64;
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
        let late = v.iter().filter(|&&x| x > base_ms + 20.0).count();
        println!(
            "{name:28} n={n} lost={:.2}% p50={:.1} p95={:.1} p99={:.1} max={:.1} jitter={:.2} late>+20ms={:.2}%",
            100.0 * lost as f64 / n as f64,
            p(0.5),
            p(0.95),
            p(0.99),
            v[v.len() - 1],
            jitter,
            100.0 * late as f64 / n as f64
        );
    }
}
