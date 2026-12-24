//! `--suspend`: a host thread suspended inside a request must not block the audio engine.
//!
//! `ADVANCE` and `ATTACH` signal an event while they hold rundown protection on it, and
//! whoever lets that event go waits until nobody holds the protection. A suspended thread
//! stops in the kernel as soon as normal kernel APCs may run there: if that is inside the
//! request, with the protection held, the wait lasts as long as the suspension.
//!
//! Each part runs the request in a loop in a process of its own (so that the suspended thread
//! shares no lock with this one), suspends that process's main thread at a random moment, and
//! looks at what should not depend on it:
//!
//! - `advance`: `ADVANCE` completes one packet per request while a shared-mode client records;
//!   with the thread suspended, the client stops, and the audio engine must close the
//!   driver's stream, which unregisters the engine's notification event;
//! - `attach`: `ATTACH` in one thread, `DETACH` in another; with the first suspended, an
//!   `ATTACH` from this process must still be answered (refused as busy, or accepted): it takes
//!   the lock that the creation of a stream takes too.
//!
//! The suspended threads send their requests on overlapped handles. On a synchronous one the I/O
//! manager runs one request at a time, which would hold a `DETACH` back before the driver sees
//! it, and may itself keep the thread from being suspended there: a pass would say nothing.
//!
//! A part that finds a block resumes the thread and checks that the block ends with it: that is
//! what ties one to the other. The windows are a few instructions long, so a part tries again
//! until its time is up; finding nothing is not a proof that there is nothing.

