//! Windows x64。利用者のインストール済み DLL を明示的な有効化時だけ使用。
//! この API には callback のコンテキスト引数がないため、プロセス内 1 台・直列実行。
//! キーボードのグローバルフックや入力リダイレクト、マクロ記録は使わない。
use super::{identity, mode, payload};
use devhub_core::{HubError, HubResult, KeyAction};
use hidapi::HidDevice;
use libloading::os::windows::Library;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::ffi::{c_char, CStr, CString};
use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    OnceLock,
};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE},
    System::Diagnostics::ToolHelp::*,
};

pub(super) fn synapse_running() -> HubResult<bool> {
    // SAFETY: プロセス名のみを照合。列挙に失敗したら機器を操作しない。
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return Err(error("Synapse の起動状態を確認できません"));
        }
        let mut p: PROCESSENTRY32W = std::mem::zeroed();
        p.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(h, &mut p);
        let mut running = false;
        while more != 0 {
            let exe = p.szExeFile.split(|c| *c == 0).next().unwrap_or_default();
            let exe = String::from_utf16_lossy(exe);
            if [
                "RazerAppEngine.exe",
                "Razer Synapse Service.exe",
                "Razer Synapse 3.exe",
            ]
            .iter()
            .any(|s| exe.eq_ignore_ascii_case(s))
            {
                running = true;
                break;
            }
            more = Process32NextW(h, &mut p);
        }
        let complete = running || GetLastError() == ERROR_NO_MORE_FILES;
        CloseHandle(h);
        if !complete {
            return Err(error("Synapse の起動状態を確認できません"));
        }
        Ok(running)
    }
}

type Text = *const c_char;
type Finish = extern "C" fn();
type Ack = extern "C" fn(bool, Text);
type DeviceAck = extern "C" fn(bool, Text, Text);
type Event = extern "C" fn(Text, i32, Text, u64);
struct Api {
    _lib: Library,
    init: unsafe extern "C" fn(Finish),
    shutdown: unsafe extern "C" fn(Finish),
    add: unsafe extern "C" fn(Text, Event, DeviceAck),
    remove: unsafe extern "C" fn(Text, DeviceAck),
    set: unsafe extern "C" fn(Text, Text, Ack),
    enabled: unsafe extern "C" fn() -> bool,
}

fn error(msg: &str) -> HubError {
    HubError::Io(format!("Tartarus V2 — {msg}"))
}
fn api() -> HubResult<&'static Api> {
    static API: OnceLock<Api> = OnceLock::new();
    if let Some(a) = API.get() {
        return Ok(a);
    }
    // 署名と ABI を実機で確認した版だけを使用。作業ディレクトリや PATH は検索しない。
    let path = std::path::Path::new(
        r"C:\Program Files\Razer\RazerAppEngine\app-4.0.896\CommonDLL\mapping_engine.dll",
    );
    let bytes = std::fs::read(path)
        .map_err(|_| error("RazerAppEngine 4.0.896 の mapping_engine.dll が見つかりません"))?;
    if format!("{:x}", Sha256::digest(bytes))
        != "c64e539437b50da2b1f2e4155d8cbb0fb1c3e1ebaad894caf509bad97e9857f9"
    {
        return Err(error(
            "動作確認済みの DLL と一致しないため読み込みを中止しました",
        ));
    }
    let bad = |_: libloading::Error| error("mapping_engine 1.3.17.2 を読み込めません");
    // SAFETY: 上記版の x64 C ABI に限定。関数ポインター使用中と遅延 callback に備えて
    // Library をプロセス終了まで保持。依存 DLL の検索先は System32。
    let api = unsafe {
        let lib = Library::load_with_flags(path, 0x800).map_err(bad)?;
        Api {
            init: *lib.get(b"mappingEngineInitialize\0").map_err(bad)?,
            shutdown: *lib.get(b"mappingEngineShutdown\0").map_err(bad)?,
            add: *lib.get(b"addUsbDevice\0").map_err(bad)?,
            remove: *lib.get(b"removeUsbDevice\0").map_err(bad)?,
            set: *lib.get(b"localStorageSetItem\0").map_err(bad)?,
            enabled: *lib.get(b"isMappingEnabled\0").map_err(bad)?,
            _lib: lib,
        }
    };
    Ok(API.get_or_init(|| api))
}

static IN_USE: AtomicBool = AtomicBool::new(false);
static FAILED: AtomicBool = AtomicBool::new(false);
static INIT: AtomicU8 = AtomicU8::new(0);
static CLOSE: AtomicU8 = AtomicU8::new(0);
static ADDED: AtomicU8 = AtomicU8::new(0);
static REMOVED: AtomicU8 = AtomicU8::new(0);
static ACCEPTED: AtomicU8 = AtomicU8::new(0);
static APPLIED: AtomicU8 = AtomicU8::new(0);
static READY: AtomicU8 = AtomicU8::new(0);

