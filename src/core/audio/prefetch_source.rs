//! Local-file media source with background read-ahead.
//!
//! The decoder thread asks symphonia for audio at playback pace. Reading the
//! file directly from that thread means any disk stall caused by another
//! process (world loading, backups, antivirus scans) blocks decoding and can
//! drain the output ring buffer. A dedicated worker thread keeps a large
//! sliding window of bytes read ahead so the decoder only blocks if a stall
//! outlasts the whole window.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use symphonia::core::io::MediaSource;

/// Bytes kept read ahead of the decoder. For compressed audio this is minutes
/// of playback, enough to ride out long disk contention spells.
const READ_AHEAD_BYTES: usize = 4 * 1024 * 1024;
/// Size of a single background file read.
const READ_CHUNK_BYTES: usize = 256 * 1024;

pub struct PrefetchMediaSource {
    shared: Arc<Shared>,
    pos: u64,
    len: Option<u64>,
}

struct Shared {
    state: Mutex<State>,
    cond: Condvar,
    stop: AtomicBool,
}

struct State {
    /// Bytes of the file starting at `base`, already fetched but not consumed.
    window: VecDeque<u8>,
    base: u64,
    /// Bumped on seek; in-flight worker reads from older generations are
    /// discarded instead of being appended at the wrong offset.
    generation: u64,
    eof: bool,
    error: Option<(io::ErrorKind, String)>,
}

impl PrefetchMediaSource {
    pub fn new(file: File) -> io::Result<Self> {
        let len = file.metadata().ok().map(|meta| meta.len());
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                window: VecDeque::with_capacity(READ_AHEAD_BYTES + READ_CHUNK_BYTES),
                base: 0,
                generation: 0,
                eof: false,
                error: None,
            }),
            cond: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let worker_shared = shared.clone();
        thread::Builder::new()
            .name("bamboo-audio-prefetch".to_string())
            .spawn(move || worker(file, worker_shared))
            .map_err(|err| {
                io::Error::new(
                    err.kind(),
                    format!("{}: {err}", crate::i18n::tr("无法启动音频预读线程")),
                )
            })?;
        Ok(Self {
            shared,
            pos: 0,
            len,
        })
    }
}

