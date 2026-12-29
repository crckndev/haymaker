use crate::RATE;
use gpu::{Error, Result};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::GUID;

/// Windows' own AAC encoder.
pub struct Aac {
    transform: IMFTransform,
    /// What players have to know before they can decode it.
    pub settings: Vec<u8>,
    fed: i64,
}

const AAC_ENCODER: GUID = GUID::from_u128(0x93af0c51_2275_45d2_a35b_f2ba21caed00);

impl Aac {
    /// Samples in one block.
    pub const BLOCK: usize = 1024;
    /// What the encoder puts before the first real sample.
    pub const PRIMING: u32 = 1024;

    /// Bits per second go up to 192 000.
    pub fn new(bitrate: u32) -> Result<Self> {
        unsafe {
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
            let transform: IMFTransform = CoCreateInstance(&AAC_ENCODER, None, CLSCTX_ALL)?;
            let kind = |sub: &GUID| -> Result<IMFMediaType> {
                let kind = MFCreateMediaType()?;
                kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                kind.SetGUID(&MF_MT_SUBTYPE, sub)?;
                kind.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
                kind.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                kind.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                Ok(kind)
            };
            let input = kind(&MFAudioFormat_PCM)?;
            input.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            input.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 4)?;
            let output = kind(&MFAudioFormat_AAC)?;
            output.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bitrate / 8)?;
            transform.SetInputType(0, &input, 0)?;
            transform.SetOutputType(0, &output, 0)?;
            // Twelve bytes about the format come before what goes into the file.
            let chosen = transform.GetOutputCurrentType(0)?;
            let mut data = [0u8; 64];
            let mut length = 0;
            chosen.GetBlob(&MF_MT_USER_DATA, &mut data, Some(&mut length))?;
            let settings = data[12..(length as usize).max(12)].to_vec();
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            Ok(Self {
                transform,
                settings,
                fed: 0,
            })
        }
    }

    /// Encodes samples, or what is left with `None`. `out` gets finished blocks.
    pub fn run(
        &mut self,
        samples: Option<&[i16]>,
        mut out: impl FnMut(&[u8]) -> bool,
    ) -> Result<()> {
        unsafe {
            match samples {
                Some(samples) => {
                    let bytes = size_of_val(samples);
                    let buffer = MFCreateMemoryBuffer(bytes as u32)?;
                    let mut data = std::ptr::null_mut();
                    buffer.Lock(&mut data, None, None)?;
                    std::ptr::copy_nonoverlapping(samples.as_ptr().cast(), data, bytes);
                    buffer.Unlock()?;
                    buffer.SetCurrentLength(bytes as u32)?;
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&buffer)?;
                    sample.SetSampleTime(self.fed * 10_000_000 / i64::from(RATE))?;
                    let count = samples.len() as i64 / 2;
                    sample.SetSampleDuration(count * 10_000_000 / i64::from(RATE))?;
                    self.fed += count;
                    self.transform.ProcessInput(0, &sample, 0)?;
                }
                None => self
                    .transform
                    .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?,
            }
            loop {
                let sample = MFCreateSample()?;
                sample.AddBuffer(&MFCreateMemoryBuffer(8192)?)?;
                let mut wanted = [MFT_OUTPUT_DATA_BUFFER {
                    pSample: std::mem::ManuallyDrop::new(Some(sample.clone())),
                    ..Default::default()
                }];
                let mut status = 0;
                let result = self.transform.ProcessOutput(0, &mut wanted, &mut status);
                let [mut wanted] = wanted;
                std::mem::ManuallyDrop::drop(&mut wanted.pSample);
                std::mem::ManuallyDrop::drop(&mut wanted.pEvents);
                match result {
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                    other => other?,
                }
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut data, mut length) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut data, None, Some(&mut length))?;
                let fine = length == 0 || out(std::slice::from_raw_parts(data, length as usize));
                buffer.Unlock()?;
                if !fine {
                    return Err(Error::Unsupported("writing the file"));
                }
            }
        }
    }
}
