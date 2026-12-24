//! Razer Tartarus V2 (1532:022B)。設定は PC に保存し、実機の通常入力は既定で変更しない。
#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod identity;
mod keymap;
#[cfg(any(windows, test))]
mod mode;
#[cfg(any(windows, test))]
mod payload;
mod profile;
use crate::Watcher;
use devhub_core::*;
use hidapi::HidDevice;
use profile::Profile;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
};

use devhub_core::tartarus::ENABLE;
static SESSION: Mutex<Weak<Mutex<Runtime>>> = Mutex::new(Weak::new());

struct Runtime {
    #[cfg(windows)]
    dev: HidDevice,
    #[cfg(windows)]
    events: Option<Watcher>,
    #[cfg(windows)]
    id: DeviceId,
    #[cfg(windows)]
    engine: Option<engine::Engine>,
    #[cfg(windows)]
    owner: mode::Ownership,
    config: Profile,
    path: PathBuf,
    closed: bool,
}
impl Runtime {
    fn stop(&mut self) -> HubResult<()> {
        #[cfg(windows)]
        {
            drop(self.engine.take());
            // 通常終了でも一時的な I/O エラーなら再試行する。失敗が続けば
            // 後続のオフ操作・再有効化・終了処理が再び復元を試みる。
            let normal = || mode::set(&self.dev, 0);
            if self.owner.restore(engine::synapse_running, normal).is_err() {
                std::thread::sleep(std::time::Duration::from_millis(20));
                self.owner.restore(engine::synapse_running, normal)?;
            }
        }
        Ok(())
    }
    // 変換を停止したら次回接続時もオフにする。既存のキー割り当ては維持する。
    fn disable(&mut self) -> HubResult<()> {
        if self.config.enabled {
            self.config.enabled = false;
            self.config.save(&self.path)?;
        }
        Ok(())
    }

