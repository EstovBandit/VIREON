use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::time::Instant;

/// The writer of the run's per-present CSV: one a process, kept here so
/// [`finish`] can flush it at a clean exit or a device loss (the presenter
/// that writes it is never dropped then).
static OUT: std::sync::Mutex<Option<BufWriter<File>>> = std::sync::Mutex::new(None);

/// Flushes the per-present CSV (VIREON).
pub(crate) fn finish() {
    if let Some(out) = OUT.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        let _ = out.flush();
    }
}

pub(super) struct FrameLog {
    start: Instant,
    /// The wall clock at `start`, in ms since 1970: with it each row has
    /// its wall time, so the summary can take the log's lines (the CPU's
    /// split, per second) over the same route as the frames.
    unix_start_ms: f64,
    last: Instant,
    drawn: u64,
    frame: u64,
    /// The running totals of [`FrameLog::present`]'s `events` at the last present.
    events: [u64; 3],
}

impl FrameLog {
    pub(super) fn open(now: Instant, drawn: u64) -> Option<Self> {
        let path = std::env::var_os("VICTORY_BENCH_CSV")?;
        let path = Path::new(&path);
        Self::create(path, now, drawn)
            .inspect_err(|error| {
                tracing::warn!(path = %path.display(), %error, "cannot create frame CSV");
            })
            .ok()
    }

    fn create(path: &Path, now: Instant, drawn: u64) -> io::Result<Self> {
        let mut file = BufWriter::new(File::create_new(path)?);
        // `title_frame`: the title's presents so far (`crate::queue::presented`), which
        // `VICTORY_GPU_CSV`'s rows name their lists by (VIREON). `unix_ms`: the wall
        // clock, which the log's lines are stamped with. `mem_crit_ms`: the frame's title-memory
        // work while the card had nothing of ours queued (`super::critical`). Then what may
        // make a frame a spike, as counts in it: pipelines made, BLAS builds and refits, tile
        // mapping calls (levels on demand).
        writeln!(file, "frame,elapsed_ms,frame_ms,draws,title_frame,unix_ms,mem_crit_ms,pipelines_made,blas_built,tile_maps")?;
        *OUT.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
        let unix_start_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
        Ok(Self {
            unix_start_ms,
            start: now,
            last: now,
            drawn,
            frame: 0,
            events: [u64::MAX; 3],
        })
    }

    pub(super) fn present(&mut self, now: Instant, drawn: u64, mem_crit_ms: f64, events: [u64; 3]) -> io::Result<()> {
        // (The first present has no earlier totals: its counts are 0.)
        let delta: [u64; 3] = std::array::from_fn(|i| if self.events[i] == u64::MAX { 0 } else { events[i].saturating_sub(self.events[i]) });
        self.events = events;
        self.frame += 1;
        let elapsed = now.duration_since(self.start).as_secs_f64() * 1000.0;
        let ms = now.duration_since(self.last).as_secs_f64() * 1000.0;
        let mut out = OUT.lock().unwrap_or_else(|e| e.into_inner());
        let Some(file) = out.as_mut() else {
            return Err(io::Error::other("the frame CSV was closed"));
        };
        writeln!(
            file,
            "{},{elapsed:.3},{ms:.3},{},{},{:.0},{mem_crit_ms:.3},{},{},{}",
            self.frame,
            drawn.saturating_sub(self.drawn),
            crate::queue::presented(),
            self.unix_start_ms + elapsed,
            delta[0],
            delta[1],
            delta[2]
        )?;
        if self.frame.is_multiple_of(16) {
            file.flush()?;
        }
        self.last = now;
        self.drawn = drawn;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn csv_records_intervals_and_draw_deltas_without_replacing_a_capture() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frames.csv");
        let start = Instant::now();
        let mut log = FrameLog::create(&path, start, 10).unwrap();
        log.present(start + Duration::from_millis(12), 14, 0.0, [5, 0, 1]).unwrap();
        log.present(start + Duration::from_millis(27), 19, 1.25, [7, 3, 1]).unwrap();
        let unix = log.unix_start_ms;
        let _ = log;
        finish();
        assert!(FrameLog::create(&path, start, 10).is_err());
        let csv = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            csv,
            format!(
                "frame,elapsed_ms,frame_ms,draws,title_frame,unix_ms,mem_crit_ms,pipelines_made,blas_built,tile_maps\n1,12.000,12.000,4,0,{:.0},0.000,0,0,0\n2,27.000,15.000,5,0,{:.0},1.250,2,3,0\n",
                unix + 12.0,
                unix + 27.0
            )
        );
    }
}
