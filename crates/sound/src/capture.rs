//! Collects sound from one source.

use gpu::{Error, Result};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::{BLOB, CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{HSTRING, Interface, PCWSTR, Ref, implement};

/// Samples a second. Everything is kept in stereo with 16 bits.
pub const RATE: u32 = 48_000;

/// Windows keeps this much until it is collected, in 100 ns units. For single programs it keeps
/// only the last 30 ms, whatever is asked for.
const BUFFER: i64 = 10_000_000;

/// How often `Capture::read` has to be called to miss nothing.
pub const VISIT: Duration = Duration::from_millis(20);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// One program and everything it starts.
    Program(u32),
    /// Everything except for one program and what it started.
    AllBut(u32),
    /// Everything that is audible on the default device.
    All,
    /// A microphone by Windows' id, or the default one.
    Microphone(Option<String>),
}

/// The sound of one source, from the moment it was opened.
pub struct Capture {
    client: IAudioClient,
    reader: IAudioCaptureClient,
    /// When the last block ended, to notice what Windows left out.
    pub source: Source,
}

unsafe impl Send for Capture {}

fn format() -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 2,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * 4,
        nBlockAlign: 4,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}

impl Capture {
    pub fn open(source: Source) -> Result<Self> {
        let client = match &source {
            Source::Program(id) => of_program(*id, true)?,
            Source::AllBut(id) => of_program(*id, false)?,
            Source::All => of_device(eRender, None)?,
            Source::Microphone(id) => of_device(eCapture, id.as_deref())?,
        };
        let shared = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        let flags = match &source {
            Source::Microphone(_) => shared,
            _ => shared | AUDCLNT_STREAMFLAGS_LOOPBACK,
        };
        unsafe {
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, BUFFER, 0, &format(), None)?;
            let reader = client.GetService()?;
            client.Start()?;
            Ok(Self {
                client,
                reader,
                source,
            })
        }
    }

    /// Hands over everything since the last call: when each block started, in 100 ns units of the
    /// performance counter, and its samples. Silence comes as zeros.
    pub fn read(&mut self, mut take: impl FnMut(i64, &[i16])) -> Result<()> {
        static QUIET: [i16; 9600] = [0; 9600];
        unsafe {
            while self.reader.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags, mut time) = (std::ptr::null_mut(), 0, 0, 0);
                self.reader
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut time))?;
                let count = frames as usize * 2;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    take(time as i64, &QUIET[..count.min(QUIET.len())]);
                } else {
                    take(
                        time as i64,
                        std::slice::from_raw_parts(data.cast::<i16>(), count),
                    );
                }
                self.reader.ReleaseBuffer(frames)?;
            }
        }
        Ok(())
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

fn of_device(flow: EDataFlow, id: Option<&str>) -> Result<IAudioClient> {
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let known = id.and_then(|id| all.GetDevice(&HSTRING::from(id)).ok());
        let device = match known {
            Some(device) => device,
            None => all.GetDefaultAudioEndpoint(flow, eConsole)?,
        };
        Ok(device.Activate(CLSCTX_ALL, None)?)
    }
}

type Answer = Arc<(Mutex<bool>, Condvar)>;

/// Windows calls this once the client is ready.
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Ready(Answer);

impl IActivateAudioInterfaceCompletionHandler_Impl for Ready_Impl {
    fn ActivateCompleted(
        &self,
        _: Ref<IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        if let Ok(mut ready) = self.0.0.lock() {
            *ready = true;
        }
        self.0.1.notify_all();
        Ok(())
    }
}

fn of_program(id: u32, only: bool) -> Result<IAudioClient> {
    let mode = if only {
        PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
    } else {
        PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
    };
    let mut wanted = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: id,
                ProcessLoopbackMode: mode,
            },
        },
    };
    let blob = BLOB {
        cbSize: size_of_val(&wanted) as u32,
        pBlobData: (&raw mut wanted).cast(),
    };
    // It only points to `wanted`, so nothing may free it.
    let params = std::mem::ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                Anonymous: PROPVARIANT_0_0_0 { blob },
                ..Default::default()
            }),
        },
    });
    let answer = Answer::default();
    unsafe {
        let handler: IActivateAudioInterfaceCompletionHandler = Ready(answer.clone()).into();
        let running = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&raw const *params),
            &handler,
        )?;
        let ready = answer
            .0
            .lock()
            .map_err(|_| Error::Unsupported("sound of single programs"))?;
        let waited = answer
            .1
            .wait_timeout_while(ready, Duration::from_secs(3), |ready| !*ready);
        if waited.map_or(true, |(_, late)| late.timed_out()) {
            return Err(Error::Unsupported("sound of single programs"));
        }
        let (mut result, mut client) = (Default::default(), None);
        running.GetActivateResult(&mut result, &mut client)?;
        result.ok()?;
        Ok(client
            .ok_or(Error::Unsupported("sound of single programs"))?
            .cast()?)
    }
}

/// Reads a text that Windows allocated, and frees it.
pub(crate) unsafe fn taken(text: windows::core::PWSTR) -> String {
    unsafe {
        let copy = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(PCWSTR(text.0).0.cast()));
        copy
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    /// Only counts what comes, and keeps nothing of it.
    #[test]
    #[ignore = "needs a sound device"]
    fn hears_everything_but_one_program() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut capture = Capture::open(Source::AllBut(std::process::id())).unwrap();
        let mut count = 0;
        for _ in 0..50 {
            std::thread::sleep(VISIT);
            capture
                .read(|_, samples| count += samples.len() / 2)
                .unwrap();
        }
        assert!(count > 40_000, "{count}");
    }

    /// Opens this program's own sound, which is silent, so nothing of the user is recorded.
    #[test]
    #[ignore = "needs a sound device"]
    fn follows_one_program() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut capture = Capture::open(Source::Program(std::process::id())).unwrap();
        let mut loudest = 0;
        let mut count = 0;
        let (mut next, mut gaps) = (0i64, 0);
        for _ in 0..50 {
            std::thread::sleep(VISIT);
            let mut frames = 0;
            capture
                .read(|time, samples| {
                    gaps += u32::from(next != 0 && (time - next).abs() > 20_000);
                    next = time + samples.len() as i64 / 2 * 10_000_000 / i64::from(RATE);
                    frames += samples.len() / 2;
                    loudest = samples.iter().fold(loudest, |m, s| m.max(s.unsigned_abs()));
                })
                .unwrap();
            count += frames;
        }
        println!("{count} frames, {gaps} gaps, loudest {loudest}");
        assert!(count > 40_000);
        assert!(loudest <= 1, "this program is silent");
        assert_eq!(gaps, 0, "nothing is lost between visits");
    }
}
