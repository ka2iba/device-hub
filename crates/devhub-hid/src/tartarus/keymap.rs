//! Tartarus V2 の割り当て検証・編集とホスト用の変換レコード。

pub(super) use devhub_core::tartarus::defaults;
use devhub_core::tartarus::{scan_code, INPUTS};
use devhub_core::{Change, HubError, HubResult, KeyAction};

pub(super) fn validate(map: &[KeyAction]) -> HubResult<()> {
    if map.len() != INPUTS.len() {
        return Err(HubError::Invalid(
            "Tartarus V2 のキー割り当ては 25 件必要です".into(),
        ));
    }
    for action in map {
        match action {
            KeyAction::None | KeyAction::Transparent => (),
            KeyAction::Code(u) if scan_code(*u).is_some() => (),
            _ => {
                return Err(HubError::Invalid(
                    "Tartarus V2 で扱えないキー割り当てです".into(),
                ))
            }
        }
    }
    Ok(())
}

pub(super) fn edit(current: &[KeyAction], change: &Change) -> HubResult<Vec<KeyAction>> {
    match change {
        Change::KeyMapReset { layer: 0 } => Ok(defaults()),
        Change::KeyMap {
            layer: 0,
            key,
            action,
        } => {
            let mut map = current.to_vec();
            let slot = map
                .get_mut(*key)
                .ok_or_else(|| HubError::Invalid("キー番号が範囲外です".into()))?;
            *slot = *action;
            validate(&map)?;
            Ok(map)
        }
        Change::KeyMap { .. } | Change::KeyMapReset { .. } => {
            Err(HubError::Invalid("レイヤー番号が範囲外です".into()))
        }
        _ => Err(HubError::Unsupported("Tartarus V2 keymap")),
    }
}

/// このデバイス由来の押下だけを解決する。None は素通し、0 は抑止、それ以外は置換先。
#[cfg(any(windows, test))]
pub(super) fn resolve(map: &[KeyAction], scan: u16) -> Option<u16> {
    if map.len() != INPUTS.len() {
        return None;
    }
    let i = INPUTS
        .iter()
        .position(|&u| scan_code(u.into()) == Some(scan))?;
    match map[i] {
        KeyAction::None => Some(0),
        KeyAction::Code(u) => scan_code(u).filter(|&target| target != scan),
        _ => None,
    }
}

