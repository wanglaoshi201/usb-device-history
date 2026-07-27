use chrono::{DateTime, Utc};

use crate::app::{SourceState, SourceStatus};
use crate::usb::classify::DeviceKind;
use crate::usb::model::{ConnectionState, EvidenceAction, UsbDeepReport};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobileKind {
    Android,
    Apple,
    Portable,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct MobileProfile {
    pub usb_profile_id: usize,
    pub kind: MobileKind,
    pub display_name: String,
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub vid: Option<String>,
    pub pid: Option<String>,
    pub state: ConnectionState,
    pub first_seen: Option<DateTime<Utc>>,
    pub last_seen: Option<DateTime<Utc>>,
    pub evidence_ids: Vec<u64>,
}

#[derive(Debug, Clone)]
pub struct MobileHistoryEntry {
    pub usb_profile_id: usize,
    pub evidence_id: u64,
    pub time: Option<DateTime<Utc>>,
    pub action: EvidenceAction,
    pub source: String,
}

#[derive(Debug, Clone, Default)]
pub struct MobileScanReport {
    pub profiles: Vec<MobileProfile>,
    pub history: Vec<MobileHistoryEntry>,
    pub sources: Vec<SourceStatus>,
}

/// 从已经完成物理归并的 USB 档案派生手机视图，不进行第二次模糊归并。
pub fn build_mobile_report(deep: &UsbDeepReport) -> MobileScanReport {
    let mut profiles = Vec::new();
    let mut history = Vec::new();
    for profile in &deep.profiles {
        let text = format!(
            "{} {} {} {} {} {}",
            profile.display_name,
            profile.category.as_deref().unwrap_or(""),
            profile.details.manufacturer.as_deref().unwrap_or(""),
            profile.details.hardware_ids.join(" "),
            profile.details.compatible_ids.join(" "),
            profile.device_instances.join(" ")
        )
        .to_ascii_lowercase();
        let kind =
            if text.contains("android") || text.contains("adb") || text.contains("subclass_42") {
                Some(MobileKind::Android)
            } else if text.contains("iphone")
                || text.contains("apple")
                || profile.vid.as_deref() == Some("05AC")
            {
                Some(MobileKind::Apple)
            } else if profile.details.kind == DeviceKind::Mobile
                || text.contains("mtp")
                || text.contains("ptp")
            {
                Some(MobileKind::Portable)
            } else {
                None
            };
        let Some(kind) = kind else { continue };
        profiles.push(MobileProfile {
            usb_profile_id: profile.id,
            kind,
            display_name: profile.display_name.clone(),
            manufacturer: profile.details.manufacturer.clone(),
            model: profile.details.model.clone(),
            serial: profile.serial.clone(),
            vid: profile.vid.clone(),
            pid: profile.pid.clone(),
            state: profile.state,
            first_seen: profile.first_seen,
            last_seen: profile.last_seen,
            evidence_ids: profile.evidence_ids.clone(),
        });
        history.extend(profile.evidence_ids.iter().filter_map(|id| {
            deep.evidence
                .iter()
                .find(|record| record.id == *id)
                .map(|record| MobileHistoryEntry {
                    usb_profile_id: profile.id,
                    evidence_id: *id,
                    time: record.time,
                    action: record.action,
                    source: record.source_name.clone(),
                })
        }));
    }
    history.sort_by(|left, right| right.time.cmp(&left.time));
    let state = if profiles.is_empty() {
        SourceState::Empty
    } else {
        SourceState::Available
    };
    MobileScanReport {
        profiles,
        history,
        sources: vec![SourceStatus {
            name: "手机设备视图（由 USB/WPD 证据派生）",
            state,
            detail: Some(
                "库存无可靠时间时保持“未记录”，不会使用注册表写入时间代替连接时间".to_string(),
            ),
        }],
    }
}
