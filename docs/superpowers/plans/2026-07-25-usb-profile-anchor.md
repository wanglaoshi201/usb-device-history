# USB Profile Anchor Noise Reduction Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Stop low-information USB interface traces from creating standalone “未知 USB 设备” profiles while preserving every source record for review.

**Architecture:** Precompute profile anchor keys from direct USB/USBSTOR inventory, exact VID/PID/serial identities, and ContainerID evidence. Canonicalized support identities may join those anchors regardless of scan order; otherwise they remain unmatched. Profile display fields are projected only from unique non-conflicting values, while presentation-only status wording distinguishes partial access/parse failures from total failures.

**Tech Stack:** Rust 2024, existing `windows`/`winreg` integrations, native Win32 UI, built-in Rust collections, existing Cargo test suite.

---

## File Map

- Modify `src/usb/correlate.rs`: anchor selection, canonical identity keys, storage inventory keys, unmatched reason, safe profile-field projection.
- Modify `src/presentation.rs`: partial-access and partial-parse user-facing labels.
- Modify `tests/usb_correlation.rs`: regression coverage for weak evidence, order independence, canonical identities, USBSTOR anchors, non-merging, and session tests under the new anchor rule.
- Modify `tests/usb_presentation.rs`: partial-versus-total failure wording.
- Modify `README.md`: append the dated profile-noise-reduction release note at the bottom.

No new dependency, persistent store, registry write, privilege bypass, or background collector is required.

### Task 1: Anchor Profiles and Canonicalize Device Identities

**Files:**
- Modify: `tests/usb_correlation.rs`
- Modify: `src/usb/correlate.rs`

- [ ] **Step 1: Add the failing anchor helpers and regression tests**

Append the helpers near the existing `exact` helper:

```rust
fn inventory_instance(record_id: &str, instance: &str, name: &str) -> UsbEvidenceRecord {
    let mut record = evidence(EvidenceAction::Seen, None, record_id);
    record.source_name = "USB 设备注册表库存".to_string();
    record.source_locator =
        format!(r"HKLM\SYSTEM\CurrentControlSet\Enum\USB\{instance}");
    record.device_instance = Some(instance.to_string());
    record
        .raw_fields
        .push(("设备名称".to_string(), name.to_string()));
    record
}

fn inventory_storage(record_id: &str, storage_id: &str, name: &str) -> UsbEvidenceRecord {
    let mut record = evidence(EvidenceAction::Seen, None, record_id);
    record.source_name = "USB 设备注册表库存".to_string();
    record.source_locator =
        format!(r"HKLM\SYSTEM\CurrentControlSet\Enum\USBSTOR\{storage_id}");
    record.storage_id = Some(storage_id.to_string());
    record
        .raw_fields
        .push(("设备名称".to_string(), name.to_string()));
    record
}
```

Append these tests:

```rust
#[test]
fn interface_only_seen_evidence_stays_unmatched_without_an_anchor() {
    let mut interface = evidence(EvidenceAction::Seen, None, "interface");
    interface.source_name = "USB DeviceClasses".to_string();
    interface.device_instance =
        Some(r"\\?\USB#VID_1234&PID_5678#6&ABC&0&3#{A5DCBF10-6530-11D2-901F-00C04FB951ED}".to_string());

    let report = correlate_evidence(vec![interface]);

    assert!(report.profiles.is_empty());
    assert_eq!(report.evidence.len(), 1);
    assert_eq!(report.unmatched_evidence_ids, vec![1]);
    assert!(report.timeline[0]
        .association_reason
        .contains("未匹配到可建立档案的 USB 锚点"));
}

#[test]
fn canonical_interface_joins_a_future_inventory_anchor() {
    let inventory = inventory_instance(
        "inventory",
        r"USB\VID_1234&PID_5678\6&ABC&0&3",
        "测试 USB 设备",
    );
    let mut interface = evidence(EvidenceAction::Seen, None, "interface");
    interface.source_name = "USB DeviceClasses".to_string();
    interface.device_instance =
        Some(r"\\?\USB#VID_1234&PID_5678#6&ABC&0&3#{A5DCBF10-6530-11D2-901F-00C04FB951ED}".to_string());

    let forward = correlate_evidence(vec![interface.clone(), inventory.clone()]);
    let reverse = correlate_evidence(vec![inventory, interface]);

    for report in [forward, reverse] {
        assert_eq!(report.profiles.len(), 1);
        assert_eq!(report.profiles[0].display_name, "测试 USB 设备");
        assert_eq!(report.profiles[0].evidence_ids.len(), 2);
        assert!(report.unmatched_evidence_ids.is_empty());
    }
}

#[test]
fn direct_usbstor_inventory_anchors_matching_wpd_evidence() {
    let storage = r"USBSTOR\DISK&VEN_TEST&PROD_FLASH\SERIAL-A";
    let inventory = inventory_storage("inventory", storage, "测试 U 盘");
    let mut wpd = evidence(EvidenceAction::Seen, None, "wpd");
    wpd.source_name = "Windows Portable Devices".to_string();
    wpd.storage_id =
        Some(r"SWD\WPDBUSENUM\_??_USBSTOR#DISK&VEN_TEST&PROD_FLASH#SERIAL-A".to_string());

    let report = correlate_evidence(vec![wpd, inventory]);

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].display_name, "测试 U 盘");
    assert_eq!(report.profiles[0].evidence_ids.len(), 2);
    assert!(report.unmatched_evidence_ids.is_empty());
}

#[test]
fn indirect_wpd_storage_identity_does_not_anchor_by_itself() {
    let mut wpd = evidence(EvidenceAction::Seen, None, "wpd");
    wpd.source_name = "Windows Portable Devices".to_string();
    wpd.storage_id =
        Some(r"SWD\WPDBUSENUM\_??_USBSTOR#DISK&VEN_TEST&PROD_FLASH#SERIAL-A".to_string());

    let report = correlate_evidence(vec![wpd]);

    assert!(report.profiles.is_empty());
    assert_eq!(report.unmatched_evidence_ids, vec![1]);
}

#[test]
fn canonicalization_keeps_different_interface_segments_separate() {
    let inventory = inventory_instance(
        "inventory",
        r"USB\VID_1234&PID_5678&MI_00\6&ABC&0&0000",
        "复合 USB 设备",
    );
    let mut other_interface = evidence(EvidenceAction::Seen, None, "mi-01");
    other_interface.source_name = "USB DeviceClasses".to_string();
    other_interface.device_instance =
        Some(r"\\?\USB#VID_1234&PID_5678&MI_01#6&ABC&0&0001#{A5DCBF10-6530-11D2-901F-00C04FB951ED}".to_string());

    let report = correlate_evidence(vec![other_interface, inventory]);

    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 1);
    assert_eq!(report.unmatched_evidence_ids.len(), 1);
}
```

- [ ] **Step 2: Run the focused test and verify RED**

Run:

```powershell
& 'C:\Users\王森01\.cargo\bin\cargo.exe' test --locked --test usb_correlation
```

Expected: the interface-only and WPD-only cases incorrectly create profiles, canonical `#`/`\` identities do not join, and direct USBSTOR inventory does not create the expected profile.

- [ ] **Step 3: Add canonical keys and anchor precomputation**

In `src/usb/correlate.rs`, extend the key enum:

```rust
enum DeviceKey {
    Exact(String, String, String),
    Instance(String),
    Container(String),
    Storage(String),
}
```

Add the following helpers beside `normalized`:

```rust
const INVENTORY_SOURCE: &str = "USB 设备注册表库存";
const UNANCHORED_REASON: &str =
    "只有接口或间接身份，未匹配到可建立档案的 USB 锚点";

fn is_braced_guid(value: &str) -> bool {
    value.len() == 38
        && value.starts_with('{')
        && value.ends_with('}')
        && value
            .bytes()
            .enumerate()
            .all(|(index, byte)| match index {
                0 | 37 => matches!(byte, b'{' | b'}'),
                9 | 14 | 19 | 24 => byte == b'-',
                _ => byte.is_ascii_hexdigit(),
            })
}

