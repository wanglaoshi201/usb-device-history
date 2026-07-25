# USB Deep Inspection Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 在现有 Windows 7–11 便携查看器中增加只读、可解释的 USB 设备档案、使用时间线和未关联证据视图。

**Architecture:** 各采集器只产生统一的 `UsbEvidenceRecord`，集中关联器按稳定标识生成 `UsbDeviceProfile` 与 `UsbTimelineEvent`。UI 使用独立的 USB 原生标签页和虚拟列表展示三个结果集；所有原始来源、关联依据、可信度、错误和截断状态保留到详情区。

**Tech Stack:** Rust 2024、`windows` 0.58 Win32/COM/Registry/EventLog、`winreg`、`chrono`、原生 Win32 Tab/ListView、标准库线程与通道。

---

## File map

**Create**

- `src/usb/mod.rs`：USB 深度扫描编排和结果装配。
- `src/usb/model.rs`：证据、设备档案、时间线、可信度和动作类型。
- `src/usb/correlate.rs`：标识归一化、确定/高可信/间接关联、去重和会话配对。
- `src/usb/user_artifacts.rs`：当前用户及 `RegLoadAppKeyW` 全用户 `MountPoints2` 读取。
- `src/usb/shell_links.rs`：近期 `.lnk` 的只读 COM 解析。
- `src/usb/filter.rs`：USB 三个标签页共用的动作、可信度、设备和日期筛选。
- `src/ui/usb.rs`：USB TabControl、虚拟列表、排序、详情和行文本。
- `tests/usb_evidence_model.rs`
- `tests/usb_correlation.rs`
- `tests/usb_user_artifacts.rs`
- `tests/usb_shell_links.rs`
- `tests/usb_scan_assembly.rs`
- `tests/usb_deep_presentation.rs`

**Modify**

- `src/lib.rs`：导出 `usb`，把 USB 深度报告接入 `ScanReport`。
- `src/app.rs`：扩展 `UsbScanReport`，保留独立来源状态。
- `src/setupapi.rs`：从“每设备一个时间”升级为保留全部安装证据。
- `src/registry.rs`：把库存设备转换为无虚构时间的原始证据。
- `src/mounted.rs`：返回可解释的卷/盘符证据，而不是仅返回映射表。
- `src/eventlog.rs`：保留每条事件的通道、事件 ID、记录 ID、动作和原始字段。
- `src/filter.rs`：继续服务网络/浏览器；USB 深度筛选迁到 `usb/filter.rs`。
- `src/presentation.rs`：增加 USB 档案、时间线、未关联证据的行文本与摘要。
- `src/ui.rs`：创建和布局 USB 专用控件，传递扫描阶段消息。
- `src/ui/tables.rs`：移除旧 USB 普通列表逻辑，只保留网络、浏览器和数据源通用处理。
- `README.md`：底部记录深度检查范围、权限和证据边界。
- `scripts/build-win7.ps1`、`scripts/package-portable.ps1`：无需改变行为，只在最终门禁中复用。

---

### Task 1: Establish the evidence model

**Files:**
- Create: `src/usb/mod.rs`
- Create: `src/usb/model.rs`
- Create: `tests/usb_evidence_model.rs`
- Modify: `src/lib.rs`

- [ ] **Step 1: Write the failing model test**

```rust
// tests/usb_evidence_model.rs
use chrono::{TimeZone, Utc};
use usb_device_history::usb::model::{
    AssociationConfidence, EvidenceAction, UsbEvidenceRecord,
};

#[test]
fn evidence_preserves_action_source_and_original_time() {
    let time = Utc.with_ymd_and_hms(2026, 7, 25, 1, 2, 3).unwrap();
    let evidence = UsbEvidenceRecord::new(
        EvidenceAction::Installed,
        Some(time),
        "SetupAPI",
        r"C:\Windows\INF\setupapi.dev.log",
    )
    .with_device_instance(r"USB\VID_0781&PID_5591\SERIAL-A")
    .with_original_time("2026/07/25 09:02:03");

    assert_eq!(evidence.time, Some(time));
    assert_eq!(
        evidence.original_time.as_deref(),
        Some("2026/07/25 09:02:03")
    );
    assert_eq!(evidence.action, EvidenceAction::Installed);
    assert_eq!(evidence.source_name, "SetupAPI");
    assert_eq!(evidence.source_locator, r"C:\Windows\INF\setupapi.dev.log");
    assert_eq!(
        AssociationConfidence::Indirect.as_str(),
        "间接证据"
    );
}
```

- [ ] **Step 2: Run the test and verify the missing module failure**

Run:

```powershell
cargo test --locked --test usb_evidence_model
```

Expected: compilation fails because `usb::model` does not exist.

- [ ] **Step 3: Add the minimal public model**

```rust
// src/usb/model.rs
use chrono::{DateTime, Utc};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EvidenceAction {
    Installed,
    Connected,
    Disconnected,
    Mounted,
    ShellAccess,
    Seen,
}

impl EvidenceAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Installed => "安装",
            Self::Connected => "连接",
            Self::Disconnected => "断开",
            Self::Mounted => "挂载",
            Self::ShellAccess => "文件访问痕迹",
            Self::Seen => "设备出现痕迹",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AssociationConfidence {
    Indirect,
    High,
    Confirmed,
}

impl AssociationConfidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "已确认",
            Self::High => "高可信",
            Self::Indirect => "间接证据",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UsbEvidenceRecord {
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

    pub fn with_device_instance(mut self, value: impl Into<String>) -> Self {
        self.device_instance = Some(value.into());
        self
    }

    pub fn with_original_time(mut self, value: impl Into<String>) -> Self {
        self.original_time = Some(value.into());
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Connected,
    Disconnected,
    Unknown,
}

#[derive(Debug, Clone)]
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
}

#[derive(Debug, Clone)]
pub struct UsbTimelineEvent {
    pub evidence_id: u64,
    pub profile_id: Option<usize>,
    pub confidence: Option<AssociationConfidence>,
    pub association_reason: String,
    pub conflict: Option<String>,
    pub paired_evidence_id: Option<u64>,
    pub duration_seconds: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct UsbDeepReport {
    pub evidence: Vec<UsbEvidenceRecord>,
    pub profiles: Vec<UsbDeviceProfile>,
    pub timeline: Vec<UsbTimelineEvent>,
    pub unmatched_evidence_ids: Vec<u64>,
}
```

```rust
// src/usb/mod.rs
pub mod model;
```

Add `pub mod usb;` to `src/lib.rs`.

- [ ] **Step 4: Run the focused and full tests**

Run:

```powershell
cargo test --locked --test usb_evidence_model
cargo test --locked
```

Expected: the new test and all existing tests pass.

- [ ] **Step 5: Commit**

```powershell
git add src/usb src/lib.rs tests/usb_evidence_model.rs
git commit -m "feat: add USB evidence model"
```

---

### Task 2: Implement deterministic device correlation

**Files:**
- Create: `src/usb/correlate.rs`
- Create: `tests/usb_correlation.rs`
- Modify: `src/usb/mod.rs`
- Modify: `src/usb/model.rs`

- [ ] **Step 1: Write failing strong/indirect association tests**

