//! WASAPI shared-mode, event-driven endpoint (microphone or loopback) as a capture `Endpoint`.

use windows::core::{Error, Result, GUID};
use windows::Win32::Foundation::{E_ACCESSDENIED, HANDLE};
use windows::Win32::Media::Audio::{
    IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR, AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK, DEVICE_STATE_ACTIVE, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{CoTaskMemFree, CLSCTX_ALL};

use super::core::{Endpoint, EndpointError, Packet};
use super::format::{MixFormat, PacketConverter, SampleKind};
use super::sys::Event;
use crate::devices::{device_id, device_name, DeviceKind, Role};

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
// KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
const SUBTYPE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureKind {
    Microphone,
    /// What the default render device plays.
    Loopback,
}

/// Parses the mix format returned by `GetMixFormat`.
fn parse_format(p: *const WAVEFORMATEX) -> std::result::Result<MixFormat, String> {
    // SAFETY: `p` is the non-null result of GetMixFormat; WAVEFORMATEX is packed so fields are
    // read unaligned. The extensible tail is read only when the tag and cbSize say it exists.
    unsafe {
        let w = p.read_unaligned();
        let mut tag = w.wFormatTag;
        if tag == WAVE_FORMAT_EXTENSIBLE && usize::from(w.cbSize) >= 22 {
            let ext = (p as *const WAVEFORMATEXTENSIBLE).read_unaligned();
            let sub = ext.SubFormat;
            tag = if sub == SUBTYPE_FLOAT { WAVE_FORMAT_IEEE_FLOAT } else { WAVE_FORMAT_PCM };
        }
        let kind = match tag {
            WAVE_FORMAT_PCM => SampleKind::Int,
            WAVE_FORMAT_IEEE_FLOAT => SampleKind::Float,
            other => return Err(format!("unsupported mix format tag {other:#x}")),
        };
        Ok(MixFormat { rate: w.nSamplesPerSec, channels: w.nChannels, bits: w.wBitsPerSample, kind })
    }
}

fn describe(e: &Error, what: &str) -> String {
    if e.code() == E_ACCESSDENIED {
        format!("{what}: access denied (microphone privacy setting?)")
    } else {
        format!("{what}: {e}")
    }
}

pub struct WasapiEndpoint {
    id: String,
    name: String,
    client: IAudioClient,
    capture: IAudioCaptureClient,
    event: Event,
    conv: PacketConverter,
    pcm: Vec<f32>,
    started: bool,
}

impl WasapiEndpoint {
    pub fn open(device: &IMMDevice, kind: CaptureKind) -> std::result::Result<Self, String> {
        let id = device_id(device).map_err(|e| describe(&e, "device id"))?;
        let name = device_name(device);
        let name = if name.is_empty() { id.clone() } else { name };
        // SAFETY: activation, format query and initialisation of a fresh client; the mix format
        // buffer is freed right after use.
        unsafe {
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(|e| describe(&e, "activate"))?;
            let pf = client.GetMixFormat().map_err(|e| describe(&e, "mix format"))?;
            let fmt = parse_format(pf);
            let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | if kind == CaptureKind::Loopback { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
            let init = client
                .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, pf, None)
                .map_err(|e| describe(&e, "initialize"));
            CoTaskMemFree(Some(pf as *const _));
            let fmt = fmt?;
            init?;
            let conv = PacketConverter::new(fmt).map_err(|e| e.to_string())?;
            let event = Event::new(false).map_err(|e| describe(&e, "event"))?;
            client.SetEventHandle(event.handle()).map_err(|e| describe(&e, "event handle"))?;
            let capture: IAudioCaptureClient = client.GetService().map_err(|e| describe(&e, "capture service"))?;
            client.Start().map_err(|e| describe(&e, "start"))?;
            Ok(Self { id, name, client, capture, event, conv, pcm: Vec::new(), started: true })
        }
    }

    /// Signalled by the engine when a buffer is ready.
    pub fn wait_handle(&self) -> HANDLE {
        self.event.handle()
    }
}

impl Drop for WasapiEndpoint {
    fn drop(&mut self) {
        if self.started {
            // SAFETY: stopping our own started client.
            let _ = unsafe { self.client.Stop() };
        }
    }
}

fn endpoint_error(e: &Error, what: &str) -> EndpointError {
    EndpointError { message: describe(e, what), invalidated: e.code() == AUDCLNT_E_DEVICE_INVALIDATED }
}

impl Endpoint for WasapiEndpoint {
    fn id(&self) -> String {
        self.id.clone()
    }

    fn name(&self) -> String {
        self.name.clone()
    }

    fn drain(&mut self, out: &mut Vec<Packet>) -> std::result::Result<(), EndpointError> {
        let align = self.conv.format().frame_bytes();
        loop {
            // SAFETY: standard WASAPI capture loop: GetBuffer/ReleaseBuffer pairs, the slice is
            // only used before the release.
            unsafe {
                let n = self.capture.GetNextPacketSize().map_err(|e| endpoint_error(&e, "packet size"))?;
                if n == 0 {
                    return Ok(());
                }
                let (mut data, mut frames, mut flags, mut qpc) = (std::ptr::null_mut(), 0_u32, 0_u32, 0_u64);
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc))
                    .map_err(|e| endpoint_error(&e, "get buffer"))?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                let bad_ts = flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0;
                let bytes: &[u8] =
                    if data.is_null() { &[] } else { std::slice::from_raw_parts(data, frames as usize * align) };
                let res = self.conv.convert(bytes, frames as usize, silent || data.is_null(), &mut self.pcm);
                let rel = self.capture.ReleaseBuffer(frames);
                res.map_err(|e| EndpointError { message: e.to_string(), invalidated: false })?;
                rel.map_err(|e| endpoint_error(&e, "release buffer"))?;
                out.push(Packet { qpc: (!bad_ts && qpc != 0).then_some(qpc), samples: std::mem::take(&mut self.pcm) });
            }
        }
    }
}

