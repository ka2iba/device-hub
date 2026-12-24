//! mapping_engine 1.3.17.2 の割り当て形式。保存済みの Synapse データは入力にしない。
use super::keymap;
use devhub_core::KeyAction;
use md5::{Digest, Md5};
use serde_json::{json, Value};

fn engine(rows: Vec<Value>) -> Value {
    // キー順を正規化した UTF-8 の JSON に対する互換性用チェックサム。
    // serde_json の preserve_order が workspace の機能統合で有効になる場合も同じ結果にする。
    let mut obj = json!({"mappings":rows});
    obj.sort_all_objects();
    let sum = Md5::digest(obj.to_string().as_bytes());
    obj["hash"] = json!(format!("{sum:x}"));
    obj
}

pub(super) fn encode(map: &[KeyAction], version: u64) -> String {
    const PROFILE: &str = "e6f3f142-28ee-4c86-a51b-d2714abbc410";
    json!({
        "version":version, "schemaVersion":14, "category":"KEYPAD",
        "vendorId":0x1532, "productId":0x022b, "bluetoothLE":false,
        "reportIDs":{"4":"razerKeyReportID","5":"hardwareEventReportID"},
        "activeProfile":PROFILE,
        "profiles":[{"guid":PROFILE,"name":"Device HUB","directionMode":1,
           "mappings":[], "appEngine":engine(keymap::records(map))}],
        "defaultMappings":{"appEngine":engine(vec![])}
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn application_payload_is_canonical() {
        let mut keys = keymap::defaults();
        keys[0] = KeyAction::Code(0x24);
        keys[21] = KeyAction::Code(0x25);
        let data: Value = serde_json::from_str(&encode(&keys, 7)).unwrap();
        assert_eq!(
            data["defaultMappings"]["appEngine"]["hash"],
            "de2ccb2014607a84df08306567cd96f0"
        );
        assert_eq!(
            data["profiles"][0]["appEngine"]["hash"],
            "e8fa805066da83182bcefb5aa3a96e57"
        );
        assert_eq!(data["version"], 7);
        assert_eq!(data["activeProfile"], data["profiles"][0]["guid"]);
    }
}