```rust
// tests/usb_correlation.rs
use chrono::{TimeZone, Utc};
use usb_device_history::usb::correlate::correlate;
use usb_device_history::usb::model::{
    AssociationConfidence, EvidenceAction, UsbEvidenceRecord,
};

fn direct(serial: &str) -> UsbEvidenceRecord {
    let mut value = UsbEvidenceRecord::new(
        EvidenceAction::Seen,
        None,
        "注册表",
        r"HKLM\SYSTEM\CurrentControlSet\Enum\USB",
    );
    value.vid = Some("0781".into());
    value.pid = Some("5591".into());
    value.serial = Some(serial.into());
    value
}

#[test]
fn same_vid_pid_with_different_serials_stays_separate() {
    let report = correlate(vec![direct("SERIAL-A"), direct("SERIAL-B")]);
    assert_eq!(report.profiles.len(), 2);
}

#[test]
fn drive_letter_only_is_kept_as_unmatched_indirect_evidence() {
    let mut value = UsbEvidenceRecord::new(
        EvidenceAction::ShellAccess,
        None,
        "近期快捷方式",
        r"C:\Users\Test\AppData\Roaming\Microsoft\Windows\Recent\a.lnk",
    );
    value.drive_letter = Some("E:".into());

    let report = correlate(vec![value]);
    assert!(report.profiles.is_empty());
    assert_eq!(report.unmatched_evidence_ids.len(), 1);
    assert_eq!(
        report.timeline[0].confidence,
        Some(AssociationConfidence::Indirect)
    );
}

#[test]
fn exact_and_instance_aliases_merge_into_one_profile() {
    let mut inventory = direct("SERIAL-A");
    inventory.device_instance =
        Some(r"USB\VID_0781&PID_5591\SERIAL-A".into());
    let event = UsbEvidenceRecord::new(
        EvidenceAction::Connected,
        None,
        "DriverFrameworks",
        "event:42",
    )
    .with_device_instance(r"USB\VID_0781&PID_5591\SERIAL-A");

    let report = correlate(vec![inventory, event]);
    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 2);
}

#[test]
fn reused_serial_on_different_vid_is_not_merged() {
    let first = direct("SERIAL-A");
    let mut second = direct("SERIAL-A");
    second.vid = Some("0951".into());
    assert_eq!(correlate(vec![first, second]).profiles.len(), 2);
}

#[test]
fn placeholder_serial_without_another_strong_id_stays_unmatched() {
    let report = correlate(vec![direct("000000000000")]);
    assert!(report.profiles.is_empty());
    assert_eq!(report.unmatched_evidence_ids.len(), 1);
}

#[test]
fn exact_duplicate_is_kept_once() {
    let value = direct("SERIAL-A");
    let report = correlate(vec![value.clone(), value]);
    assert_eq!(report.evidence.len(), 1);
}

#[test]
fn disconnect_before_connect_is_not_paired() {
    let instance = r"USB\VID_0781&PID_5591\SERIAL-A";
    let mut disconnected = UsbEvidenceRecord::new(
        EvidenceAction::Disconnected,
        Some(Utc.with_ymd_and_hms(2026, 7, 25, 1, 0, 0).unwrap()),
        "事件日志",
        "event:1",
    )
    .with_device_instance(instance);
    let connected = UsbEvidenceRecord::new(
        EvidenceAction::Connected,
        Some(Utc.with_ymd_and_hms(2026, 7, 25, 2, 0, 0).unwrap()),
        "事件日志",
        "event:2",
    )
    .with_device_instance(instance);
    disconnected.source_record_id = Some("1".into());
    let report = correlate(vec![connected, disconnected]);
    assert!(report.timeline.iter().all(|event| {
        event.paired_evidence_id.is_none()
    }));
}

#[test]
fn ordered_connect_disconnect_pair_has_duration() {
    let instance = r"USB\VID_0781&PID_5591\SERIAL-A";
    let connected = UsbEvidenceRecord::new(
        EvidenceAction::Connected,
        Some(Utc.with_ymd_and_hms(2026, 7, 25, 1, 0, 0).unwrap()),
        "事件日志",
        "event:1",
    )
    .with_device_instance(instance);
    let disconnected = UsbEvidenceRecord::new(
        EvidenceAction::Disconnected,
        Some(Utc.with_ymd_and_hms(2026, 7, 25, 2, 0, 0).unwrap()),
        "事件日志",
        "event:2",
    )
    .with_device_instance(instance);

    let report = correlate(vec![disconnected, connected]);
    let paired = report.timeline.iter().find(|event| {
        event.paired_evidence_id.is_some()
    }).unwrap();
    assert_eq!(paired.duration_seconds, Some(3600));
}

#[test]
fn unique_drive_bridge_is_indirect_but_associated() {
    let mut mounted = direct("SERIAL-A");
    mounted.device_instance =
        Some(r"USB\VID_0781&PID_5591\SERIAL-A".into());
    mounted.drive_letter = Some("E:".into());
    let mut shell = UsbEvidenceRecord::new(
        EvidenceAction::ShellAccess,
        None,
        "近期快捷方式",
        "recent:a.lnk",
    );
    shell.drive_letter = Some("E:".into());

    let report = correlate(vec![mounted, shell]);
    let shell_event = report.timeline.iter().find(|event| {
        report.evidence[(event.evidence_id - 1) as usize].action
            == EvidenceAction::ShellAccess
    }).unwrap();
    assert_eq!(shell_event.profile_id, Some(0));
    assert_eq!(
        shell_event.confidence,
        Some(AssociationConfidence::Indirect)
    );
}

#[test]
fn ambiguous_drive_bridge_stays_unmatched() {
    let mut first = direct("SERIAL-A");
    first.drive_letter = Some("E:".into());
    let mut second = direct("SERIAL-B");
    second.drive_letter = Some("E:".into());
    let mut shell = UsbEvidenceRecord::new(
        EvidenceAction::ShellAccess,
        None,
        "近期快捷方式",
        "recent:a.lnk",
    );
    shell.drive_letter = Some("E:".into());

    let report = correlate(vec![first, second, shell]);
    assert_eq!(report.profiles.len(), 2);
    assert_eq!(report.unmatched_evidence_ids.len(), 1);
}
```

- [ ] **Step 2: Verify the tests fail**

Run:

```powershell
cargo test --locked --test usb_correlation
```

Expected: compilation fails because `usb::correlate` does not exist.

- [ ] **Step 3: Implement normalization, grouping and reasons**

