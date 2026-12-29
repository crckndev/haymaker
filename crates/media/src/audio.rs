use crate::decode::{open_reader, read_sample, seek_reader};
use gpu::{Error, Result};
use std::path::Path;
use windows::Win32::Media::MediaFoundation::*;

/// Everything is recorded and mixed at this rate, in stereo.
pub const RATE: u32 = 48_000;

/// Windows lists a file's streams in its own order, which has been backwards so far, and its
/// stream ids follow that order. The recorder always writes the video first, so the video's
/// place in the list tells which way round it is.
unsafe fn nth_audio_stream(reader: &IMFSourceReader, position: u32) -> Result<u32> {
    let mut kinds = Vec::new();
    while let Ok(kind) = unsafe { reader.GetNativeMediaType(kinds.len() as u32, 0) } {
        kinds.push(unsafe { kind.GetMajorType()? });
    }
    let is_audio = |&stream: &u32| kinds[stream as usize] == MFMediaType_Audio;
    let backwards = kinds.first() == Some(&MFMediaType_Audio);
    let streams = 0..kinds.len() as u32;
    let position = position as usize;
    let found = if backwards {
        streams.rev().filter(is_audio).nth(position)
    } else {
        streams.filter(is_audio).nth(position)
    };
    found.ok_or(Error::Unsupported("a clip without that audio track"))
}

/// Decodes one of a file's audio tracks.
pub struct AudioReader {
    reader: IMFSourceReader,
    stream: u32,
}

impl AudioReader {
    /// `position` counts the file's audio tracks from zero.
    pub fn open(path: &Path, position: u32) -> Result<Self> {
        let reader = open_reader(path, None)?;
        let stream = unsafe { nth_audio_stream(&reader, position)? };
        unsafe {
            reader.SetStreamSelection(stream, true)?;
            let wanted = MFCreateMediaType()?;
            wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            wanted.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
            reader.SetCurrentMediaType(stream, None, &wanted)?;
            let actual = reader.GetCurrentMediaType(stream)?;
            let rate = actual.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
            let channels = actual.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?;
            if (rate, channels) != (RATE, 2) {
                return Err(Error::Unsupported("audio that is not 48 kHz stereo"));
            }
        }
        Ok(Self { reader, stream })
    }

    pub fn seek(&mut self, time: i64) -> Result<()> {
        seek_reader(&self.reader, time)
    }

    /// Appends the next stretch of left and right samples and returns when it starts, or
    /// `None` at the end.
    pub fn read(&mut self, samples: &mut Vec<f32>) -> Result<Option<i64>> {
        let Some((time, sample)) = read_sample(&self.reader, self.stream)? else {
            return Ok(None);
        };
        unsafe {
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut data, mut length) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut data, None, Some(&mut length))?;
            samples.extend_from_slice(std::slice::from_raw_parts(
                data.cast::<f32>(),
                length as usize / 4,
            ));
            buffer.Unlock()?;
        }
        Ok(Some(time))
    }
}
