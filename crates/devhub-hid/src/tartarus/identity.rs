//! 複合 HID の各インターフェースではなく、現在接続中の USB 親ノードを識別する。

use devhub_core::{HubError, HubResult};
use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Get_Device_ID_ListW, CM_Get_Device_ID_List_SizeW,
    CM_Locate_DevNodeW, CM_GETIDLIST_FILTER_ENUMERATOR, CM_GETIDLIST_FILTER_PRESENT,
    CM_LOCATE_DEVNODE_NORMAL, CR_BUFFER_SMALL, CR_SUCCESS,
};
use windows_sys::Win32::Devices::Properties::{DEVPKEY_Device_ContainerId, DEVPROP_TYPE_GUID};

pub(super) fn identify() -> HubResult<(String, String)> {
    let ids = usb_ids()?;
    let (id, instance) = select_parent(&ids)?;
    let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
    let mut node = 0;
    // SAFETY: wide は終端 NUL 付き。列挙後に抜かれていれば通常の検索に失敗する。
    if unsafe { CM_Locate_DevNodeW(&mut node, wide.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) }
        != CR_SUCCESS
    {
        return Err(HubError::Disconnected);
    }

    let mut guid = GUID::from_u128(0);
    let mut ty = 0;
    let mut size = size_of::<GUID>() as u32;
    // SAFETY: 要求サイズは出力先 GUID のバイト数。型と実際の長さも照合する。
    let status = unsafe {
        CM_Get_DevNode_PropertyW(
            node,
            &DEVPKEY_Device_ContainerId,
            &mut ty,
            std::ptr::addr_of_mut!(guid).cast(),
            &mut size,
            0,
        )
    };
    if status != CR_SUCCESS
        || ty != DEVPROP_TYPE_GUID
        || size as usize != size_of::<GUID>()
        || (guid.data1, guid.data2, guid.data3, guid.data4) == (0, 0, 0, [0; 8])
    {
        return Err(HubError::Io(
            "Tartarus V2 のコンテナー ID を取得できません".into(),
        ));
    }
    Ok((format_guid(guid), instance))
}

fn usb_ids() -> HubResult<Vec<u16>> {
    let filter = windows_sys::w!("USB");
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    // サイズ取得と列挙の間に USB 機器が増えた場合のみ再試行する。
    for _ in 0..3 {
        let mut chars = 0;
        // SAFETY: filter は静的な終端 NUL 付き文字列。長さは UTF-16 コード単位。
        if unsafe { CM_Get_Device_ID_List_SizeW(&mut chars, filter, flags) } != CR_SUCCESS
            || chars == 0
        {
            break;
        }
        let mut ids = vec![0; chars as usize];
        // SAFETY: ids には chars 要素の書き込み領域がある。
        match unsafe { CM_Get_Device_ID_ListW(filter, ids.as_mut_ptr(), chars, flags) } {
            CR_SUCCESS => return Ok(ids),
            CR_BUFFER_SMALL => continue,
            _ => break,
        }
    }
    Err(HubError::Io("接続中の USB 機器を列挙できません".into()))
}

fn select_parent(ids: &[u16]) -> HubResult<(String, String)> {
    let mut found = None;
    for units in ids.split(|&c| c == 0).take_while(|s| !s.is_empty()) {
        let id = String::from_utf16_lossy(units);
        let Some((device, suffix)) = id.rsplit_once('\\') else {
            continue;
        };
        // 完全一致で &MI_00 などの子や、別製品・別列挙子を除く。
        if !device.eq_ignore_ascii_case(r"USB\VID_1532&PID_022B") {
            continue;
        }
        if found.is_some() {
            return Err(HubError::Invalid(
                "Tartarus V2 は 1 台だけ接続してください".into(),
            ));
        }
        if suffix.is_empty()
            || !suffix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'&' | b'_' | b'-'))
        {
            return Err(HubError::Invalid(
                "Tartarus V2 の USB インスタンス ID が不正です".into(),
            ));
        }
        let instance = suffix.to_ascii_lowercase().replace('&', "_");
        found = Some((id, instance));
    }
    found.ok_or(HubError::Disconnected)
}

fn format_guid(g: GUID) -> String {
    let [a, b, c, d, e, f, h, i] = g.data4;
    format!(
        "{{{:08X}-{:04X}-{:04X}-{a:02X}{b:02X}-{c:02X}{d:02X}{e:02X}{f:02X}{h:02X}{i:02X}}}",
        g.data1, g.data2, g.data3
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn select(ids: &[&str]) -> HubResult<(String, String)> {
        let multi: Vec<u16> = ids
            .iter()
            .flat_map(|id| id.encode_utf16().chain([0]))
            .chain([0])
            .collect();
        select_parent(&multi)
    }

    #[test]
    fn normalizes_only_the_physical_instance() {
        let parent = r"Usb\Vid_1532&Pid_022b\7&0ABCdef&0&3";
        let (id, instance) = select(&[
            r"USB\VID_1532&PID_022B&MI_01\7&0ABCdef&0&3",
            r"HID\VID_1532&PID_022B\Other",
            r"USB\VID_1532&PID_0244\Other",
            parent,
        ])
        .unwrap();
        assert_eq!(id, parent);
        assert_eq!(instance, "7_0abcdef_0_3");
    }

    #[test]
    fn rejects_missing_ambiguous_and_invalid_instances() {
        assert!(select(&[r"USB\VID_1532&PID_022B&MI_00\A"]).is_err());
        assert!(select(&[r"USB\VID_1532&PID_022B\A", r"USB\VID_1532&PID_022B\B"]).is_err());
        assert!(select(&[r"USB\VID_1532&PID_022B\"]).is_err());
        assert!(select(&[r"USB\VID_1532&PID_022B\.."]).is_err());
    }

    #[test]
    fn formats_container_id_with_braces_in_guid_field_order() {
        let guid = GUID::from_u128(0x00ab1234_0567_8bcd_00ef_fedcba987654);
        assert_eq!(format_guid(guid), "{00AB1234-0567-8BCD-00EF-FEDCBA987654}");
    }
}
