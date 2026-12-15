pub const SAMPLE_RATE: usize = 48_000;
pub const AAC_SAMPLES: u64 = 1024;

/// Only the final submission may pad to the next AAC-LC frame.
pub fn audio_boundary(samples: u64, final_block: bool) -> u64 {
    if final_block {
        samples.div_ceil(AAC_SAMPLES) * AAC_SAMPLES
    } else {
        samples / AAC_SAMPLES * AAC_SAMPLES
    }
}

pub fn sample_time(samples: u64) -> i64 {
    (samples * 10_000_000 / SAMPLE_RATE as u64) as i64
}
pub fn frame_time(index: u64, fps: u32) -> i64 {
    (index * 10_000_000 / fps as u64) as i64
}

/// Positions count sample frames, independent of the output channel count.
#[derive(Debug)]
pub struct AudioPacket {
    pub start: u64,
    pub samples: Vec<[f32; 2]>,
}

/// A WASAPI packet in native sample frames, before resampling. Position
/// counts frames on the endpoint. The optional QPC time is in 100 ns units.
pub struct DevicePacket {
    pub position: u64,
    pub timestamp: Option<u64>,
    pub discontinuity: bool,
    pub samples: Vec<[f32; 2]>,
}

pub const AUDIO_BUFFER_MS: u64 = 500;
// Keep one full device buffer plus scheduling headroom before committing AAC.
pub const MIX_DELAY_MS: u64 = AUDIO_BUFFER_MS + 100;

const TICKS_PER_SECOND: u64 = 10_000_000;
const RATE: i64 = SAMPLE_RATE as i64;

fn output_frames(count: u64, frequency: u64) -> i64 {
    let frames = u128::from(count) * SAMPLE_RATE as u128 / u128::from(frequency);
    i64::try_from(frames).unwrap_or(i64::MAX)
}

/// One shared-mode endpoint. Keep a sample cursor even when the device
/// position is missing, stuck, reset, or in a different clock domain.
pub struct AudioClock {
    epoch: u64,
    rate: u64,
    buffer_ticks: u64,
    expected_position: Option<u64>,
    next: Option<i64>,
    phase: u64,
    drift: i64,
    pub corrections: u64,
    pub gaps: u64,
    pub excess: u64,
}

impl AudioClock {
    pub fn new(epoch: u64, rate: u32, buffer_frames: u32) -> Self {
        let rate = u64::from(rate);
        Self {
            epoch,
            rate,
            buffer_ticks: (u64::from(buffer_frames) * TICKS_PER_SECOND).div_ceil(rate),
            expected_position: None,
            next: None,
            phase: 0,
            drift: 0,
            corrections: 0,
            gaps: 0,
            excess: 0,
        }
    }

    /// Drain in capture order. Work backwards from the end of the entire
    /// burst for the arrival estimate, not from each GetBuffer call.
    pub fn drain(
        &mut self,
        batch: &mut Vec<DevicePacket>,
        received: u64,
        mut emit: impl FnMut(AudioPacket),
    ) {
        let mut remaining: u64 = batch.iter().map(|p| p.samples.len() as u64).sum();
        let end = output_frames(received.saturating_sub(self.epoch), TICKS_PER_SECOND);
        for packet in batch.drain(..) {
            let arrival = end - output_frames(remaining, self.rate);
            remaining -= packet.samples.len() as u64;
            let audio = self.packet(packet, received, arrival);
            if !audio.samples.is_empty() {
                emit(audio);
            }
        }
    }

