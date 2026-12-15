use super::media::Com;
use crate::config::{Input, Recording};
use crate::timeline::{
    AUDIO_BUFFER_MS, AudioClock, AudioPacket, DevicePacket, MIX_DELAY_MS, mix_packet, stereo_frame,
};
use anyhow::{Context, Result, ensure};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use windows::Win32::{
    Media::Audio::*,
    System::{Com::*, Performance::*},
};
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName, System::Com::StructuredStorage::*,
    },
    core::PWSTR,
};

pub fn clock_100ns() -> Result<u64> {
    let (mut count, mut frequency) = (0, 0);
    // SAFETY: Both output pointers refer to valid stack variables.
    unsafe {
        QueryPerformanceCounter(&mut count)?;
        QueryPerformanceFrequency(&mut frequency)?;
    }
    Ok((count as u128 * 10_000_000 / frequency as u128) as u64)
}

fn endpoint_id(device: &IMMDevice) -> Result<String> {
    // SAFETY: GetId returns a task-allocated, nul-terminated string.
    unsafe { take_string(device.GetId()?) }
}

unsafe fn take_string(value: PWSTR) -> Result<String> {
    // SAFETY: Callers transfer a single COM string allocation, copied before free.
    unsafe {
        let result = value.to_string();
        CoTaskMemFree(Some(value.0.cast()));
        Ok(result?)
    }
}

fn friendly_name(device: &IMMDevice) -> Result<String> {
    // SAFETY: Open read-only on the worker apartment and clear the owned variant once.
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ)?;
        let mut name = store.GetValue(&PKEY_Device_FriendlyName)?;
        let text = PropVariantToStringAlloc(&name);
        PropVariantClear(&mut name)?;
        take_string(text?)
    }
}

// Resolve from active capture endpoints only, even for a manually edited ID.
fn inputs(enumerator: &IMMDeviceEnumerator) -> Result<Vec<(String, IMMDevice)>> {
    // SAFETY: All references stay in this worker's COM apartment.
    unsafe {
        let devices = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
        let mut result = Vec::new();
        for i in 0..devices.GetCount()? {
            if let Ok(device) = devices.Item(i)
                && let Ok(id) = endpoint_id(&device)
            {
                result.push((id, device));
            }
        }
        Ok(result)
    }
}

pub fn list_inputs() -> Result<Vec<(String, String)>> {
    let _com = Com::new()?;
    // SAFETY: This worker owns its COM apartment and returns only strings.
    let enumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    Ok(inputs(&enumerator)?
        .into_iter()
        .map(|(id, d)| {
            let name = friendly_name(&d).unwrap_or_else(|_| id.clone());
            (id, name)
        })
        .collect())
}

struct Startup {
    channels: SyncSender<u32>,
    epoch: Receiver<u64>,
}

// One packet per millisecond, with room for a full burst behind the mixer.
const QUEUE_PACKETS: usize = (MIX_DELAY_MS + AUDIO_BUFFER_MS) as usize;