fn worker(mut file: File, shared: Arc<Shared>) {
    let mut buf = vec![0u8; READ_CHUNK_BYTES];
    let mut file_offset = 0u64;
    let mut generation = 0u64;

    loop {
        let (want_generation, read_at, want) = {
            let mut state = shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            loop {
                if shared.stop.load(Ordering::Acquire) {
                    return;
                }
                if state.generation != generation {
                    break (state.generation, state.base, READ_CHUNK_BYTES);
                }
                let room = READ_AHEAD_BYTES.saturating_sub(state.window.len());
                if !state.eof && state.error.is_none() && room > 0 {
                    let read_at = state.base + state.window.len() as u64;
                    break (state.generation, read_at, room.min(READ_CHUNK_BYTES));
                }
                state = shared
                    .cond
                    .wait(state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        };

        if generation != want_generation || file_offset != read_at {
            if let Err(err) = file.seek(SeekFrom::Start(read_at)) {
                let mut state = shared
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if state.generation == want_generation {
                    state.error = Some((err.kind(), err.to_string()));
                }
                drop(state);
                shared.cond.notify_all();
                continue;
            }
            generation = want_generation;
            file_offset = read_at;
        }

        match file.read(&mut buf[..want]) {
            Ok(0) => {
                let mut state = shared
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if state.generation == want_generation {
                    state.eof = true;
                }
                drop(state);
                shared.cond.notify_all();
            }
            Ok(read) => {
                let mut state = shared
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if state.generation == want_generation {
                    state.window.extend(&buf[..read]);
                    file_offset = read_at + read as u64;
                }
                drop(state);
                shared.cond.notify_all();
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => {
                let mut state = shared
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if state.generation == want_generation {
                    state.error = Some((err.kind(), err.to_string()));
                }
                drop(state);
                shared.cond.notify_all();
            }
        }
    }
}

impl Read for PrefetchMediaSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            if let Some((kind, message)) = &state.error {
                return Err(io::Error::new(*kind, message.clone()));
            }
            if !state.window.is_empty() {
                let count = state.window.len().min(buf.len());
                let (front, back) = state.window.as_slices();
                let first = count.min(front.len());
                buf[..first].copy_from_slice(&front[..first]);
                if first < count {
                    buf[first..count].copy_from_slice(&back[..count - first]);
                }
                state.window.drain(..count);
                state.base += count as u64;
                self.pos += count as u64;
                drop(state);
                // Wake the worker if it was waiting for window space.
                self.shared.cond.notify_all();
                return Ok(count);
            }
            if state.eof {
                return Ok(0);
            }
            state = self
                .shared
                .cond
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
}

impl Seek for PrefetchMediaSource {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let target = match pos {
            SeekFrom::Start(offset) => offset,
            SeekFrom::Current(delta) => {
                if delta >= 0 {
                    self.pos.saturating_add(delta as u64)
                } else {
                    self.pos.saturating_sub(delta.unsigned_abs())
                }
            }
            SeekFrom::End(delta) => {
                let len = self.len.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::Unsupported, crate::i18n::tr("长度未知"))
                })?;
                if delta >= 0 {
                    len.saturating_add(delta as u64)
                } else {
                    len.saturating_sub(delta.unsigned_abs())
                }
            }
        };
        if target == self.pos {
            return Ok(target);
        }
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.generation = state.generation.wrapping_add(1);
        state.base = target;
        state.window.clear();
        state.eof = false;
        state.error = None;
        self.pos = target;
        drop(state);
        self.shared.cond.notify_all();
        Ok(target)
    }
}

impl MediaSource for PrefetchMediaSource {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        self.len
    }
}

impl Drop for PrefetchMediaSource {
    fn drop(&mut self) {
        // Do not join: the worker may be blocked in a slow disk read, and
        // dropping a deck must never stall the audio thread. It exits after
        // the current read completes and sees the stop flag.
        self.shared.stop.store(true, Ordering::Release);
        self.shared.cond.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "bamboo-prefetch-{}-{}-{name}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ))
    }

    fn sample_bytes(len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| (i.wrapping_mul(31) ^ (i >> 3)) as u8)
            .collect()
    }

    #[test]
    fn reads_sequentially_and_seeks_across_window() {
        let data = sample_bytes(READ_AHEAD_BYTES + 512 * 1024);
        let path = temp_path("seq");
        File::create(&path).unwrap().write_all(&data).unwrap();

        let mut source = PrefetchMediaSource::new(File::open(&path).unwrap()).unwrap();
        assert_eq!(source.byte_len(), Some(data.len() as u64));
        assert!(source.is_seekable());

        let mut got = vec![0u8; data.len()];
        source.read_exact(&mut got).unwrap();
        assert_eq!(got, data);
        assert_eq!(source.read(&mut [0u8; 8]).unwrap(), 0);

        // Seek backwards into already-consumed data and forwards past the
        // initial window; the worker must reset its generation each time.
        source.seek(SeekFrom::Start(1234)).unwrap();
        let mut chunk = vec![0u8; 4096];
        source.read_exact(&mut chunk).unwrap();
        assert_eq!(chunk, data[1234..1234 + 4096]);

        let offset = READ_AHEAD_BYTES + 100_000;
        source.seek(SeekFrom::Start(offset as u64)).unwrap();
        let mut tail = vec![0u8; 4096];
        source.read_exact(&mut tail).unwrap();
        assert_eq!(tail, data[offset..offset + 4096]);

        source.seek(SeekFrom::End(-10)).unwrap();
        let mut end = [0u8; 10];
        source.read_exact(&mut end).unwrap();
        assert_eq!(end, data[data.len() - 10..]);

        drop(source);
        let _ = std::fs::remove_file(&path);
    }
}
