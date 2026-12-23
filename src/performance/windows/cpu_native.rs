use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{fence, AtomicU32, Ordering};
use windows::core::{w, PCWSTR};
use windows::Win32::{
    Foundation::CloseHandle,
    System::{
        Memory::{MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ},
        SystemInformation::GetTickCount64,
    },
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_HIDE},
};

pub(crate) const NATIVE_CPU_AVAILABLE: bool =
    cfg!(daozai_bundled_cpu_probe) || option_env!("DAOZAI_CPU_PROBE_SHA256").is_some() || option_env!("DAOZAI_TEST_BUILD").is_some();

#[repr(C)]
struct Sample {
    sequence: u32,
    version: u32,
    tick: u64,
    celsius: f32,
    watts: f32,
}

impl Sample {
    fn active(&self, now: u64) -> bool {
        self.version == 1 && self.tick != 0 && now.checked_sub(self.tick).is_some_and(|age| age <= 4_000)
    }

    fn values(&self, now: u64) -> (Option<f32>, Option<f32>) {
        if !self.active(now) {
            return (None, None);
        }
        let temperature = (self.celsius > 0. && self.celsius <= 150.).then_some(self.celsius);
        (temperature, super::cpu_temperature::valid_watts(self.watts))
    }
}

pub(super) fn read() -> (Option<f32>, Option<f32>, bool) {
    if !NATIVE_CPU_AVAILABLE {
        return (None, None, false);
    }
    let name: Vec<_> = format!(r"Local\Daozai.CpuSensor.{}", std::process::id())
        .encode_utf16()
        .chain([0])
        .collect();
    unsafe {
        let Ok(mapping) = OpenFileMappingW(FILE_MAP_READ.0, false, PCWSTR(name.as_ptr())) else {
            return (None, None, false);
        };
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, size_of::<Sample>());
        let _ = CloseHandle(mapping);
        let sample = view.Value.cast::<Sample>();
        if sample.is_null() {
            return (None, None, false);
        }
        // 采集器先写奇数序号，再写数据，最后发布偶数序号。
        let sequence = &*sample.cast::<AtomicU32>();
        let before = sequence.load(Ordering::Acquire);
        let values = sample.read_volatile();
        fence(Ordering::AcqRel);
        let after = sequence.load(Ordering::Acquire);
        let _ = UnmapViewOfFile(view);
        if before == after && before == values.sequence && before & 1 == 0 {
            let now = GetTickCount64();
            let (temperature, watts) = values.values(now);
            (temperature, watts, values.active(now))
        } else {
            (None, None, false)
        }
    }
}

#[cfg(any(daozai_bundled_cpu_probe, test))]
fn prepare_bundled_probe(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<std::fs::File> {
    use std::{fs, io::Read, os::windows::fs::OpenOptionsExt};
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    let open_verified = || {
        let file = fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(path)?;
        let mut actual = Vec::new();
        (&file).take(bytes.len() as u64 + 1).read_to_end(&mut actual)?;
        if actual != bytes {
            return Err(std::io::Error::other("CPU 采集器校验失败"));
        }
        Ok(file)
    };
    if let Ok(verified) = open_verified() {
        return Ok(verified);
    }
    fs::create_dir_all(path.parent().unwrap())?;
    crate::model::atomic_write(path, bytes)?;
    open_verified()
}

fn pawnio_installed() -> bool {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};
    let mut size = std::mem::size_of::<u32>() as u32;
    unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, w!("SYSTEM\\CurrentControlSet\\Services\\PawnIO"),
            w!("Type"), RRF_RT_REG_DWORD, None, None, Some(&mut size)).is_ok()
    }
}

fn probe_cache_path() -> std::path::PathBuf {
    crate::model::config_dir().join("cpu-temperature-probe")
        .join(concat!("CpuTemperatureProbe-", env!("CARGO_PKG_VERSION"), ".exe"))
}

fn launch_probe(path: &std::path::Path) -> Result<(), &'static str> {
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let args: Vec<_> = format!("--serve {}", std::process::id())
        .encode_utf16()
        .chain([0])
        .collect();
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            PCWSTR(path.as_ptr()),
            PCWSTR(args.as_ptr()),
            PCWSTR::null(),
            SW_HIDE,
        )
    };
    if result.0 as isize > 32 { Ok(()) } else { Err(crate::tr!("无法启动 CPU 采集器", "Could not start the CPU sensor reader")) }
}

