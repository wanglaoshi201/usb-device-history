use crate::vendors::{lookup_vendor, parse_vid_pid};
use chrono::{DateTime, Utc};
use winreg::RegKey;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DeviceCategory {
    Storage,
    Input,
    Audio,
    Mobile,
    Hub,
    Other,
}

impl DeviceCategory {
    pub fn as_str(&self) -> &str {
        match self {
            DeviceCategory::Storage => "存储设备",
            DeviceCategory::Input => "输入设备",
            DeviceCategory::Audio => "音频设备",
            DeviceCategory::Mobile => "移动设备",
            DeviceCategory::Hub => "USB 集线器",
            DeviceCategory::Other => "其他设备",
        }
    }
}

#[derive(Debug, Clone)]
pub struct UsbDevice {
    pub vendor_product: String,
    pub serial_number: String,
    pub friendly_name: Option<String>,
    pub device_desc: Option<String>,
    pub vid: Option<String>,
    pub pid: Option<String>,
    pub vendor_name: Option<String>,
    pub install_time: Option<DateTime<Utc>>,
    pub install_time_source: Option<&'static str>,
    pub drive_letter: Option<String>,
    pub device_category: DeviceCategory,
    pub container_id: Option<String>,
    pub parent_id: Option<String>,
    pub class_guid: Option<String>,
}

impl UsbDevice {
    pub fn from_registry(
        category: String,
        device_type: String,
        serial: String,
        key: &RegKey,
    ) -> Self {
        let (vid, pid) = parse_vid_pid(&device_type);
        let vendor_name = vid.as_ref().and_then(|v| lookup_vendor(v));
        let friendly_name: Option<String> = key.get_value("FriendlyName").ok();
        let device_desc: Option<String> = key.get_value("DeviceDesc").ok();
        let class: Option<String> = key.get_value("Class").ok();
        let container_id = key.get_value("ContainerID").ok();
        let parent_id = key
            .get_value("ParentIdPrefix")
            .or_else(|_| key.get_value("ParentId"))
            .ok();
        let class_guid = key.get_value("ClassGUID").ok();

        // Determine device category
        let device_category = Self::categorize(
            &category,
            &device_type,
            &friendly_name,
            &device_desc,
            &class,
        );

        Self {
            vendor_product: device_type,
            serial_number: serial,
            friendly_name,
            device_desc,
            vid,
            pid,
            vendor_name,
            install_time: None,
            install_time_source: None,
            drive_letter: None,
            device_category,
            container_id,
            parent_id,
            class_guid,
        }
    }

    /// 构造不依赖真实注册表的库存设备，供证据转换和纯单元测试使用。
    pub fn from_parts_for_evidence(
        vendor_product: String,
        serial_number: String,
        friendly_name: Option<String>,
    ) -> Self {
        let (vid, pid) = parse_vid_pid(&vendor_product);
        let vendor_name = vid.as_ref().and_then(|value| lookup_vendor(value));
        Self {
            vendor_product,
            serial_number,
            friendly_name,
            device_desc: None,
            vid,
            pid,
            vendor_name,
            install_time: None,
            install_time_source: None,
            drive_letter: None,
            device_category: DeviceCategory::Other,
            container_id: None,
            parent_id: None,
            class_guid: None,
        }
    }

    /// 返回用于列表显示和去重质量判断的最佳可用名称。
    pub fn display_name(&self) -> &str {
        self.friendly_name
            .as_deref()
            .or(self.device_desc.as_deref())
            .unwrap_or("未知 USB 设备")
    }

    fn categorize(
        category: &str,
        device_type: &str,
        friendly_name: &Option<String>,
        device_desc: &Option<String>,
        class: &Option<String>,
    ) -> DeviceCategory {
        let full_text = format!(
            "{} {} {} {} {}",
            category,
            device_type,
            friendly_name.as_deref().unwrap_or(""),
            device_desc.as_deref().unwrap_or(""),
            class.as_deref().unwrap_or("")
        )
        .to_lowercase();

        // Storage devices
        if full_text.contains("storage")
            || full_text.contains("disk")
            || full_text.contains("drive")
            || full_text.contains("usbstor")
            || full_text.contains("mass storage")
        {
            return DeviceCategory::Storage;
        }

        // Audio devices
        if full_text.contains("audio")
            || full_text.contains("sound")
            || full_text.contains("microphone")
            || full_text.contains("headset")
            || full_text.contains("speaker")
            || full_text.contains("shure")
            || full_text.contains("g735")
            // Logitech G735 VID:PID
            || full_text.contains("046d:0ad8")
        {
            return DeviceCategory::Audio;
        }

        // Input devices
        if full_text.contains("keyboard")
            || full_text.contains("mouse")
            || full_text.contains("controller")
            || full_text.contains("gamepad")
            || full_text.contains("hid")
            || full_text.contains("input")
            || full_text.contains("razer")
            || full_text.contains("steelseries")
            || full_text.contains("logitech")
            || full_text.contains("xbox")
        {
            return DeviceCategory::Input;
        }

        // Mobile devices
        if full_text.contains("mobile")
            || full_text.contains("phone")
            || full_text.contains("iphone")
            || full_text.contains("android")
            || full_text.contains("mtp")
            || full_text.contains("apple")
            || full_text.contains("oneplus")
        {
            return DeviceCategory::Mobile;
        }

        // USB Hubs
        if full_text.contains("hub") {
            return DeviceCategory::Hub;
        }

        DeviceCategory::Other
    }
}
