//! A named pipe with any number of windows at the other end.

use gpu::{Error, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::JoinHandle;
use windows::Win32::Foundation::*;
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::*;
use windows::Win32::System::Threading::*;
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// Longer lines than this are not ours.
const LONGEST: usize = 1 << 20;
/// Threads here do almost nothing, so they need little room.
const STACK: usize = 96 * 1024;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Handle(HANDLE);

unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn event() -> Result<Handle> {
    Ok(Handle(unsafe { CreateEventW(None, false, false, None)? }))
}

/// The user's id in the form that access rules use.
fn user() -> Result<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let token = Handle(token);
        let mut data = [0u64; 32];
        let mut length = 0;
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(data.as_mut_ptr().cast()),
            size_of_val(&data) as u32,
            &mut length,
        )?;
        let mut text = PWSTR::null();
        ConvertSidToStringSidW((*data.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text)?;
        let copy = text.to_string().unwrap_or_default();
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(copy)
    }
}

fn path(name: &str) -> Result<HSTRING> {
    // Two users of one PC each have a recorder of their own.
    let hash = user()?.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    Ok(HSTRING::from(format!("\\\\.\\pipe\\{name}-{hash:016x}")))
}

/// Lines that wait to be written to one other end.
struct Outbox {
    lines: Mutex<VecDeque<Vec<u8>>>,
    wake: Handle,
    closed: AtomicBool,
}

impl Outbox {
    fn new() -> Result<Self> {
        Ok(Self {
            lines: Mutex::default(),
            wake: event()?,
            closed: AtomicBool::new(false),
        })
    }

    fn send(&self, message: &impl Serialize) {
        if let Ok(mut line) = serde_json::to_vec(message) {
            line.push(b'\n');
            let mut lines = lock(&self.lines);
            // Someone who never reads must not fill the memory.
            if lines.len() < 200 {
                lines.push_back(line);
            }
        }
        let _ = unsafe { SetEvent(self.wake.0) };
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        let _ = unsafe { SetEvent(self.wake.0) };
    }
}

/// Reads and writes lines until one side is gone.
fn talk<T: DeserializeOwned>(
    pipe: &Handle,
    outbox: &Outbox,
    heard: &mut dyn FnMut(T),
) -> Result<()> {
    unsafe {
        let (arrived, sent) = (event()?, event()?);
        let mut reading = OVERLAPPED {
            hEvent: arrived.0,
            ..Default::default()
        };
        let mut writing = OVERLAPPED {
            hEvent: sent.0,
            ..Default::default()
        };
        let mut buffer = [0u8; 4096];
        let mut line: Vec<u8> = Vec::new();
        let mut current: Option<Vec<u8>> = None;
        let pending = |result: windows::core::Result<()>| match result {
            Err(e) if e.code() != ERROR_IO_PENDING.to_hresult() => Err(e),
            _ => Ok(()),
        };
        pending(ReadFile(
            pipe.0,
            Some(&mut buffer),
            None,
            Some(&mut reading),
        ))?;
        let result = loop {
            if current.is_none() {
                current = lock(&outbox.lines).pop_front();
                if let Some(next) = &current
                    && let Err(e) = pending(WriteFile(pipe.0, Some(next), None, Some(&mut writing)))
                {
                    break Err(e);
                }
            }
            if outbox.closed.load(Ordering::Relaxed) && current.is_none() {
                break Ok(());
            }
            let events = [arrived.0, outbox.wake.0, sent.0];
            let which = WaitForMultipleObjects(&events, false, INFINITE).0;
            let mut count = 0;
            if which == 0 {
                if let Err(e) = GetOverlappedResult(pipe.0, &reading, &mut count, false) {
                    break Err(e);
                }
                for &byte in &buffer[..count as usize] {
                    if byte == b'\n' {
                        if let Ok(message) = serde_json::from_slice(&line) {
                            heard(message);
                        }
                        line.clear();
                    } else if line.len() < LONGEST {
                        line.push(byte);
                    }
                }
                if let Err(e) = pending(ReadFile(
                    pipe.0,
                    Some(&mut buffer),
                    None,
                    Some(&mut reading),
                )) {
                    break Err(e);
                }
            } else if which == 2 {
                if let Err(e) = GetOverlappedResult(pipe.0, &writing, &mut count, false) {
                    break Err(e);
                }
                current = None;
            }
        };
        // Windows may still write into the buffers until this is through.
        let _ = CancelIoEx(pipe.0, None);
        let mut count = 0;
        let _ = GetOverlappedResult(pipe.0, &reading, &mut count, true);
        if current.is_some() {
            let _ = GetOverlappedResult(pipe.0, &writing, &mut count, true);
        }
        Ok(result?)
    }
}