pub struct Audio {
    pub channels: u32,
    starts: Vec<SyncSender<u64>>,
    receivers: Vec<Receiver<AudioPacket>>,
    pending: Vec<Option<AudioPacket>>,
    stop: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
    warnings: Receiver<String>,
    late_frames: u64,
}
impl Audio {
    pub fn prepare(options: &Recording) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (warnings_tx, warnings) = mpsc::sync_channel(8);
        let mut receivers = Vec::new();
        let mut workers = Vec::new();
        let (ready_tx, ready_rx) = mpsc::sync_channel(2);
        let mut starts = Vec::new();
        let mut endpoints = Vec::new();
        if options.system_audio {
            endpoints.push((eRender, "System audio", None));
        }
        match &options.input {
            Input::Off => {}
            Input::Default => endpoints.push((eCapture, "Microphone", None)),
            Input::Device(id) => endpoints.push((eCapture, "Microphone", Some(id.clone()))),
        }
        for (flow, label, id) in endpoints {
            let (tx, rx) = mpsc::sync_channel(QUEUE_PACKETS);
            receivers.push(rx);
            let stop = stop.clone();
            let (start, epoch) = mpsc::sync_channel(1);
            starts.push(start);
            let startup = Startup {
                channels: ready_tx.clone(),
                epoch,
            };
            let warning = warnings_tx.clone();
            workers.push(thread::spawn(move || {
                if let Err(e) = capture(flow, label, id.as_deref(), startup, &stop, tx) {
                    let text = format!("{label} unavailable: {e:#}");
                    log::warn!("{text}");
                    let _ = warning.try_send(text);
                }
            }));
        }
        // Workers report the actual shared-mode format, then wait. A failed
        // initialization drops its sender and cannot block the other endpoint.
        drop(ready_tx);
        let channels = ready_rx.into_iter().max().unwrap_or(1);
        Self {
            channels,
            starts,
            pending: (0..receivers.len()).map(|_| None).collect(),
            receivers,
            stop,
            workers,
            warnings,
            late_frames: 0,
        }
    }
    pub fn start(&mut self, epoch: u64) {
        for tx in self.starts.drain(..) {
            let _ = tx.send(epoch);
        }
    }
    pub fn mix(&mut self, start: u64, len: usize) -> Vec<[f32; 2]> {
        let mut output = vec![[0.0; 2]; len];
        for (rx, pending) in self.receivers.iter().zip(&mut self.pending) {
            // Packets are monotonic. Leave future data in the bounded channel.
            loop {
                let packet = if let Some(packet) = pending.take() {
                    packet
                } else {
                    let Ok(packet) = rx.try_recv() else { break };
                    self.late_frames += start
                        .saturating_sub(packet.start)
                        .min(packet.samples.len() as u64);
                    packet
                };
                mix_packet(&mut output, start, &packet);
                if packet.start + packet.samples.len() as u64 > start + len as u64 {
                    *pending = Some(packet);
                    break;
                }
            }
        }
        output
    }
    pub fn warnings(&self) -> Vec<String> {
        self.warnings.try_iter().collect()
    }
    pub fn stop(&mut self) {
        self.starts.clear();
        self.stop.store(true, Ordering::Release);
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        self.stop();
        if self.late_frames > 0 {
            log::warn!("Audio mixer clipped {} late frames", self.late_frames);
        }
    }
}