```rust
// src/usb/correlate.rs
use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::model::{
    AssociationConfidence, ConnectionState, EvidenceAction, UsbDeepReport,
    UsbDeviceProfile, UsbEvidenceRecord, UsbTimelineEvent,
};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum DeviceKey {
    Exact(String, String, String),
    Instance(String),
    Container(String),
}

fn normalized(value: &str) -> String {
    value.trim().to_ascii_uppercase()
}

fn valid_serial(value: &str) -> bool {
    let value = normalized(value);
    !value.is_empty()
        && value != "000000000000"
        && value != "FFFFFFFFFFFF"
        && value.len() >= 4
}

fn device_aliases(
    value: &UsbEvidenceRecord,
) -> Vec<(DeviceKey, AssociationConfidence, &'static str)> {
    let mut aliases = Vec::new();
    if let Some(instance) = value.device_instance.as_deref() {
        aliases.push((
            DeviceKey::Instance(normalized(instance)),
            AssociationConfidence::Confirmed,
            "设备实例路径完全一致",
        ));
    }
    if let (Some(vid), Some(pid), Some(serial)) =
        (&value.vid, &value.pid, &value.serial)
    {
        if valid_serial(serial) {
            aliases.push((
                DeviceKey::Exact(
                    normalized(vid),
                    normalized(pid),
                    normalized(serial),
                ),
                AssociationConfidence::High,
                "VID/PID 与有效序列号完全一致",
            ));
        }
    }
    if let Some(container) = value.container_id.as_deref() {
        aliases.push((
            DeviceKey::Container(normalized(container)),
            AssociationConfidence::High,
            "容器标识完全一致",
        ));
    }
    aliases
}

pub fn correlate(mut evidence: Vec<UsbEvidenceRecord>) -> UsbDeepReport {
    let mut seen = HashSet::new();
    evidence.retain(|item| seen.insert(item.clone()));
    evidence.sort_by(|left, right| {
        left.time
            .cmp(&right.time)
            .then_with(|| left.source_locator.cmp(&right.source_locator))
            .then_with(|| left.source_record_id.cmp(&right.source_record_id))
            .then_with(|| left.device_instance.cmp(&right.device_instance))
            .then_with(|| left.action.as_str().cmp(right.action.as_str()))
    });
    for (index, item) in evidence.iter_mut().enumerate() {
        item.id = index as u64 + 1;
    }

    // 一个证据可能同时携带实例路径、序列号和 ContainerId。用别名所有者表让这些
    // 强标识指向同一档案；若别名已分别属于多个档案，则保留为冲突证据，不强行合并。
    let mut owners: BTreeMap<DeviceKey, usize> = BTreeMap::new();
    let mut groups: Vec<Vec<(u64, AssociationConfidence, String)>> = Vec::new();
    let mut timeline = Vec::new();
    let mut unmatched = Vec::new();
    let mut conflicted_profiles = BTreeSet::new();
    for item in &evidence {
        let aliases = device_aliases(item);
        let matched = aliases
            .iter()
            .filter_map(|(key, _, _)| owners.get(key).copied())
            .collect::<BTreeSet<_>>();
        if aliases.is_empty() || matched.len() > 1 {
            if matched.len() > 1 {
                conflicted_profiles.extend(matched.iter().copied());
            }
            unmatched.push(item.id);
            timeline.push(UsbTimelineEvent {
                evidence_id: item.id,
                profile_id: None,
                confidence: Some(AssociationConfidence::Indirect),
                association_reason: if aliases.is_empty() {
                    "只有盘符、卷标或路径，不能确定物理设备"
                } else {
                    "强标识分别指向多个设备档案，已保留为冲突证据"
                }
                .into(),
                conflict: (matched.len() > 1)
                    .then(|| "强标识分别指向多个设备档案".into()),
                paired_evidence_id: None,
                duration_seconds: None,
            });
            continue;
        }
        let profile_id = matched
            .iter()
            .next()
            .copied()
            .unwrap_or_else(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
        let confidence = aliases
            .iter()
            .map(|(_, confidence, _)| *confidence)
            .max()
            .unwrap();
        let reason = aliases
            .iter()
            .map(|(_, _, reason)| *reason)
            .collect::<Vec<_>>()
            .join("；");
        groups[profile_id].push((item.id, confidence, reason));
        for (key, _, _) in aliases {
            owners.insert(key, profile_id);
        }
    }

    let mut profiles = Vec::new();
    for (profile_id, values) in groups.into_iter().enumerate() {
        let related = values
            .iter()
            .filter_map(|(id, _, _)| evidence.iter().find(|item| item.id == *id))
            .collect::<Vec<_>>();
        let first_seen = related.iter().filter_map(|item| item.time).min();
        let last_seen = related.iter().filter_map(|item| item.time).max();
        let latest_action = related
            .iter()
            .filter(|item| {
                matches!(
                    item.action,
                    EvidenceAction::Connected | EvidenceAction::Disconnected
                )
            })
            .filter_map(|item| item.time.map(|time| (time, item.action)))
            .max_by_key(|(time, _)| *time)
            .map(|(_, action)| action);
        let state = match latest_action {
            Some(EvidenceAction::Connected) => ConnectionState::Connected,
            Some(EvidenceAction::Disconnected) => ConnectionState::Disconnected,
            _ => ConnectionState::Unknown,
        };
        let highest_confidence = values
            .iter()
            .map(|(_, confidence, _)| *confidence)
            .max()
            .unwrap_or(AssociationConfidence::Indirect);
        profiles.push(UsbDeviceProfile {
            id: profile_id,
            display_name: related
                .iter()
                .flat_map(|item| item.raw_fields.iter())
                .find(|(name, _)| name == "设备名称")
                .map(|(_, value)| value.clone())
                .unwrap_or_else(|| "未知 USB 设备".into()),
            category: related
                .iter()
                .flat_map(|item| item.raw_fields.iter())
                .find(|(name, _)| name == "设备类别")
                .map(|(_, value)| value.clone()),
            vendor_name: related
                .iter()
                .flat_map(|item| item.raw_fields.iter())
                .find(|(name, _)| name == "厂商")
                .map(|(_, value)| value.clone()),
            vid: related.iter().find_map(|item| item.vid.clone()),
            pid: related.iter().find_map(|item| item.pid.clone()),
            serial: related.iter().find_map(|item| item.serial.clone()),
            device_instances: related
                .iter()
                .filter_map(|item| item.device_instance.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            container_ids: related
                .iter()
                .filter_map(|item| item.container_id.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            first_seen,
            last_seen,
            state,
            highest_confidence,
            evidence_ids: values.iter().map(|(id, _, _)| *id).collect(),
            conflict: conflicted_profiles
                .contains(&profile_id)
                .then(|| "存在与其他设备档案冲突的强标识证据".into()),
        });
        timeline.extend(values.into_iter().map(|(evidence_id, confidence, reason)| {
            UsbTimelineEvent {
                evidence_id,
                profile_id: Some(profile_id),
                confidence: Some(confidence),
                association_reason: reason,
                conflict: None,
                paired_evidence_id: None,
                duration_seconds: None,
            }
        }));
    }
    timeline.sort_by_key(|event| {
        evidence
            .iter()
            .find(|item| item.id == event.evidence_id)
            .and_then(|item| item.time)
    });
    UsbDeepReport {
        evidence,
        profiles,
        timeline,
        unmatched_evidence_ids: unmatched,
    }
}
```

Before the final timeline sort, add one conservative indirect pass:

1. For evidence already assigned to profiles, build maps for normalized
   `storage_id`, `volume_guid` and `drive_letter`.
2. A map value is `Some(profile_id)` only when exactly one profile owns the
   value; if a second profile owns it, replace the value with `None`.
3. Revisit only events whose `profile_id` is `None`. Match in the order
   storage ID, volume GUID, drive letter.
4. On a unique match, set the profile, confidence `Indirect`, and reason such
   as `盘符 E: 在本次扫描中只映射到此设备`; add the evidence ID to the profile
   and remove it from `unmatched_evidence_ids`. If the indirect evidence has a
   time, update the profile's first/last time without changing its highest
   confidence above the actual association level.
5. On zero or ambiguous matches, leave the event unmatched. Never use time
   proximity alone in this release.

Export it from `src/usb/mod.rs`:

```rust
pub mod correlate;
pub mod model;
```

- [ ] **Step 4: Add connection/disconnection pairing without inference**

Add a second pass in `correlate` that, per profile, walks timed events in order. Store the last unmatched `Connected` evidence ID; pair it only with the next later `Disconnected` event for the same profile when both timestamps exist. Set `duration_seconds` to the non-negative UTC difference. Clear the pending connection on every successful pair. Do not pair `Installed`, `Seen`, `Mounted` or `ShellAccess`.

```rust
let mut pending_connected: BTreeMap<usize, u64> = BTreeMap::new();
for event in &mut timeline {
    let Some(profile_id) = event.profile_id else { continue };
    let Some(source) = evidence.iter().find(|item| item.id == event.evidence_id) else {
        continue;
    };
    match source.action {
        EvidenceAction::Connected => {
            pending_connected.insert(profile_id, event.evidence_id);
        }
        EvidenceAction::Disconnected => {
            if let Some(&connected_id) = pending_connected.get(&profile_id) {
                let connected_time = evidence
                    .iter()
                    .find(|item| item.id == connected_id)
                    .and_then(|item| item.time);
                if let (Some(start), Some(end)) = (connected_time, source.time) {
                    let seconds = (end - start).num_seconds();
                    if seconds >= 0 {
                        pending_connected.remove(&profile_id);
                        event.paired_evidence_id = Some(connected_id);
                        event.duration_seconds = Some(seconds);
                    }
                }
            }
        }
        _ => {}
    }
}
```

- [ ] **Step 5: Run tests and commit**

Run:

```powershell
cargo test --locked --test usb_correlation
cargo test --locked
```

Expected: all tests pass.

```powershell
git add src/usb tests/usb_correlation.rs
git commit -m "feat: correlate USB evidence"
```

---

### Task 3: Preserve every SetupAPI installation record

**Files:**
- Modify: `src/setupapi.rs`
- Modify: `tests/setupapi_parser.rs`
- Add: `tests/fixtures/setupapi-multiple.log`
- Add: `tests/fixtures/setupapi-usbstor.log`

- [ ] **Step 1: Add a fixture with repeated installs**