/// Ids of the endpoints a source of this kind wants right now.
/// Microphone: the selected one if still present, else the default (console, then communications).
/// Loopback: both default render endpoints (a headset has its own communications endpoint).
pub fn resolve_devices(
    e: &IMMDeviceEnumerator,
    kind: CaptureKind,
    selected: Option<&str>,
) -> std::result::Result<Vec<IMMDevice>, String> {
    let default = |flow: DeviceKind, role: Role| -> Result<IMMDevice> {
        // SAFETY: plain query on a live enumerator.
        unsafe { e.GetDefaultAudioEndpoint(flow.flow(), role.erole()) }
    };
    match kind {
        CaptureKind::Microphone => {
            if let Some(id) = selected {
                let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
                // SAFETY: NUL-terminated id kept alive across the call.
                if let Ok(d) = unsafe { e.GetDevice(windows::core::PCWSTR(wide.as_ptr())) } {
                    // GetDevice also returns unplugged and disabled endpoints.
                    // SAFETY: plain query on the device just returned.
                    if unsafe { d.GetState() }.is_ok_and(|s| s == DEVICE_STATE_ACTIVE) {
                        return Ok(vec![d]);
                    }
                }
            }
            default(DeviceKind::Capture, Role::Console)
                .or_else(|_| default(DeviceKind::Capture, Role::Communications))
                .map(|d| vec![d])
                .map_err(|e| describe(&e, "no microphone"))
        }
        CaptureKind::Loopback => {
            let mut out: Vec<IMMDevice> = Vec::new();
            let mut seen: Vec<String> = Vec::new();
            let mut last_err = None;
            for role in [Role::Console, Role::Communications] {
                match default(DeviceKind::Render, role) {
                    Ok(d) => {
                        let id = device_id(&d).map_err(|e| describe(&e, "device id"))?;
                        if !seen.contains(&id) {
                            seen.push(id);
                            out.push(d);
                        }
                    }
                    Err(e) => last_err = Some(e),
                }
            }
            if out.is_empty() {
                Err(last_err.map_or_else(|| "no playback device".to_string(), |e| describe(&e, "no playback device")))
            } else {
                Ok(out)
            }
        }
    }
}

pub fn resolve_ids(e: &IMMDeviceEnumerator, kind: CaptureKind, selected: Option<&str>) -> Vec<String> {
    resolve_devices(e, kind, selected).map(|v| v.iter().filter_map(|d| device_id(d).ok()).collect()).unwrap_or_default()
}
