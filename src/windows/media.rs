use crate::{
    config::{Quality, Recording},
    timeline::SAMPLE_RATE,
};
use anyhow::{Context, Result};
use std::path::Path;
use windows::{
    Win32::{Media::MediaFoundation::*, System::Com::*},
    core::*,
};

pub struct Com;
impl Com {
    pub fn new() -> Result<Self> {
        // SAFETY: Each worker initializes MTA once and drops COM objects before guard.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        Ok(Self)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: Matches successful CoInitializeEx on this thread.
        unsafe {
            CoUninitialize();
        }
    }
}
struct Foundation;
impl Foundation {
    fn new() -> Result<Self> {
        // SAFETY: Balanced MF startup/shutdown; no work-queue callbacks call shutdown.
        unsafe {
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        }
        Ok(Self)
    }
}
impl Drop for Foundation {
    fn drop(&mut self) {
        // SAFETY: All writer references have been dropped before this guard.
        unsafe {
            let _ = MFShutdown();
        }
    }
}

/// Sink writer's hardware-transform flag is explicitly disabled. NV12 input
/// avoids a GPU video processor or RGB conversion transform altogether.
pub struct Writer {
    writer: IMFSinkWriter,
    video: u32,
    audio: Option<u32>,
    _mf: Foundation,
}
impl Writer {
    pub fn new(
        path: &Path,
        width: u32,
        height: u32,
        options: &Recording,
        channels: u32,
    ) -> Result<Self> {
        let mf = Foundation::new()?;
        // SAFETY: Media types are initialized before use, strings remain live,
        // and all COM calls execute on the owning worker's MTA.
        unsafe {
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 4)?;
            let attrs = attrs.unwrap();
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 0)?;
            attrs.SetUINT32(&MF_LOW_LATENCY, 1)?;
            let name: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            let writer = MFCreateSinkWriterFromURL(PCWSTR(name.as_ptr()), None, &attrs)
                .context("Create MP4 writer")?;
            let vout = MFCreateMediaType()?;
            vout.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            vout.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            video_attrs(&vout, width, height, options.fps)?;
            // Media Foundation requires a nominal bitrate even in quality mode.
            vout.SetUINT32(&MF_MT_AVG_BITRATE, 1_500_000)?;
            vout.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            let video = writer.AddStream(&vout)?;
            let vin = MFCreateMediaType()?;
            vin.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            vin.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            video_attrs(&vin, width, height, options.fps)?;
            let mut encoding = None;
            MFCreateAttributes(&mut encoding, 7)?;
            let encoding = encoding.unwrap();
            encoding.SetUINT32(
                &CODECAPI_AVEncNumWorkerThreads,
                std::thread::available_parallelism().map_or(2, |n| n.get().min(8)) as u32,
            )?;
            encoding.SetUINT32(&CODECAPI_AVEncCommonQualityVsSpeed, 25)?;
            encoding.SetUINT32(
                &CODECAPI_AVEncCommonRateControlMode,
                eAVEncCommonRateControlMode_Quality.0 as u32,
            )?;
            encoding.SetUINT32(
                &CODECAPI_AVEncCommonQuality,
                match options.quality {
                    Quality::Compact => 58,
                    Quality::Balanced => 70,
                    Quality::Detail => 80,
                },
            )?;
            // Reordering a long first sample can delay the first visible frame.
            encoding.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0)?;
            encoding.SetUINT32(&CODECAPI_AVEncMPVGOPSize, options.fps * 4)?;
            encoding.SetUINT32(&CODECAPI_AVEncH264CABACEnable, 1)?;
            writer
                .SetInputMediaType(video, &vin, &encoding)
                .context("Configure software H.264 encoder")?;
            let audio = if channels > 0 {
                let aout = MFCreateMediaType()?;
                aout.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                aout.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
                aout.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels)?;
                aout.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SAMPLE_RATE as u32)?;
                aout.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                aout.SetUINT32(
                    &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                    if channels == 2 { 16_000 } else { 12_000 },
                )?;
                aout.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
                aout.SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29)?;
                let audio = writer.AddStream(&aout)?;
                let ain = MFCreateMediaType()?;
                ain.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                ain.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
                ain.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels)?;
                ain.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SAMPLE_RATE as u32)?;
                ain.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                ain.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 2 * channels)?;
                ain.SetUINT32(
                    &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                    SAMPLE_RATE as u32 * 2 * channels,
                )?;
                writer
                    .SetInputMediaType(audio, &ain, None)
                    .context("Configure AAC-LC encoder")?;
                Some(audio)
            } else {
                None
            };
            writer.BeginWriting()?;
            Ok(Self {
                writer,
                video,
                audio,
                _mf: mf,
            })
        }
    }
    pub fn video(&self, bytes: &[u8], time: i64, duration: i64) -> Result<()> {
        self.write(self.video, bytes, time, duration)
    }
    pub fn audio(&self, bytes: &[u8], time: i64, duration: i64) -> Result<()> {
        self.write(self.audio.context("Audio disabled")?, bytes, time, duration)
    }
    fn write(&self, stream: u32, bytes: &[u8], time: i64, duration: i64) -> Result<()> {
        // SAFETY: Buffer allocation matches slice length; unlock precedes sample
        // submission. Writer retains COM references, never Rust slice pointers.
        unsafe {
            let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
            let mut dst = std::ptr::null_mut();
            buffer.Lock(&mut dst, None, None)?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(bytes.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(duration)?;
            self.writer
                .WriteSample(stream, &sample)
                .context("Encode media sample")?;
        }
        Ok(())
    }
    pub fn finish(self) -> Result<()> {
        // SAFETY: Called once after the final sample; writer is still live.
        unsafe { self.writer.Finalize().context("Finalize MP4") }
    }
}
unsafe fn video_attrs(mt: &IMFMediaType, w: u32, h: u32, fps: u32) -> windows::core::Result<()> {
    // SAFETY: Caller provides a live, initialized media type; all values are scalars.
    unsafe {
        mt.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
        mt.SetUINT64(&MF_MT_FRAME_RATE, ((fps as u64) << 32) | 1)?;
        mt.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
        mt.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        mt.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        mt.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT601.0 as u32)?;
        Ok(())
    }
}
use std::os::windows::ffi::OsStrExt;

