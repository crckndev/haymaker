//! Compares what was said with the few phrases that mean something.

use crate::{Command, HERTZ, PHRASES};
use gpu::{Error, Result};
use serde::{Deserialize, Serialize};
use windows::Win32::Media::Audio::{WAVE_FORMAT_PCM, WAVEFORMATEX};
use windows::Win32::Media::Speech::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{GUID, HSTRING, Interface};

const WAVE_FORMAT: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);
/// Quiet before and after, so that the recognizer notices where speech begins and ends.
const BEFORE: usize = HERTZ as usize * 3 / 10;
const AFTER: usize = HERTZ as usize * 6 / 10;

/// What the recognizer makes of something that was said.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Heard {
    pub text: String,
    /// From 0 to 1: how well all of it fits, and how well the name does.
    pub sure: f32,
    pub name: f32,
    pub command: Option<Command>,
    /// How far into the sound the first word begins, in milliseconds.
    pub begins_ms: u32,
}

impl Heard {
    /// Whether to do it. `strict` goes from 0 to 1.
    pub fn counts(&self, strict: f32) -> bool {
        let least = 0.25 + strict * 0.6;
        self.command.is_some() && self.sure >= least && self.name >= least * 0.8
    }
}

/// Whether this PC has a recognizer.
pub fn is_there() -> bool {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        create().is_ok()
    }
}

unsafe fn create() -> Result<ISpRecognizer> {
    Ok(unsafe { CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_ALL)? })
}

const fn interest(event: SPEVENTENUM) -> u64 {
    1 << event.0 | 1 << 30 | 1 << 33
}

/// Knows one name and all phrases. Stays on the thread that made it.
pub struct Recognizer {
    recognizer: ISpRecognizer,
    context: ISpRecoContext,
    _grammar: ISpRecoGrammar,
    words: usize,
}

impl Recognizer {
    pub fn new(name: &str) -> Result<Self> {
        const FAILED: Error = Error::Unsupported("speech recognition on this PC");
        let name = clean(name);
        if name.is_empty() {
            return Err(FAILED);
        }
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let recognizer = create()?;
            let context = recognizer.CreateRecoContext()?;
            context.SetNotifyWin32Event()?;
            let wanted = interest(SPEI_RECOGNITION)
                | interest(SPEI_FALSE_RECOGNITION)
                | interest(SPEI_END_SR_STREAM);
            context.SetInterest(wanted, wanted)?;
            let grammar = context.CreateGrammar(1)?;
            let builder: ISpGrammarBuilder = grammar.cast()?;
            let mut start = SPSTATEHANDLE::default();
            let attributes = (SPRAF_TopLevel.0 | SPRAF_Active.0) as u32;
            builder.GetRule(
                windows::core::w!("command"),
                1,
                attributes,
                true,
                &mut start,
            )?;
            for (phrase, _) in PHRASES {
                let text = HSTRING::from(format!("{name} {phrase}"));
                builder.AddWordTransition(
                    start,
                    SPSTATEHANDLE::default(),
                    &text,
                    windows::core::w!(" "),
                    SPWT_LEXICAL,
                    1.,
                    std::ptr::null(),
                )?;
            }
            builder.Commit(0)?;
            grammar.SetGrammarState(SPGS_ENABLED)?;
            grammar.SetRuleIdState(1, SPRS_ACTIVE)?;
            Ok(Self {
                recognizer,
                context,
                _grammar: grammar,
                words: name.split(' ').count(),
            })
        }
    }

    /// Listens to something that was said, in 16 000 samples a second.
    pub fn listen(&self, samples: &[i16]) -> Result<Option<Heard>> {
        let mut all = vec![0i16; BEFORE];
        all.extend_from_slice(samples);
        all.resize(all.len() + AFTER, 0);
        // Complete silence looks like a broken microphone.
        for (n, sample) in all.iter_mut().enumerate() {
            *sample = sample.saturating_add(((n * 7919 % 13) as i16) - 6);
        }
        unsafe {
            let bytes = std::slice::from_raw_parts(all.as_ptr().cast::<u8>(), all.len() * 2);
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
            self.recognizer.SetInput(&stream, true)?;
            self.recognizer.SetRecoState(SPRST_ACTIVE)?;
            let mut best: Option<Heard> = None;
            for _ in 0..40 {
                let _ = self.context.WaitForNotifyEvent(100);
                loop {
                    let (mut event, mut count) = (SPEVENT::default(), 0);
                    self.context.GetEvents(1, &mut event, &mut count)?;
                    if count == 0 {
                        break;
                    }
                    let kind = event._bitfield & 0xffff;
                    if kind == SPEI_END_SR_STREAM.0 {
                        self.recognizer.SetRecoState(SPRST_INACTIVE)?;
                        return Ok(best);
                    }
                    let said = kind == SPEI_RECOGNITION.0 || kind == SPEI_FALSE_RECOGNITION.0;
                    if said && event.lParam.0 != 0 {
                        let result = ISpRecoResult::from_raw(event.lParam.0 as *mut _);
                        let heard = self.read(&result)?;
                        if best.as_ref().is_none_or(|b| heard.sure > b.sure) {
                            best = Some(heard);
                        }
                    }
                }
            }
            self.recognizer.SetRecoState(SPRST_INACTIVE)?;
            Ok(best)
        }
    }

    unsafe fn read(&self, result: &ISpRecoResult) -> Result<Heard> {
        unsafe {
            let mut times = SPRECORESULTTIMES::default();
            result.GetResultTimes(&mut times)?;
            let phrase = result.GetPhrase()?;
            let base = &(*phrase).Base;
            let count = base.Rule.ulCountOfElements as usize;
            let (mut texts, mut sums) = (Vec::new(), Vec::new());
            let mut first = 0;
            if !base.pElements.is_null() {
                for element in std::slice::from_raw_parts(base.pElements, count) {
                    if texts.is_empty() {
                        first = (times.ullStart + u64::from(element.ulAudioTimeOffset)) / 10_000;
                    }
                    texts.push(element.pszLexicalForm.to_string().unwrap_or_default());
                    sums.push(element.SREngineConfidence.clamp(0., 1.));
                }
            }
            CoTaskMemFree(Some(phrase.cast()));
            let mean = |all: &[f32]| all.iter().sum::<f32>() / all.len().max(1) as f32;
            let name = mean(&sums[..self.words.min(sums.len())]);
            let rest = texts
                .get(self.words..)
                .map(|words| words.join(" ").to_lowercase())
                .unwrap_or_default();
            let command = PHRASES.iter().find(|p| p.0 == rest).map(|p| p.1);
            Ok(Heard {
                text: texts.join(" "),
                sure: mean(&sums),
                name,
                command,
                begins_ms: (first as u32).saturating_sub(BEFORE as u32 * 1000 / HERTZ),
            })
        }
    }
}

