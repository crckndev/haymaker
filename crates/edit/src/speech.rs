//! Writes down what is said, with the speech recognition that is part of Windows. Nothing leaves
//! the PC and nothing has to be downloaded.

use crate::model::*;
use gpu::{Error, Result};
use media::{AudioReader, RATE};
use std::path::Path;
use windows::Win32::Media::Audio::{WAVE_FORMAT_PCM, WAVEFORMATEX};
use windows::Win32::Media::Speech::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{GUID, Interface};

/// What the recognizer listens to: 16 000 samples a second, one channel.
const HERTZ: u32 = 16_000;
const STEP: usize = (RATE / HERTZ) as usize;
const WAVE_FORMAT: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);

/// Whether this PC has a recognizer.
pub fn can_transcribe() -> bool {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        recognizer().is_ok()
    }
}

/// The recognizer for the user's language.
unsafe fn recognizer() -> Result<ISpRecognizer> {
    Ok(unsafe { CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_ALL)? })
}

/// A recognizer that listens to a stream, and the context that reports what it hears.
unsafe fn listener(stream: &ISpStream) -> Result<(ISpRecoContext, ISpRecoGrammar)> {
    unsafe {
        let recognizer = recognizer()?;
        recognizer.SetInput(stream, true)?;
        let context = recognizer.CreateRecoContext()?;
        context.SetNotifyWin32Event()?;
        let wanted = interest(SPEI_RECOGNITION) | interest(SPEI_END_SR_STREAM);
        context.SetInterest(wanted, wanted)?;
        let grammar = context.CreateGrammar(1)?;
        grammar.LoadDictation(None, SPLO_STATIC)?;
        grammar.SetDictationState(SPRS_ACTIVE)?;
        Ok((context, grammar))
    }
}

/// Sound tracks of a file mixed together, the way the recognizer wants them.
fn listen(file: &Path, sounds: &[u32], from: Time, length: Time) -> Result<Vec<i16>> {
    let count = (length * i64::from(HERTZ) / SECOND).max(0) as usize;
    let mut sum = vec![0f32; count];
    for &sound in sounds {
        let mut reader = AudioReader::open(file, sound)?;
        reader.seek(from * 10)?;
        let mut samples = Vec::new();
        while let Some(time) = reader.read(&mut samples)? {
            let start = (time - from * 10) * i64::from(HERTZ) / 10_000_000;
            for (n, group) in samples.as_chunks::<{ STEP * 2 }>().0.iter().enumerate() {
                if let Some(slot) = usize::try_from(start + n as i64)
                    .ok()
                    .and_then(|n| sum.get_mut(n))
                {
                    *slot += group.iter().sum::<f32>() / group.len() as f32;
                }
            }
            samples.clear();
            if start >= count as i64 {
                break;
            }
        }
    }
    let loudest = sum.iter().fold(0f32, |m, s| m.max(s.abs())).max(0.02);
    Ok(sum
        .iter()
        .map(|s| (s / loudest * 0.8 * 32767.) as i16)
        .collect())
}

const fn interest(event: SPEVENTENUM) -> u64 {
    1 << event.0 | 1 << 30 | 1 << 33
}

/// Every word that is said, with times that count from `from`. `progress` gets numbers from 0 to
/// 1 and returns whether to go on.
pub fn transcribe(
    file: &Path,
    sounds: &[u32],
    from: Time,
    length: Time,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Vec<Word>> {
    let samples = listen(file, sounds, from, length)?;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let bytes = std::slice::from_raw_parts(samples.as_ptr().cast::<u8>(), samples.len() * 2);
        let memory =
            SHCreateMemStream(Some(bytes)).ok_or(Error::Unsupported("speech recognition"))?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: HERTZ,
            nAvgBytesPerSec: HERTZ * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
        stream.SetBaseStream(&memory, &WAVE_FORMAT, &format)?;
        let (context, _grammar) = listener(&stream)?;
        let mut words = Vec::new();
        let mut done = 0f32;
        let mut quiet = 0;
        loop {
            context.WaitForNotifyEvent(400)?;
            let mut nothing = true;
            loop {
                let (mut event, mut count) = (SPEVENT::default(), 0);
                context.GetEvents(1, &mut event, &mut count)?;
                if count == 0 {
                    break;
                }
                nothing = false;
                let kind = event._bitfield & 0xffff;
                if kind == SPEI_END_SR_STREAM.0 {
                    return Ok(words);
                }
                if kind == SPEI_RECOGNITION.0 && event.lParam.0 != 0 {
                    let result = ISpRecoResult::from_raw(event.lParam.0 as *mut _);
                    done = done.max(event.ullAudioStreamOffset as f32 / bytes.len().max(1) as f32);
                    words.extend(spoken(&result)?);
                }
            }
            quiet = if nothing { quiet + 1 } else { 0 };
            // Half a minute without a sign of life, or the user has seen enough.
            if quiet > 75 || !progress(done.min(1.)) {
                return if quiet > 75 {
                    Ok(words)
                } else {
                    Err(Error::Unsupported("a cancelled transcript"))
                };
            }
        }
    }
}

unsafe fn spoken(result: &ISpRecoResult) -> Result<Vec<Word>> {
    unsafe {
        let mut times = SPRECORESULTTIMES::default();
        result.GetResultTimes(&mut times)?;
        let phrase = result.GetPhrase()?;
        let base = &(*phrase).Base;
        let count = base.Rule.ulCountOfElements as usize;
        let mut words = Vec::with_capacity(count);
        if !base.pElements.is_null() {
            for element in std::slice::from_raw_parts(base.pElements, count) {
                let start = (times.ullStart + u64::from(element.ulAudioTimeOffset)) as Time / 10;
                let text = element.pszDisplayText.to_string().unwrap_or_default();
                // Guesses about noise.
                if text.is_empty() || element.SREngineConfidence < 0.12 {
                    continue;
                }
                words.push(Word {
                    from: start,
                    to: start + Time::from(element.ulAudioSizeTime) / 10,
                    text,
                });
            }
        }
        CoTaskMemFree(Some(phrase.cast()));
        Ok(words)
    }
}