#[cfg(test)]
pub fn check_streams(path: &Path, channels: u32, frames: u64) -> Result<()> {
    let _com = Com::new()?;
    let _mf = Foundation::new()?;
    let name: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: The local file is finalized. Reader and types stay in this COM apartment.
    unsafe {
        let reader = MFCreateSourceReaderFromURL(PCWSTR(name.as_ptr()), None)?;
        let video = reader.GetNativeMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, 0)?;
        assert_eq!(video.GetGUID(&MF_MT_SUBTYPE)?, MFVideoFormat_H264);
        for index in 0..frames {
            let mut sample = None;
            let mut flags = 0;
            reader.ReadSample(
                MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                0,
                None,
                Some(&mut flags),
                None,
                Some(&mut sample),
            )?;
            let time = sample.context("Missing video sample")?.GetSampleTime()?;
            let expected = crate::timeline::frame_time(index, Recording::default().fps);
            assert!(
                time.abs_diff(expected) <= 1,
                "Frame {index}: expected {expected}, got {time}"
            );
        }
        let stream = reader.GetNativeMediaType(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32, 0);
        if channels > 0 {
            let stream = stream?;
            assert_eq!(stream.GetGUID(&MF_MT_SUBTYPE)?, MFAudioFormat_AAC);
            assert_eq!(stream.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?, channels);
            assert_eq!(
                stream.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?,
                SAMPLE_RATE as u32
            );
        } else {
            assert!(stream.is_err());
        }
    }
    Ok(())
}