/// The recorder's end.
pub struct Server {
    clients: Arc<Mutex<Vec<Weak<Outbox>>>>,
}

impl Server {
    /// Listens from now on. `heard` gets every message, on threads of its own. Fails if another
    /// recorder of this user is running.
    pub fn start<T: DeserializeOwned>(
        name: &str,
        heard: impl Fn(T) + Send + Sync + 'static,
    ) -> Result<Self> {
        let path = path(name)?;
        let clients: Arc<Mutex<Vec<Weak<Outbox>>>> = Arc::default();
        let first = open_end(&path, true)?;
        let known = clients.clone();
        let heard = Arc::new(heard);
        std::thread::Builder::new()
            .stack_size(STACK)
            .spawn(move || {
                let mut end = Some(first);
                loop {
                    let Some(pipe) = end.take().or_else(|| open_end(&path, false).ok()) else {
                        std::thread::sleep(std::time::Duration::from_secs(1));
                        continue;
                    };
                    if wait_for_client(&pipe).is_err() {
                        continue;
                    }
                    let Ok(outbox) = Outbox::new().map(Arc::new) else {
                        continue;
                    };
                    lock(&known).push(Arc::downgrade(&outbox));
                    let heard = heard.clone();
                    let _ = std::thread::Builder::new()
                        .stack_size(STACK)
                        .spawn(move || {
                            let _ = talk(&pipe, &outbox, &mut |message| heard(message));
                        });
                }
            })
            .map_err(|_| Error::Unsupported("another thread"))?;
        Ok(Self { clients })
    }

    /// Tells everyone who listens.
    pub fn send(&self, message: &impl Serialize) {
        lock(&self.clients).retain(|client| client.upgrade().map(|c| c.send(message)).is_some());
    }

    pub fn has_clients(&self) -> bool {
        lock(&self.clients)
            .iter()
            .any(|client| client.strong_count() > 0)
    }
}

fn open_end(path: &HSTRING, first: bool) -> Result<Handle> {
    unsafe {
        let user = user()?;
        // Only this user, also when one of the two programs runs as administrator.
        let rules = HSTRING::from(format!("D:P(A;;GA;;;{user})S:(ML;;NW;;;ME)"));
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &rules,
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )?;
        let access = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        let mut mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
        if first {
            mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        let kind = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS;
        let pipe = CreateNamedPipeW(
            path,
            mode,
            kind,
            PIPE_UNLIMITED_INSTANCES,
            8192,
            8192,
            0,
            Some(&access),
        );
        let problem = windows::core::Error::from_thread();
        LocalFree(Some(HLOCAL(descriptor.0)));
        if pipe.is_invalid() {
            Err(problem.into())
        } else {
            Ok(Handle(pipe))
        }
    }
}

fn wait_for_client(pipe: &Handle) -> Result<()> {
    unsafe {
        let ready = event()?;
        let mut waiting = OVERLAPPED {
            hEvent: ready.0,
            ..Default::default()
        };
        match ConnectNamedPipe(pipe.0, Some(&mut waiting)) {
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                let mut count = 0;
                GetOverlappedResult(pipe.0, &waiting, &mut count, true)?;
            }
            Err(e) if e.code() != ERROR_PIPE_CONNECTED.to_hresult() => return Err(e.into()),
            _ => {}
        }
        Ok(())
    }
}

