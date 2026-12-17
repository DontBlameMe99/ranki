use std::env;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::BenchResult;
use super::Workload;
use super::message;

#[derive(Clone, Copy)]
pub(super) struct Sampling {
    pub samples: usize,
    pub repeat: usize,
    pub warmup: usize,
}

pub(super) struct Benchmark {
    pub name: &'static str,
    pub criterion: &'static str,
    pub budget_ms: f64,
    pub sampling: Sampling,
}

pub(super) struct Trial<S, F> {
    setup: S,
    run: F,
}

impl<S, F> Trial<S, F> {
    pub(super) const fn new(setup: S, run: F) -> Self {
        Self { setup, run }
    }
}

#[derive(Default)]
pub(super) struct Recorder {
    results: Vec<Workload>,
}

impl Recorder {
    pub(super) fn finish(self) -> Vec<Workload> {
        self.results
    }

    pub(super) fn measure<F>(
        &mut self,
        benchmark: &Benchmark,
        run: F,
    ) -> BenchResult<()>
    where
        F: FnMut() -> BenchResult<()>,
    {
        self.measure_trial(benchmark, Trial::new(|| Ok(()), run))
    }

    pub(super) fn measure_trial<S, F>(
        &mut self,
        benchmark: &Benchmark,
        mut trial: Trial<S, F>,
    ) -> BenchResult<()>
    where
        S: FnMut() -> BenchResult<()>,
        F: FnMut() -> BenchResult<()>,
    {
        if env::var_os("RANKI_BENCH_VERBOSE").is_some() {
            eprintln!("benchmarking {}", benchmark.name);
        }
        warm_up(benchmark, &mut trial)?;
        let monitor = Monitor::start();
        let mut times = sample(benchmark, &mut trial)?;
        let max_gap_ms = monitor.finish();
        times.sort_by(f64::total_cmp);
        self.results.push(record(benchmark, &times, max_gap_ms));
        Ok(())
    }
}

fn warm_up<S, F>(
    benchmark: &Benchmark,
    trial: &mut Trial<S, F>,
) -> BenchResult<()>
where
    S: FnMut() -> BenchResult<()>,
    F: FnMut() -> BenchResult<()>,
{
    let name = benchmark.name;
    for _ in 0..benchmark.sampling.warmup {
        (trial.setup)()
            .map_err(|error| message(format!("{name} setup: {error}")))?;
        (trial.run)().map_err(|error| message(format!("{name}: {error}")))?;
    }
    Ok(())
}

fn sample<S, F>(
    benchmark: &Benchmark,
    trial: &mut Trial<S, F>,
) -> BenchResult<Vec<f64>>
where
    S: FnMut() -> BenchResult<()>,
    F: FnMut() -> BenchResult<()>,
{
    let name = benchmark.name;
    let sampling = benchmark.sampling;
    let mut times =
        Vec::with_capacity(sampling.samples.saturating_mul(sampling.repeat));
    for _ in 0..sampling.samples {
        for _ in 0..sampling.repeat {
            (trial.setup)()
                .map_err(|error| message(format!("{name} setup: {error}")))?;
            let start = Instant::now();
            (trial.run)()
                .map_err(|error| message(format!("{name}: {error}")))?;
            times.push(start.elapsed().as_secs_f64() * 1_000.0);
        }
        thread::sleep(Duration::from_millis(2));
    }
    Ok(times)
}

fn record(benchmark: &Benchmark, times: &[f64], max_gap_ms: f64) -> Workload {
    let sampling = benchmark.sampling;
    Workload {
        name: benchmark.name.to_owned(),
        criterion: benchmark.criterion.to_owned(),
        budget_ms: benchmark.budget_ms,
        samples: sampling.samples,
        repeat: sampling.repeat,
        warmup: sampling.warmup,
        median_ms: rank(times, 1, 2),
        p95_ms: rank(times, 95, 100),
        max_gap_ms,
    }
}

fn rank(times: &[f64], numerator: usize, denominator: usize) -> f64 {
    let length = times.len();
    if length == 0 {
        return 0.0;
    }
    let index = length
        .saturating_mul(numerator)
        .div_ceil(denominator)
        .saturating_sub(1)
        .min(length.saturating_sub(1));
    times.get(index).copied().unwrap_or(0.0)
}

struct Monitor {
    stop: Arc<AtomicBool>,
    maximum: Arc<AtomicU64>,
    handle: JoinHandle<()>,
}

impl Monitor {
    fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let maximum = Arc::new(AtomicU64::new(0));
        let thread_stop = Arc::clone(&stop);
        let thread_maximum = Arc::clone(&maximum);
        let handle =
            thread::spawn(move || monitor_loop(&thread_stop, &thread_maximum));
        Self {
            stop,
            maximum,
            handle,
        }
    }

    fn finish(self) -> f64 {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.handle.join();
        let micros = self
            .maximum
            .load(Ordering::Relaxed)
            .min(u64::from(u32::MAX));
        f64::from(u32::try_from(micros).unwrap_or(u32::MAX)) / 1_000.0
    }
}

fn monitor_loop(stop: &AtomicBool, maximum: &AtomicU64) {
    while !stop.load(Ordering::Relaxed) {
        let start = Instant::now();
        thread::sleep(Duration::from_millis(1));
        let micros =
            u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX);
        maximum.fetch_max(micros, Ordering::Relaxed);
    }
}