use std::{
    process::ExitCode,
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use hostmic_abi::{
    AdvanceReply, AdvanceRequest, AttachReply, Format, IOCTL_ADVANCE, IOCTL_ATTACH, IOCTL_DETACH,
    IOCTL_GET_STREAM, State, StreamState,
};
use windows::Win32::{
    Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
    Foundation::{ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, WAIT_OBJECT_0},
    Media::Audio::{
        AUDCLNT_SHAREMODE_SHARED, DEVICE_STATE_ACTIVE, IAudioClient, IMMDevice,
        IMMDeviceEnumerator, MMDeviceEnumerator, eCapture,
    },
    System::{
        Com::{
            CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
            CoUninitialize, STGM_READ, StructuredStorage::PropVariantToBSTR,
        },
        IO::{DeviceIoControl, GetOverlappedResult, OVERLAPPED},
        Threading::{ResumeThread, SuspendThread, WaitForSingleObject},
    },
};

use super::{
    Findings, Handle, Rng, attach, attach_request, control, interface_path, new_event, new_job,
    open, program, read_stats, start_process,
};

/// How long something that does not depend on the suspended thread may take before it counts
/// as blocked. The `advance` part raises it to five times what an undisturbed close takes.
const LIMIT: Duration = Duration::from_secs(10);

/// How long the endpoint, the stream or a host may take to come up.
const SETUP: Duration = Duration::from_secs(30);

/// From `SuspendThread`, which does not wait for the thread to stop, to the check.
const SUSPENDED: Duration = Duration::from_millis(5);

/// Runs both parts, each for up to `seconds`.
pub fn run(seconds: u64, rng: &mut Rng, findings: &mut Findings) -> Result<(), String> {
    let path = interface_path()?;
    let job = new_job()?;
    let duration = Duration::from_secs(seconds);
    // The part without audio first: it needs nothing but the driver.
    attach_part(&path, duration, rng, findings)?;
    advance_part(&path, duration, rng, findings)?;
    // Kills whatever process is left.
    drop(job);
    Ok(())
}

/// A process of this program whose main thread gets suspended.
struct Target {
    process: Handle,
    thread: Handle,
}

impl Target {
    fn start(option: &str) -> Result<Self, String> {
        let (process, thread) = start_process(&format!("\"{}\" {option}", program()), false)?;
        Ok(Self { process, thread })
    }

    fn suspend(&self) -> Result<(), String> {
        // SAFETY: the thread's handle, from CreateProcessW, with every access.
        if unsafe { SuspendThread(self.thread.0) } == u32::MAX {
            return Err("SuspendThread failed: the host process ended".to_owned());
        }
        thread::sleep(SUSPENDED);
        Ok(())
    }

    fn resume(&self) {
        // SAFETY: as in `suspend`.
        unsafe { ResumeThread(self.thread.0) };
    }

    fn check_alive(&self) -> Result<(), String> {
        // SAFETY: a process handle this program owns.
        if unsafe { WaitForSingleObject(self.process.0, 0) } == WAIT_OBJECT_0 {
            return Err("the host process ended on its own".to_owned());
        }
        Ok(())
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        // Ends the process even while its thread is suspended.
        super::kill(&self.process);
    }
}

/// `attach`: an `ATTACH` from here is answered while the other process's thread is suspended.
fn attach_part(
    path: &str,
    duration: Duration,
    rng: &mut Rng,
    findings: &mut Findings,
) -> Result<(), String> {
    let target = Target::start("--suspend-attacher")?;
    let end = Instant::now() + duration;
    let mut rounds = 0u32;
    let mut accepted = 0u32;
    while Instant::now() < end {
        thread::sleep(Duration::from_micros(rng.below(2_000)));
        target.check_alive()?;
        target.suspend()?;
        rounds += 1;
        let probe = probe_attach(path)?;
        if let Ok(attached) = probe.recv_timeout(LIMIT) {
            accepted += u32::from(attached);
            target.resume();
            continue;
        }
        target.resume();
        let resumed = Instant::now();
        let freed = probe.recv_timeout(LIMIT).is_ok();
        findings.note(&format!(
            "suspend attach: round {rounds}: an ATTACH was still blocked {} s after the host's thread was suspended; {}",
            LIMIT.as_secs(),
            after_resume(freed, resumed)
        ));
        return Ok(());
    }
    if accepted == 0 {
        // Refused as busy every time is possible only if the loop never detached.
        findings.note("suspend attach: no ATTACH was accepted between two of the loop's");
    }
    println!(
        "suspend    attach: {rounds} suspensions, never blocked ({accepted} ATTACHes accepted meanwhile)"
    );
    Ok(())
}

/// Sends one `ATTACH` (and `DETACH` if it is accepted) from a thread of its own, which may
/// block; the receiver gets whether it was accepted.
fn probe_attach(path: &str) -> Result<Receiver<bool>, String> {
    let device = open(path, GENERIC_READ.0 | GENERIC_WRITE.0, false)
        .map_err(|e| format!("open for the probe: {e}"))?;
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let attached = attach(&device);
        if attached.is_ok() {
            let _ = control(&device, IOCTL_DETACH, &[], &mut []);
        }
        // Closed before the answer: closing detaches, hence takes the same lock.
        drop(device);
        let _ = sender.send(attached.is_ok());
    });
    Ok(receiver)
}