/// Only letters and single spaces, which is what can be said.
fn clean(name: &str) -> String {
    let letters: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '\'' {
                c
            } else {
                ' '
            }
        })
        .collect();
    letters.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Has Windows read a text into memory, without playing it. `voice` is a number, and `speed`
    /// goes from -10 to 10.
    pub fn speak(text: &str, voice: u32, speed: i32, pitch: i32) -> Option<Vec<i16>> {
        use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let memory = CreateStreamOnHGlobal(Default::default(), true).ok()?;
            let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL).ok()?;
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 1,
                nSamplesPerSec: HERTZ,
                nAvgBytesPerSec: HERTZ * 2,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            stream.SetBaseStream(&memory, &WAVE_FORMAT, &format).ok()?;
            let speaker: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL).ok()?;
            let category: ISpObjectTokenCategory =
                CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL).ok()?;
            category.SetId(SPCAT_VOICES, false).ok()?;
            let all = category.EnumTokens(None, None).ok()?;
            let mut count = 0;
            all.GetCount(&mut count).ok()?;
            if voice >= count {
                return None;
            }
            speaker.SetVoice(&all.Item(voice).ok()?).ok()?;
            speaker.SetRate(speed).ok()?;
            speaker.SetOutput(&stream, true).ok()?;
            let text = HSTRING::from(format!("<pitch absmiddle=\"{pitch}\"/>{text}"));
            speaker.Speak(&text, SPF_IS_XML.0 as u32, None).ok()?;
            let mut size = STATSTG::default();
            memory.Stat(&mut size, STATFLAG_NONAME).ok()?;
            memory.Seek(0, STREAM_SEEK_SET, None).ok()?;
            let mut samples = vec![0i16; size.cbSize as usize / 2];
            let mut read = 0;
            let bytes = samples.len() as u32 * 2;
            memory
                .Read(samples.as_mut_ptr().cast(), bytes, Some(&mut read))
                .ok()
                .ok()?;
            Some(samples)
        }
    }

    #[test]
    fn names_are_words() {
        assert_eq!(clean("  Keep-Sake! 2 "), "Keep Sake 2");
        assert!(Recognizer::new(" - ").is_err());
    }

    /// The whole way, from endless sound to a command and its time.
    #[test]
    #[ignore = "needs a speech recognizer"]
    fn hears_a_command_in_running_sound() {
        let recognizer = Recognizer::new("Killfeed").unwrap();
        let said = speak("Killfeed, clip that!", 0, 0, 0).unwrap();
        // Two seconds of quiet noise, the command, and quiet again, the way a microphone gives it.
        let mut sound: Vec<i16> = Vec::new();
        let mut put = |sample: i16| {
            let noisy = sample.saturating_add((sound.len() as i32 * 7919 % 41 - 20) as i16);
            sound.extend([noisy; 6]);
        };
        (0..HERTZ * 2).for_each(|_| put(0));
        said.iter().for_each(|s| put(*s));
        (0..HERTZ * 2).for_each(|_| put(0));
        let mut cutter = crate::Cutter::default();
        let mut found = Vec::new();
        for (n, piece) in sound.chunks(960).enumerate() {
            let time = n as i64 * 100_000;
            cutter.hear(time, piece, |u| {
                let heard = recognizer.listen(&u.samples).unwrap().unwrap();
                found.push((heard.command, u.time / 10_000 + i64::from(heard.begins_ms)));
            });
        }
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, Some(Command::Clip(None)));
        // The voice begins a moment after its sound does.
        assert!((1950..2250).contains(&found[0].1), "{} ms", found[0].1);
    }

    /// Compares names. `NAMES` has them, separated by commas.
    #[test]
    #[ignore = "needs a speech recognizer"]
    fn compares_names() {
        let names = std::env::var("NAMES").unwrap();
        // What is said around the command counts as noise. Game sounds leak into microphones.
        let mut seed = 1u32;
        let mut noise = move |level: f32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((seed >> 16) as f32 / 32768. - 1.) * level
        };
        let chatter = [
            "he is one shot behind the box",
            "did you clip that",
            "nice clip man that was insane",
            "clip that somebody clip that",
            "push long I will flash for you",
            "they have the bomb rotate now",
            "wait what how did he see me",
            "one more left he is saving that gun",
        ];
        for name in names.split(',') {
            let recognizer = Recognizer::new(name).unwrap();
            let mut right: Vec<f32> = Vec::new();
            let mut wrong: Vec<f32> = Vec::new();
            let begun = std::time::Instant::now();
            for voice in 0..4 {
                for (speed, pitch, level) in [
                    (0, 0, 60.),
                    (3, 4, 200.),
                    (4, 6, 500.),
                    (-1, -6, 200.),
                    (2, 0, 1000.),
                ] {
                    let mut said = |text: &str| {
                        let mut samples = speak(text, voice, speed, pitch)?;
                        for s in &mut samples {
                            *s = (f32::from(*s) * 0.5 + noise(level)) as i16;
                        }
                        Some(recognizer.listen(&samples).unwrap())
                    };
                    let Some(heard) = said(&format!("{name}, clip that!")) else {
                        break;
                    };
                    let fits = heard.filter(|h| h.command == Some(Command::Clip(None)));
                    right.push(fits.map_or(0., |h| h.sure.min(h.name / 0.8)));
                    for text in chatter {
                        let heard = said(text).flatten().filter(|h| h.command.is_some());
                        wrong.push(heard.map_or(0., |h| h.sure.min(h.name / 0.8)));
                    }
                }
            }
            right.sort_by(f32::total_cmp);
            wrong.sort_by(|a, b| b.total_cmp(a));
            let over = |least: f32| {
                let hit = right.iter().filter(|r| **r >= least).count() * 100 / right.len();
                let miss = wrong.iter().filter(|w| **w >= least).count();
                format!("{least:.2}: {hit:>3}% heard, {miss} false")
            };
            println!(
                "{name:<11} {} | {} | {} | weakest right {:.2} {:.2}, strongest wrong {:.2}, {:.0?}",
                over(0.35),
                over(0.45),
                over(0.55),
                right[0],
                right[1],
                wrong[0],
                begun.elapsed()
            );
        }
    }
}