```text
>>>  [Device Install (Hardware initiated) - usb\vid_0781&pid_5591\SERIAL-A]
>>>  Section start 2025/01/01 09:10:11.000
<<<  Section end 2025/01/01 09:10:12.000
>>>  [Device Install (Hardware initiated) - usb\vid_0781&pid_5591\SERIAL-A]
>>>  Section start 2026/02/02 10:20:30.000
<<<  Section end 2026/02/02 10:20:31.000
```

Add this test:

```rust
use usb_device_history::setupapi::parse_setupapi_evidence_reader;

#[test]
fn preserves_repeated_install_sections() {
    let input = include_str!("fixtures/setupapi-multiple.log");
    let records = parse_setupapi_evidence_reader(
        std::io::Cursor::new(input),
        r"C:\Windows\INF\setupapi.dev.log",
    )
    .unwrap();
    assert_eq!(records.len(), 2);
    assert!(records.iter().all(|record| {
        record.action == usb_device_history::usb::model::EvidenceAction::Installed
    }));
}

#[test]
fn preserves_usbstor_identity() {
    let input = include_str!("fixtures/setupapi-usbstor.log");
    let records = parse_setupapi_evidence_reader(
        std::io::Cursor::new(input),
        "setupapi-usbstor.log",
    )
    .unwrap();
    assert_eq!(records.len(), 1);
    assert!(records[0]
        .storage_id
        .as_deref()
        .unwrap()
        .to_ascii_uppercase()
        .starts_with(r"USBSTOR\"));
}
```

`setupapi-usbstor.log` contains one complete install section whose instance is
`USBSTOR\Disk&Ven_SanDisk&Prod_Ultra&Rev_1.00\SERIAL-A&0`.

- [ ] **Step 2: Verify the test fails**

Run:

```powershell
cargo test --locked --test setupapi_parser preserves_repeated_install_sections
```

Expected: compilation fails because `parse_setupapi_evidence_reader` is missing.

- [ ] **Step 3: Implement the evidence parser and compatibility adapter**

Refactor the current parser so every completed section pushes one record:

```rust
pub fn parse_setupapi_evidence_reader(
    reader: impl BufRead,
    source_path: &str,
) -> io::Result<Vec<UsbEvidenceRecord>> {
    let mut records = Vec::new();
    let mut current_device = None;
    for line in reader.lines() {
        let line = line?;
        let normalized = line.trim().to_ascii_uppercase();
        if normalized.starts_with(">>>") && normalized.contains("DEVICE INSTALL") {
            current_device = extract_device_instance(line.trim());
        } else if normalized.contains("SECTION START") {
            if let (Some(device), Some(time)) =
                (current_device.take(), parse_timestamp(line.trim()))
            {
                let mut evidence = UsbEvidenceRecord::new(
                    EvidenceAction::Installed,
                    Some(time),
                    "SetupAPI 设备安装日志",
                    source_path,
                )
                .with_device_instance(device.clone())
                .with_original_time(
                    line.trim()
                        .split_once("Section start")
                        .map(|(_, value)| value.trim())
                        .unwrap_or_default(),
                );
                let (vid, pid, serial) = split_instance_identity(&device);
                evidence.vid = vid;
                evidence.pid = pid;
                evidence.serial = serial;
                if device.to_ascii_uppercase().starts_with(r"USBSTOR\") {
                    evidence.storage_id = Some(device.clone());
                }
                records.push(evidence);
            }
        }
    }
    Ok(records)
}
```

Add the identity splitter next to the parser so no later task depends on an
undefined helper:

```rust
fn split_instance_identity(
    device: &str,
) -> (Option<String>, Option<String>, Option<String>) {
    let parts = device.split('\\').collect::<Vec<_>>();
    let serial = parts.last()
        .filter(|value| parts.len() > 2 && !value.is_empty())
        .map(|value| (*value).to_owned());
    let (vid, pid) = crate::vendors::parse_vid_pid(device);
    (vid, pid, serial)
}

fn extract_device_instance(line: &str) -> Option<String> {
    let start = line.rfind(" - ")? + 3;
    let end = line[start..].find(']')? + start;
    let value = line[start..end].trim();
    let upper = value.to_ascii_uppercase();
    (upper.starts_with(r"USB\") || upper.starts_with(r"USBSTOR\"))
        .then(|| value.to_owned())
}
```

Keep `parse_setupapi_reader` as a compatibility adapter until Task 8:

```rust
pub fn parse_setupapi_reader(
    reader: impl BufRead,
) -> io::Result<HashMap<String, DateTime<Utc>>> {
    Ok(parse_setupapi_evidence_reader(reader, "setupapi.dev.log")?
        .into_iter()
        .filter_map(|record| {
            let instance = record.device_instance?.to_ascii_uppercase();
            Some((
                instance.trim_start_matches(r"USB\").to_string(),
                record.time?,
            ))
        })
        .collect())
}
```

- [ ] **Step 4: Add rotated file discovery**

Implement `collect_setupapi_evidence` to read `%SystemRoot%\INF\setupapi.dev.log` plus files in the same directory whose names begin with `setupapi.dev.log.`. Sort paths lexically for deterministic IDs. Return evidence and one `SourceStatus` per file; `NotFound` on optional rotated files is not an error.

Stop after 100,000 installation sections across all files, keep the records
already parsed and mark the file that reached the cap `Truncated`. Use the
static source name `SetupAPI 设备安装日志` and put the concrete file path and
count in `SourceStatus.detail`.

- [ ] **Step 5: Run and commit**

```powershell
cargo test --locked --test setupapi_parser
cargo test --locked
git add src/setupapi.rs tests/setupapi_parser.rs tests/fixtures/setupapi-multiple.log tests/fixtures/setupapi-usbstor.log
git commit -m "feat: preserve SetupAPI USB evidence"
```

---

### Task 4: Convert registry and mounted data into evidence

**Files:**
- Modify: `src/registry.rs`
- Modify: `src/mounted.rs`
- Modify: `src/device.rs`
- Modify: `src/app.rs`
- Modify: `src/presentation.rs`
- Add: `tests/usb_registry_evidence.rs`
- Modify: `tests/usb_install_times.rs`
- Modify: `tests/usb_normalization.rs`
- Modify: `tests/usb_presentation.rs`
- Modify: `tests/source_status.rs`

- [ ] **Step 1: Write failing conversion tests**

```rust
use usb_device_history::registry::{
    device_to_evidence, is_usb_registry_identity,
};
use usb_device_history::usb::model::EvidenceAction;

#[test]
fn registry_inventory_has_no_invented_time() {
    let device = usb_device_history::device::UsbDevice::from_parts_for_evidence(
        "VID_0781&PID_5591".into(),
        "SERIAL-A".into(),
        Some("测试U盘".into()),
    );
    let evidence = device_to_evidence(&device);
    assert_eq!(evidence.action, EvidenceAction::Seen);
    assert_eq!(evidence.time, None);
    assert_eq!(evidence.serial.as_deref(), Some("SERIAL-A"));
}

#[test]
fn recognizes_only_usb_registry_identities() {
    assert!(is_usb_registry_identity(
        r"##?#USBSTOR#Disk&Ven_SanDisk#SERIAL-A"
    ));
    assert!(is_usb_registry_identity(
        r"SWD\WPDBUSENUM\_??_USBSTOR#Disk&Ven_SanDisk"
    ));
    assert!(!is_usb_registry_identity(
        r"PCI\VEN_8086&DEV_1234"
    ));
}
```

Add a public constructor with explicit fields and no registry handle:

```rust
pub fn from_parts_for_evidence(
    vendor_product: String,
    serial_number: String,
    friendly_name: Option<String>,
) -> Self {
    let (vid, pid) = parse_vid_pid(&vendor_product);
    Self {
        vendor_product,
        serial_number,
        friendly_name,
        device_desc: None,
        vid,
        pid,
        vendor_name: None,
        install_time: None,
        install_time_source: None,
        drive_letter: None,
        device_category: DeviceCategory::Other,
        container_id: None,
        parent_id: None,
        class_guid: None,
    }
}
```