    fn packet(&mut self, packet: DevicePacket, received: u64, arrival: i64) -> AudioPacket {
        let time = packet
            .timestamp
            .filter(|&t| t <= received && received - t <= self.buffer_ticks);
        let target = match time {
            Some(t) => {
                output_frames(t.abs_diff(self.epoch), TICKS_PER_SECOND)
                    * if t < self.epoch { -1 } else { 1 }
            }
            None => {
                self.corrections += 1;
                arrival
            }
        };
        let count = packet.samples.len() as u64;
        let delta = self
            .expected_position
            .and_then(|p| packet.position.checked_sub(p));
        self.expected_position = packet.position.checked_add(count);
        let next = self.next.unwrap_or(target);
        // A forward device jump is a hole only if the shared clock agrees.
        // Never turn a bogus counter or timestamp into unbounded queued audio.
        let gap = delta
            .filter(|&d| d > 0)
            .map(|d| output_frames(d, self.rate))
            .filter(|&d| (target - next).abs_diff(d) <= (d / 2).min(RATE / 50) as u64);
        let mut start = next;
        if let Some(gap) = gap {
            start += gap;
        } else if arrival - next > output_frames(self.buffer_ticks, TICKS_PER_SECOND)
            || (packet.discontinuity && target - next > RATE / 50)
        {
            start = target.max(next);
        } else if next - arrival > RATE / 10 {
            // A redirected source can flush pre-recording audio at startup.
            // Discard the overlap instead of scheduling it far into the future.
            start = arrival;
        }
        if start != next {
            self.phase = 0;
            self.drift = 0;
            if start > next {
                self.gaps += 1;
            }
        }

        // Only correct a persistent error (>20 ms for a second). Slew the
        // resampling rate by 0.25% without inserting gaps or repeating audio.
        let error = target - start;
        let direction = if error.abs() > RATE / 50 {
            error.signum()
        } else {
            0
        };
        if self.drift.signum() != direction {
            self.drift = 0;
        }
        self.drift = (self.drift + direction * output_frames(count, self.rate)).clamp(-RATE, RATE);
        let rate = if self.drift.abs() >= RATE {
            (self.rate as i64 - direction * (self.rate / 400) as i64) as u64
        } else {
            self.rate
        };
        let mut samples = resample(&packet.samples, rate, &mut self.phase);
        let end = start + samples.len() as i64;
        self.next = Some(next.max(end));
        let first = start.max(next).max(0);
        if start < next {
            self.excess += (next - start).min(samples.len() as i64) as u64;
        }
        samples.drain(..((first - start) as usize).min(samples.len()));
        AudioPacket {
            start: first as u64,
            samples,
        }
    }
}

pub fn stereo_frame(mut channels: impl Iterator<Item = f32>) -> [f32; 2] {
    let left = channels.next().unwrap_or_default();
    let right = channels.next().unwrap_or(left);
    // Preserve the front pair. Fold additional channels into the center.
    let mut center = 0.0;
    let mut count = 0;
    for extra in channels {
        center += extra;
        count += 1;
    }
    if count == 0 {
        return [left, right];
    }
    let center = center / count as f32;
    [(left + center) * 0.5, (right + center) * 0.5]
}

// Carry fractional source position across packet boundaries. Rounding the
// frame count independently per packet loses samples at rates like 44.1 kHz.
fn resample(input: &[[f32; 2]], rate: u64, phase: &mut u64) -> Vec<[f32; 2]> {
    let limit = input.len() as u64 * SAMPLE_RATE as u64;
    let mut out = Vec::with_capacity(limit.div_ceil(rate) as usize);
    while *phase < limit {
        let at = (*phase / SAMPLE_RATE as u64) as usize;
        let frac = (*phase % SAMPLE_RATE as u64) as f32 / SAMPLE_RATE as f32;
        let a = input[at];
        let b = input.get(at + 1).unwrap_or(&a);
        out.push(std::array::from_fn(|ch| {
            let value = a[ch] + (b[ch] - a[ch]) * frac;
            if value.is_finite() { value } else { 0.0 }
        }));
        *phase += rate;
    }
    *phase -= limit;
    out
}

pub fn mix_packet(output: &mut [[f32; 2]], start: u64, packet: &AudioPacket) {
    let lo = start.max(packet.start);
    let hi = (start + output.len() as u64).min(packet.start + packet.samples.len() as u64);
    for i in lo..hi {
        let sample = &mut output[(i - start) as usize];
        let frame = packet.samples[(i - packet.start) as usize];
        sample[0] += frame[0];
        sample[1] += frame[1];
    }
}