pub(crate) fn start_cpu_probe() -> Result<(), String> {
    let failed = || crate::tr!("无法启动 CPU 采集器", "Could not start the CPU sensor reader").to_owned();
    if !NATIVE_CPU_AVAILABLE {
        return Err(failed());
    }
    // 模块重新开启后，首帧读数可能还没回到界面。
    if read().2 {
        return Ok(());
    }
    if !pawnio_installed() {
        return Err(crate::tr!("请先安装 PawnIO 驱动", "Install the PawnIO driver first").to_owned());
    }
    #[cfg(daozai_bundled_cpu_probe)]
    {
        const BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/CpuTemperatureProbe.exe"));
        let path = probe_cache_path();
        // 保持只共享读取的句柄，防止已校验的文件在启动前被覆盖。
        let _verified = prepare_bundled_probe(&path, BYTES).map_err(|_| failed())?;
        launch_probe(&path).map_err(|error| error.to_owned())
    }
    #[cfg(not(daozai_bundled_cpu_probe))]
    {
        let path = probe_cache_path();
        if probe_download::is_ready(&path) {
            launch_probe(&path).map_err(|error| error.to_owned())
        } else {
            Err(probe_download::request(path))
        }
    }
}

/// 未内嵌探针时：首次启用温度监测再按需下载（校验 SHA-256、缓存到数据目录、
/// 完成后自动请求管理员授权启动），避免所有用户都为 38 MB 的 .NET 探针买单。
#[cfg(not(daozai_bundled_cpu_probe))]
mod probe_download {
    use super::*;
    use std::io::Read;
    use std::sync::{atomic::AtomicBool, Mutex};

    const MAX_BYTES: u64 = 80 * 1024 * 1024;
    static DOWNLOADING: AtomicBool = AtomicBool::new(false);
    static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

    fn expected_sha256() -> Option<&'static str> {
        option_env!("DAOZAI_CPU_PROBE_SHA256")
    }

    pub(super) fn sha256_hex(bytes: &[u8]) -> String {
        use std::fmt::Write;
        let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
        digest.as_ref().iter().fold(String::new(), |mut out, byte| { let _ = write!(out, "{byte:02x}"); out })
    }

    /** 已缓存的探针文件是否与编译期哈希一致。 */
    pub(super) fn is_ready(path: &std::path::Path) -> bool {
        let Some(expected) = expected_sha256() else { return false; };
        std::fs::read(path).is_ok_and(|bytes| sha256_hex(&bytes).eq_ignore_ascii_case(expected))
    }

    fn urls() -> Vec<String> {
        // 测试或自建镜像可用它覆盖下载地址（支持 http://127.0.0.1）。
        if let Ok(url) = std::env::var("DAOZAI_CPU_PROBE_URL") {
            let url = url.trim().to_owned();
            if !url.is_empty() { return vec![url]; }
        }
        vec![
            format!("https://github.com/Renly1994/xiaotang-daozai/releases/download/v{}/CpuTemperatureProbe.exe", env!("CARGO_PKG_VERSION")),
            format!("https://gitee.com/xiaotangtoken/xiaotang-daozai/releases/download/v{}/CpuTemperatureProbe.exe", env!("CARGO_PKG_VERSION")),
        ]
    }

    fn fetch(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, String> {
        let response = agent.get(url)
            .set("User-Agent", concat!("Daozai/", env!("CARGO_PKG_VERSION")))
            .call().map_err(|error| error.to_string())?;
        let mut bytes = Vec::new();
        response.into_reader().take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
        if bytes.len() as u64 > MAX_BYTES { return Err(crate::tr!("CPU 采集器文件过大", "CPU sensor file is too large").to_owned()); }
        Ok(bytes)
    }

    /** 发起下载并立即返回给界面的提示；下载、校验、落盘、提权启动都在后台线程完成。 */
    pub(super) fn request(path: std::path::PathBuf) -> String {
        if DOWNLOADING.load(Ordering::Acquire) {
            return crate::tr!("正在下载 CPU 采集器，请稍候…", "Downloading the CPU sensor reader…").to_owned();
        }
        let previous = LAST_ERROR.lock().unwrap_or_else(|error| error.into_inner()).take();
        DOWNLOADING.store(true, Ordering::Release);
        let spawned = std::thread::Builder::new().name("daozai-cpu-probe-download".into()).spawn(move || {
            let result = download_and_launch(&path);
            DOWNLOADING.store(false, Ordering::Release);
            if let Err(error) = result {
                *LAST_ERROR.lock().unwrap_or_else(|error| error.into_inner()) = Some(error);
            }
        });
        if spawned.is_err() {
            DOWNLOADING.store(false, Ordering::Release);
            return crate::tr!("无法启动 CPU 采集器下载", "Could not start the CPU sensor download").to_owned();
        }
        previous.unwrap_or_else(|| crate::tr!("正在下载 CPU 采集器（约 40 MB），完成后会请求管理员授权", "Downloading the CPU sensor reader (about 40 MB); administrator consent will be requested when done").to_owned())
    }

    fn download_and_launch(path: &std::path::Path) -> Result<(), String> {
        let expected = expected_sha256().ok_or_else(|| crate::tr!("未配置 CPU 采集器校验值", "CPU sensor checksum is not configured").to_owned())?;
        let agent = crate::updates::http_agent_builder()?.build();
        let mut last = crate::tr!("无法下载 CPU 采集器", "Could not download the CPU sensor reader").to_owned();
        for url in urls() {
            let bytes = match fetch(&agent, &url) {
                Ok(bytes) => bytes,
                Err(error) => { last = error; continue; }
            };
            if !sha256_hex(&bytes).eq_ignore_ascii_case(expected) {
                last = crate::tr!("CPU 采集器校验失败", "CPU sensor reader checksum mismatch").to_owned();
                continue;
            }
            if let Some(directory) = path.parent() {
                std::fs::create_dir_all(directory).map_err(|error| format!("{error}"))?;
            }
            crate::model::atomic_write(path, &bytes).map_err(|error| format!("{error}"))?;
            return launch_probe(path).map_err(|error| error.to_owned());
        }
        Err(last)
    }
}

