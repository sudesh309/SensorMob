//! Health of the Linux host.

use sb_core::now_ns;
use sb_protocol::HealthReport;
use std::path::Path;

fn read(p: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_owned())
}

fn cpu_temp() -> Option<i32> {
    let zones = std::fs::read_dir("/sys/class/thermal").ok()?;
    zones.flatten().map(|z| z.path()).find_map(|z| {
        let t = read(z.join("type"))?.to_lowercase();
        (t.contains("cpu") || t.contains("soc")).then(|| read(z.join("temp"))?.parse().ok())?
    })
}

fn mem_available() -> Option<u64> {
    let m = read("/proc/meminfo")?;
    let l = m.lines().find(|l| l.starts_with("MemAvailable:"))?;
    Some(l.split_whitespace().nth(1)?.parse::<u64>().ok()? * 1024)
}

/// Unavailable facts stay `None`.
pub(crate) fn health(storage: &Path, min_free: u64) -> HealthReport {
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let load = read("/proc/loadavg").and_then(|l| l.split(' ').next()?.parse::<f64>().ok());
    let free = rustix::fs::statvfs(storage).ok().map(|s| s.f_bavail * s.f_frsize);
    let cpu_temp_milli_c = cpu_temp();
    let mut warnings = vec![];
    if free.is_some_and(|f| f < min_free * 2) {
        warnings.push("storage is almost full".into());
    }
    if cpu_temp_milli_c.is_some_and(|t| t >= 80_000) {
        warnings.push("processor is hot".into());
    }
    HealthReport {
        uptime_ns: now_ns(),
        cpu_temp_milli_c,
        load_permille: load.map(|l| (l / cpus * 1000.0) as u32),
        mem_available_bytes: mem_available(),
        storage_free_bytes: free,
        mcu_link_up: None,
        warnings,
    }
}