    fn switch(&mut self, next: &Profile) -> HubResult<()> {
        if !next.enabled {
            return self.stop();
        }
        #[cfg(windows)]
        {
            if let Some(active) = self.engine.as_mut() {
                active.update(&next.map)
            } else {
                self.stop()?;
                self.engine = Some(engine::Engine::start(
                    &self.dev,
                    &next.map,
                    &mut self.owner,
                )?);
                Ok(())
            }
        }
        #[cfg(not(windows))]
        Err(HubError::Unsupported("Windows のキー変換"))
    }
    fn apply(&mut self, change: &Change) -> HubResult<()> {
        if self.closed {
            return Err(HubError::Disconnected);
        }
        let mut next = self.config.clone();
        match change {
            Change::Setting {
                id,
                value: SettingValue::Bool(on),
            } if id == ENABLE => next.enabled = *on,
            _ => next.map = keymap::edit(&next.map, change)?,
        }
        if self.config == next {
            return if next.enabled { Ok(()) } else { self.stop() };
        }
        // 書き込みに失敗した状態を UI に適用済みと表示しない。変換失敗時は通常入力へ戻す。
        if let Err(e) = self.switch(&next).and_then(|()| next.save(&self.path)) {
            let stopped = self.stop();
            self.disable()?;
            stopped?;
            return Err(e);
        }
        self.config = next;
        Ok(())
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

// 2 秒ごとの列挙時、有効なセッションだけを確認する。Synapse が起動したら
// 自分の登録を解除し、Synapse が管理するモードには書き込まない。
#[cfg(windows)]
pub(crate) fn pause_if_conflict() {
    let Some(state) = SESSION.try_lock().ok().and_then(|s| s.upgrade()) else {
        return;
    };
    let Ok(mut runtime) = state.try_lock() else {
        return;
    };
    if runtime.engine.is_none() || !matches!(engine::synapse_running(), Ok(true)) {
        return;
    }
    drop(runtime.engine.take());
    runtime.owner.hand_off();
    if let Err(e) = runtime.disable() {
        eprintln!("{e}");
    }
    let event = runtime
        .events
        .clone()
        .map(|notify| (notify, runtime.id.clone()));
    drop(runtime);
    if let Some((notify, id)) = event {
        notify(HubEvent::StateChanged(id));
    }
}

pub(crate) fn shutdown() {
    if let Some(runtime) = SESSION.lock().unwrap_or_else(|e| e.into_inner()).upgrade() {
        let mut runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());
        runtime.closed = true;
        let _ = runtime.stop();
    }
}

pub(crate) struct Driver {
    info: DeviceInfo,
    state: Arc<Mutex<Runtime>>,
    note: Option<String>,
}

pub(crate) fn open(dev: HidDevice, info: DeviceInfo, events: Option<Watcher>) -> HubResult<Driver> {
    // callback はプロセス共通。別のドライバで終了時の復元先を上書きしない。
    let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if session.upgrade().is_some() {
        return Err(HubError::Invalid(
            "Tartarus V2 は 1 台だけ使用できます".into(),
        ));
    }
    #[cfg(not(windows))]
    let _ = (dev, events);
    #[cfg(windows)]
    let mut info = info;
    let path = profile::path()?;
    let config = Profile::load(&path)?;
    #[cfg(windows)]
    if matches!(engine::synapse_running(), Ok(false)) {
        info.firmware = mode::firmware(&dev).ok()
    }
    let mut state = Runtime {
        #[cfg(windows)]
        dev,
        #[cfg(windows)]
        events,
        #[cfg(windows)]
        id: info.id.clone(),
        config: config.clone(),
        path,
        closed: false,
        #[cfg(windows)]
        engine: None,
        #[cfg(windows)]
        owner: mode::Ownership::default(),
    };
    let mut note = None;
    if config.enabled {
        if let Err(e) = state.switch(&config) {
            let stopped = state.stop();
            state.disable()?;
            note = Some(match stopped {
                Ok(()) => format!("接続時の自動適用に失敗しました。{e}"),
                Err(restore) => format!("通常モードへの復帰に失敗しました。{restore}"),
            });
        }
    }
    let state = Arc::new(Mutex::new(state));
    *session = Arc::downgrade(&state);
    Ok(Driver { info, state, note })
}

fn capabilities(note: Option<&str>) -> Capabilities {
    devhub_core::tartarus::capabilities(note.unwrap_or(
        "この PC に保存します。Synapse を終了してからオンにしてください。既存の Razer ドライバーと DLL が必要です。",
    ))
}

fn snapshot(config: &Profile) -> DeviceState {
    DeviceState {
        profile: Default::default(),
        settings: [(ENABLE.into(), SettingValue::Bool(config.enabled))].into(),
        keyboard: Some(KeyboardState {
            keymap: vec![config.map.clone()],
            perf: vec![],
            advanced: vec![],
            macros: vec![],
        }),
        lighting: Default::default(),
        mouse: None,
        peq: None,
        unsaved: false,
    }
}
impl DeviceDriver for Driver {
    fn info(&self) -> DeviceInfo {
        self.info.clone()
    }
    fn caps(&self) -> Capabilities {
        capabilities(self.note.as_deref())
    }
    fn read(&self) -> HubResult<DeviceState> {
        Ok(snapshot(
            &self.state.lock().unwrap_or_else(|p| p.into_inner()).config,
        ))
    }
    fn apply(&self, change: &Change) -> HubResult<()> {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .apply(change)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_control_interface_is_registered() {
        let check = |page, usage| registry::match_device(0x1532, 0x022b, page, usage);
        assert_eq!(check(1, 2).unwrap().driver, DriverKind::TartarusV2);
        for (p, u) in [(1, 6), (1, 0), (1, 4), (12, 1)] {
            assert!(check(p, u).is_none());
        }
        assert!(registry::match_device(0x1532, 0x0244, 1, 2).is_none());
    }
    #[test]
    fn keypad_starts_disabled_without_unavailable_tabs() {
        let caps = capabilities(None);
        let state = snapshot(&Profile::default());
        assert_eq!(caps.keyboard.unwrap().layout.len(), 25);
        assert!(caps.mouse.is_none() && caps.lighting.is_empty());
        assert_eq!(state.settings[ENABLE], SettingValue::Bool(false));
        assert_eq!(state.keyboard.unwrap().keymap[0].len(), 25);
    }
}