pub(in crate::performance) fn pause_probe() -> Option<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows::Win32::System::Threading::CreateEventW;
    let name = windows::core::HSTRING::from(format!(r"Local\Daozai.SensorPaused.{}", std::process::id()));
    unsafe {
        let handle = CreateEventW(None, true, true, &name).ok()?;
        Some(OwnedHandle::from_raw_handle(handle.0))
    }
}

#[derive(Default)]
pub(super) struct GpuDemand(Option<windows::Win32::Foundation::HANDLE>);

impl GpuDemand {
    pub(super) fn set(&mut self, needed: bool) {
        use windows::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent};
        if option_env!("DAOZAI_TEST_BUILD").is_none() { return; }
        if needed && self.0.is_none() {
            let name: Vec<_> = format!(r"Local\Daozai.GpuDemand.{}", std::process::id())
                .encode_utf16().chain([0]).collect();
            self.0 = unsafe { CreateEventW(None, true, false, PCWSTR(name.as_ptr())).ok() };
        }
        if let Some(h) = self.0 {
            let _ = unsafe { if needed { SetEvent(h) } else { ResetEvent(h) } };
        }
    }
}
impl Drop for GpuDemand {
    fn drop(&mut self) {
        self.set(false);
        if let Some(h) = self.0.take() { let _ = unsafe { CloseHandle(h) }; }
    }
}

#[repr(C)]
struct GpuSample {
    sequence: u32,
    version: u32,
    tick: u64,
    amd_kind: u32,
    amd_watts: f32,
    amd_device: u32,
    intel_kind: u32,
    intel_watts: f32,
    intel_device: u32,
}

impl GpuSample {
    fn reading(&self, vendor: u32, device: u32, now: u64) -> Option<(f32, super::super::GpuPowerKind)> {
        use super::super::GpuPowerKind::*;
        if self.version != 1 || self.tick == 0 || now.checked_sub(self.tick)? > 5_000 { return None; }
        let (kind, watts, sampled_device) = match vendor {
            0x1002 => (self.amd_kind, self.amd_watts, self.amd_device),
            0x8086 => (self.intel_kind, self.intel_watts, self.intel_device),
            _ => return None,
        };
        if device == 0 || device != sampled_device { return None; }
        let kind = match kind { 1 => Board, 2 => Package, 3 => Core, _ => return None };
        Some((super::cpu_temperature::valid_watts(watts)?, kind))
    }
}

