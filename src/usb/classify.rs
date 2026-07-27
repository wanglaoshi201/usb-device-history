use crate::usb::model::{UsbDeviceProfile, UsbEvidenceRecord};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DeviceKind {
    Storage,
    Input,
    Audio,
    Printer,
    Imaging,
    NetworkCommunication,
    Mobile,
    HubController,
    Security,
    #[default]
    Other,
}

impl DeviceKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Storage => "存储设备",
            Self::Input => "输入设备",
            Self::Audio => "音频设备",
            Self::Printer => "打印设备",
            Self::Imaging => "影像设备",
            Self::NetworkCommunication => "网络/通信设备",
            Self::Mobile => "手机/便携设备",
            Self::HubController => "USB Hub/控制器",
            Self::Security => "安全设备",
            Self::Other => "其他设备",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DevicePlacement {
    External,
    Internal,
    #[default]
    Unknown,
}

impl DevicePlacement {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::External => "外接设备",
            Self::Internal => "本机内置",
            Self::Unknown => "无法确认",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileDetails {
    pub kind: DeviceKind,
    pub placement: DevicePlacement,
    pub placement_reason: String,
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub driver_provider: Option<String>,
    pub driver_description: Option<String>,
    pub driver_version: Option<String>,
    pub driver_date: Option<String>,
    pub vid_vendor: Option<String>,
    pub chip_vendor: Option<String>,
    pub service: Option<String>,
    pub class_guid: Option<String>,
    pub hardware_ids: Vec<String>,
    pub compatible_ids: Vec<String>,
    pub parent_id: Option<String>,
    pub location: Option<String>,
    pub removal_policy: Option<String>,
}

/// 根据采集到的原始字段做保守分类；没有直接证据时保持“其他/无法确认”。
pub fn classify_fields(fields: &[(String, String)]) -> ProfileDetails {
    let values = |name: &str| {
        fields
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim().to_string())
            .filter(|value| !value.is_empty() && value != "未提供")
            .collect::<Vec<_>>()
    };
    let value = |name: &str| values(name).into_iter().next();
    let class = values("Class").join(" ").to_ascii_lowercase();
    let service = values("Service").join(" ").to_ascii_lowercase();
    let hardware = values("硬件 ID").join(" ").to_ascii_lowercase();
    let compatible = values("兼容 ID").join(" ").to_ascii_lowercase();
    let names = format!("{class} {service} {hardware} {compatible}");
    let fallback = format!(
        "{} {}",
        values("设备类别").join(" "),
        values("设备名称").join(" ")
    )
    .to_ascii_lowercase();
    let kind = if names.contains("mtp")
        || names.contains("ptp")
        || names.contains("subclass_42")
        || class.split_whitespace().any(|value| value == "wpd")
        || fallback.contains("android")
        || fallback.contains("iphone")
        || fallback.contains("phone")
        || fallback.contains("移动设备")
    {
        DeviceKind::Mobile
    } else if names.contains("usbstor")
        || class.split_whitespace().any(|value| value == "diskdrive")
    {
        DeviceKind::Storage
    } else if names.contains("hid") {
        DeviceKind::Input
    } else if names.contains("audio") {
        DeviceKind::Audio
    } else if names.contains("print") {
        DeviceKind::Printer
    } else if names.contains("image") || names.contains("camera") {
        DeviceKind::Imaging
    } else if names.contains("net") || names.contains("modem") {
        DeviceKind::NetworkCommunication
    } else if names.contains("hub") || names.contains("usbccgp") {
        DeviceKind::HubController
    } else if names.contains("smartcard") || names.contains("security") {
        DeviceKind::Security
    } else {
        DeviceKind::Other
    };
    let removal_policy = value("移除策略");
    let capabilities = value("设备能力");
    let (placement, placement_reason) = match removal_policy.as_deref() {
        Some("ExpectOrderlyRemoval" | "ExpectSurpriseRemoval") => (
            DevicePlacement::External,
            format!("移除策略：{}", removal_policy.as_deref().unwrap()),
        ),
        Some("ExpectNoRemoval")
            if capabilities
                .as_deref()
                .is_some_and(|value| !value.contains("REMOVABLE")) =>
        {
            (
                DevicePlacement::Internal,
                "移除策略为不可移除，且设备能力未声明可移除".to_string(),
            )
        }
        _ => (DevicePlacement::Unknown, "证据不足，无法确认".to_string()),
    };
    ProfileDetails {
        kind,
        placement,
        placement_reason,
        manufacturer: value("设备制造商"),
        model: value("设备型号").or_else(|| value("设备描述")),
        driver_provider: value("驱动提供商"),
        driver_description: value("驱动描述"),
        driver_version: value("驱动版本"),
        driver_date: value("驱动日期"),
        vid_vendor: value("VID 注册厂商"),
        chip_vendor: value("芯片/控制器厂商"),
        service: value("Service"),
        class_guid: value("Class GUID"),
        hardware_ids: values("硬件 ID"),
        compatible_ids: values("兼容 ID"),
        parent_id: value("父设备"),
        location: value("位置"),
        removal_policy,
    }
}

/// 用档案已关联的证据补充详情，避免在分类层重新发明设备归并规则。
pub fn enrich_profiles(profiles: &mut [UsbDeviceProfile], evidence: &[UsbEvidenceRecord]) {
    for profile in profiles {
        let fields = profile
            .evidence_ids
            .iter()
            .filter_map(|id| evidence.iter().find(|record| record.id == *id))
            .flat_map(|record| record.raw_fields.iter().cloned())
            .collect::<Vec<_>>();
        let mut details = classify_fields(&fields);
        details.vid_vendor = profile
            .vid
            .as_deref()
            .and_then(crate::vendors::lookup_vendor)
            .or(details.vid_vendor);
        profile.vendor_name = details.vid_vendor.clone();
        profile.category = Some(details.kind.as_str().to_string());
        profile.details = details;
    }
}
