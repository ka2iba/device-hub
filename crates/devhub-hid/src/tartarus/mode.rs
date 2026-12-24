//! Tartarus V2 の FW・モード用 feature report。MI_02 を開いた呼び出し側が
//! 同一ハンドルの操作を直列化し、使用後のモード復元も担当する。

use devhub_core::{HubError, HubResult};
#[cfg(windows)]
use hidapi::HidDevice;
#[cfg(windows)]
use std::time::Duration;

const FW: u8 = 0x81;
const GET_MODE: u8 = 0x84;
const SET_MODE: u8 = 0x04;
type Report = [u8; 91]; // report ID 0 + 本体 90 バイト

/// DLL の有無と独立して、この接続でモード復元が必要かを保持する。
/// 設定送信後に読み戻しだけが失敗した場合も復元の対象とする。
#[derive(Default)]
pub(super) struct Ownership {
    pending: bool,
}

impl Ownership {
    pub(super) fn enter(&mut self, switch: impl FnOnce() -> HubResult<()>) -> HubResult<()> {
        self.pending = true;
        switch()
    }

    pub(super) fn hand_off(&mut self) {
        self.pending = false;
    }

    pub(super) fn restore(
        &mut self,
        synapse: impl FnOnce() -> HubResult<bool>,
        normal: impl FnOnce() -> HubResult<()>,
    ) -> HubResult<()> {
        if self.pending {
            if !synapse()? {
                normal()?;
            }
            // Synapse が管理を引き継いだか、モード 0 の読み戻しまで成功した。
            self.hand_off();
        }
        Ok(())
    }
}

fn checksum(body: &[u8]) -> u8 {
    body[2..88].iter().fold(0, |sum, byte| sum ^ byte)
}

fn request(command: u8, arg: u8) -> Report {
    let mut report = [0; 91];
    let body = &mut report[1..];
    body[1] = 0xff;
    body[5] = 2;
    body[7] = command;
    body[8] = arg;
    body[88] = checksum(body);
    report
}

fn parse(report: &Report, len: usize, command: u8) -> HubResult<[u8; 2]> {
    // hidapi 2.6.7 の Windows 実装は ID 0 の場合、OS の受信長に 1 を足す。
    // ID 込みで返すドライバでは 92 になり得るため、返却長でスライスしない。
    if len != report.len() && !(cfg!(windows) && len == report.len() + 1) {
        return Err(HubError::Protocol(format!(
            "Tartarus V2 の応答長が不正です ({len})"
        )));
    }
    let body = &report[1..];
    if report[0] != 0 || body[1..8] != [0xff, 0, 0, 0, 2, 0, command] {
        return Err(HubError::Protocol(
            "Tartarus V2 の応答が要求と一致しません".into(),
        ));
    }
    if body[0] != 2 {
        return Err(HubError::Protocol(format!(
            "Tartarus V2 のコマンド {command:02X} が失敗しました (状態 {:02X})",
            body[0]
        )));
    }
    if body[88] != checksum(body) {
        return Err(HubError::Protocol(
            "Tartarus V2 の応答チェックサムが不正です".into(),
        ));
    }
    Ok([body[8], body[9]])
}

#[cfg(windows)]
fn exchange(dev: &HidDevice, command: u8, arg: u8) -> HubResult<[u8; 2]> {
    dev.send_feature_report(&request(command, arg))
        .map_err(|e| HubError::Io(format!("Tartarus V2 feature write: {e}")))?;
    std::thread::sleep(Duration::from_millis(2));
    let mut reply = [0; 91];
    let len = dev
        .get_feature_report(&mut reply)
        .map_err(|e| HubError::Io(format!("Tartarus V2 feature read: {e}")))?;
    parse(&reply, len, command)
}

#[cfg(windows)]
pub(super) fn firmware(dev: &HidDevice) -> HubResult<String> {
    let [major, minor] = exchange(dev, FW, 0)?;
    Ok(format!("{major}.{minor}"))
}

#[cfg(windows)]
pub(super) fn get(dev: &HidDevice) -> HubResult<u8> {
    match exchange(dev, GET_MODE, 0)? {
        [mode @ (0 | 3), 0] => Ok(mode),
        _ => Err(HubError::Protocol(
            "Tartarus V2 のモードが未対応です".into(),
        )),
    }
}

#[cfg(windows)]
pub(super) fn set(dev: &HidDevice, mode: u8) -> HubResult<()> {
    if !matches!(mode, 0 | 3) {
        return Err(HubError::Invalid(
            "Tartarus V2 のモードは 0 または 3 を指定してください".into(),
        ));
    }
    exchange(dev, SET_MODE, mode)?;
    if get(dev)? != mode {
        return Err(HubError::Protocol(
            "Tartarus V2 のモード変更が反映されませんでした".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_retries_after_engine_removal_until_confirmed() {
        let mut owner = Ownership::default();
        owner.enter(|| Ok(())).unwrap();
        let idle = || Ok(false);
        assert!(owner.restore(idle, || Err(HubError::Disconnected)).is_err());
        assert!(owner.pending);
        // プロセス照会に失敗しても所有権は捨てない。
        assert!(owner
            .restore(|| Err(HubError::Disconnected), || panic!())
            .is_err());
        let mut calls = 0;
        owner
            .restore(idle, || {
                calls += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(calls, 1);
        owner.restore(|| panic!(), || panic!()).unwrap();
    }

    #[test]
    fn failed_entry_still_needs_cleanup_unless_synapse_takes_over() {
        let mut owner = Ownership::default();
        assert!(owner.enter(|| Err(HubError::Disconnected)).is_err());
        assert!(owner.pending);
        owner.restore(|| Ok(true), || panic!()).unwrap();
        assert!(!owner.pending);
    }

    #[test]
    fn requests_have_id_zero_and_correct_xor() {
        for (cmd, arg, xor) in [
            (FW, 0, 0x83),
            (GET_MODE, 0, 0x86),
            (SET_MODE, 3, 5),
            (SET_MODE, 0, 6),
        ] {
            let frame = request(cmd, arg);
            assert_eq!(&frame[..11], &[0, 0, 0xff, 0, 0, 0, 2, 0, cmd, arg, 0]);
            assert_eq!(&frame[11..89], &[0; 78]);
            assert_eq!(&frame[89..], &[xor, 0]);
        }
    }

    #[test]
    fn accepts_firmware_reply_and_rejects_mismatches() {
        let mut reply = [0; 91];
        reply[..11].copy_from_slice(&[0, 2, 0xff, 0, 0, 0, 2, 0, 0x81, 1, 0]);
        reply[89] = 0x82;
        assert_eq!(parse(&reply, 91, FW).unwrap(), [1, 0]);
        assert_eq!(parse(&reply, 92, FW).is_ok(), cfg!(windows));
        assert!(parse(&reply, 90, FW).is_err());
        assert!(parse(&reply, 93, FW).is_err());
        assert!(parse(&reply, 91, GET_MODE).is_err());
        for i in [0, 1, 2, 6, 7, 8, 9, 88, 89] {
            let mut invalid = reply;
            invalid[i] ^= 1;
            assert!(parse(&invalid, 91, FW).is_err());
        }
    }
}