/// The window's end.
pub struct Client {
    outbox: Arc<Outbox>,
    thread: Option<JoinHandle<()>>,
}

impl Client {
    /// Fails when no recorder is running. `heard` gets every message on a thread of its own, and
    /// `None` once the recorder is gone.
    pub fn connect<T: DeserializeOwned>(
        name: &str,
        mut heard: impl FnMut(Option<T>) + Send + 'static,
    ) -> Result<Self> {
        let path = path(name)?;
        let access = GENERIC_READ.0 | GENERIC_WRITE.0;
        let pipe = unsafe {
            if !WaitNamedPipeW(&path, 50).as_bool() {
                return Err(windows::core::Error::from_thread().into());
            }
            // The recorder may not act in the name of this program.
            let how = FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION;
            Handle(CreateFileW(
                PCWSTR(path.as_ptr()),
                access,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                how,
                None,
            )?)
        };
        let outbox = Arc::new(Outbox::new()?);
        let own = outbox.clone();
        let thread = std::thread::Builder::new()
            .stack_size(STACK)
            .spawn(move || {
                let _ = talk(&pipe, &own, &mut |message| heard(Some(message)));
                heard(None);
            })
            .map_err(|_| Error::Unsupported("another thread"))?;
        Ok(Self {
            outbox,
            thread: Some(thread),
        })
    }

    /// Waits until everything is sent, for programs that end right after.
    pub fn finish(mut self) {
        self.outbox.close();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    pub fn send(&self, message: &impl Serialize) {
        self.outbox.send(message);
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.outbox.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClipInfo, Event, Request, State, Status};
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn talks_in_both_directions() {
        let name = format!("link-test-{}", std::process::id());
        let wait = Duration::from_secs(5);
        assert!(
            Client::connect::<Event>(&name, |_| ()).is_err(),
            "nobody is there yet"
        );
        let (asked, requests) = channel();
        let server =
            Server::start(&name, move |request: Request| asked.send(request).unwrap()).unwrap();
        assert!(
            Server::start(&name, |_: Request| ()).is_err(),
            "there is only one recorder"
        );
        let (told, events) = channel();
        let client =
            Client::connect(&name, move |event: Option<Event>| told.send(event).unwrap()).unwrap();
        client.send(&Request::Hello);
        client.send(&Request::SaveClip { seconds: 45 });
        assert_eq!(requests.recv_timeout(wait).unwrap(), Request::Hello);
        assert_eq!(
            requests.recv_timeout(wait).unwrap(),
            Request::SaveClip { seconds: 45 }
        );
        let status = Status {
            state: State::Replay,
            game: Some("Spiel \u{1f3ae}".into()),
            ..Default::default()
        };
        // Larger than one piece of the pipe.
        let clip = ClipInfo {
            title: "Ace".repeat(9000),
            ..Default::default()
        };
        server.send(&Event::Status(status.clone()));
        server.send(&Event::Saved(Box::new(clip.clone())));
        assert_eq!(
            events.recv_timeout(wait).unwrap(),
            Some(Event::Status(status))
        );
        assert_eq!(
            events.recv_timeout(wait).unwrap(),
            Some(Event::Saved(Box::new(clip)))
        );
        assert!(server.has_clients());
        drop(client);
        assert_eq!(events.recv_timeout(wait).unwrap(), None);
        std::thread::sleep(Duration::from_millis(100));
        server.send(&Event::Marked);
        assert!(!server.has_clients());
        // The next window finds the recorder again.
        let (told, events) = channel();
        let _client =
            Client::connect(&name, move |event: Option<Event>| drop(told.send(event))).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        server.send(&Event::Marked);
        assert_eq!(events.recv_timeout(wait).unwrap(), Some(Event::Marked));
    }
}
