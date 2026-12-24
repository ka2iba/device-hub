//! 読み取りのみの既定動作では、変換が未設定の一時 APPDATA を使う。
//! --test は明示的に要求された 2 キーを一時適用。Enter で解除。
use devhub_core::{Change, DriverKind, KeyAction, SettingValue};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let test = std::env::args().nth(1).as_deref() == Some("--test");
    let tmp = std::env::temp_dir().join(format!(
        "devhub-pad-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir(&tmp)?;
    std::env::set_var("APPDATA", &tmp);
    let result = run(test);
    devhub_hid::shutdown_host_mappings();
    let _ = std::fs::remove_file(tmp.join("DeviceHub/tartarus-v2.json"));
    let _ = std::fs::remove_dir(tmp.join("DeviceHub"));
    let _ = std::fs::remove_dir(tmp);
    result
}
fn run(test: bool) -> Result<(), Box<dyn std::error::Error>> {
    let hub = devhub_hid::connect_with_host_mappings()?;
    let list = hub
        .scan()?
        .into_iter()
        .filter(|d| d.driver == DriverKind::TartarusV2)
        .collect::<Vec<_>>();
    if list.len() != 1 {
        return Err(format!("Tartarus V2 detected {}", list.len()).into());
    }
    let pad = hub.driver(&list[0].id)?;
    println!(
        "Tartarus V2 firmware {:?}, {} keys, enabled {:?}",
        pad.info().firmware,
        pad.caps().keyboard.unwrap().layout.len(),
        pad.read()?.settings["host_keymap"]
    );
    if !test {
        return Ok(());
    }
    for (key, code) in [(0, 0x24), (21, 0x25)] {
        pad.apply(&Change::KeyMap {
            layer: 0,
            key,
            action: KeyAction::Code(code),
        })?;
    }
    let toggle = |on| {
        pad.apply(&Change::Setting {
            id: "host_keymap".into(),
            value: SettingValue::Bool(on),
        })
    };
    toggle(true)?;
    println!("READY 01 -> 7, UP -> 8. Press Enter to restore.");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = std::io::stdin().read_line(&mut text);
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(std::time::Duration::from_secs(150));
    toggle(false)?;
    println!("normal mode restored");
    Ok(())
}
