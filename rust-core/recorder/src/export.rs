//! Reading finished recordings: CSV export and reduced series for charts.

use crate::container::{ChunkKind, ContainerReader};
use crate::manifest::{ClockRecord, Manifest, StreamRecord};
use crate::verify::session_path;
use crate::{RecorderError, StreamKey, StreamMedia};
use sb_protocol::{Sample, SampleValues, SensorDescriptor, ACCURACY_UNKNOWN};
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

fn sensor(s: &StreamRecord) -> Option<&SensorDescriptor> {
    match &s.info.media {
        StreamMedia::Sensor(d) => Some(d),
        StreamMedia::Video(_) => None,
    }
}

fn for_each_sample(dir: &Path, s: &StreamRecord, mut f: impl FnMut(&Sample) -> Result<(), RecorderError>) -> Result<(), RecorderError> {
    for file in s.files.iter().filter(|f| f.path.ends_with(".sbr")) {
        if file.path.split('/').any(|c| c == ".." || c.is_empty()) {
            return Err(RecorderError::Corrupt("path escapes the session"));
        }
        let mut r = ContainerReader::open(BufReader::new(File::open(dir.join(&file.path))?))?;
        while let Some(c) = r.next_chunk()? {
            if c.kind == ChunkKind::Samples {
                c.decode_samples()?.samples().iter().try_for_each(&mut f)?;
            }
        }
    }
    Ok(())
}

/// Text from other devices: quoted, and never a spreadsheet formula.
fn cell(s: &str) -> String {
    let guard = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { "'" } else { "" };
    format!("\"{guard}{}\"", s.replace('"', "\"\""))
}

/// Write one CSV file per sensor into `out` and return their paths.
///
/// `timestamp_ns` is the original acquisition time. `recorder_time_ns` is the
/// same instant on the recording device's clock, empty when the relation
/// between the two clocks was not measured.
pub fn export_csv(root: &Path, session: &str, out: &Path) -> Result<Vec<PathBuf>, RecorderError> {
    let dir = session_path(root, session)?;
    let m = Manifest::load(&dir)?;
    std::fs::create_dir_all(out)?;
    let mut written = Vec::new();
    for s in &m.streams {
        let Some(d) = sensor(s) else { continue };
        let path = out.join(format!("{session}_{}_{}.csv", s.info.key.device_id.short(), s.info.key.stream_id));
        let mut w = BufWriter::new(File::create(&path)?);
        let unit = if d.unit.is_empty() { String::new() } else { format!(" [{}]", d.unit) };
        let columns: Vec<_> = d.channels.iter().map(|c| cell(&format!("{c}{unit}"))).collect();
        writeln!(w, "sequence,timestamp_ns,recorder_time_ns,accuracy,{}", columns.join(","))?;
        let clock = clock(&m, s);
        for_each_sample(&dir, s, |x| {
            let local = clock.map(|c| (x.timestamp_ns as i128 - c.offset_ns as i128).to_string()).unwrap_or_default();
            let accuracy = if x.accuracy == ACCURACY_UNKNOWN { String::new() } else { x.accuracy.to_string() };
            write!(w, "{},{},{local},{accuracy}", x.sequence, x.timestamp_ns)?;
            match &x.values {
                SampleValues::F32(v) => v.iter().try_for_each(|v| write!(w, ",{v}"))?,
                SampleValues::F64(v) => v.iter().try_for_each(|v| write!(w, ",{v}"))?,
                SampleValues::I32(v) => v.iter().try_for_each(|v| write!(w, ",{v}"))?,
                SampleValues::I64(v) => v.iter().try_for_each(|v| write!(w, ",{v}"))?,
            }
            Ok(writeln!(w)?)
        })?;
        w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        written.push(path);
    }
    Ok(written)
}

fn clock<'a>(m: &'a Manifest, s: &StreamRecord) -> Option<&'a ClockRecord> {
    m.clocks.iter().find(|c| c.device_id == s.info.key.device_id && c.domain == s.info.clock)
}

/// At most about `max_points` evenly picked samples of one sensor, for charts.
/// Peaks between the picked samples are not visible.
pub fn load_series(root: &Path, session: &str, key: StreamKey, max_points: usize) -> Result<Vec<Sample>, RecorderError> {
    let dir = session_path(root, session)?;
    let m = Manifest::load(&dir)?;
    let s = m.streams.iter().find(|s| s.info.key == key && sensor(s).is_some()).ok_or(RecorderError::Corrupt("no such sensor stream"))?;
    let step = s.records.div_ceil(max_points.max(1) as u64).max(1);
    let (mut n, mut out) = (0, Vec::new());
    for_each_sample(&dir, s, |x| {
        if n % step == 0 {
            out.push(x.clone());
        }
        n += 1;
        Ok(())
    })?;
    Ok(out)
}