/// `advance`: the audio engine closes the stream while the host's thread is suspended.
fn advance_part(
    path: &str,
    duration: Duration,
    rng: &mut Rng,
    findings: &mut Findings,
) -> Result<(), String> {
    let device =
        open(path, GENERIC_READ.0, false).map_err(|e| format!("open for the state: {e}"))?;
    let target = Target::start("--suspend-advancer")?;

    // Undisturbed first: how long a close takes here.
    let client = start_recording(&device)?;
    client.stop();
    let undisturbed = wait_closed(&device, SETUP)
        .ok_or("the stream did not close even with the host's thread running")?;
    client.finish();
    let limit = LIMIT.max(undisturbed * 5);

    let end = Instant::now() + duration;
    let mut rounds = 0u32;
    // The slowest close with the thread suspended. A suspended host also stops advancing, which
    // alone could slow the audio engine down: the rounds that pass show that it does not.
    let mut slowest = Duration::ZERO;
    while Instant::now() < end {
        target.check_alive()?;
        let client = start_recording(&device)?;
        thread::sleep(Duration::from_micros(rng.below(20_000)));
        target.suspend()?;
        rounds += 1;
        client.stop();
        if let Some(closed) = wait_closed(&device, limit) {
            slowest = slowest.max(closed);
            target.resume();
            client.finish();
            continue;
        }
        target.resume();
        let resumed = Instant::now();
        let freed = wait_closed(&device, limit).is_some();
        let outcome = after_resume(freed, resumed);
        let before = if rounds == 1 {
            "no earlier suspension to compare with: run again, as a host that merely stops advancing could explain this".to_owned()
        } else {
            format!(
                "the {} suspension(s) before it closed within {} ms",
                rounds - 1,
                slowest.as_millis()
            )
        };
        findings.note(&format!(
            "suspend advance: round {rounds}: the audio engine had not closed the stream {} s after the host's thread was suspended ({} ms undisturbed); {outcome}; {before}",
            limit.as_secs(),
            undisturbed.as_millis(),
        ));
        if freed {
            client.finish();
        }
        return Ok(());
    }
    println!(
        "suspend    advance: {rounds} suspensions, the stream always closed (slowest {} ms, {} ms undisturbed)",
        slowest.as_millis(),
        undisturbed.as_millis()
    );
    Ok(())
}

/// What followed the thread's resumption, for a finding.
fn after_resume(freed: bool, resumed: Instant) -> String {
    if freed {
        format!(
            "unblocked {} ms after it was resumed",
            resumed.elapsed().as_millis()
        )
    } else {
        "still blocked after it was resumed: the suspension is not the cause, or not the only one"
            .to_owned()
    }
}

/// `GET_STREAM`.
fn read_stream(device: &Handle) -> Option<StreamState> {
    let mut out = [0u8; StreamState::SIZE];
    control(device, IOCTL_GET_STREAM, &[], &mut out).ok()?;
    Some(StreamState::from_bytes(&out))
}