pub(super) fn read_gpu(vendor: u32, device: u32) -> Option<(f32, super::super::GpuPowerKind)> {
    option_env!("DAOZAI_TEST_BUILD")?;
    let name: Vec<_> = format!(r"Local\Daozai.GpuSensor.{}", std::process::id())
        .encode_utf16().chain([0]).collect();
    unsafe {
        let h = OpenFileMappingW(FILE_MAP_READ.0, false, PCWSTR(name.as_ptr())).ok()?;
        let view = MapViewOfFile(h, FILE_MAP_READ, 0, 0, size_of::<GpuSample>());
        let _ = CloseHandle(h);
        let sample = view.Value.cast::<GpuSample>();
        if sample.is_null() { return None; }
        let sequence = &*sample.cast::<AtomicU32>();
        let before = sequence.load(Ordering::Acquire);
        let values = sample.read_volatile();
        fence(Ordering::AcqRel);
        let after = sequence.load(Ordering::Acquire);
        let _ = UnmapViewOfFile(view);
        if before != after || before != values.sequence || before & 1 != 0 { return None; }
        values.reading(vendor, device, GetTickCount64())
    }
}

#[cfg(test)]
mod tests {
    use super::{GpuSample, Sample};

    #[test]
    fn bundled_cpu_probe_is_available_with_only_the_main_exe_and_repairs_invalid_cache() {
        let root = std::env::temp_dir().join(format!("daozai-cpu-probe-{}", std::process::id()));
        let path = root.join("probe.exe");
        let payload = b"verified helper";
        let prepared = super::prepare_bundled_probe(&path, payload).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), payload);
        assert!(std::fs::write(&path, b"invalid").is_err());
        drop(prepared);
        std::fs::write(&path, b"invalid").unwrap();
        drop(super::prepare_bundled_probe(&path, payload).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), payload);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    #[cfg(not(daozai_bundled_cpu_probe))]
    fn probe_download_hash_matches_known_vector() {
        assert_eq!(super::probe_download::sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(!super::probe_download::is_ready(std::path::Path::new("daozai-missing-probe.exe")));
    }

    #[test]
    fn resident_gpu_power_requires_recent_matching_device_and_known_scope() {
        use crate::performance::GpuPowerKind::{Board, Package};
        let frame = GpuSample { sequence: 2, version: 1, tick: 100,
            amd_kind: 2, amd_watts: 17.5, amd_device: 0x7403,
            intel_kind: 1, intel_watts: 5.5, intel_device: 0x1234 };
        assert_eq!(frame.reading(0x1002, 0x7403, 200), Some((17.5, Package)));
        assert_eq!(frame.reading(0x8086, 0x1234, 200), Some((5.5, Board)));
        assert_eq!(frame.reading(0x8086, 0x7403, 200), None);
        assert_eq!(frame.reading(0x1002, 0x7403, 5101), None);
        assert_eq!(frame.reading(0x1002, 0x7403, 99), None);
    }

    #[test]
    fn cpu_native_samples_require_a_recent_supported_payload() {
        assert_eq!(size_of::<Sample>(), 24);
        let mut sample = Sample {
            sequence: 2,
            version: 1,
            tick: 10_000,
            celsius: 63.5,
            watts: 24.,
        };
        assert_eq!(sample.values(10_020), (Some(63.5), Some(24.)));
        assert_eq!(sample.values(14_001), (None, None));
        assert_eq!(sample.values(9_999), (None, None));
        sample.celsius = f32::NAN;
        assert_eq!(sample.values(10_020), (None, Some(24.)));
        sample.watts = f32::NAN;
        assert_eq!(sample.values(10_020), (None, None));
        assert!(sample.active(10_020));
        assert!(!sample.active(14_001));
        sample.version = 2;
        assert!(!sample.active(10_020));
        assert_eq!(sample.values(10_020), (None, None));
    }
}
