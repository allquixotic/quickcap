use super::{
    audio::{self, Audio},
    capture::{self, Grabber, Target, VideoGrabber},
    media::{Com, Writer},
    paths,
};
use crate::{config::Recording, pixels::Frame, timeline::*};
use anyhow::{Context, Result};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub struct Outcome {
    pub path: PathBuf,
    pub warnings: Vec<String>,
    pub dropped: u64,
}

/// Keep a steady sample cadence even when the image is unchanged. Some
/// players discard brief changes after a long variable-duration sample.
#[derive(Default)]
struct VideoTrack {
    pending: Option<(i64, Vec<u8>)>,
}

impl VideoTrack {
    fn poll(&mut self, writer: &Writer, time: i64, change: Option<Vec<u8>>) -> Result<()> {
        if let Some((previous, pixels)) = &mut self.pending {
            writer.video(pixels, *previous, time - *previous)?;
            *previous = time;
        }
        if let Some(pixels) = change {
            self.pending = Some((time, pixels));
        }
        Ok(())
    }

    fn finish(self, writer: &Writer, end: i64) -> Result<()> {
        let (time, pixels) = self.pending.context("No video frames captured")?;
        writer.video(&pixels, time, (end - time).max(1))
    }
}

pub fn record(
    target: Target,
    options: Recording,
    folder: &Path,
    stop: Arc<AtomicBool>,
    started: impl FnOnce(),
) -> Result<Outcome> {
    let _com = Com::new()?;
    options.validate()?;
    let fps = options.fps;
    let limit = options.max_height;
    let (w, h) = target.bounds()?.fit((limit * 16 / 9, limit))?;
    let (partial, reservation) = paths::reserve(folder, "partial.mp4")?;
    drop(reservation);
    let mut audio = options.has_audio().then(|| Audio::prepare(&options));
    let channels = audio.as_ref().map_or(0, |a| a.channels);
    let writer = Writer::new(&partial, w, h, &options, channels)?;
    let epoch_qpc = audio::clock_100ns()?;
    let epoch = Instant::now();
    if let Some(a) = &mut audio {
        a.start(epoch_qpc);
    }
    let (tx, rx) = mpsc::sync_channel(1);
    let end = stop.clone();
    let capture = thread::spawn(move || -> Result<()> {
        let mut grabber = VideoGrabber::new(target, (w, h))?;
        let mut index = 0;
        loop {
            let frame = grabber.next_frame(options.cursor)?;
            // Bound the queue. A lagging encoder skips future polls, never a
            // changed frame that the next poll might classify as unchanged.
            if tx.send((index, frame)).is_err() {
                break;
            }
            let next = Duration::from_secs_f64((index + 1) as f64 / fps as f64);
            if let Some(delay) = next.checked_sub(epoch.elapsed()) {
                thread::park_timeout(delay);
            }
            if end.load(Ordering::Acquire) {
                break;
            }
            index = ((epoch.elapsed().as_secs_f64() * fps as f64) as u64).max(index + 1);
        }
        Ok(())
    });
    let mut audio_pos = 0;
    let mut dropped = 0;
    let mut video = VideoTrack::default();
    let mut started = Some(started);
    let mut last_poll = 0;
    let result = (|| -> Result<()> {
        while video.pending.is_none() || !stop.load(Ordering::Acquire) {
            match rx.recv_timeout(Duration::from_millis(25)) {
                Ok((index, change)) => {
                    dropped += index.saturating_sub(last_poll + 1);
                    last_poll = index;
                    if let Some(started) = started.take() {
                        log::info!(
                            "Recording started: {}; {w}x{h} at {fps} fps, {channels} audio channels",
                            partial.display()
                        );
                        started();
                    }
                    video.poll(&writer, frame_time(index, fps), change)?;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if let Some(audio) = &mut audio {
                let available = epoch
                    .elapsed()
                    .saturating_sub(Duration::from_millis(MIX_DELAY_MS));
                write_audio(
                    &writer,
                    audio,
                    &mut audio_pos,
                    (available.as_secs_f64() * SAMPLE_RATE as f64) as u64,
                    false,
                )?;
            }
        }
        Ok(())
    })();
    let duration = epoch.elapsed();
    stop.store(true, Ordering::Release);
    drop(rx);
    capture.thread().unpark();
    let capture_result = capture
        .join()
        .map_err(|_| anyhow::anyhow!("Capture worker panicked"))?;
    result?;
    let mut warnings = Vec::new();
    if let Err(error) = capture_result {
        if video.pending.is_none() {
            return Err(error);
        }
        let warning = format!("Capture ended early: {error:#}");
        log::warn!("{warning}");
        warnings.push(warning);
    }
    video.finish(&writer, (duration.as_nanos() / 100) as i64)?;
    if let Some(audio) = &mut audio {
        audio.stop();
        write_audio(
            &writer,
            audio,
            &mut audio_pos,
            (duration.as_secs_f64() * SAMPLE_RATE as f64).ceil() as u64,
            true,
        )?;
        warnings.extend(audio.warnings());
    }
    if dropped > 0 {
        log::warn!(
            "Video skipped {dropped} frames under load in {:.1} seconds",
            duration.as_secs_f64()
        );
    }
    let path = publish(writer, &partial)?;
    log::info!(
        "Saved {}; {:.1} seconds",
        path.display(),
        duration.as_secs_f64()
    );
    Ok(Outcome {
        path,
        warnings,
        dropped,
    })
}

fn publish(writer: Writer, partial: &Path) -> Result<PathBuf> {
    writer.finish()?;
    let path = partial.with_extension("").with_extension("mp4");
    // Windows rename fails if destination already exists; never overwrite.
    std::fs::rename(partial, &path).context("Publish completed MP4")?;
    Ok(path)
}

fn write_audio(
    writer: &Writer,
    audio: &mut Audio,
    position: &mut u64,
    end: u64,
    final_block: bool,
) -> Result<()> {
    let aligned_end = audio_boundary(end, final_block);
    while *position < aligned_end {
        let count = AAC_SAMPLES as usize;
        let pcm = pcm16(&audio.mix(*position, count), audio.channels);
        writer.audio(
            &pcm,
            sample_time(*position),
            sample_time(*position + count as u64) - sample_time(*position),
        )?;
        *position += count as u64;
    }
    Ok(())
}

pub fn smoke_test(folder: &Path, live: bool) -> Result<String> {
    if live {
        let region = capture::desktop()?;
        let frame = Grabber::new(region, false)?.grab(true)?;
        capture::clipboard(&frame)?;
        let jpeg = capture::jpeg(&frame, folder)?;
        let stop = Arc::new(AtomicBool::new(false));
        let end = stop.clone();
        let timer = thread::spawn(move || {
            thread::sleep(Duration::from_secs(4));
            end.store(true, Ordering::Release);
        });
        let result = record(
            Target::Area(region),
            Recording::default(),
            folder,
            stop,
            || {},
        );
        let _ = timer.join();
        let result = result?;
        return Ok(format!(
            "OK\nJPEG={}\nMP4={}\nWarnings={}\nDropped={}\n",
            jpeg.display(),
            result.path.display(),
            result.warnings.join("; "),
            result.dropped
        ));
    }
    synthetic(folder, 1)
}

fn synthetic(folder: &Path, channels: u32) -> Result<String> {
    let _com = Com::new()?;
    let (partial, reservation) = paths::reserve(folder, "partial.mp4")?;
    drop(reservation);
    let options = Recording::default();
    let writer = Writer::new(&partial, 640, 360, &options, channels)?;
    let fps = options.fps;
    let frames = u64::from(fps) * 3;
    let mut audio_pos = 0;
    for n in 0..frames {
        let mut frame = Frame {
            width: 640,
            height: 360,
            bgra: vec![0; 640 * 360 * 4],
        };
        for (i, p) in frame.bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % 640, i / 640);
            p.copy_from_slice(&[
                if x < (n as usize * 20) % 640 { 240 } else { 20 },
                (y * 255 / 360) as u8,
                120,
                255,
            ]);
        }
        if n == 0 {
            capture::jpeg(&frame, folder)?;
        }
        let start = frame_time(n, fps);
        writer.video(&frame.nv12()?, start, frame_time(n + 1, fps) - start)?;
        while audio_pos
            < audio_boundary(
                (n + 1) * SAMPLE_RATE as u64 / u64::from(fps),
                n + 1 == frames,
            )
        {
            let samples = (0..AAC_SAMPLES)
                .map(|i| {
                    let angle =
                        (audio_pos + i) as f64 * std::f64::consts::TAU * 440.0 / SAMPLE_RATE as f64;
                    [angle.sin() as f32 * 0.2, (angle * 2.0).sin() as f32 * 0.2]
                })
                .collect::<Vec<_>>();
            writer.audio(
                &pcm16(&samples, channels),
                sample_time(audio_pos),
                sample_time(audio_pos + AAC_SAMPLES) - sample_time(audio_pos),
            )?;
            audio_pos += AAC_SAMPLES;
        }
    }
    let path = publish(writer, &partial)?;
    Ok(format!(
        "OK\nMP4={}\nExpected=H264 640x360 {fps}fps + AAC-LC {channels}ch 48000Hz; 3 seconds\n",
        path.display()
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_software_h264_aac_smoke() {
        let folder = std::env::temp_dir().join(format!(
            "quickcap-smoke-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let result = super::smoke_test(&folder, false).unwrap();
        assert!(result.starts_with("OK\n"));
        let paths = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect::<Vec<_>>();
        let mp4 = paths
            .iter()
            .find(|p| p.extension().is_some_and(|e| e == "mp4"))
            .unwrap();
        assert!(!mp4.to_string_lossy().contains("partial"));
        crate::windows::media::check_streams(mp4, 1, 45).unwrap();
        let bytes = std::fs::read(mp4).unwrap();
        for tag in [b"ftyp", b"moov", b"avc1", b"mp4a"] {
            assert!(bytes.windows(4).any(|s| s == tag));
        }
        let stereo = folder.join("stereo");
        std::fs::create_dir_all(&stereo).unwrap();
        super::synthetic(&stereo, 2).unwrap();
        let file = std::fs::read_dir(&stereo)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|s| s == "mp4"))
            .unwrap();
        crate::windows::media::check_streams(&file, 2, 45).unwrap();
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn v4_v19_silent_mp4_retains_every_static_frame() {
        use super::*;
        let _com = Com::new().unwrap();
        let options = Recording {
            input: crate::config::Input::Off,
            ..Default::default()
        };
        let folder = std::env::temp_dir();
        let (partial, reservation) = paths::reserve(&folder, "partial.mp4").unwrap();
        drop(reservation);
        let writer = Writer::new(&partial, 1920, 1080, &options, 0).unwrap();
        let mut video = VideoTrack::default();
        video
            .poll(&writer, 0, Some(vec![128; 1920 * 1080 * 3 / 2]))
            .unwrap();
        for i in 1..15 {
            video
                .poll(&writer, frame_time(i, options.fps), None)
                .unwrap();
        }
        video.finish(&writer, 10_000_000).unwrap();
        let mp4 = publish(writer, &partial).unwrap();
        assert!(!partial.exists());
        crate::windows::media::check_streams(&mp4, 0, 15).unwrap();
        std::fs::remove_file(mp4).unwrap();
    }
}