fn canonical_identity(value: &str) -> Option<String> {
    let replaced = value.trim().replace('#', r"\").to_ascii_uppercase();
    let without_prefix = replaced
        .strip_prefix("\\\\?\\")
        .or_else(|| replaced.strip_prefix("\\??\\"))
        .unwrap_or(&replaced);
    let mut parts: Vec<_> = without_prefix
        .split('\\')
        .filter(|part| !part.is_empty())
        .collect();
    if parts.last().is_some_and(|part| is_braced_guid(part)) {
        parts.pop();
    }
    if let Some(start) = parts.iter().position(|part| {
        *part == "USB" || *part == "USBSTOR" || part.ends_with("_USBSTOR")
    }) {
        parts.drain(..start);
        if parts.first().is_some_and(|part| part.ends_with("_USBSTOR")) {
            parts[0] = "USBSTOR";
        }
    }
    (!parts.is_empty()).then(|| parts.join(r"\"))
}

fn is_inventory_record(record: &UsbEvidenceRecord) -> bool {
    record.source_name == INVENTORY_SOURCE
        && (record
            .device_instance
            .as_deref()
            .and_then(canonical_identity)
            .is_some()
            || record
                .storage_id
                .as_deref()
                .and_then(canonical_identity)
                .is_some())
}

fn is_profile_anchor(record: &UsbEvidenceRecord) -> bool {
    is_inventory_record(record)
        || record
            .container_id
            .as_deref()
            .and_then(normalized)
            .is_some()
        || matches!(
            (
                record.vid.as_deref().and_then(normalized),
                record.pid.as_deref().and_then(normalized),
                record.serial.as_deref().and_then(valid_serial),
            ),
            (Some(_), Some(_), Some(_))
        )
}

fn can_seed_profile(
    record: &UsbEvidenceRecord,
    aliases: &[(DeviceKey, AssociationConfidence, &'static str)],
    anchor_keys: &BTreeSet<DeviceKey>,
) -> bool {
    is_profile_anchor(record)
        || aliases
            .iter()
            .any(|(key, _, _)| anchor_keys.contains(key))
}
```

Update `device_aliases` to canonicalize direct identities and expose storage identities without letting them create profiles by themselves:

```rust
fn device_aliases(
    record: &UsbEvidenceRecord,
) -> Vec<(DeviceKey, AssociationConfidence, &'static str)> {
    let mut aliases = Vec::with_capacity(4);
    if let (Some(vid), Some(pid), Some(serial)) = (
        record.vid.as_deref().and_then(normalized),
        record.pid.as_deref().and_then(normalized),
        record.serial.as_deref().and_then(valid_serial),
    ) {
        aliases.push((
            DeviceKey::Exact(vid, pid, serial),
            AssociationConfidence::High,
            "VID、PID 与有效序列号完全一致",
        ));
    }
    if let Some(instance) = record
        .device_instance
        .as_deref()
        .and_then(canonical_identity)
    {
        aliases.push((
            DeviceKey::Instance(instance),
            AssociationConfidence::Confirmed,
            "规范化设备实例完全一致",
        ));
    }
    if let Some(container) = record.container_id.as_deref().and_then(normalized) {
        aliases.push((
            DeviceKey::Container(container),
            AssociationConfidence::High,
            "容器标识完全一致",
        ));
    }
    if let Some(storage) = record.storage_id.as_deref().and_then(canonical_identity) {
        aliases.push((
            DeviceKey::Storage(storage),
            if is_inventory_record(record) {
                AssociationConfidence::Confirmed
            } else {
                AssociationConfidence::Indirect
            },
            if is_inventory_record(record) {
                "USBSTOR 库存实例完全一致"
            } else {
                "存储实例与 USBSTOR 库存完全一致"
            },
        ));
    }
    aliases
}
```

Before the first-pass loop, precompute:

```rust
let anchor_keys: BTreeSet<_> = evidence
    .iter()
    .filter(|record| is_profile_anchor(record))
    .flat_map(device_aliases)
    .map(|(key, _, _)| key)
    .collect();
```

Insert this guarded match arm immediately before the existing unguarded `0 =>` group-creation arm. The existing group-creation arm then remains the path for anchor-backed evidence:

```rust
0 if !can_seed_profile(record, &aliases, &anchor_keys) => (
        None,
        AssociationConfidence::Indirect,
        UNANCHORED_REASON.to_string(),
        None,
    ),
```

Do not let the later drive/volume indirect pass overwrite this reason:

```rust
if event.profile_id.is_some()
    || event.conflict.is_some()
    || !device_aliases(&evidence[index]).is_empty()
{
    continue;
}
```

- [ ] **Step 4: Update connection-session tests to include an explicit inventory anchor**

The new design intentionally rejects instance-only connection pairs unless an anchor exists. In these existing tests, add:

```rust
let anchor = inventory_instance("inventory", "INSTANCE-A", "测试 USB 设备");
```

and include `anchor` in the vector passed to `correlate_evidence`:

- `does_not_pair_disconnect_before_connect`
- `pairs_later_disconnect_with_connected_for_same_profile`
- `indirect_events_do_not_replace_or_close_a_confirmed_connection`
- `does_not_pair_connected_and_disconnected_at_same_time`
- `does_not_invent_pairing_when_timestamps_are_missing`
- `simultaneous_latest_connect_and_disconnect_leave_state_unknown`

Keep the assertions based on `source_record_id`, action, state, and pairing rather than hard-coded evidence array positions.

- [ ] **Step 5: Run the focused test and verify GREEN**

Run:

```powershell
& 'C:\Users\王森01\.cargo\bin\cargo.exe' test --locked --test usb_correlation
```

Expected: all correlation tests pass; low-information interface evidence remains unmatched while canonical anchor matches are order-independent.

- [ ] **Step 6: Commit Task 1**

```powershell
git add -- src/usb/correlate.rs tests/usb_correlation.rs
git -c user.name=Codex -c user.email=codex@local commit -m "fix: anchor USB profiles to physical evidence"
```

### Task 2: Project the Best Non-Conflicting Profile Fields

**Files:**
- Modify: `tests/usb_correlation.rs`
- Modify: `src/usb/correlate.rs`

- [ ] **Step 1: Add failing projection tests**

Append:

```rust
#[test]
fn profile_prefers_a_real_name_over_the_unknown_placeholder() {
    let mut weak_name =
        inventory_instance("weak-name", "INSTANCE-A", "未知 USB 设备");
    let mut better_name =
        inventory_instance("better-name", "INSTANCE-A", "Canon TR160 series");
    weak_name.vid = Some("04A9".to_string());
    weak_name.pid = Some("1176".to_string());
    better_name.vid = Some("04a9".to_string());
    better_name.pid = Some("1176".to_string());

    let report = correlate_evidence(vec![weak_name, better_name]);
    let profile = &report.profiles[0];

    assert_eq!(profile.display_name, "Canon TR160 series");
    assert_eq!(profile.vid.as_deref(), Some("04A9"));
    assert_eq!(profile.pid.as_deref(), Some("1176"));
}

#[test]
fn profile_does_not_project_conflicting_vid_pid_values() {
    let mut first = inventory_instance("first", "INSTANCE-A", "测试设备");
    first.vid = Some("1111".to_string());
    first.pid = Some("2222".to_string());
    let mut second = inventory_instance("second", "INSTANCE-A", "测试设备");
    second.vid = Some("3333".to_string());
    second.pid = Some("4444".to_string());

    let report = correlate_evidence(vec![first, second]);
    let profile = &report.profiles[0];

    assert_eq!(profile.vid, None);
    assert_eq!(profile.pid, None);
}

#[test]
fn noise_reduction_preserves_every_input_evidence_record() {
    let inventory =
        inventory_instance("inventory", "INSTANCE-A", "测试 USB 设备");
    let mut matched = evidence(EvidenceAction::Seen, None, "matched");
    matched.device_instance = Some("INSTANCE-A".to_string());
    let mut unmatched = evidence(EvidenceAction::Seen, None, "unmatched");
    unmatched.device_instance = Some("INSTANCE-B".to_string());

    let report = correlate_evidence(vec![unmatched, matched, inventory]);

    assert_eq!(report.evidence.len(), 3);
    assert_eq!(report.profiles.len(), 1);
    assert_eq!(report.profiles[0].evidence_ids.len(), 2);
    assert_eq!(report.unmatched_evidence_ids.len(), 1);
}
```

- [ ] **Step 2: Run the focused test and verify RED**

Run:

```powershell
& 'C:\Users\王森01\.cargo\bin\cargo.exe' test --locked --test usb_correlation
```

Expected: the placeholder name wins based on sort order and non-exact profiles leave the unique VID/PID blank.

- [ ] **Step 3: Implement conservative profile projection**

Add:

```rust
const UNKNOWN_DEVICE_NAME: &str = "未知 USB 设备";

fn best_display_name(indices: &[usize], evidence: &[UsbEvidenceRecord]) -> String {
    let names: Vec<_> = indices
        .iter()
        .filter_map(|index| {
            evidence[*index]
                .raw_fields
                .iter()
                .find(|(key, value)| key == "设备名称" && !value.trim().is_empty())
                .map(|(_, value)| value.trim().to_string())
        })
        .collect();
    names
        .iter()
        .find(|name| !name.eq_ignore_ascii_case(UNKNOWN_DEVICE_NAME))
        .cloned()
        .or_else(|| names.into_iter().next())
        .unwrap_or_else(|| UNKNOWN_DEVICE_NAME.to_string())
}

fn unique_vid_pid(
    indices: &[usize],
    evidence: &[UsbEvidenceRecord],
) -> (Option<String>, Option<String>) {
    let pairs: BTreeSet<_> = indices
        .iter()
        .filter_map(|index| {
            Some((
                evidence[*index].vid.as_deref().and_then(normalized)?,
                evidence[*index].pid.as_deref().and_then(normalized)?,
            ))
        })
        .collect();
    if pairs.len() == 1 {
        let (vid, pid) = pairs.into_iter().next().expect("已确认只有一组 VID/PID");
        (Some(vid), Some(pid))
    } else {
        (None, None)
    }
}

fn unique_serial(indices: &[usize], evidence: &[UsbEvidenceRecord]) -> Option<String> {
    let values: BTreeSet<_> = indices
        .iter()
        .filter_map(|index| evidence[*index].serial.as_deref().and_then(valid_serial))
        .collect();
    (values.len() == 1)
        .then(|| values.into_iter().next())
        .flatten()
}
```

In `build_profile`, replace the current name and exact-only field projection with:

```rust
let display_name = best_display_name(&indices, evidence);
let (vid, pid, serial) = match &group.exact_key {
    Some(DeviceKey::Exact(vid, pid, serial)) => {
        (Some(vid.clone()), Some(pid.clone()), Some(serial.clone()))
    }
    _ => {
        let (vid, pid) = unique_vid_pid(&indices, evidence);
        (vid, pid, unique_serial(&indices, evidence))
    }
};
```

Leave category/vendor projection conservative and leave raw evidence untouched.

- [ ] **Step 4: Run the focused test and verify GREEN**

```powershell
& 'C:\Users\王森01\.cargo\bin\cargo.exe' test --locked --test usb_correlation
```

Expected: all correlation tests pass, real names win, unique identifiers display, conflicting identifiers remain blank, and evidence count is unchanged.

- [ ] **Step 5: Commit Task 2**

```powershell
git add -- src/usb/correlate.rs tests/usb_correlation.rs
git -c user.name=Codex -c user.email=codex@local commit -m "fix: project reliable USB profile fields"
```

### Task 3: Distinguish Partial Source Failures in User-Facing Text

**Files:**
- Modify: `tests/usb_presentation.rs`
- Modify: `src/presentation.rs`

- [ ] **Step 1: Add failing presentation tests**

Append:

```rust
#[test]
fn labels_retained_registry_records_as_partial_permission() {
    let status = SourceStatus {
        name: "USB DeviceClasses",
        state: SourceState::AccessDenied,
        detail: Some(
            r"HKLM\SYSTEM\CurrentControlSet\Control\DeviceClasses：检查 7305 个候选，已保留 248 条；部分节点失败（277 处：读取失败 0，权限不足 277）"
                .to_string(),
        ),
    };

    assert!(source_status_text(&status)
        .starts_with("USB DeviceClasses：部分节点权限不足"));
}

#[test]
fn labels_retained_event_records_as_partial_parse_failure() {
    let status = SourceStatus {
        name: "Kernel-PnP Configuration 400 USB 事件",
        state: SourceState::Failed,
        detail: Some(
            "通道：Microsoft-Windows-Kernel-PnP/Configuration；候选：360；保留：108；拒绝：32；截断：否；错误：USB 事件缺少可识别的设备实例"
                .to_string(),
        ),
    };

    assert!(source_status_text(&status)
        .starts_with("Kernel-PnP Configuration 400 USB 事件：部分记录解析失败"));
}

#[test]
fn total_permission_and_read_failures_keep_existing_labels() {
    let denied = SourceStatus {
        name: "USB 注册表",
        state: SourceState::AccessDenied,
        detail: Some("拒绝访问".to_string()),
    };
    let failed = SourceStatus {
        name: "USB 事件",
        state: SourceState::Failed,
        detail: Some("通道无法打开".to_string()),
    };

    assert!(source_status_text(&denied).starts_with("USB 注册表：权限不足"));
    assert!(source_status_text(&failed).starts_with("USB 事件：读取失败"));
}
```

- [ ] **Step 2: Run the presentation test and verify RED**

```powershell
& 'C:\Users\王森01\.cargo\bin\cargo.exe' test --locked --test usb_presentation
```

Expected: the two partial cases still use the total-failure labels.

- [ ] **Step 3: Implement minimal count-aware wording**

Add above `source_status_text`:

```rust
fn detail_count(detail: &str, marker: &str) -> Option<usize> {
    let suffix = detail.split_once(marker)?.1.trim_start();
    let digits: String = suffix
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    (!digits.is_empty()).then(|| digits.parse().ok()).flatten()
}
```

Change only the label selection:

```rust
let detail = status.detail.as_deref().unwrap_or("");
let state = match status.state {
    SourceState::Available => "可用",
    SourceState::Empty => "未发现记录",
    SourceState::Unavailable => "系统未提供",
    SourceState::AccessDenied
        if detail.contains("部分节点失败")
            && detail_count(detail, "已保留 ").is_some_and(|count| count > 0) =>
    {
        "部分节点权限不足"
    }
    SourceState::AccessDenied => "权限不足",
    SourceState::Corrupt => "内容损坏",
    SourceState::ClearedOrRotated => "可能已清理或轮转",
    SourceState::Truncated => "达到读取上限",
    SourceState::Failed
        if detail_count(detail, "保留：").is_some_and(|count| count > 0)
            && detail_count(detail, "拒绝：").is_some_and(|count| count > 0) =>
    {
        "部分记录解析失败"
    }
    SourceState::Failed => "读取失败",
};
```

Do not change `SourceState`, `UsbScanReport::is_partial`, or the original error details.

- [ ] **Step 4: Run focused presentation tests and verify GREEN**

```powershell
& 'C:\Users\王森01\.cargo\bin\cargo.exe' test --locked --test usb_presentation
```

Expected: partial and total failure labels are distinct and all presentation tests pass.

- [ ] **Step 5: Commit Task 3**

```powershell
git add -- src/presentation.rs tests/usb_presentation.rs
git -c user.name=Codex -c user.email=codex@local commit -m "fix: clarify partial USB source failures"
```

### Task 4: Document, Verify, Scan, and Package

**Files:**
- Modify: `README.md`
- Verify only: all source/test/resource files

- [ ] **Step 1: Append the dated README entry at the file bottom**

Append exactly:

```markdown

### 2026-07-25 — USB 设备档案去噪

- 设备档案改为由 USB/USBSTOR 库存、稳定 VID/PID/序列号或 ContainerID 锚点建立；只有接口路径的低信息痕迹在无法匹配锚点时进入“未关联证据”，原始证据不会删除。
- 设备实例关联会规范化 `#`、`\`、设备路径前缀和末尾接口类 GUID，但不会按 VID/PID 或名称模糊合并同型号设备。
- 档案优先显示有效设备名称，并只投影档案内唯一、不冲突的 VID/PID/序列号。
- 数据源说明区分“部分节点权限不足”“部分记录解析失败”与整源读取失败；程序仍不修改注册表 ACL，也不会绕过 Windows 权限。
```

- [ ] **Step 2: Run format and focused regression checks**

```powershell
& 'C:\Users\王森01\.cargo\bin\cargo.exe' fmt --all -- --check
& 'C:\Users\王森01\.cargo\bin\cargo.exe' test --locked --test usb_correlation
& 'C:\Users\王森01\.cargo\bin\cargo.exe' test --locked --test usb_presentation
git diff --check
```

Expected: every command exits `0`.

- [ ] **Step 3: Run the full test suite**

```powershell
& 'C:\Users\王森01\.cargo\bin\cargo.exe' test --locked
```

Expected: all unit, integration, binary-resource, and documentation tests pass with zero failures.

- [ ] **Step 4: Build both Windows 7 targets**

```powershell
& .\scripts\build-win7.ps1 -Architecture x86
& .\scripts\build-win7.ps1 -Architecture x64
```

Expected: both release builds exit `0`; the existing PE/resource tests continue to verify manifest, icon, VERSIONINFO, architecture, GUI subsystem, and forbidden imports.

- [ ] **Step 5: Perform the local USB scan comparison**

Run the x64 release executable, choose “管理员扫描（所有用户）”, and record:

- device profile count;
- timeline/evidence count;
- unmatched evidence count;
- `USB DeviceClasses` and `Kernel-PnP Configuration 400` visible status labels.

Compare against the supplied pre-fix evidence: 166 profiles, 307 timeline entries, 137 unmatched entries, `USB DeviceClasses：权限不足`, and `Kernel-PnP Configuration 400 USB 事件：读取失败`.

Acceptance:

- profile count decreases;
- evidence/timeline records remain available rather than disappearing;
- unmatched count increases by the records no longer promoted to profiles;
- known named devices such as “Canon TR160 series” remain profiles;
- partial source labels use the new wording;
- selecting moved records in “未关联证据” still displays source locator and raw identity;
- the application closes without a remaining `usb-device-history.exe` process.

- [ ] **Step 6: Commit documentation**

```powershell
git add -- README.md
git -c user.name=Codex -c user.email=codex@local commit -m "docs: document USB profile noise reduction"
```

- [ ] **Step 7: Create and independently verify the unique package**

```powershell
& .\scripts\package-portable.ps1
```

Resolve the exact expected package path from the committed HEAD:

```powershell
$shortSha = git rev-parse --short=8 HEAD
$packagePath =
    "release\本机历史记录查看器-v1.0.0-Win7至Win11-便携版-$shortSha.zip"
Get-Item -LiteralPath $packagePath
```

Open the ZIP with `System.IO.Compression.ZipFile`, verify it contains only:

```text
LICENSE
README.md
SHA256SUMS.txt
本机历史记录查看器-win7-x86.exe
本机历史记录查看器-win7-x64.exe
```

Recompute both EXE SHA-256 values from ZIP streams and compare them with `SHA256SUMS.txt`. Do not overwrite or remove any older ZIP.

- [ ] **Step 8: Confirm final repository state**

```powershell
git status --short
git log -6 --oneline
```

Expected: working tree clean; the design, implementation, presentation, and README commits are present; release artifacts remain ignored.