/// Waits up to `limit` for the driver to have no stream (its format is then all zeroes: the
/// last thing the stream's release does); how long it took.
fn wait_closed(device: &Handle, limit: Duration) -> Option<Duration> {
    let start = Instant::now();
    loop {
        if read_stream(device).is_some_and(|stream| stream.format == Format::default()) {
            return Some(start.elapsed());
        }
        if start.elapsed() >= limit {
            return None;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// A shared-mode client recording from the endpoint, in a thread of its own: its calls may
/// block with the audio engine.
struct Recording {
    stop: Sender<()>,
    thread: JoinHandle<()>,
}

impl Recording {
    /// Tells the client to stop and go, without waiting for it.
    fn stop(&self) {
        let _ = self.stop.send(());
    }

    /// Waits for the client's thread, once the stream is closed.
    fn finish(self) {
        let _ = self.thread.join();
    }
}

/// Starts recording, and returns once the host's `ADVANCE`s complete packets: only those
/// signal the audio engine's event.
fn start_recording(device: &Handle) -> Result<Recording, String> {
    let (stop, stopped) = mpsc::channel();
    let (sender, started) = mpsc::channel();
    let thread = thread::spawn(move || {
        if let Err(error) = record(&sender, &stopped) {
            let _ = sender.send(Err(error));
        }
    });
    let recording = Recording { stop, thread };
    started
        .recv_timeout(SETUP * 2)
        .map_err(|_| "the recording did not start".to_owned())??;
    let before = read_stats(device).ok_or("GET_STATS failed")?;
    let end = Instant::now() + SETUP;
    while Instant::now() < end {
        let now = read_stats(device).ok_or("GET_STATS failed")?;
        if now.packets_completed > before.packets_completed {
            return Ok(recording);
        }
        thread::sleep(Duration::from_millis(1));
    }
    Err(format!(
        "no packet completed while recording: the audio engine's event was never signaled (stream: {:?})",
        read_stream(device)
    ))
}

/// Records until `stopped`; says on `started` when the client runs.
fn record(started: &Sender<Result<(), String>>, stopped: &Receiver<()>) -> Result<(), String> {
    // SAFETY: first COM call of this thread; undone below, once every interface is released.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
        .ok()
        .map_err(|e| format!("CoInitializeEx: {e}"))?;
    let result = record_with_com(started, stopped);
    // SAFETY: matches the call above; `record_with_com` released its interfaces.
    unsafe { CoUninitialize() };
    result
}

fn record_with_com(
    started: &Sender<Result<(), String>>,
    stopped: &Receiver<()>,
) -> Result<(), String> {
    let endpoint = wait_endpoint()?;
    // SAFETY: a live endpoint; no activation parameters.
    let client: IAudioClient =
        unsafe { endpoint.Activate(CLSCTX_ALL, None) }.map_err(|e| format!("Activate: {e}"))?;
    // SAFETY: a live, uninitialized audio client.
    let format = unsafe { client.GetMixFormat() }.map_err(|e| format!("GetMixFormat: {e}"))?;
    // SAFETY: as above; `format` is the client's own mix format. No event: nothing is read.
    let initialized = unsafe { client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 0, 0, format, None) };
    // SAFETY: `GetMixFormat` allocated it with `CoTaskMemAlloc`; not used afterwards.
    unsafe { CoTaskMemFree(Some(format.cast_const().cast())) };
    initialized.map_err(|e| format!("Initialize: {e}"))?;
    // SAFETY: an initialized client.
    unsafe { client.Start() }.map_err(|e| format!("Start: {e}"))?;
    let _ = started.send(Ok(()));
    // An error means that the other side is gone: stop as well.
    let _ = stopped.recv();
    // SAFETY: started above.
    let _ = unsafe { client.Stop() };
    Ok(())
}

/// The active "hostmic" capture endpoint, once the attached host has plugged it in.
fn wait_endpoint() -> Result<IMMDevice, String> {
    // SAFETY: COM is initialized on this thread.
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| format!("MMDeviceEnumerator: {e}"))?;
    let end = Instant::now() + SETUP;
    loop {
        if let Some(endpoint) =
            find_endpoint(&enumerator).map_err(|e| format!("looking for the endpoint: {e}"))?
        {
            return Ok(endpoint);
        }
        if Instant::now() >= end {
            return Err("no active \"hostmic\" capture endpoint".to_owned());
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn find_endpoint(enumerator: &IMMDeviceEnumerator) -> windows::core::Result<Option<IMMDevice>> {
    // SAFETY: a live enumerator.
    let devices = unsafe { enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) }?;
    // SAFETY: a live collection.
    let count = unsafe { devices.GetCount() }?;
    for index in 0..count {
        // SAFETY: an index below the collection's count.
        let device = unsafe { devices.Item(index) }?;
        // SAFETY: a live endpoint.
        let store = unsafe { device.OpenPropertyStore(STGM_READ) }?;
        // SAFETY: a live store; a valid key.
        let value = unsafe { store.GetValue(&PKEY_Device_FriendlyName) }?;
        // SAFETY: a valid PROPVARIANT owned here.
        let name = unsafe { PropVariantToBSTR(&raw const value) }?;
        if String::from_utf16_lossy(&name)
            .to_lowercase()
            .contains("hostmic")
        {
            return Ok(Some(device));
        }
    }
    Ok(None)
}

/// `--suspend-advancer`: attaches, then advances by one packet per request, as fast as it can,
/// whenever a stream runs. Ends when killed, or with 1 when it cannot attach.
pub fn advancer() -> ExitCode {
    let Ok(path) = interface_path() else {
        return ExitCode::FAILURE;
    };
    // Attached through the same overlapped handle that advances: the driver knows its host by it.
    let (Ok(device), Ok(host_event), Ok(done)) = (
        open(&path, GENERIC_READ.0 | GENERIC_WRITE.0, true),
        new_event(),
        new_event(),
    ) else {
        return ExitCode::FAILURE;
    };
    let request = attach_request(host_event.value()).to_bytes();
    // The previous part's process may still be letting the interface go.
    let end = Instant::now() + LIMIT;
    let mut reply = [0u8; AttachReply::SIZE];
    while !overlapped(&device, &done, IOCTL_ATTACH, &request, &mut reply) {
        if Instant::now() >= end {
            return ExitCode::FAILURE;
        }
        thread::sleep(Duration::from_millis(20));
    }
    loop {
        let mut state = [0u8; StreamState::SIZE];
        let read = overlapped(&device, &done, IOCTL_GET_STREAM, &[], &mut state);
        let stream = if read {
            StreamState::from_bytes(&state)
        } else {
            StreamState::default()
        };
        if stream.state != State::Running.code() || stream.frames_per_packet == 0 {
            thread::sleep(Duration::from_millis(1));
            continue;
        }
        let mut from = stream.position;
        loop {
            let request = AdvanceRequest {
                generation: stream.generation,
                frames: stream.frames_per_packet,
                from,
            };
            let mut reply = [0u8; AdvanceReply::SIZE];
            if !overlapped(
                &device,
                &done,
                IOCTL_ADVANCE,
                &request.to_bytes(),
                &mut reply,
            ) {
                break;
            }
            from = AdvanceReply::from_bytes(&reply).position;
        }
    }
}

/// `--suspend-attacher`: attaches in a loop in the main thread, which gets suspended, and
/// detaches in a loop in another. Ends when killed.
///
/// Both use one overlapped handle: the I/O manager serializes the requests on a synchronous
/// one, so the suspended thread would hold the other back before the driver sees anything.
pub fn attacher() -> ExitCode {
    let Ok(path) = interface_path() else {
        return ExitCode::FAILURE;
    };
    let (Ok(device), Ok(host_event), Ok(done), Ok(detach_done)) = (
        open(&path, GENERIC_READ.0 | GENERIC_WRITE.0, true),
        new_event(),
        new_event(),
        new_event(),
    ) else {
        return ExitCode::FAILURE;
    };
    let request = attach_request(host_event.value()).to_bytes();
    thread::scope(|scope| {
        let device = &device;
        scope.spawn(move || {
            loop {
                overlapped(device, &detach_done, IOCTL_DETACH, &[], &mut []);
            }
        });
        loop {
            let mut reply = [0u8; AttachReply::SIZE];
            overlapped(device, &done, IOCTL_ATTACH, &request, &mut reply);
        }
    })
}

/// One request on an overlapped handle, waited for; whether it succeeded.
fn overlapped(device: &Handle, done: &Handle, code: u32, input: &[u8], output: &mut [u8]) -> bool {
    let mut overlapped = OVERLAPPED {
        hEvent: done.0,
        ..Default::default()
    };
    // SAFETY: an overlapped handle; the buffers and the OVERLAPPED live until the request is
    // over, waited for below without a limit.
    let started = unsafe {
        DeviceIoControl(
            device.0,
            code,
            (!input.is_empty()).then_some(input.as_ptr().cast()),
            u32::try_from(input.len()).unwrap_or(0),
            (!output.is_empty()).then_some(output.as_mut_ptr().cast()),
            u32::try_from(output.len()).unwrap_or(0),
            None,
            Some(&raw mut overlapped),
        )
    };
    if let Err(error) = started
        && error.code() != ERROR_IO_PENDING.to_hresult()
    {
        return false;
    }
    let mut transferred = 0u32;
    // SAFETY: the request just sent, on its own handle and OVERLAPPED.
    unsafe { GetOverlappedResult(device.0, &raw const overlapped, &raw mut transferred, true) }
        .is_ok()
}