Use that constructor in the test.

- [ ] **Step 2: Verify the test fails**

```powershell
cargo test --locked --test usb_registry_evidence
```

Expected: compilation fails because the constructor and converter are missing.

- [ ] **Step 3: Implement lossless registry conversion**

```rust
pub fn device_to_evidence(device: &UsbDevice) -> UsbEvidenceRecord {
    let mut evidence = UsbEvidenceRecord::new(
        EvidenceAction::Seen,
        None,
        "USB 设备注册表库存",
        r"HKLM\SYSTEM\CurrentControlSet\Enum\USB、USBSTOR",
    );
    evidence.vid = device.vid.clone();
    evidence.pid = device.pid.clone();
    evidence.serial = (!device.serial_number.trim().is_empty())
        .then(|| device.serial_number.clone());
    evidence.device_instance = Some(format!(
        r"{}\{}",
        device.vendor_product, device.serial_number
    ));
    evidence.raw_fields = vec![
        ("设备名称".into(), device.display_name().into()),
        ("设备类别".into(), device.device_category.as_str().into()),
        (
            "厂商".into(),
            device.vendor_name.clone().unwrap_or_else(|| "未知".into()),
        ),
        ("注册表设备类型".into(), device.vendor_product.clone()),
    ];
    evidence
}
```

Extend `UsbDevice` with optional `container_id`, `parent_id` and `class_guid`, populated from existing registry values when present. Do not assign a time from a key last-write timestamp in this task.

Add `SourceState::Truncated`; include it in `SourceStatus::is_partial`, render it
as `达到读取上限`, and cover that wording in `tests/source_status.rs`. This is
distinct from `Failed`: the retained rows are valid, but the source was not
read to its end.

Add `container_id: None`, `parent_id: None` and `class_guid: None` to the
existing `UsbDevice` literals in `tests/usb_install_times.rs`,
`tests/usb_normalization.rs` and `tests/usb_presentation.rs`.

In the same collector, read these additional branches with `KEY_READ` only:

- `HKLM\SYSTEM\CurrentControlSet\Control\DeviceClasses`;
- `HKLM\SOFTWARE\Microsoft\Windows Portable Devices\Devices`;
- `HKLM\SYSTEM\CurrentControlSet\Enum\SWD\WPDBUSENUM`.

Use this pure predicate before creating evidence from interface strings:

```rust
pub fn is_usb_registry_identity(value: &str) -> bool {
    let value = value.to_ascii_uppercase();
    value.contains(r"USB\VID_")
        || value.contains("USBSTOR")
        || value.contains(r"SWD\WPDBUSENUM")
}
```

Return a separate `SourceStatus` for each branch. A missing optional branch is
`Unavailable`, not `Empty`; stop a branch after 50,000 keys, keep the evidence
already read and mark the source `Truncated`.

- [ ] **Step 4: Return mounted evidence without treating it as a connection time**

Change `mounted::get_mounted_devices` to return records containing raw registry value, drive letter and decoded device path. Convert them to `EvidenceAction::Mounted` with `time: None`, because `MountedDevices` values have no reliable per-use timestamp.

```rust
pub struct MountedDeviceRecord {
    pub device_path: String,
    pub drive_letter: String,
}

pub struct MountedScanReport {
    pub records: Vec<MountedDeviceRecord>,
    pub truncated: bool,
}
```

Make `get_mounted_devices` return `io::Result<MountedScanReport>`. Cap
`MountedDevices` at 50,000 values; the assembler maps `truncated` to
`SourceState::Truncated` while preserving the decoded records.

- [ ] **Step 5: Run and commit**

```powershell
cargo test --locked --test usb_registry_evidence
cargo test --locked
git add src/registry.rs src/mounted.rs src/device.rs src/app.rs src/presentation.rs tests/usb_registry_evidence.rs tests/usb_install_times.rs tests/usb_normalization.rs tests/usb_presentation.rs tests/source_status.rs
git commit -m "feat: collect registry USB evidence"
```

---

### Task 5: Preserve event log records and conservative actions

**Files:**
- Modify: `src/eventlog.rs`
- Modify: `tests/usb_eventlog_parser.rs`
- Add: `tests/fixtures/usb-event-connected.xml`
- Add: `tests/fixtures/usb-event-non-usb.xml`

- [ ] **Step 1: Write failing structured event tests**

```rust
use usb_device_history::eventlog::parse_usb_event_xml;
use usb_device_history::usb::model::EvidenceAction;

#[test]
fn event_keeps_record_id_channel_and_explicit_action() {
    let xml = include_str!("fixtures/usb-event-connected.xml");
    let evidence = parse_usb_event_xml(
        "Microsoft-Windows-DriverFrameworks-UserMode/Operational",
        xml,
    )
    .unwrap()
    .unwrap();
    assert_eq!(evidence.action, EvidenceAction::Connected);
    assert_eq!(evidence.source_record_id.as_deref(), Some("42"));
    assert!(evidence.device_instance.as_deref().unwrap().contains("VID_0781"));
}

#[test]
fn non_usb_event_is_skipped() {
    let xml = include_str!("fixtures/usb-event-non-usb.xml");
    assert!(parse_usb_event_xml("System", xml).unwrap().is_none());
}
```

The connected fixture must include:

```xml
<Event>
  <System>
    <Provider Name='Microsoft-Windows-DriverFrameworks-UserMode'/>
    <EventID>2003</EventID>
    <EventRecordID>42</EventRecordID>
    <TimeCreated SystemTime='2026-07-25T01:02:03Z'/>
  </System>
  <EventData>
    <Data Name='DeviceInstanceId'>USB\VID_0781&amp;PID_5591\SERIAL-A</Data>
    <Data Name='Action'>Connected</Data>
  </EventData>
</Event>
```

- [ ] **Step 2: Verify the new parser test fails**

```powershell
cargo test --locked --test usb_eventlog_parser
```

Expected: compilation fails because `parse_usb_event_xml` is missing.

- [ ] **Step 3: Replace timestamp maps with evidence vectors**

Introduce:

```rust
pub struct UsbEventScanReport {
    pub evidence: Vec<UsbEvidenceRecord>,
    pub sources: Vec<SourceStatus>,
}
```

Parse provider, `EventID`, `EventRecordID`, `SystemTime`, named `<Data>` fields and device identity. Action rules are deliberately conservative:

Store the exact `SystemTime` attribute in `original_time` before parsing it to
UTC. Preserve the provider and event ID in `raw_fields`, even when the action
falls back to `Seen`.

```rust
fn classify_action(fields: &HashMap<String, String>) -> EvidenceAction {
    match fields.get("Action").map(|value| value.to_ascii_uppercase()) {
        Some(value) if matches!(value.as_str(), "CONNECTED" | "ARRIVAL") => {
            EvidenceAction::Connected
        }
        Some(value) if matches!(value.as_str(), "DISCONNECTED" | "REMOVAL") => {
            EvidenceAction::Disconnected
        }
        _ => EvidenceAction::Seen,
    }
}
```

Kernel-PnP 400, Kernel-PnP 219 and DriverFrameworks 2003 without an explicit action remain `Seen`; do not label them as a confirmed connection or disconnection.

- [ ] **Step 4: Keep per-channel failures independent**

Query `System` and `DriverFrameworks-UserMode/Operational` separately. Each channel returns its own status and at most 5,000 candidate events. Missing channel is `Unavailable`; access denied is `AccessDenied`; reaching the cap is `Truncated`; parse failures retain successfully parsed records and mark that source `Failed` with the rejected count.

- [ ] **Step 5: Run and commit**

```powershell
cargo test --locked --test usb_eventlog_parser
cargo test --locked
git add src/eventlog.rs tests/usb_eventlog_parser.rs tests/fixtures/usb-event-*.xml
git commit -m "feat: collect structured USB event evidence"
```

---

### Task 6: Read MountPoints2 for current and all authorized users

**Files:**
- Create: `src/usb/user_artifacts.rs`
- Create: `tests/usb_user_artifacts.rs`
- Modify: `src/usb/mod.rs`

