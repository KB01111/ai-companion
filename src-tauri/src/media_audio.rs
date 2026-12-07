//! Native microphone/playback buffers. No microphone bytes cross the webview boundary.
use crate::error::{AppError, AppResult};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
pub const RATE: usize = 24_000;
const MAX_CAPTURE: usize = RATE * 120;
const MAX_PLAYBACK: usize = RATE * 60;
#[derive(Default)]
pub struct PcmBuffer {
    pub recording: bool,
    pub muted: bool,
    captured: Vec<i16>,
    output: VecDeque<i16>,
    played: usize,
    capture_phase: u64,
    submitted: Option<(std::time::Instant, usize)>,
    pub error: Option<String>,
}
impl PcmBuffer {
    pub fn capture(&mut self, samples: &[f32], channels: usize, rate: u32) {
        if !self.recording || self.muted || channels == 0 || rate == 0 || self.error.is_some() {
            return;
        }
        for frame in samples.chunks_exact(channels) {
            self.capture_phase += RATE as u64;
            while self.capture_phase >= rate as u64 {
                self.capture_phase -= rate as u64;
                if self.captured.len() >= MAX_CAPTURE {
                    self.error = Some("Recording reached two minutes. Finish a shorter utterance.".into());
                    self.recording = false;
                    return;
                }
                let sample = (frame.iter().copied().sum::<f32>() / channels as f32).clamp(-1.0, 1.0);
                self.captured.push((sample * i16::MAX as f32) as i16);
            }
        }
    }
    pub fn take_recording(&mut self) -> AppResult<Vec<u8>> {
        self.recording = false;
        if let Some(error) = &self.error {
            return Err(AppError::InvalidInput(error.clone()));
        }
        let samples = std::mem::take(&mut self.captured);
        self.capture_phase = 0;
        if samples.len() < RATE / 10 {
            return Err(AppError::InvalidInput("Record at least a tenth of a second before finishing.".into()));
        }
        Ok(wav(&samples))
    }
    pub fn record(&mut self) {
        self.captured.clear();
        self.capture_phase = 0;
        self.recording = true;
    }
    pub fn queue(&mut self, bytes: &[u8]) -> AppResult<()> {
        if !bytes.len().is_multiple_of(2) || self.output.len() + bytes.len() / 2 > MAX_PLAYBACK {
            return Err(AppError::InvalidInput(
                "Speech audio is invalid or the playback queue exceeded one minute.".into(),
            ));
        }
        self.output.extend(bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])));
        Ok(())
    }
    pub fn output(&mut self) -> f32 {
        if let Some(sample) = self.output.pop_front() {
            self.played += 1;
            sample as f32 / i16::MAX as f32
        } else {
            0.0
        }
    }
    pub fn interrupt(&mut self) -> usize {
        let ms = self.played.saturating_sub(self.pending_samples()) * 1000 / RATE;
        self.output.clear();
        self.played = 0;
        self.submitted = None;
        ms
    }
    pub fn queued(&self) -> usize {
        self.output.len()
    }
    fn pending_samples(&self) -> usize {
        self.submitted.map(|(at, n)| n.saturating_sub((at.elapsed().as_secs_f64() * RATE as f64) as usize)).unwrap_or(0)
    }
    pub fn playback_pending(&self) -> bool {
        !self.output.is_empty() || self.pending_samples() > 0
    }
}
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let size = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(size as usize + 44);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(size + 36).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(RATE as u32).to_le_bytes());
    out.extend_from_slice(&(RATE as u32 * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&size.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}
pub type SharedPcm = Arc<Mutex<PcmBuffer>>;
pub fn devices() -> AppResult<Vec<String>> {
    cpal::default_host()
        .input_devices()
        .map_err(|_| device_error())?
        .map(|d| d.description().map(|d| d.name().to_string()).map_err(|_| device_error()))
        .collect()
}
fn device_error() -> AppError {
    AppError::InvalidInput("Audio device unavailable or permission denied. Enable microphone access in Windows Privacy settings, then choose an available device.".into())
}
/// Runs on tracked blocking work; streams are dropped before this function returns.
pub fn run_device(
    pcm: SharedPcm,
    input: bool,
    output: bool,
    name: Option<String>,
    cancel: tokio_util::sync::CancellationToken,
    ready: tokio::sync::oneshot::Sender<AppResult<()>>,
) -> AppResult<()> {
    if cancel.is_cancelled() {
        let _ = ready.send(Err(AppError::InvalidInput("Voice start cancelled.".into())));
        return Ok(());
    }
    let host = cpal::default_host();
    let streams = (|| {
        let mic = if input {
            let device = if let Some(name) = name {
                host.input_devices()
                    .map_err(|_| device_error())?
                    .find(|d| d.description().ok().is_some_and(|d| d.name() == name))
                    .ok_or_else(device_error)?
            } else {
                host.default_input_device().ok_or_else(device_error)?
            };
            let config = device.default_input_config().map_err(|_| device_error())?;
            let stream = match config.sample_format() {
                cpal::SampleFormat::F32 => input_stream::<f32>(&device, &config.into(), pcm.clone()),
                cpal::SampleFormat::I16 => input_stream::<i16>(&device, &config.into(), pcm.clone()),
                cpal::SampleFormat::U16 => input_stream::<u16>(&device, &config.into(), pcm.clone()),
                _ => Err(device_error()),
            }?;
            stream.play().map_err(|_| device_error())?;
            Some(stream)
        } else {
            None
        };
        let speaker = if output {
            let device = host.default_output_device().ok_or_else(device_error)?;
            let config = device.default_output_config().map_err(|_| device_error())?;
            let stream = match config.sample_format() {
                cpal::SampleFormat::F32 => output_stream::<f32>(&device, &config.into(), pcm.clone()),
                cpal::SampleFormat::I16 => output_stream::<i16>(&device, &config.into(), pcm.clone()),
                cpal::SampleFormat::U16 => output_stream::<u16>(&device, &config.into(), pcm.clone()),
                _ => Err(device_error()),
            }?;
            stream.play().map_err(|_| device_error())?;
            Some(stream)
        } else {
            None
        };
        Ok((mic, speaker))
    })();
    let streams = match streams {
        Ok(v) => {
            let _ = ready.send(Ok(()));
            v
        }
        Err(e) => {
            let _ = ready.send(Err(device_error()));
            return Err(e);
        }
    };
    while !cancel.is_cancelled() {
        if pcm.lock().unwrap_or_else(std::sync::PoisonError::into_inner).error.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    drop(streams);
    let mut b = pcm.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    b.recording = false;
    b.captured.clear();
    b.output.clear();
    Ok(())
}
fn input_stream<T>(device: &cpal::Device, config: &cpal::StreamConfig, pcm: SharedPcm) -> AppResult<cpal::Stream>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    use cpal::Sample;
    let channels = config.channels as usize;
    let rate = config.sample_rate;
    let errors = pcm.clone();
    device
        .build_input_stream(
            config,
            move |samples: &[T], _| {
                let converted: Vec<f32> = samples.iter().map(|s| f32::from_sample(*s)).collect();
                pcm.lock().unwrap_or_else(std::sync::PoisonError::into_inner).capture(&converted, channels, rate);
            },
            move |_| {
                errors.lock().unwrap_or_else(std::sync::PoisonError::into_inner).error =
                    Some(device_error().to_string());
            },
            None,
        )
        .map_err(|_| device_error())
}
struct OutputResampler {
    rate: u64,
    phase: u64,
}
impl OutputResampler {
    fn new(rate: u32) -> Self {
        assert!(rate > 0);
        Self { rate: rate as u64, phase: 0 }
    }
    fn render<T: cpal::SizedSample + cpal::FromSample<f32>>(
        &mut self,
        pcm: &mut PcmBuffer,
        samples: &mut [T],
        channels: usize,
    ) {
        for frame in samples.chunks_exact_mut(channels) {
            // A held source sample is read from the queue, so interruption cannot leave stale
            // cached audio. Advance all samples due at this device frame's ending boundary.
            let current = pcm.output.front().map_or(0.0, |sample| *sample as f32 / i16::MAX as f32);
            self.phase += RATE as u64;
            let due = (self.phase / self.rate) as usize;
            self.phase %= self.rate;
            for _ in 0..due.min(pcm.output.len()) {
                pcm.output();
            }
            for sample in frame {
                *sample = T::from_sample(current);
            }
        }
    }
}
fn output_stream<T>(device: &cpal::Device, config: &cpal::StreamConfig, pcm: SharedPcm) -> AppResult<cpal::Stream>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let channels = config.channels as usize;
    let rate = config.sample_rate as u64;
    let mut resampler = OutputResampler::new(config.sample_rate);
    let errors = pcm.clone();
    device
        .build_output_stream(
            config,
            move |samples: &mut [T], info| {
                let mut b = pcm.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let before = b.played;
                let frames = samples.len() / channels;
                resampler.render(&mut b, samples, channels);
                if b.played > before {
                    let timestamp = info.timestamp();
                    let latency = timestamp
                        .playback
                        .duration_since(&timestamp.callback)
                        .unwrap_or(std::time::Duration::from_millis(200));
                    let pending = (latency.as_secs_f64() * RATE as f64) as usize + frames * RATE / rate as usize;
                    b.submitted = Some((std::time::Instant::now(), pending));
                }
            },
            move |_| {
                errors.lock().unwrap_or_else(std::sync::PoisonError::into_inner).error =
                    Some(device_error().to_string());
            },
            None,
        )
        .map_err(|_| device_error())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_output_resampling_keeps_duration_and_interruption_offsets_at_all_supported_rates() {
        for rate in [16_000, 24_000, 44_100, 48_000] {
            let mut b = PcmBuffer::default();
            b.queue(&vec![32; RATE * 2]).unwrap();
            let mut output = OutputResampler::new(rate);
            // Exercise callback-sized fragments, including boundaries with fractional source phase.
            let mut frames = rate as usize / 4;
            while frames > 0 {
                let n = frames.min(137);
                output.render(&mut b, &mut vec![0.0f32; n * 2], 2);
                frames -= n;
            }
            assert_eq!(b.played, RATE / 4, "source duration drift at {rate} Hz");
            assert_eq!(b.interrupt(), 250, "interruption offset at {rate} Hz");
            let mut silence = [1.0f32; 8];
            output.render(&mut b, &mut silence, 2);
            assert!(silence.iter().all(|s| *s == 0.0), "held audio after interruption at {rate}");
            let mut b = PcmBuffer::default();
            b.queue(&vec![32; RATE * 2]).unwrap();
            let mut output = OutputResampler::new(rate);
            output.render(&mut b, &mut vec![0.0f32; rate as usize * 2], 2);
            assert_eq!(b.queued(), 0, "one second of source must finish in one second at {rate}");
            assert_eq!(b.interrupt(), 1000);
        }
    }
    #[test]
    fn synthetic_device_pcm_resamples_recording_mutes_and_never_saves_raw_audio() {
        let mut b = PcmBuffer { recording: true, ..Default::default() };
        b.capture(&vec![0.5; 4800 * 2], 2, 48_000);
        b.muted = true;
        b.capture(&[0.9; 200], 2, 48_000);
        b.muted = false;
        let wav = b.take_recording().unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(wav.len(), 44 + 2400 * 2);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 24000);
        assert!(b.take_recording().is_err());
    }
    #[test]
    fn playback_completion_and_interrupt_use_consumed_samples_and_bound_queues() {
        let mut b = PcmBuffer::default();
        b.queue(&vec![0; RATE * 2]).unwrap();
        for _ in 0..1200 {
            b.output();
        }
        assert_eq!(b.interrupt(), 50);
        assert_eq!(b.queued(), 0);
        assert!(b.queue(&[0]).is_err());
        assert!(b.queue(&vec![0; MAX_PLAYBACK * 2 + 2]).is_err());
        b.recording = true;
        b.capture(&vec![0.2; MAX_CAPTURE + 1], 1, 24_000);
        assert!(b.take_recording().is_err());
    }
}