fn finish(s: &AtomicU8, ok: bool) {
    s.store(if ok { 1 } else { 2 }, Ordering::Release);
}
extern "C" fn initialized() {
    finish(&INIT, true)
}
extern "C" fn closed() {
    finish(&CLOSE, true)
}
extern "C" fn added(ok: bool, _: Text, _: Text) {
    finish(&ADDED, ok)
}
extern "C" fn removed(ok: bool, _: Text, _: Text) {
    finish(&REMOVED, ok)
}
extern "C" fn accepted(ok: bool, _: Text) {
    finish(&ACCEPTED, ok)
}
extern "C" fn event(_: Text, kind: i32, data: Text, _: u64) {
    if kind != 5 || data.is_null() {
        return;
    }
    // SAFETY: イベント中のみ有効な NUL 終端 JSON。状態フラグ以外は保持しない。
    let bytes = unsafe { CStr::from_ptr(data) }.to_bytes();
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return;
    };
    if let Some(s) = value["info"].as_str() {
        if s == "driver ready" {
            finish(&READY, true)
        }
        if s.starts_with("json data applied[synapse_555_") {
            finish(&APPLIED, true)
        }
    } else if value["error"]
        .as_str()
        .is_some_and(|s| s.starts_with("json data error["))
    {
        finish(&APPLIED, false)
    }
}

fn wait(s: &AtomicU8, step: &str) -> HubResult<()> {
    let start = Instant::now();
    loop {
        match s.load(Ordering::Acquire) {
            1 => return Ok(()),
            2 => return Err(error(&format!("{step} に失敗しました"))),
            _ if start.elapsed() > Duration::from_secs(2) => {
                // 古い callback を次の操作の完了と混同しない。
                FAILED.store(true, Ordering::Release);
                return Err(error(&format!(
                    "{step} がタイムアウトしました。Device HUB を再起動してください"
                )));
            }
            _ => std::thread::sleep(Duration::from_millis(3)),
        }
    }
}

pub(super) struct Engine {
    api: &'static Api,
    info: CString,
    key: CString,
    registered: bool,
    version: u64,
}

impl Engine {
    pub(super) fn start(
        dev: &HidDevice,
        map: &[KeyAction],
        owner: &mut mode::Ownership,
    ) -> HubResult<Self> {
        if synapse_running()? {
            return Err(error("先に通知領域から Synapse を終了してください"));
        }
        let (container, instance) = identity::identify()?;
        let api = api()?;
        let info = CString::new(
            json!({"vendorId":5426,"productId":555,
          "containerId":container,"usbInstanceId":instance,
          "guid":"ed561870-5a02-49ff-81f4-bc4136328c65"})
            .to_string(),
        )
        .unwrap();
        let key = CString::new(format!("synapse_555_{container}")).unwrap();
        let check_available = || {
            if synapse_running()? {
                return Err(error("先に通知領域から Synapse を終了してください"));
            }
            if mode::get(dev)? != 0 {
                return Err(error(
                    "すでに他のソフトが使用中です。終了後に接続し直してください",
                ));
            }
            Ok(())
        };
        check_available()?;
        if FAILED.load(Ordering::Acquire) || IN_USE.swap(true, Ordering::AcqRel) {
            return Err(error("使用中、または再起動が必要です"));
        }
        for flag in [&INIT, &CLOSE, &ADDED, &REMOVED, &READY] {
            flag.store(0, Ordering::Release)
        }
        let mut engine = Self {
            api,
            info,
            key,
            registered: false,
            version: 0,
        };
        // SAFETY: API の呼び出しは唯一の Engine のみ。callback はすべて静的。
        unsafe { (api.init)(initialized) };
        wait(&INIT, "エンジン初期化")?;
        // 初期化中に Synapse が起動した場合は DLL だけを終了し、モードには触れない。
        check_available()?;
        // 起動途中の失敗も Runtime::stop が復元する。DLL を先に解放するため、
        // 復元の責任はこの Engine 自体には持たせない。
        owner.enter(|| mode::set(dev, 3))?;
        engine.registered = true;
        unsafe { (api.add)(engine.info.as_ptr(), event, added) };
        wait(&ADDED, "USB 登録")?;
        wait(&READY, "Razer ドライバーの準備")?;
        engine.update(map)?;
        Ok(engine)
    }

    pub(super) fn update(&mut self, map: &[KeyAction]) -> HubResult<()> {
        if synapse_running()? {
            return Err(error("Synapse が起動したためキー変換を停止しました"));
        }
        self.version += 1;
        let data = CString::new(payload::encode(map, self.version)).unwrap();
        ACCEPTED.store(0, Ordering::Release);
        APPLIED.store(0, Ordering::Release);
        // SAFETY: 呼び出し中は文字列を保持。受付と非同期適用の両方を待つ。
        unsafe { (self.api.set)(self.key.as_ptr(), data.as_ptr(), accepted) };
        wait(&ACCEPTED, "設定受理")?;
        wait(&APPLIED, "キー割り当ての適用")?;
        if !unsafe { (self.api.enabled)() } {
            return Err(error("キー変換が無効です"));
        }
        Ok(())
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: add → remove → shutdown の順で登録と処理スレッドを解放。
        if self.registered {
            unsafe { (self.api.remove)(self.info.as_ptr(), removed) };
            if wait(&REMOVED, "登録解除").is_err() {
                FAILED.store(true, Ordering::Release)
            }
        }
        unsafe { (self.api.shutdown)(closed) };
        let _ = wait(&CLOSE, "終了");
        IN_USE.store(false, Ordering::Release);
    }
}