- [ ] **Step 1: Add pure MountPoints2 name parsing tests**

```rust
use usb_device_history::usb::user_artifacts::parse_mountpoint_name;

#[test]
fn parses_volume_guid_and_drive_letter_mountpoints() {
    let volume = parse_mountpoint_name(
        "##?#Volume{11111111-2222-3333-4444-555555555555}#",
    )
    .unwrap();
    assert_eq!(
        volume.volume_guid.as_deref(),
        Some("{11111111-2222-3333-4444-555555555555}")
    );

    let drive = parse_mountpoint_name("E").unwrap();
    assert_eq!(drive.drive_letter.as_deref(), Some("E:"));
}
```

- [ ] **Step 2: Verify the test fails**

```powershell
cargo test --locked --test usb_user_artifacts
```

Expected: compilation fails because `user_artifacts` is missing.

- [ ] **Step 3: Add the pure parser and current-user reader**

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountPointIdentity {
    pub volume_guid: Option<String>,
    pub drive_letter: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserProfile {
    pub sid: String,
    pub name: String,
    pub profile_path: PathBuf,
}

pub fn parse_mountpoint_name(value: &str) -> Option<MountPointIdentity> {
    if value.len() == 1 && value.as_bytes()[0].is_ascii_alphabetic() {
        return Some(MountPointIdentity {
            volume_guid: None,
            drive_letter: Some(format!("{}:", value.to_ascii_uppercase())),
        });
    }
    let upper = value.to_ascii_uppercase();
    let start = upper.find("VOLUME{")? + "VOLUME".len();
    let end = upper[start..].find('}')? + start + 1;
    Some(MountPointIdentity {
        volume_guid: Some(upper[start..end].to_string()),
        drive_letter: None,
    })
}
```

Read `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\MountPoints2`. Each key becomes `EvidenceAction::Mounted`, `time: None`, current SID/name, source locator containing the full registry path, and `AssociationConfidence::Indirect` at correlation time.

Cap each user's `MountPoints2` branch at 50,000 subkeys and report
`Truncated` for that user while keeping the records already read.

- [ ] **Step 4: Add read-only all-user app-hive loading**

Enumerate `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList` for SID and `ProfileImagePath`. For non-current users, call:

```rust
let hive = RegKey::load_app_key_with_flags(
    ntuser_path,
    KEY_READ,
    REG_PROCESS_APPKEY,
)?;
```

`winreg` 0.56 already wraps `RegLoadAppKeyW`; use that installed wrapper instead
of adding a second raw-FFI path. On Windows 7, let every subkey and the
application-hive `RegKey` drop before opening the next profile. Never use
`RegLoadKey`, never mount under `HKEY_USERS`, and never request `KEY_WRITE`.

- [ ] **Step 5: Test status mapping and commit**

Keep the error isolation in one small helper used by both the current-user and
loaded-hive loops:

```rust
pub fn append_user_result(
    user: &str,
    result: io::Result<Vec<UsbEvidenceRecord>>,
    evidence: &mut Vec<UsbEvidenceRecord>,
    sources: &mut Vec<SourceStatus>,
) {
    match result {
        Ok(mut records) => {
            let state = if records.is_empty() {
                SourceState::Empty
            } else {
                SourceState::Available
            };
            evidence.append(&mut records);
            sources.push(SourceStatus {
                name: "用户 MountPoints2",
                state,
                detail: Some(user.to_owned()),
            });
        }
        Err(error) => {
            let mut status =
                SourceStatus::from_io_error("用户 MountPoints2", &error);
            status.detail = Some(format!("{user}: {error}"));
            sources.push(status);
        }
    }
}
```

Add this test to `tests/usb_user_artifacts.rs`:

```rust
#[test]
fn denied_user_does_not_discard_other_user_evidence() {
    let mut evidence = Vec::new();
    let mut sources = Vec::new();
    append_user_result(
        "可读取用户",
        Ok(vec![UsbEvidenceRecord::new(
            EvidenceAction::Mounted,
            None,
            "MountPoints2",
            "HKCU",
        )]),
        &mut evidence,
        &mut sources,
    );
    append_user_result(
        "拒绝用户",
        Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied")),
        &mut evidence,
        &mut sources,
    );
    assert_eq!(evidence.len(), 1);
    assert!(sources.iter().any(|source| {
        source.state == SourceState::AccessDenied
            && source.detail.as_deref().unwrap_or_default().contains("拒绝用户")
    }));
}
```

```powershell
cargo test --locked --test usb_user_artifacts
cargo test --locked
git add src/usb/user_artifacts.rs src/usb/mod.rs tests/usb_user_artifacts.rs
git commit -m "feat: read per-user USB mount evidence"
```

---

### Task 7: Read Recent shell links without resolving or writing

**Files:**
- Create: `src/usb/shell_links.rs`
- Create: `tests/usb_shell_links.rs`
- Modify: `src/usb/mod.rs`

- [ ] **Step 1: Write path classification tests**

```rust
use usb_device_history::usb::shell_links::drive_letter_from_target;

#[test]
fn accepts_local_drive_targets_and_rejects_unc() {
    assert_eq!(
        drive_letter_from_target(r"E:\Evidence\report.docx").as_deref(),
        Some("E:")
    );
    assert_eq!(drive_letter_from_target(r"\\server\share\a.docx"), None);
}
```

- [ ] **Step 2: Verify the test fails**

```powershell
cargo test --locked --test usb_shell_links
```

Expected: compilation fails because `shell_links` is missing.

- [ ] **Step 3: Implement pure target parsing**

```rust
pub fn drive_letter_from_target(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/'))
    .then(|| format!("{}:", (bytes[0] as char).to_ascii_uppercase()))
}
```

- [ ] **Step 4: Implement read-only COM loading**

The current `Win32_System_Com` and `Win32_UI_Shell` features already expose
`IPersistFile`, `STGM_READ` and `IShellLinkW`; do not add a dependency or
feature.

For every selected `UserProfile`, inspect `.lnk` files directly under
`profile_path\AppData\Roaming\Microsoft\Windows\Recent`. The profile list is
the output of `select_user_profiles`, so ordinary mode never reaches another
user. On the scan thread, call
`CoInitializeEx(None, COINIT_APARTMENTTHREADED)` before the first link and
store the inner scan result, call `CoUninitialize`, then return that stored
result so early `?` operators cannot skip COM cleanup. For each file:

1. `CoCreateInstance::<IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER)`;
2. cast to `IPersistFile`;
3. call `IPersistFile::Load(path, STGM_READ)`;
4. call `IShellLinkW::GetPath`;
5. do **not** call `Resolve`, `Save` or setters;
6. use the `.lnk` file modification time as an indirect `ShellAccess` time;
7. ignore targets without a local drive letter.

Set `warning` to `快捷方式修改时间只能证明该快捷方式元数据曾更新，不能单独证明文件已成功打开` and preserve the target path in `raw_fields`.

Limit each user to the newest 10,000 `.lnk` files and mark that source truncated if the cap is reached.

- [ ] **Step 5: Run and commit**

```powershell
cargo test --locked --test usb_shell_links
cargo test --locked
git add src/usb/shell_links.rs src/usb/mod.rs tests/usb_shell_links.rs
git commit -m "feat: read USB shell link evidence"
```

---

### Task 8: Assemble the deep USB scan and progress messages

**Files:**
- Modify: `src/usb/mod.rs`
- Modify: `src/app.rs`
- Modify: `src/lib.rs`
- Modify: `src/ui.rs`
- Create: `tests/usb_scan_assembly.rs`
- Modify: `tests/source_status.rs`
- Modify: `tests/usb_presentation.rs`

- [ ] **Step 1: Write an assembly test with independent collector results**

```rust
// tests/usb_scan_assembly.rs
use std::io;