/// Words that belong on screen together: a few at a time, and never across a pause.
pub fn lines(words: &[Word], most: usize) -> Vec<Vec<Word>> {
    let mut lines: Vec<Vec<Word>> = Vec::new();
    for word in words {
        let fits = lines.last().is_some_and(|line| {
            let (first, last) = (&line[0], &line[line.len() - 1]);
            let ended = last.text.ends_with(['.', '?', '!']);
            line.len() < most
                && !ended
                && word.from - last.to < 600_000
                && word.to - first.from < 4 * SECOND
        });
        match lines.last_mut() {
            Some(line) if fits => line.push(word.clone()),
            _ => lines.push(vec![word.clone()]),
        }
    }
    lines
}

/// Reads the captions of a subtitle file: start, end and text of each.
pub fn read_subtitles(text: &str) -> Vec<(Time, Time, String)> {
    let time = |text: &str| -> Option<Time> {
        let (clock, part) = text
            .trim()
            .split_once([',', '.'])
            .unwrap_or((text.trim(), "0"));
        let seconds = clock
            .split(':')
            .try_fold(0, |sum, n| Some(sum * 60 + n.trim().parse::<Time>().ok()?))?;
        let digits: String = part
            .chars()
            .take_while(char::is_ascii_digit)
            .take(3)
            .collect();
        Some(seconds * SECOND + format!("{digits:0<3}").parse::<Time>().ok()? * 1000)
    };
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let blocks = text.split("\n\n").filter_map(|block| {
        let mut lines = block.lines().skip_while(|line| !line.contains("-->"));
        let (from, to) = lines.next()?.split_once("-->")?;
        let text = lines.collect::<Vec<_>>().join("\n");
        Some((time(from)?, time(to.trim().split(' ').next()?)?, text))
            .filter(|(from, to, text)| to > from && !text.is_empty())
    });
    blocks.collect()
}

/// Writes captions as a subtitle file.
pub fn write_subtitles(captions: &[(Time, Time, String)]) -> String {
    let time = |t: Time| {
        let ms = t / 1000;
        format!(
            "{:02}:{:02}:{:02},{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    };
    let blocks = captions.iter().enumerate().map(|(n, (from, to, text))| {
        format!("{}\n{} --> {}\n{text}\n", n + 1, time(*from), time(*to))
    });
    blocks.collect::<Vec<_>>().join("\n")
}

/// Has Windows read a text into a sound file, without playing it.
#[cfg(test)]
fn speak(text: &str, file: &Path) -> Result<()> {
    use windows::core::HSTRING;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: 48_000,
            nAvgBytesPerSec: 96_000,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        stream.BindToFile(
            &HSTRING::from(file),
            SPFM_CREATE_ALWAYS,
            Some(&WAVE_FORMAT),
            Some(&format),
            0,
        )?;
        let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)?;
        voice.SetOutput(&stream, true)?;
        voice.Speak(&HSTRING::from(text), 0, None)?;
        stream.Close()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_words_into_lines() {
        let word = |from: Time, text: &str| Word {
            from: from * 100_000,
            to: from * 100_000 + 80_000,
            text: text.into(),
        };
        let words = [
            word(0, "he"),
            word(1, "is"),
            word(2, "low."),
            word(3, "push"),
            word(4, "now"),
            word(20, "nice"),
            word(21, "one"),
            word(22, "man"),
            word(23, "wow"),
        ];
        let lines: Vec<String> = lines(&words, 3)
            .iter()
            .map(|l| {
                l.iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        assert_eq!(lines, ["he is low.", "push now", "nice one man", "wow"]);
    }

    #[test]
    fn reads_and_writes_subtitles() {
        let text = "\u{feff}1\r\n00:00:01,500 --> 00:00:03,000\r\nNice shot\r\nman\r\n\r\n2\r\n01:00:00.25 --> 01:00:01.000 align:left\r\nWow\r\n\r\nbroken\r\n";
        let found = read_subtitles(text);
        assert_eq!(
            found,
            [
                (1_500_000, 3_000_000, "Nice shot\nman".into()),
                (3_600_250_000, 3_601_000_000, "Wow".into())
            ]
        );
        assert_eq!(read_subtitles(&write_subtitles(&found)), found);
    }

    #[test]
    #[ignore = "needs a speech recognizer"]
    fn understands_speech() {
        let file = std::env::temp_dir().join(format!("speech-{}.wav", std::process::id()));
        speak(
            "Hello everyone. The bomb has been planted in the northern corner of the building.",
            &file,
        )
        .unwrap();
        let started = std::time::Instant::now();
        let words = transcribe(&file, &[0], 0, 8 * SECOND, |_| true).unwrap();
        std::fs::remove_file(&file).unwrap();
        let text = words
            .iter()
            .map(|w| w.text.to_lowercase())
            .collect::<Vec<_>>()
            .join(" ");
        println!("{text} ({:?})", started.elapsed());
        let known = ["planted", "northern", "corner", "building"]
            .iter()
            .filter(|w| text.contains(**w))
            .count();
        assert!(known >= 3);
        assert!(words.windows(2).all(|w| w[0].from <= w[1].from));
    }
}