pub fn pcm16(mix: &[[f32; 2]], channels: u32) -> Vec<u8> {
    mix.iter()
        .flat_map(|pair| &pair[..channels as usize])
        .flat_map(|sample| ((sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn variable_poll_times_preserve_fixed_aac_frames() {
        let mut position = 0;
        for end in [30, 900, 1200, 1262, 3400, 4800, 5200, 8888] {
            let aligned = audio_boundary(end, false);
            while position < aligned {
                assert_eq!(position % AAC_SAMPLES, 0);
                position += AAC_SAMPLES;
            }
            assert!(position <= end);
        }
        let final_end = audio_boundary(8888, true);
        assert!(final_end >= 8888 && final_end - 8888 < AAC_SAMPLES);
        assert_eq!(final_end % AAC_SAMPLES, 0);
    }
    #[test]
    fn timestamps_do_not_depend_on_encoder_throughput() {
        for fps in crate::config::FRAME_RATES {
            let frames = u64::from(fps) * 3600;
            assert_eq!(frame_time(frames, fps), sample_time(48_000 * 3600));
            assert_eq!(
                frame_time(frames, fps) - frame_time(frames - 1, fps),
                10_000_000_u64.div_ceil(fps as u64) as i64
            );
        }
        assert_eq!(frame_time(10, 10), sample_time(48000));
        assert_eq!(frame_time(35, 10), 35_000_000);
    }
    #[test]
    fn mixing_aligns_endpoints_and_clips_late_packets() {
        let mut out = vec![[0.0; 2]; 4];
        mix_packet(
            &mut out,
            10,
            &AudioPacket {
                start: 8,
                samples: vec![[0.5; 2]; 4],
            },
        );
        mix_packet(
            &mut out,
            10,
            &AudioPacket {
                start: 11,
                samples: vec![[0.5; 2]; 4],
            },
        );
        assert_eq!(out, vec![[0.5; 2], [1.0; 2], [0.5; 2], [0.5; 2]]);
    }
    #[test]
    fn v17_stereo_survives_resampling_mixing_and_interleaving() {
        let left = stereo_frame([1.0, 0.0].into_iter());
        let right = stereo_frame([0.0, -1.0].into_iter());
        let mono = stereo_frame([0.25].into_iter());
        assert_eq!(mono, [0.25; 2]);
        let frames = resample(&[left, right], 24_000, &mut 0);
        assert_eq!(frames, [left, [0.5, -0.5], right, right]);
        let mut mixed = vec![mono; 2];
        mix_packet(
            &mut mixed,
            1,
            &AudioPacket {
                start: 0,
                samples: frames,
            },
        );
        assert_eq!(mixed, [[0.75, -0.25], [0.25, -0.75]]);
        assert_eq!(pcm16(&[left, right], 2), [255, 127, 0, 0, 0, 0, 1, 128]);
        assert_eq!(pcm16(&[mono; 1024], 1).len(), 2048);
        assert_eq!(pcm16(&[mono; 1024], 2).len(), 4096);
    }
    fn input(position: u64, timestamp: Option<u64>, n: usize) -> DevicePacket {
        DevicePacket {
            position,
            timestamp,
            discontinuity: false,
            samples: vec![[0.4, -0.4]; n],
        }
    }

    #[test]
    fn v18_bad_device_time_cannot_starve_mixer() {
        let epoch = 100_000_000;
        let mut clock = AudioClock::new(epoch, 48_000, 24_000);
        for i in 0..6000 {
            let arrival = epoch + (i + 1) * 100_000 + (i % 3) * 20_000;
            let stamp = [Some(u64::MAX), None, Some(1)][i as usize % 3];
            let mut out = [[0.0; 2]; 480];
            clock.drain(&mut vec![input(0, stamp, 480)], arrival, |packet| {
                assert_eq!(packet.start, i * 480);
                mix_packet(&mut out, i * 480, &packet);
            });
            assert_eq!(out, [[0.4, -0.4]; 480]);
        }
        assert_eq!(clock.corrections, 6000);
    }

    #[test]
    fn v18_valid_device_time_trims_before_epoch_and_keeps_gaps() {
        let mut clock = AudioClock::new(1_000_000, 48_000, 24_000);
        let packet = clock.packet(input(0, Some(950_000), 480), 1_050_000, -240);
        assert_eq!((packet.start, packet.samples.len()), (0, 240));
        let packet = clock.packet(input(480, Some(11_000_000), 480), 11_150_000, 48_240);
        assert_eq!(packet.start, 48_000);
        assert_eq!((clock.corrections, clock.gaps), (0, 1));
    }

    #[test]
    fn v23_remote_audio_bursts_preserve_every_frame() {
        let epoch = 100_000_000;
        for mode in 0..4 {
            let mut clock = AudioClock::new(epoch, 44_100, 22_050);
            let mut index = 0;
            for size in [7, 3, 4, 20, 50, 2, 7, 7].into_iter().cycle().take(80) {
                let stamp = epoch + index * 100_000;
                let mut batch = (index..index + size)
                    .map(|i| {
                        let time = match mode {
                            0 => None,
                            1 => Some(stamp), // repeated within the burst
                            2 => Some(epoch + i * 100_000),
                            _ if i % 2 == 0 => Some(u64::MAX),
                            _ => Some(epoch + i * 100_000 + 40_000),
                        };
                        let mut p = input(i * 441, time, 441);
                        p.discontinuity = i == 0;
                        p
                    })
                    .collect::<Vec<_>>();
                let mut out = vec![[0.0; 2]; size as usize * 480];
                let start = index * 480;
                clock.drain(&mut batch, stamp + size * 100_000, |p| {
                    assert_eq!(p.start, index * 480);
                    assert_eq!(p.samples.len(), 480);
                    mix_packet(&mut out, start, &p);
                    index += 1;
                });
                assert!(out.iter().all(|&v| v == [0.4, -0.4]));
            }
            assert_eq!(index, 1000);
            assert_eq!((clock.gaps, clock.excess), (0, 0));
        }
    }

    #[test]
    fn v23_device_positions_preserve_loss_and_recover_from_counter_resets() {
        let mut clock = AudioClock::new(0, 48_000, 24_000);
        // A missing 30 ms of input with a 5 ms polling delay.
        let mut starts = Vec::new();
        for (pos, ms) in [(0, 10), (1920, 55), (0, 60), (u64::MAX, 70), (0, 80)] {
            clock.drain(&mut vec![input(pos, None, 480)], ms * 10_000, |p| {
                starts.push(p.start)
            });
        }
        assert_eq!(starts, [0, 1920, 2400, 2880, 3360]);
        assert_eq!(clock.gaps, 1);
        let mut reset = input(0, None, 480);
        reset.discontinuity = true;
        clock.drain(&mut vec![reset], 2_000_000, |p| assert_eq!(p.start, 9120));
        assert_eq!(clock.gaps, 2);
    }

    #[test]
    fn v23_stuck_position_and_startup_backlog_cannot_schedule_future_audio() {
        let mut clock = AudioClock::new(0, 48_000, 24_000);
        let mut cursor = 0;
        for i in 0..120 {
            let pos = match i {
                70 => 0,
                82 => u64::MAX - 1,
                _ => i * 480,
            };
            // 500 ms of stale packets followed by normal 10 ms delivery.
            let ms = (i * 10).saturating_sub(490);
            clock.drain(&mut vec![input(pos, None, 480)], ms * 10_000, |p| {
                assert_eq!(p.start, cursor);
                cursor += p.samples.len() as u64;
                assert!(cursor <= (ms + 100) * 48);
            });
        }
        assert!(clock.excess > 0);
        assert_eq!(clock.gaps, 0);
        assert!(cursor >= 700 * 48);
    }

    #[test]
    fn v23_resampling_preserves_fractional_frames_and_slews_sustained_drift() {
        let mut clock = AudioClock::new(0, 44_100, 22_050);
        let mut cursor = 0;
        for i in 0..441 {
            clock.drain(
                &mut vec![input(i * 100, None, 100)],
                (i + 1) * TICKS_PER_SECOND / 441,
                |p| {
                    assert_eq!(p.start, cursor);
                    cursor += p.samples.len() as u64;
                },
            );
        }
        assert_eq!(cursor, 48_000);
        for sign in [-1i64, 1] {
            let mut clock = AudioClock::new(0, 48_000, 24_000);
            let mut cursor = 0;
            for i in 0..600 {
                let arrival = (i + 1) * 100_000 + 500_000;
                let t =
                    (i as i64 * 100_000 + 400_000 + if i == 0 { 0 } else { sign * 300_000 }) as u64;
                clock.drain(
                    &mut vec![input(i * 480, Some(t), 480)],
                    arrival + 400_000,
                    |p| {
                        if i > 0 {
                            assert_eq!(p.start, cursor);
                        }
                        cursor = p.start + p.samples.len() as u64;
                    },
                );
            }
            let adjustment = (cursor as i64 - 288_000 - 1920) * sign;
            assert!((400..=600).contains(&adjustment), "{adjustment}");
        }
    }
    #[test]
    fn silent_devices_and_clipping_are_safe() {
        assert_eq!(
            pcm16(&[[0.0; 2], [2.0; 2], [-2.0; 2]], 1),
            vec![0, 0, 255, 127, 1, 128]
        );
    }
}