/// mapping_engine 用。未変更キーは登録せず、変更したキーだけ押下と解放を対にする。
#[cfg(any(windows, test))]
pub(super) fn records(map: &[KeyAction]) -> Vec<serde_json::Value> {
    use serde_json::json;

    let mut rows = Vec::new();
    for source in INPUTS.into_iter().filter_map(|u| scan_code(u.into())) {
        let Some(target) = resolve(map, source) else {
            continue;
        };
        for edge in [0u8, 1] {
            // bit 0 は解放、bit 1 は E0。入力と出力の拡張フラグは独立。
            let flag = |scan: u16| edge | if scan >> 8 == 0xe0 { 2 } else { 0 };
            let output = if target == 0 {
                json!({"type": "disabled"})
            } else {
                json!({
                    "type": "keyboard",
                    "scancode": target & 0xff,
                    "flag": flag(target),
                })
            };
            rows.push(json!({
                "input": {
                    "type": "keyboard",
                    "scancode": source & 0xff,
                    "hypershift": false,
                    "flag": flag(source),
                },
                "output": output,
            }));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use devhub_core::tartarus::caps;
    use std::collections::HashSet;

    #[test]
    fn records_only_pair_changed_keys_and_keep_extension_bits_separate() {
        use serde_json::json;
        let mut map = defaults();
        assert!(records(&map).is_empty());
        map[0] = KeyAction::Transparent;
        map[15] = KeyAction::Code(0xe0); // 左 Shift → 左 Ctrl
        map[19] = KeyAction::Code(0xe4); // Space → 右 Ctrl
        map[21] = KeyAction::Code(0x1a); // ↑ → W
        let rows = records(&map);
        assert_eq!(rows.len(), 6);
        let expected = [(42, 0, 29, 0), (57, 0, 29, 2), (72, 2, 17, 0)];
        for (pair, (from, src_flag, to, dst_flag)) in rows.chunks_exact(2).zip(expected) {
            for (edge, row) in pair.iter().enumerate() {
                assert_eq!(
                    *row,
                    json!({
                        "input": {"type":"keyboard","scancode":from,"hypershift":false,"flag":src_flag + edge},
                        "output": {"type":"keyboard","scancode":to,"flag":dst_flag + edge},
                    })
                );
            }
        }
    }

    #[test]
    fn disabled_direction_suppresses_both_edges() {
        let mut map = defaults();
        map[24] = KeyAction::None;
        let rows = records(&map);
        assert_eq!(rows.len(), 2);
        for (edge, row) in rows.iter().enumerate() {
            assert_eq!(row["input"]["scancode"], 0x4d);
            assert_eq!(row["input"]["flag"], 2 + edge);
            assert_eq!(row["output"], serde_json::json!({"type":"disabled"}));
        }
    }

    #[test]
    fn factory_inputs_are_distinct_and_pass_through() {
        let c = caps();
        let mut map = defaults();
        validate(&map).unwrap();
        let inputs = [
            0x02, 0x03, 0x04, 0x05, 0x06, 0x0f, 0x10, 0x11, 0x12, 0x13, 0x3a, 0x1e, 0x1f, 0x20,
            0x21, 0x2a, 0x2c, 0x2d, 0x2e, 0x39, 0x38, 0xe048, 0xe050, 0xe04b, 0xe04d,
        ];
        assert_eq!(c.layout.len(), inputs.len());
        assert_eq!(c.layout[19].label, "20");
        for (i, scan) in inputs.into_iter().enumerate() {
            let code = u32::from(c.layout[i].id);
            assert!(c.code_label(code).is_some());
            assert_eq!(map[i], KeyAction::Code(code));
            assert_eq!(scan_code(code), Some(scan));
            assert_eq!(resolve(&map, scan), None);
            map[i] = KeyAction::None;
            assert_eq!(resolve(&map, scan), Some(0));
            map[i] = KeyAction::Transparent;
            assert_eq!(resolve(&map, scan), None);
        }
    }

    #[test]
    fn catalog_matches_encodable_targets() {
        let c = caps();
        let mut scans = HashSet::new();
        let mut usages = HashSet::new();
        for k in &c.catalog[0].keys {
            let scan = scan_code(k.code).unwrap();
            assert_ne!(scan, 0);
            assert!(scans.insert(scan));
            assert!(usages.insert(k.code));
        }
        for code in 0..=0xff {
            assert_eq!(usages.contains(&code), scan_code(code).is_some());
        }
        assert_eq!(scan_code(0x44), Some(0x57));
        assert_eq!(scan_code(0x68), Some(0x64));
        assert_eq!(scan_code(0x73), Some(0x76));
        assert_eq!(scan_code(0x8b), Some(0x7b));
        assert_eq!(scan_code(0xe0), Some(0x1d));
        assert_eq!(scan_code(0xe4), Some(0xe01d));
        assert_eq!(scan_code(0x58), Some(0xe01c));
    }

    #[test]
    fn remap_is_scoped_to_source_and_resettable() {
        let base = defaults();
        let map = edit(
            &base,
            &Change::KeyMap {
                layer: 0,
                key: 21,
                action: KeyAction::Code(0xe6),
            },
        )
        .unwrap();
        assert_eq!(resolve(&map, 0xe048), Some(0xe038));
        assert_eq!(resolve(&map, 0x48), None); // テンキー 8
        assert_eq!(resolve(&map, 0xe050), None);
        assert_eq!(resolve(&base, 0xe048), None);
        assert_eq!(edit(&map, &Change::KeyMapReset { layer: 0 }).unwrap(), base);
    }

    #[test]
    fn invalid_or_unsupported_edits_do_not_replace_input() {
        let mut map = defaults();
        for bad in [
            KeyAction::Code(0),
            KeyAction::Code(0x48),
            KeyAction::Code(0x10004),
            KeyAction::Macro(0),
            KeyAction::Combo { mods: 1, code: 4 },
        ] {
            assert!(edit(
                &map,
                &Change::KeyMap {
                    layer: 0,
                    key: 0,
                    action: bad
                }
            )
            .is_err());
            map[0] = bad;
            assert!(validate(&map).is_err());
            assert_eq!(resolve(&map, 2), None);
        }
        assert!(edit(&map, &Change::KeyMapReset { layer: 1 }).is_err());
        assert!(edit(
            &map,
            &Change::KeyMap {
                layer: 0,
                key: 25,
                action: KeyAction::None
            }
        )
        .is_err());
        map[0] = KeyAction::None;
        assert!(validate(&map[..24]).is_err());
        assert_eq!(resolve(&map[..24], 2), None);
    }
}
