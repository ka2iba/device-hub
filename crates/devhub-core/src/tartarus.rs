//! Tartarus V2 の既定キーを、Windows 上で 1 キーずつ置換するための変換表。
//! https://dl.razerzone.com/master-guides/RazerSynapse3/TartarusV2-00000555-en.pdf#page=9

use crate::{keys, section, Capabilities, KeyAction, KeyboardCaps, LayoutKey, SettingSpec};

pub const ENABLE: &str = "host_keymap";

pub fn capabilities(help: &str) -> Capabilities {
    Capabilities {
        keyboard: Some(caps()),
        settings: vec![SettingSpec::toggle(
            ENABLE,
            section::KEYMAP,
            "Device HUB の起動中にキーを変換",
        )
        .help(help)],
        ..Capabilities::empty()
    }
}

// 保存順もこの順。各値は素のキーパッドが送る Keyboard/Keypad usage。
// ホイールはマウスの別インターフェース。斜め入力は方向キー 2 個の同時押し。
pub const INPUTS: [u16; 25] = [
    0x1e, 0x1f, 0x20, 0x21, 0x22, // 01–05: 1 2 3 4 5
    0x2b, 0x14, 0x1a, 0x08, 0x15, // 06–10: Tab Q W E R
    0x39, 0x04, 0x16, 0x07, 0x09, // 11–15: Caps A S D F
    0xe1, 0x1d, 0x1b, 0x06, // 16–19: 左 Shift Z X C
    0x2c, 0xe2, // 20: Space, 丸ボタン: 左 Alt
    0x52, 0x51, 0x50, 0x4f, // 十字キー: ↑ ↓ ← →
];

pub fn caps() -> KeyboardCaps {
    let layout = INPUTS
        .iter()
        .enumerate()
        .map(|(i, &id)| {
            let (x, y, w, label) = match i {
                0..=18 => ((i % 5) as f32, (i / 5) as f32, 1., format!("{:02}", i + 1)),
                19 => (4.35, 3.25, 1.65, "20".into()),
                20 => (5.35, 0., 1.35, "丸ボタン".into()),
                21 => (6.35, 1.1, 1., "十字↑".into()),
                22 => (6.35, 3.1, 1., "十字↓".into()),
                23 => (5.35, 2.1, 1., "十字←".into()),
                24 => (7.35, 2.1, 1., "十字→".into()),
                _ => unreachable!(),
            };
            LayoutKey {
                id,
                x,
                y,
                w,
                h: 1.,
                label,
            }
        })
        .collect();
    let mut basic = keys::basic_group();
    basic.keys.retain(|k| scan_code(k.code).is_some());
    KeyboardCaps {
        layout,
        factory_keymap: Some(defaults()),
        layers: vec!["通常".into()],
        catalog: vec![basic],
        combos: false,
        perf: None,
        advanced: vec![],
        macros: None,
    }
}

pub fn defaults() -> Vec<KeyAction> {
    INPUTS
        .iter()
        .map(|&id| KeyAction::Code(id.into()))
        .collect()
}

// HID usage → Windows Scan 1 Make。E0 は上位バイトに保持。Pause の E1 列は扱わない。
// https://learn.microsoft.com/en-us/windows/win32/inputdev/about-keyboard-input
pub fn scan_code(usage: u32) -> Option<u16> {
    let u = u16::try_from(usage).ok()?;
    Some(match u {
        0x04..=0x1d => [
            0x1e, 0x30, 0x2e, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31,
            0x18, 0x19, 0x10, 0x13, 0x1f, 0x14, 0x16, 0x2f, 0x11, 0x2d, 0x15, 0x2c,
        ][usize::from(u - 0x04)],
        0x1e..=0x27 => 0x02 + (u - 0x1e), // 1–0
        0x28..=0x31 => {
            [0x1c, 0x01, 0x0e, 0x0f, 0x39, 0x0c, 0x0d, 0x1a, 0x1b, 0x2b][usize::from(u - 0x28)]
        }
        0x33..=0x39 => [0x27, 0x28, 0x29, 0x33, 0x34, 0x35, 0x3a][usize::from(u - 0x33)],
        0x3a..=0x43 => 0x3b + (u - 0x3a), // F1–F10
        0x44 => 0x57,
        0x45 => 0x58,
        0x46 => 0xe037,
        0x47 => 0x46,
        0x49..=0x52 => [
            0xe052, 0xe047, 0xe049, 0xe053, 0xe04f, 0xe051, 0xe04d, 0xe04b, 0xe050, 0xe048,
        ][usize::from(u - 0x49)],
        0x53..=0x63 => [
            0x45, 0xe035, 0x37, 0x4a, 0x4e, 0xe01c, 0x4f, 0x50, 0x51, 0x4b, 0x4c, 0x4d, 0x47, 0x48,
            0x49, 0x52, 0x53,
        ][usize::from(u - 0x53)],
        0x64 => 0x56,
        0x65 => 0xe05d,
        0x68..=0x72 => 0x64 + (u - 0x68), // F13–F23
        0x73 => 0x76,                     // F24
        0x87..=0x8b => [0x73, 0x70, 0x7d, 0x79, 0x7b][usize::from(u - 0x87)], // JIS
        0xe0..=0xe7 => {
            [0x1d, 0x2a, 0x38, 0xe05b, 0xe01d, 0x36, 0xe038, 0xe05c][usize::from(u - 0xe0)]
        }
        _ => return None,
    })
}
