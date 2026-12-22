//! CPU and GPU-engine use of this process, sampled once a second.
use anyhow::{Result, ensure};
use std::collections::BTreeMap;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::System::Performance::*;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::System::WindowsProgramming::QueryProcessCycleTime;
use windows::core::HSTRING;

pub struct Report {
    pub cpu_cores: f64,
    /// Average use per engine type. Two encoders can add up to 200%.
    pub gpu: BTreeMap<String, f64>,
}

pub struct Usage {
    clock: u64,
    cpu: u64,
    stop: Sender<()>,
    sampler: JoinHandle<BTreeMap<String, f64>>,
}

impl Usage {
    pub fn start() -> Result<Self> {
        let (stop, stopped) = channel();
        let mut query = PDH_HQUERY::default();
        let mut counter = PDH_HCOUNTER::default();
        let path = HSTRING::from(format!(
            "\\GPU Engine(pid_{}_*)\\Utilization Percentage",
            std::process::id()
        ));
        unsafe {
            ensure!(
                PdhOpenQueryW(None, 0, &mut query) == 0,
                "performance counters are unavailable"
            );
            ensure!(
                PdhAddEnglishCounterW(query, &path, 0, &mut counter) == 0,
                "GPU counters are unavailable"
            );
        }
        let (query, counter) = (query.0 as usize, counter.0 as usize);
        let sampler = std::thread::spawn(move || {
            let (query, counter) = (PDH_HQUERY(query as _), PDH_HCOUNTER(counter as _));
            let mut total = BTreeMap::<String, f64>::new();
            let mut samples = 0;
            unsafe { PdhCollectQueryData(query) };
            while stopped.recv_timeout(Duration::from_secs(1)) == Err(RecvTimeoutError::Timeout) {
                samples += 1;
                unsafe { PdhCollectQueryData(query) };
                for (name, value) in read(counter) {
                    let engine = name.rsplit("engtype_").next().unwrap_or(&name).to_string();
                    *total.entry(engine).or_default() += value;
                }
            }
            unsafe { PdhCloseQuery(query) };
            total.values_mut().for_each(|v| *v /= samples.max(1) as f64);
            total.retain(|_, v| *v >= 0.5);
            total
        });
        Ok(Self {
            clock: clock_cycles(),
            cpu: cpu_cycles(),
            stop,
            sampler,
        })
    }

    pub fn stop(self) -> Report {
        let cpu_cores = (cpu_cycles() - self.cpu) as f64 / (clock_cycles() - self.clock) as f64;
        _ = self.stop.send(());
        Report {
            cpu_cores,
            gpu: self.sampler.join().unwrap_or_default(),
        }
    }
}

fn read(counter: PDH_HCOUNTER) -> Vec<(String, f64)> {
    let (mut size, mut count) = (0, 0);
    unsafe {
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None);
        // The names follow the array in the same buffer, so size it in whole items.
        let mut items = vec![
            PDH_FMT_COUNTERVALUE_ITEM_W::default();
            size as usize / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>() + 1
        ];
        if size == 0
            || PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                Some(items.as_mut_ptr()),
            ) != 0
        {
            return Vec::new();
        }
        items[..count as usize]
            .iter()
            .map(|i| {
                (
                    i.szName.to_string().unwrap_or_default(),
                    i.FmtValue.Anonymous.doubleValue,
                )
            })
            .collect()
    }
}

/// Cycles used by all our threads. GetProcessTimes counts in 15 ms ticks and misses short bursts.
fn cpu_cycles() -> u64 {
    let mut cycles = 0;
    unsafe { _ = QueryProcessCycleTime(GetCurrentProcess(), &mut cycles) };
    cycles
}

/// The constant-rate counter that process cycles are measured in.
fn clock_cycles() -> u64 {
    unsafe { std::arch::x86_64::_rdtsc() }
}
