//! 跨注册表、日志与卷信息来源的 USB 证据数据结构。

use chrono::{DateTime, Utc};

/// 证据所描述的 USB 生命周期动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EvidenceAction {
    Present,
    Installed,
    Connected,
    Disconnected,
    Mounted,
    ShellAccess,
    Seen,
}

impl EvidenceAction {
    /// 返回供界面显示的动作名称。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Present => "当前在线",
            Self::Installed => "安装",
            Self::Connected => "连接",
            Self::Disconnected => "断开",
            Self::Mounted => "挂载",
            Self::ShellAccess => "文件访问痕迹",
            Self::Seen => "设备出现痕迹",
        }
    }
}

/// 证据与设备档案之间的关联可信度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AssociationConfidence {
    Indirect,
    High,
    Confirmed,
}

impl AssociationConfidence {
    /// 返回供界面显示的可信度名称。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Indirect => "间接证据",
            Self::High => "高可信",
            Self::Confirmed => "已确认",
        }
    }
}

/// 单条来源证据，保留原始时间文本以便复核解析结果。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UsbEvidenceRecord {
    /// 扫描内证据编号；`0` 表示尚未由关联器分配，不能作为关系键。
    ///
    /// 关联器输出前必须将其改为从 `1` 开始的唯一值，供档案和时间线关联。
    pub id: u64,
    pub action: EvidenceAction,
    pub original_time: Option<String>,
    pub time: Option<DateTime<Utc>>,
    pub vid: Option<String>,
    pub pid: Option<String>,
    pub serial: Option<String>,
    pub device_instance: Option<String>,
    pub container_id: Option<String>,
    pub storage_id: Option<String>,
    pub volume_guid: Option<String>,
    pub drive_letter: Option<String>,
    pub volume_label: Option<String>,
    pub user_sid: Option<String>,
    pub user_name: Option<String>,
    pub source_name: String,
    pub source_locator: String,
    pub source_record_id: Option<String>,
    pub raw_fields: Vec<(String, String)>,
    pub warning: Option<String>,
}

impl UsbEvidenceRecord {
    /// 新建一条未编号证据；关联器必须在输出前把 `id` 设为从 `1` 开始的唯一值。
    ///
    /// 采集器随后按来源补充可取得的设备标识。
    pub fn new(
        action: EvidenceAction,
        time: Option<DateTime<Utc>>,
        source_name: impl Into<String>,
        source_locator: impl Into<String>,
    ) -> Self {
        Self {
            id: 0,
            action,
            original_time: None,
            time,
            vid: None,
            pid: None,
            serial: None,
            device_instance: None,
            container_id: None,
            storage_id: None,
            volume_guid: None,
            drive_letter: None,
            volume_label: None,
            user_sid: None,
            user_name: None,
            source_name: source_name.into(),
            source_locator: source_locator.into(),
            source_record_id: None,
            raw_fields: Vec::new(),
            warning: None,
        }
    }

    /// 设置来源提供的设备实例路径。
    pub fn with_device_instance(mut self, device_instance: impl Into<String>) -> Self {
        self.device_instance = Some(device_instance.into());
        self
    }

    /// 保存尚未标准化前的原始时间文本。
    pub fn with_original_time(mut self, original_time: impl Into<String>) -> Self {
        self.original_time = Some(original_time.into());
        self
    }
}

/// 最近已知的 USB 连接状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Present,
    NotPresent,
    Connected,
    Disconnected,
    Unknown,
}

/// 归并后的物理 USB 设备档案。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbDeviceProfile {
    pub id: usize,
    pub display_name: String,
    pub category: Option<String>,
    pub vendor_name: Option<String>,
    pub vid: Option<String>,
    pub pid: Option<String>,
    pub serial: Option<String>,
    pub device_instances: Vec<String>,
    pub container_ids: Vec<String>,
    pub first_seen: Option<DateTime<Utc>>,
    pub last_seen: Option<DateTime<Utc>>,
    pub state: ConnectionState,
    pub highest_confidence: AssociationConfidence,
    pub evidence_ids: Vec<u64>,
    pub conflict: Option<String>,
    pub details: crate::usb::classify::ProfileDetails,
}

/// 时间线中一条证据与设备档案的关联结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbTimelineEvent {
    pub evidence_id: u64,
    pub profile_id: Option<usize>,
    pub confidence: Option<AssociationConfidence>,
    pub association_reason: String,
    pub conflict: Option<String>,
    pub paired_evidence_id: Option<u64>,
    pub duration_seconds: Option<i64>,
}

/// 深度分析输出，包含原始证据、设备归并与时间线。
#[derive(Debug, Clone, Default)]
pub struct UsbDeepReport {
    pub evidence: Vec<UsbEvidenceRecord>,
    pub profiles: Vec<UsbDeviceProfile>,
    pub timeline: Vec<UsbTimelineEvent>,
    pub unmatched_evidence_ids: Vec<u64>,
}