fn capture(
    flow: EDataFlow,
    label: &str,
    id: Option<&str>,
    startup: Startup,
    stop: &AtomicBool,
    tx: SyncSender<AudioPacket>,
) -> Result<()> {
    let _com = Com::new()?;
    // SAFETY: COM interfaces stay on this initialized thread. WASAPI packet
    // buffers are copied before ReleaseBuffer; format allocation freed once.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = if let Some(id) = id {
            inputs(&enumerator)?
                .into_iter()
                .find(|(key, _)| key == id)
                .context("Selected input is disconnected or disabled")?
                .1
        } else {
            enumerator.GetDefaultAudioEndpoint(flow, eConsole)?
        };
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        let f = *format;
        let float = if f.wFormatTag == 0xfffe {
            if f.cbSize < 22 {
                CoTaskMemFree(Some(format.cast()));
                anyhow::bail!("Invalid extensible audio format");
            }
            std::ptr::read_unaligned(format.cast::<WAVEFORMATEXTENSIBLE>())
                .SubFormat
                .data1
                == 3
        } else {
            f.wFormatTag == 3
        };
        let flags = if flow == eRender {
            AUDCLNT_STREAMFLAGS_LOOPBACK
        } else {
            0
        };
        let initialized = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            (AUDIO_BUFFER_MS * 10_000) as i64,
            0,
            format,
            None,
        );
        CoTaskMemFree(Some(format.cast()));
        initialized.context("Initialize WASAPI capture")?;
        ensure!(
            f.nChannels > 0 && f.nChannels <= 32 && f.nSamplesPerSec > 0,
            "Invalid device format"
        );
        let bits = f.wBitsPerSample;
        ensure!(
            (float && bits == 32) || (!float && [16, 24, 32].contains(&bits)),
            "Unsupported audio sample format"
        );
        let buffer_frames = client.GetBufferSize()?;
        ensure!(buffer_frames > 0, "Empty WASAPI buffer");
        let service: IAudioCaptureClient = client.GetService()?;
        let channels = u32::from(f.nChannels).min(2);
        let _ = startup.channels.send(channels);
        drop(startup.channels);
        let Ok(epoch) = startup.epoch.recv() else {
            return Ok(());
        };
        let rate = f.nSamplesPerSec;
        let mut clock = AudioClock::new(epoch, rate, buffer_frames);
        let mut batch = Vec::new();
        client.Start()?;
        let mut dropped = 0u64;
        let mut discontinuities = 0u64;
        let result = (|| -> Result<()> {
            loop {
                // Drain once more on stop, without waiting for new audio.
                let stopping = stop.load(Ordering::Acquire);
                let mut total = 0u64;
                while total < u64::from(buffer_frames) && service.GetNextPacketSize()? > 0 {
                    let (mut data, mut frames, mut flags, mut position, mut qpc) =
                        (std::ptr::null_mut(), 0, 0, 0, 0);
                    service.GetBuffer(
                        &mut data,
                        &mut frames,
                        &mut flags,
                        Some(&mut position),
                        Some(&mut qpc),
                    )?;
                    if frames == 0 {
                        break;
                    }
                    let discontinuity =
                        flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0;
                    if discontinuity {
                        discontinuities += 1;
                    }
                    let packet = (|| -> Result<DevicePacket> {
                        let bytes_per_frame = f.nBlockAlign as usize;
                        let bytes_per_sample = (f.wBitsPerSample / 8) as usize;
                        ensure!(
                            bytes_per_frame >= bytes_per_sample * f.nChannels as usize,
                            "Invalid block alignment"
                        );
                        let input = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                            vec![[0.0; 2]; frames as usize]
                        } else {
                            ensure!(!data.is_null(), "Missing WASAPI data");
                            let bytes =
                                std::slice::from_raw_parts(data, frames as usize * bytes_per_frame);
                            bytes
                                .chunks_exact(bytes_per_frame)
                                .map(|frame| {
                                    stereo_frame(
                                        frame[..bytes_per_sample * f.nChannels as usize]
                                            .chunks_exact(bytes_per_sample)
                                            .map(|s| {
                                                if float {
                                                    f32::from_le_bytes(s.try_into().unwrap())
                                                } else {
                                                    match bytes_per_sample {
                                                        2 => {
                                                            i16::from_le_bytes(
                                                                s.try_into().unwrap(),
                                                            )
                                                                as f32
                                                                / 32768.0
                                                        }
                                                        3 => {
                                                            ((s[0] as i32) << 8
                                                                | (s[1] as i32) << 16
                                                                | (s[2] as i32) << 24)
                                                                as f32
                                                                / 2147483648.0
                                                        }
                                                        _ => {
                                                            i32::from_le_bytes(
                                                                s.try_into().unwrap(),
                                                            )
                                                                as f32
                                                                / 2147483648.0
                                                        }
                                                    }
                                                }
                                            }),
                                    )
                                })
                                .collect::<Vec<_>>()
                        };
                        let timestamp = (flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 == 0)
                            .then_some(qpc);
                        Ok(DevicePacket {
                            position,
                            timestamp,
                            discontinuity,
                            samples: input,
                        })
                    })();
                    let release = service.ReleaseBuffer(frames);
                    let packet = packet?;
                    release?;
                    total += u64::from(frames);
                    batch.push(packet);
                }
                if !batch.is_empty() {
                    clock.drain(&mut batch, clock_100ns()?, |packet| {
                        if tx.try_send(packet).is_err() {
                            dropped += 1;
                        }
                    });
                }
                if stopping {
                    break;
                }
                thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        })();
        if clock.corrections > 0 || clock.gaps > 0 || clock.excess > 0 {
            log::info!(
                "{label}: {} invalid device timestamps, {} gaps, {} excess frames trimmed, {buffer_frames} frames in WASAPI buffer at {rate} Hz",
                clock.corrections,
                clock.gaps,
                clock.excess
            );
        }
        if dropped > 0 || discontinuities > 0 {
            log::warn!(
                "{label}: {dropped} packets dropped under load; {discontinuities} WASAPI discontinuities"
            );
        }
        if let Err(error) = client.Stop() {
            log::warn!("{label}: WASAPI stop failed: {error}");
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::AAC_SAMPLES;

    #[test]
    fn v23_mixer_keeps_a_full_burst_across_aac_boundaries_and_stop() {
        let mut audio = Audio::prepare(&Recording {
            input: Input::Off,
            ..Recording::default()
        });
        let duration = MIX_DELAY_MS + AUDIO_BUFFER_MS;
        for level in [0.25, 0.5] {
            let (tx, rx) = mpsc::sync_channel(QUEUE_PACKETS);
            audio.receivers.push(rx);
            audio.pending.push(None);
            for i in 0..duration {
                tx.try_send(AudioPacket {
                    start: i * 48,
                    samples: vec![[level; 2]; 48],
                })
                .unwrap();
            }
        }
        audio.stop();
        let end = duration * 48;
        for start in (0..end).step_by(AAC_SAMPLES as usize) {
            let block = audio.mix(start, AAC_SAMPLES as usize);
            let count = ((end - start) as usize).min(block.len());
            assert!(block[..count].iter().all(|s| *s == [0.75; 2]));
            assert!(block[count..].iter().all(|s| *s == [0.0; 2]));
        }
        assert_eq!(audio.late_frames, 0);
    }
}
