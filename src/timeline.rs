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

/// One WASAPI stream. Both QPC values use 100 ns units. Some virtual
/// endpoints report a different time origin without flagging an error.
pub struct AudioClock {
    epoch: u64,
    next: Option<u64>,
    pub corrections: u64,
}

impl AudioClock {
    pub fn new(epoch: u64) -> Self {
        Self {
            epoch,
            next: None,
            corrections: 0,
        }
    }

    pub fn packet(
        &mut self,
        timestamp: Option<u64>,
        received: u64,
        mut samples: Vec<[f32; 2]>,
    ) -> AudioPacket {
        let frames = |ticks: u64| (ticks as u128 * SAMPLE_RATE as u128 / 10_000_000) as u64;
        // A packet cannot come from the future or predate the 100 ms buffer.
        let valid = timestamp.filter(|time| *time <= received && received - *time <= 1_000_000);
        let (mut start, tolerance) = if let Some(time) = valid {
            let trim = frames(self.epoch.saturating_sub(time)) as usize;
            if trim > 0 {
                samples.drain(..trim.min(samples.len()));
            }
            (
                frames(time.saturating_sub(self.epoch)),
                SAMPLE_RATE as u64 / 500,
            )
        } else {
            self.corrections += 1;
            let end = frames(received.saturating_sub(self.epoch));
            (
                end.saturating_sub(samples.len() as u64),
                SAMPLE_RATE as u64 / 50,
            )
        };
        // Keep adjacent packets contiguous despite polling jitter. Re-anchor
        // after a gap or sustained clock drift instead of accumulating skew.
        if let Some(next) = self.next
            && start.abs_diff(next) <= tolerance
        {
            start = next;
        }
        self.next = Some(start + samples.len() as u64);
        AudioPacket { start, samples }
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

pub fn resample(input: &[[f32; 2]], rate: u32) -> Vec<[f32; 2]> {
    let count = (input.len() as u64 * SAMPLE_RATE as u64 / rate as u64) as usize;
    (0..count)
        .map(|i| {
            let pos = i as f64 * rate as f64 / SAMPLE_RATE as f64;
            let at = pos as usize;
            let a = input[at];
            let b = input.get(at + 1).unwrap_or(&a);
            std::array::from_fn(|ch| {
                let value = a[ch] + (b[ch] - a[ch]) * pos.fract() as f32;
                if value.is_finite() { value } else { 0.0 }
            })
        })
        .collect()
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
        let frames = resample(&[left, right], 24_000);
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
    #[test]
    fn v18_bad_device_time_cannot_starve_mixer() {
        let epoch = 100_000_000;
        let mut clock = AudioClock::new(epoch);
        for i in 0..6000 {
            let arrival = epoch + (i + 1) * 100_000 + (i % 3) * 20_000;
            let stamp = [Some(u64::MAX), None, Some(1)][i as usize % 3];
            let packet = clock.packet(stamp, arrival, vec![[0.4, -0.4]; 480]);
            assert_eq!(packet.start, i * 480);
            let mut out = [[0.0; 2]; 480];
            mix_packet(&mut out, i * 480, &packet);
            assert_eq!(out, [[0.4, -0.4]; 480]);
        }
        assert_eq!(clock.corrections, 6000);
    }
    #[test]
    fn v18_valid_device_time_trims_before_epoch_and_keeps_gaps() {
        let mut clock = AudioClock::new(1_000_000);
        let packet = clock.packet(Some(950_000), 1_050_000, vec![[1.0; 2]; 480]);
        assert_eq!((packet.start, packet.samples.len()), (0, 240));
        let packet = clock.packet(Some(11_000_000), 11_150_000, vec![[1.0; 2]; 480]);
        assert_eq!(packet.start, 48_000);
        assert_eq!(clock.corrections, 0);
    }
    #[test]
    fn silent_devices_and_clipping_are_safe() {
        assert_eq!(
            pcm16(&[[0.0; 2], [2.0; 2], [-2.0; 2]], 1),
            vec![0, 0, 255, 127, 1, 128]
        );
    }
}