#[test]
fn one_failed_collector_does_not_discard_other_evidence() {
    use usb_device_history::app::{SourceState, SourceStatus};
    use usb_device_history::usb::assemble_evidence;
    use usb_device_history::usb::model::{
        EvidenceAction, UsbEvidenceRecord,
    };

    let evidence = UsbEvidenceRecord::new(
        EvidenceAction::Seen,
        None,
        "注册表",
        r"HKLM\SYSTEM\CurrentControlSet\Enum\USB",
    )
    .with_device_instance(r"USB\VID_0781&PID_5591\SERIAL-A");
    let denied = io::Error::new(io::ErrorKind::PermissionDenied, "denied");
    let (deep, sources) = assemble_evidence(vec![
        (
            SourceStatus::new("USB 注册表", SourceState::Available),
            vec![evidence],
        ),
        (
            SourceStatus::from_io_error("SetupAPI", &denied),
            Vec::new(),
        ),
    ]);

    assert_eq!(deep.evidence.len(), 1);
    assert!(sources
        .iter()
        .any(|source| source.state == SourceState::AccessDenied));
}
```

- [ ] **Step 2: Verify the orchestration test fails**

Run:

```powershell
cargo test --locked --test usb_scan_assembly
```

Expected: compilation fails because `assemble_evidence` is missing.

- [ ] **Step 3: Extend `UsbScanReport` without losing source states**

```rust
pub struct UsbScanReport {
    pub scanned_at: DateTime<Local>,
    pub devices: Vec<UsbDevice>,
    pub current_removable_drives: Vec<(String, Option<String>, Option<String>)>,
    pub deep: UsbDeepReport,
    pub sources: Vec<SourceStatus>,
}
```

Keep `devices` during migration so existing overview and compatibility tests continue to work. `usb::collect_usb_report(include_all_users, progress)` gathers every collector independently, concatenates evidence, calls `correlate`, and returns both legacy device inventory and the deep report. Keep the current zero-argument `collect_scan_report()` as a compatibility wrapper for tests; add `collect_scan_report_with_options(include_all_users, progress)` for the UI.

Use this single assembly boundary; collectors remain plain functions:

```rust
pub fn assemble_evidence(
    parts: Vec<(SourceStatus, Vec<UsbEvidenceRecord>)>,
) -> (UsbDeepReport, Vec<SourceStatus>) {
    let mut evidence = Vec::new();
    let mut sources = Vec::with_capacity(parts.len());
    for (status, mut records) in parts {
        sources.push(status);
        evidence.append(&mut records);
    }
    (correlate(evidence), sources)
}
```

Update the `UsbScanReport` literals in `tests/source_status.rs` and
`tests/usb_presentation.rs` with `deep: UsbDeepReport::default()`.

- [ ] **Step 4: Add scan messages**

Replace the UI channel payload with:

```rust
enum ScanMessage {
    Progress(&'static str),
    Complete(ScanReport),
}
```

Add `WM_SCAN_PROGRESS = WM_APP + 2`. Each USB stage calls one of these exact labels:

```text
正在读取 USB 设备注册表……
正在读取 SetupAPI 安装日志……
正在读取 USB 事件日志……
正在读取用户挂载痕迹……
正在读取近期快捷方式……
正在关联 USB 证据……
```

The background thread sends progress and posts `WM_SCAN_PROGRESS`; the main thread reads the message and updates only `state.status`.

Reuse the existing `管理员重扫` button and `ShellExecuteW(..., "runas", ...)`
path. Do not introduce a second elevation mechanism. At scan start, call
Windows 7-compatible `IsUserAnAdmin()` once and pass that Boolean as
`include_all_users`; an ordinary process therefore reads the current user
only, while the copy opened by the user's explicit button click reads all
authorized profiles. Show the button whenever the process is not elevated,
rename it to `管理员扫描（所有用户）`, and hide it in the elevated copy. Never
trigger UAC automatically.

- [ ] **Step 5: Run and commit**

```powershell
cargo test --locked
git add src/usb src/app.rs src/lib.rs src/ui.rs tests/usb_scan_assembly.rs tests/source_status.rs tests/usb_presentation.rs
git commit -m "feat: assemble USB deep scan"
```

---

### Task 9: Add presentation and USB-specific filtering

**Files:**
- Create: `src/usb/filter.rs`
- Create: `tests/usb_deep_presentation.rs`
- Modify: `src/usb/mod.rs`
- Modify: `src/filter.rs`
- Modify: `src/presentation.rs`

- [ ] **Step 1: Write failing row and filter tests**

```rust
use usb_device_history::presentation::{
    usb_profile_row_values, usb_timeline_details,
    usb_timeline_row_values,
};
use usb_device_history::usb::filter::UsbDeepFilter;
use usb_device_history::usb::model::{
    AssociationConfidence, EvidenceAction, UsbEvidenceRecord,
    UsbTimelineEvent,
};
use chrono::{TimeZone, Utc};

fn sample_timeline() -> (UsbEvidenceRecord, UsbTimelineEvent) {
    let time = Utc.with_ymd_and_hms(2026, 7, 25, 1, 2, 3).unwrap();
    let evidence = UsbEvidenceRecord::new(
        EvidenceAction::Connected,
        Some(time),
        "DriverFrameworks",
        "event:42",
    )
    .with_device_instance(r"USB\VID_0781&PID_5591\SERIAL-A");
    let event = UsbTimelineEvent {
        evidence_id: 1,
        profile_id: Some(0),
        confidence: Some(AssociationConfidence::Confirmed),
        association_reason: "设备实例路径完全一致".into(),
        conflict: None,
        paired_evidence_id: None,
        duration_seconds: None,
    };
    (evidence, event)
}

#[test]
fn timeline_row_exposes_action_confidence_and_source() {
    let (evidence, event) = sample_timeline();
    let row = usb_timeline_row_values(&evidence, &event);
    assert_eq!(row[1], "连接");
    assert_eq!(row[4], "已确认");
    assert!(row[5].contains("DriverFrameworks"));
}

#[test]
fn filter_combines_date_action_and_confidence() {
    let filter = UsbDeepFilter::parse(
        "",
        "2026-07-01",
        "2026-07-31",
        Some(EvidenceAction::Connected),
        Some(AssociationConfidence::High),
    )
    .unwrap();
    let (evidence, event) = sample_timeline();
    assert!(filter.matches_timeline(&evidence, &event));
}

#[test]
fn detail_explains_source_and_confidence() {
    let (evidence, event) = sample_timeline();
    let detail = usb_timeline_details(&evidence, &event);
    assert!(detail.contains("event:42"));
    assert!(detail.contains("已确认"));
    assert!(detail.contains("设备实例路径完全一致"));
    assert!(detail.contains("系统现有痕迹不代表完整插拔流水"));
}
```

- [ ] **Step 2: Verify the tests fail**

```powershell
cargo test --locked --test usb_deep_presentation
```

Expected: missing row helpers and `UsbDeepFilter`.

- [ ] **Step 3: Implement fixed row contracts**

Use these columns:

```rust
pub fn usb_profile_row_values(profile: &UsbDeviceProfile) -> [String; 8];
// 设备名称, VID:PID, 序列号, 首次痕迹, 最后痕迹, 证据数, 当前状态, 最高可信度

pub fn usb_timeline_row_values(
    evidence: &UsbEvidenceRecord,
    event: &UsbTimelineEvent,
) -> [String; 7];
// 时间, 动作, 设备/实例, 用户, 可信度, 来源, 关联依据

pub fn usb_unmatched_row_values(evidence: &UsbEvidenceRecord) -> [String; 6];
// 时间, 动作, 原始标识, 用户, 来源, 未关联原因

pub fn usb_timeline_details(
    evidence: &UsbEvidenceRecord,
    event: &UsbTimelineEvent,
) -> String;

pub fn usb_profile_details(
    profile: &UsbDeviceProfile,
    evidence: &[UsbEvidenceRecord],
) -> String;

pub fn usb_unmatched_details(
    evidence: &UsbEvidenceRecord,
    event: &UsbTimelineEvent,
) -> String;
```

Missing times display `未记录`; they do not use the current time.

- [ ] **Step 4: Implement USB filter**

Make the existing `parse_date` helper `pub(crate)` and reuse it from
`UsbDeepFilter::parse`; do not copy the date validation. Add optional
action/confidence. A requested minimum confidence matches that level or
stronger. Profile filtering matches name, VID/PID, serial and evidence source
text.

- [ ] **Step 5: Run and commit**

```powershell
cargo test --locked --test usb_deep_presentation
cargo test --locked
git add src/usb/filter.rs src/usb/mod.rs src/filter.rs src/presentation.rs tests/usb_deep_presentation.rs
git commit -m "feat: present and filter USB evidence"
```

---

### Task 10: Build the native USB tabs and virtual list

**Files:**
- Create: `src/ui/usb.rs`
- Modify: `src/ui.rs`
- Modify: `src/ui/tables.rs`

- [ ] **Step 1: Define the USB view state and controls**

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum UsbView {
    Profiles,
    Timeline,
    Unmatched,
}

pub(super) struct UsbControls {
    pub tabs: HWND,
    pub list: HWND,
    pub action_filter: HWND,
    pub confidence_filter: HWND,
    pub profile_indices: RefCell<Vec<usize>>,
    pub timeline_indices: RefCell<Vec<usize>>,
    pub unmatched_indices: RefCell<Vec<u64>>,
    pub view: UsbView,
}
```

Create `WC_TABCONTROLW` with the labels `设备档案`, `使用时间线`, `未关联证据`. Create one `LVS_OWNERDATA | LVS_REPORT | LVS_SINGLESEL` list dedicated to USB and two `COMBOBOX` filters. Reuse the existing search and date edit controls.

Extend `InitCommonControlsEx` to request
`ICC_LISTVIEW_CLASSES | ICC_TAB_CLASSES | ICC_STANDARD_CLASSES`; do not add a
UI library.

- [ ] **Step 2: Implement tab switching and row text**

Handle:

- `TCN_SELCHANGE`: update `UsbView`, columns and item count;
- `LVN_GETDISPINFOW`: call the matching row helper;
- `LVN_COLUMNCLICK`: sort the relevant index vector, not the evidence store;
- `LVN_ITEMCHANGED`: call the matching profile/timeline/unmatched presentation
  detail helper and show full fields, source locator, record ID, original time,
  UTC time, local time, association rule, confidence explanation, conflict,
  warning and fixed evidence-boundary text.

For a paired disconnect event, also show the paired connection evidence ID
and formatted `duration_seconds`; never show a duration for an unpaired or
indirect event.

Use these column arrays:

```rust
const PROFILE_COLUMNS: [(&str, i32); 8] = [
    ("设备名称", 190), ("VID:PID", 90), ("序列号", 150),
    ("首次痕迹", 145), ("最后痕迹", 145), ("证据数", 65),
    ("当前状态", 80), ("可信度", 80),
];
const TIMELINE_COLUMNS: [(&str, i32); 7] = [
    ("时间", 145), ("动作", 85), ("设备 / 实例", 210),
    ("用户", 110), ("可信度", 80), ("来源", 180), ("关联依据", 230),
];
const UNMATCHED_COLUMNS: [(&str, i32); 6] = [
    ("时间", 145), ("动作", 90), ("原始标识", 240),
    ("用户", 110), ("来源", 190), ("未关联原因", 240),
];
```

- [ ] **Step 3: Route USB notifications out of `tables.rs`**

In `WM_NOTIFY`, call `usb::handle_notify` first when `hwndFrom` is the USB tab or USB list. Remove the old `Page::Usb` sorting, normal list insertion and selection branches from `src/ui/tables.rs`. Network and browser behavior must remain unchanged.

- [ ] **Step 4: Layout and visibility**

When `Page::Usb` is active:

- show USB tabs/list/action/confidence filters;
- hide shared normal list and browser list;
- place action/confidence on a second USB-only filter row and the tabs below
  that row, so the existing search/date buttons retain their current widths;
- place the owner-data list inside the tab client area;
- keep the existing details box below the list.

When leaving the USB page, hide every USB-specific control. Keep the minimum window size at 800×560 and verify controls do not overlap at 1024×768.

- [ ] **Step 5: Add source status and summary rendering**

The status line must report profile, timeline, indirect and unmatched counts. The details box before a row is selected shows all USB source statuses and the fixed text:

```text
系统现有痕迹不代表完整插拔流水；“安装”“出现”“挂载”和“文件访问”不会被冒充为连接或断开。
```

- [ ] **Step 6: Run tests and current-machine GUI smoke test**

```powershell
cargo fmt --all -- --check
cargo test --locked
cargo build --locked
```

Launch the debug executable on the current machine and verify:

1. three USB tabs switch without blocking;
2. row counts match the status line;
3. selecting each row type displays complete details;
4. filters update the active view;
5. network and browser pages still work;
6. closing the window exits without a leftover process.

- [ ] **Step 7: Commit**

```powershell
git add src/ui.rs src/ui/tables.rs src/ui/usb.rs
git commit -m "feat: add USB deep inspection views"
```

---

### Task 11: Finish permission behavior, documentation and release gates

**Files:**
- Modify: `README.md`
- Modify: `tests/usb_user_artifacts.rs`
- Modify: `tests/usb_scan_assembly.rs`
- Verify: `scripts/build-win7.ps1`
- Verify: `scripts/package-portable.ps1`

- [ ] **Step 1: Add permission-boundary regression tests**

Put scope selection behind this pure helper in `user_artifacts.rs`:

```rust
pub fn select_user_profiles(
    include_all_users: bool,
    current: UserProfile,
    discovered: Vec<UserProfile>,
) -> Vec<UserProfile> {
    if !include_all_users {
        return vec![current];
    }
    let mut profiles = discovered;
    if !profiles.iter().any(|profile| profile.sid == current.sid) {
        profiles.push(current);
    }
    profiles.sort_by(|left, right| left.sid.cmp(&right.sid));
    profiles.dedup_by(|left, right| left.sid == right.sid);
    profiles
}
```

In `tests/usb_user_artifacts.rs`, verify `false` returns only the current
profile, `true` returns current plus discovered profiles exactly once, and the
existing denied-user test still preserves readable evidence. The UI is the
only caller that derives `include_all_users` from `IsUserAnAdmin()`; ordinary
scans never enumerate other profiles.

- [ ] **Step 2: Run all quality gates**

```powershell
cargo fmt --all -- --check
cargo test --locked
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-win7.ps1 -Architecture all
```

Expected: formatting clean, all tests pass, both `i686-win7-windows-msvc` and `x86_64-win7-windows-msvc` release builds succeed.

- [ ] **Step 3: Inspect PE compatibility**

Use `pefile` to assert:

- x86 machine `0x14c`;
- x64 machine `0x8664`;
- subsystem version no higher than 6.1;
- imports do not contain `GetSystemTimePreciseAsFileTime`, `WaitOnAddress`, `WakeByAddress*`, `GetTempPath2*`, `GetDpiForWindow`, `CreateFile2` or `GetOverlappedResultEx`.

- [ ] **Step 4: Update README at the bottom**

Append a dated entry documenting:

- the three USB deep-inspection views;
- current-user versus administrator all-user scope;
- no raw sectors, VSS, monitoring, persistence or export;
- confirmed/high/indirect/unmatched meanings;
- SetupAPI installation is not insertion;
- Windows 7 VM runtime remains a separate gate until actually executed.

- [ ] **Step 5: Rebuild the portable package**

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package-portable.ps1
Get-Content release\SHA256SUMS.txt
```

Expected: ZIP contains x86/x64 EXEs, README, LICENSE and SHA256SUMS.

- [ ] **Step 6: Final code review and commit**

Review the diff from `15c6436` to `HEAD` for evidence overstatement, hidden writes, handle leaks, Windows 7 APIs and permission escalation. Resolve every Critical/Important issue, rerun Steps 2–5, then commit:

```powershell
git add README.md Cargo.toml Cargo.lock src tests scripts
git commit -m "feat: add USB deep inspection"
```

Do not claim Windows 7 runtime compatibility until the application has actually completed start/scan/exit on Windows 7 SP1 x86 and x64.
