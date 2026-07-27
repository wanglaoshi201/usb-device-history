//! 将不同来源的 USB 证据保守地归并为设备档案和时间线。

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, btree_map::Entry};

use chrono::{DateTime, Utc};

use super::model::{
    AssociationConfidence, ConnectionState, EvidenceAction, UsbDeepReport, UsbDeviceProfile,
    UsbEvidenceRecord, UsbTimelineEvent,
};

const INVENTORY_SOURCE: &str = "USB 设备注册表库存";
const UNANCHORED_REASON: &str = "只有接口或间接身份，未匹配到可建立档案的 USB 锚点";
const UNKNOWN_DEVICE_NAME: &str = "未知 USB 设备";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum DeviceKey {
    Exact(String, String, String),
    Instance(String),
    Container(String),
    Storage(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AliasOwner {
    Unique(usize),
    Ambiguous,
}

enum IndirectAssociation {
    Matched(usize, String),
    Unmatched(String),
}

#[derive(Default)]
struct Group {
    evidence_indices: Vec<usize>,
    exact_key: Option<DeviceKey>,
    conflict: Option<String>,
}

/// 对扫描所得证据精确去重、确定性编号，并生成保守关联的设备档案。
pub fn correlate_evidence(evidence: Vec<UsbEvidenceRecord>) -> UsbDeepReport {
    let mut evidence = evidence;
    for record in &mut evidence {
        record.id = 0;
    }
    let mut seen = HashSet::new();
    let mut evidence: Vec<_> = evidence
        .into_iter()
        .filter(|record| seen.insert(record.clone()))
        .collect();
    evidence.sort_by(compare_evidence);
    for (index, record) in evidence.iter_mut().enumerate() {
        record.id = index as u64 + 1;
    }

    let mut owners = BTreeMap::<DeviceKey, AliasOwner>::new();
    let mut groups = Vec::<Group>::new();
    let mut timeline: Vec<Option<UsbTimelineEvent>> = (0..evidence.len()).map(|_| None).collect();

    // 第一遍只让物理锚点建立档案并完成别名唯一性判定，杜绝支持证据先占档案。
    for (index, record) in evidence.iter().enumerate() {
        if !is_profile_anchor(record) {
            continue;
        }
        let aliases = device_aliases(record);
        let matched_profiles: BTreeSet<_> = aliases
            .iter()
            .filter_map(|(key, _, _)| match owners.get(key) {
                Some(AliasOwner::Unique(profile_id)) => Some(*profile_id),
                _ => None,
            })
            .collect();
        let has_ambiguous_alias = aliases
            .iter()
            .any(|(key, _, _)| owners.get(key) == Some(&AliasOwner::Ambiguous));

        let (profile_id, confidence, reason, conflict) = match matched_profiles.len() {
            0 if aliases.is_empty() => (
                None,
                AssociationConfidence::Indirect,
                "没有可用于设备归并的强标识".to_string(),
                None,
            ),
            0 => {
                let safe_aliases: Vec<_> = aliases
                    .iter()
                    .filter(|(key, _, _)| !owners.contains_key(key))
                    .cloned()
                    .collect();
                if has_ambiguous_alias && exact_alias(&safe_aliases).is_none() {
                    let message = "强标识在本次扫描中已指向多个设备档案".to_string();
                    (
                        None,
                        AssociationConfidence::Indirect,
                        message.clone(),
                        Some(message),
                    )
                } else {
                    let profile_id = groups.len();
                    let conflict =
                        has_ambiguous_alias.then(|| "证据包含已歧义的共享强标识".to_string());
                    groups.push(Group {
                        evidence_indices: vec![index],
                        exact_key: exact_alias(&safe_aliases),
                        conflict: conflict.clone(),
                    });
                    for (key, _, _) in &safe_aliases {
                        owners.insert(key.clone(), AliasOwner::Unique(profile_id));
                    }
                    let (confidence, reason) = strongest_alias(&safe_aliases);
                    let reason = if has_ambiguous_alias {
                        format!("{reason}；共享强标识已标记为歧义")
                    } else {
                        reason.to_string()
                    };
                    (Some(profile_id), confidence, reason, conflict)
                }
            }
            1 => {
                let profile_id = *matched_profiles.iter().next().expect("已确认仅有一个档案");
                let current_exact = exact_alias(&aliases);
                if current_exact.is_some()
                    && groups[profile_id].exact_key.is_some()
                    && current_exact != groups[profile_id].exact_key
                {
                    // 共享实例或容器不能覆盖互斥的 VID/PID/序列号；精确身份另建档案。
                    let message = "共享强标识对应的有效 VID、PID、序列号与已有档案冲突".to_string();
                    groups[profile_id].conflict = Some(message.clone());
                    for (key, _, _) in &aliases {
                        if owners.get(key) == Some(&AliasOwner::Unique(profile_id)) {
                            owners.insert(key.clone(), AliasOwner::Ambiguous);
                        }
                    }
                    let new_profile_id = groups.len();
                    let safe_aliases: Vec<_> = aliases
                        .iter()
                        .filter(|(key, _, _)| !owners.contains_key(key))
                        .cloned()
                        .collect();
                    let (confidence, reason) = strongest_alias(&safe_aliases);
                    groups.push(Group {
                        evidence_indices: vec![index],
                        exact_key: current_exact,
                        conflict: Some(message.clone()),
                    });
                    for (key, _, _) in safe_aliases {
                        owners.insert(key, AliasOwner::Unique(new_profile_id));
                    }
                    (
                        Some(new_profile_id),
                        confidence,
                        format!("{reason}；共享强标识与已有档案冲突"),
                        Some(message),
                    )
                } else {
                    // 当前证据的可信度只取处理前已实际命中的别名，不能被本条新别名抬升。
                    let matched_aliases: Vec<_> = aliases
                        .iter()
                        .filter(|(key, _, _)| {
                            owners.get(key) == Some(&AliasOwner::Unique(profile_id))
                        })
                        .cloned()
                        .collect();
                    groups[profile_id].evidence_indices.push(index);
                    if groups[profile_id].exact_key.is_none() {
                        groups[profile_id].exact_key = current_exact;
                    }
                    for (key, _, _) in &aliases {
                        if !owners.contains_key(key) {
                            owners.insert(key.clone(), AliasOwner::Unique(profile_id));
                        }
                    }
                    let (confidence, reason) = strongest_alias(&matched_aliases);
                    let conflict =
                        has_ambiguous_alias.then(|| "证据包含已歧义的共享强标识".to_string());
                    if let Some(message) = &conflict {
                        if groups[profile_id].conflict.is_none() {
                            groups[profile_id].conflict = Some(message.clone());
                        }
                    }
                    let reason = if has_ambiguous_alias {
                        format!("{reason}；共享强标识已标记为歧义")
                    } else {
                        reason.to_string()
                    };
                    (Some(profile_id), confidence, reason, conflict)
                }
            }
            _ => {
                let message = "强标识分别指向多个设备档案".to_string();
                for profile_id in matched_profiles {
                    groups[profile_id].conflict = Some(message.clone());
                }
                (
                    None,
                    AssociationConfidence::Indirect,
                    message.clone(),
                    Some(message),
                )
            }
        };

        timeline[index] = Some(UsbTimelineEvent {
            evidence_id: record.id,
            profile_id,
            confidence: Some(confidence),
            association_reason: reason,
            conflict,
            paired_evidence_id: None,
            duration_seconds: None,
        });
    }

    let anchor_owners = owners.clone();

    // 支持证据归档前，先用锚点建立盘符、卷和规范化存储身份的唯一所有者。
    let mut storage_owners = BTreeMap::new();
    let mut volume_owners = BTreeMap::new();
    let mut drive_owners = BTreeMap::new();
    for (index, event) in timeline.iter().enumerate() {
        let Some(event) = event else {
            continue;
        };
        if event.confidence == Some(AssociationConfidence::Indirect) {
            continue;
        }
        if let Some(profile_id) = event.profile_id {
            add_unique_owner(
                &mut storage_owners,
                evidence[index]
                    .storage_id
                    .as_deref()
                    .and_then(canonical_identity),
                profile_id,
            );
            add_unique_owner(
                &mut volume_owners,
                evidence[index].volume_guid.as_deref().and_then(normalized),
                profile_id,
            );
            add_unique_owner(
                &mut drive_owners,
                evidence[index].drive_letter.as_deref().and_then(normalized),
                profile_id,
            );
        }
    }

    // 第二遍仅将支持证据关联到已经完成唯一性判定的锚点，绝不新建设备档案。
    for (index, record) in evidence.iter().enumerate() {
        if is_profile_anchor(record) {
            continue;
        }
        let aliases = device_aliases(record);
        let anchor_profiles: BTreeSet<_> = aliases
            .iter()
            .filter_map(|(key, _, _)| match anchor_owners.get(key) {
                Some(AliasOwner::Unique(profile_id)) => Some(*profile_id),
                _ => None,
            })
            .collect();
        let known_profiles: BTreeSet<_> = aliases
            .iter()
            .filter_map(|(key, _, _)| match owners.get(key) {
                Some(AliasOwner::Unique(profile_id)) => Some(*profile_id),
                _ => None,
            })
            .collect();
        let has_ambiguous_alias = aliases
            .iter()
            .any(|(key, _, _)| owners.get(key) == Some(&AliasOwner::Ambiguous));

        let (profile_id, confidence, reason, conflict) = if aliases.is_empty() {
            (
                None,
                AssociationConfidence::Indirect,
                "没有可用于设备归并的强标识".to_string(),
                None,
            )
        } else if anchor_profiles.len() > 1 || known_profiles.len() > 1 {
            let message = "强标识分别指向多个设备档案".to_string();
            for profile_id in &known_profiles {
                groups[*profile_id].conflict = Some(message.clone());
            }
            (
                None,
                AssociationConfidence::Indirect,
                message.clone(),
                Some(message),
            )
        } else if let Some(profile_id) = anchor_profiles.iter().next().copied() {
            // 只用锚点 owners 中实际命中的别名计算当前事件可信度；本条新别名只登记到已知 owners。
            let matched_aliases: Vec<_> = aliases
                .iter()
                .filter(|(key, _, _)| {
                    anchor_owners.get(key) == Some(&AliasOwner::Unique(profile_id))
                })
                .cloned()
                .collect();
            let (confidence, reason) = strongest_alias(&matched_aliases);
            let indirect_conflict = if confidence == AssociationConfidence::Indirect
                && (record.volume_guid.is_some() || record.drive_letter.is_some())
            {
                match indirect_owner(record, &storage_owners, &volume_owners, &drive_owners) {
                    IndirectAssociation::Matched(owner, _) if owner == profile_id => None,
                    IndirectAssociation::Matched(_, reason)
                    | IndirectAssociation::Unmatched(reason) => Some(reason),
                }
            } else {
                None
            };

            if let Some(reason) = indirect_conflict {
                (None, AssociationConfidence::Indirect, reason, None)
            } else {
                groups[profile_id].evidence_indices.push(index);
                for (key, _, _) in &aliases {
                    if !owners.contains_key(key) {
                        owners.insert(key.clone(), AliasOwner::Unique(profile_id));
                    }
                }
                let conflict =
                    has_ambiguous_alias.then(|| "证据包含已歧义的共享强标识".to_string());
                if let Some(message) = &conflict
                    && groups[profile_id].conflict.is_none()
                {
                    groups[profile_id].conflict = Some(message.clone());
                }
                let reason = if has_ambiguous_alias {
                    format!("{reason}；共享强标识已标记为歧义")
                } else {
                    reason.to_string()
                };
                (Some(profile_id), confidence, reason, conflict)
            }
        } else if has_ambiguous_alias {
            let message = "强标识在本次扫描中存在歧义，已指向多个设备档案".to_string();
            (
                None,
                AssociationConfidence::Indirect,
                message.clone(),
                Some(message),
            )
        } else {
            (
                None,
                AssociationConfidence::Indirect,
                UNANCHORED_REASON.to_string(),
                None,
            )
        };

        timeline[index] = Some(UsbTimelineEvent {
            evidence_id: record.id,
            profile_id,
            confidence: Some(confidence),
            association_reason: reason,
            conflict,
            paired_evidence_id: None,
            duration_seconds: None,
        });
    }

    // 重新收集所有已确认直接证据的间接标识，再处理只含盘符或卷的弱证据。
    storage_owners.clear();
    volume_owners.clear();
    drive_owners.clear();
    for (index, event) in timeline.iter().enumerate() {
        let Some(event) = event else {
            continue;
        };
        if event.confidence == Some(AssociationConfidence::Indirect) {
            continue;
        }
        if let Some(profile_id) = event.profile_id {
            add_unique_owner(
                &mut storage_owners,
                evidence[index]
                    .storage_id
                    .as_deref()
                    .and_then(canonical_identity),
                profile_id,
            );
            add_unique_owner(
                &mut volume_owners,
                evidence[index].volume_guid.as_deref().and_then(normalized),
                profile_id,
            );
            add_unique_owner(
                &mut drive_owners,
                evidence[index].drive_letter.as_deref().and_then(normalized),
                profile_id,
            );
        }
    }

    for (index, event) in timeline.iter_mut().enumerate() {
        let event = event.as_mut().expect("每条证据都应生成时间线事件");
        if event.profile_id.is_some()
            || event.conflict.is_some()
            || !device_aliases(&evidence[index]).is_empty()
        {
            continue;
        }
        match indirect_owner(
            &evidence[index],
            &storage_owners,
            &volume_owners,
            &drive_owners,
        ) {
            IndirectAssociation::Matched(profile_id, reason) => {
                event.profile_id = Some(profile_id);
                event.confidence = Some(AssociationConfidence::Indirect);
                event.association_reason = reason;
                groups[profile_id].evidence_indices.push(index);
            }
            IndirectAssociation::Unmatched(reason) => {
                event.association_reason = reason;
            }
        }
    }

    let mut timeline: Vec<_> = timeline
        .into_iter()
        .map(|event| event.expect("每条证据都应生成时间线事件"))
        .collect();
    let profiles: Vec<_> = groups
        .iter()
        .enumerate()
        .map(|(profile_id, group)| build_profile(profile_id, group, &evidence, &timeline))
        .collect();

    let evidence_by_id: HashMap<_, _> = evidence
        .iter()
        .enumerate()
        .map(|(index, record)| (record.id, index))
        .collect();
    timeline.sort_by(|left, right| {
        match (
            evidence_by_id
                .get(&left.evidence_id)
                .and_then(|index| evidence.get(*index)),
            evidence_by_id
                .get(&right.evidence_id)
                .and_then(|index| evidence.get(*index)),
        ) {
            (Some(left_record), Some(right_record)) => compare_evidence(left_record, right_record),
            _ => left.evidence_id.cmp(&right.evidence_id),
        }
    });

    // 每个档案仅保留最近一次尚未配对的连接，断开必须发生在该连接之后。
    let mut pending = vec![None::<(u64, DateTime<Utc>)>; profiles.len()];
    for event in &mut timeline {
        let Some(profile_id) = event.profile_id else {
            continue;
        };
        // 只有最高可靠等级且没有冲突的直接设备身份，才能形成确定性会话。
        // 盘符、卷等间接事件不得覆盖或关闭尚未配对的确定连接。
        if event.confidence != Some(AssociationConfidence::Confirmed) || event.conflict.is_some() {
            continue;
        }
        let Some(record) = evidence_by_id
            .get(&event.evidence_id)
            .and_then(|index| evidence.get(*index))
        else {
            continue;
        };
        match (record.action, record.time) {
            (EvidenceAction::Connected, Some(time)) => {
                pending[profile_id] = Some((record.id, time));
            }
            (EvidenceAction::Disconnected, Some(time)) => {
                if let Some((connected_id, connected_time)) = pending[profile_id]
                    && time > connected_time
                {
                    event.paired_evidence_id = Some(connected_id);
                    event.duration_seconds = Some((time - connected_time).num_seconds());
                    pending[profile_id] = None;
                }
            }
            _ => {}
        }
    }

    let unmatched_evidence_ids = timeline
        .iter()
        .filter(|event| event.profile_id.is_none())
        .map(|event| event.evidence_id)
        .collect();

    UsbDeepReport {
        evidence,
        profiles,
        timeline,
        unmatched_evidence_ids,
    }
}

fn normalized(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_uppercase();
    (!value.is_empty()).then_some(value)
}

/// 仅为关联键规范化 Windows 设备路径；原始证据字段保持不变。
fn canonical_identity(value: &str) -> Option<String> {
    let mut value = normalized(value)?;

    // 只有明确的设备接口路径才把井号视作分隔符并移除末尾接口类 GUID。
    if let Some(interface) = value
        .strip_prefix("##?#")
        .or_else(|| value.strip_prefix(r"\\?\"))
        .or_else(|| value.strip_prefix(r"\??\"))
    {
        let interface = interface.replace('#', "\\");
        let mut segments: Vec<_> = interface
            .split('\\')
            .filter(|segment| !segment.is_empty())
            .collect();
        if segments
            .last()
            .is_some_and(|segment| is_braced_guid(segment))
        {
            segments.pop();
        }
        value = (!segments.is_empty()).then(|| segments.join("\\"))?;
    }

    // 仅识别已知 WPD/USBSTOR 包装；普通身份中的井号和中间 USB 段仍原样保留。
    let storage = value
        .strip_prefix(r"SWD\WPDBUSENUM\_??_USBSTOR")
        .filter(|storage| {
            storage.is_empty() || storage.starts_with('\\') || storage.starts_with('#')
        })
        .map(|storage| (storage, false))
        .or_else(|| {
            value
                .strip_prefix("SWD#WPDBUSENUM#_??_USBSTOR")
                .filter(|storage| storage.is_empty() || storage.starts_with('#'))
                .map(|storage| (storage, true))
        })
        .or_else(|| {
            value
                .strip_prefix("_??_USBSTOR")
                .filter(|storage| storage.is_empty() || storage.starts_with('#'))
                .map(|storage| (storage, true))
        });
    if let Some((storage, remove_interface_guid)) = storage {
        let storage = storage.replace('#', "\\");
        let mut segments: Vec<_> = storage
            .split('\\')
            .filter(|segment| !segment.is_empty())
            .collect();
        if remove_interface_guid
            && segments
                .last()
                .is_some_and(|segment| is_braced_guid(segment))
        {
            segments.pop();
        }
        let mut identity = "USBSTOR".to_string();
        for segment in segments {
            identity.push('\\');
            identity.push_str(segment);
        }
        return Some(identity);
    }

    Some(value)
}

/// 只接受带花括号、分组和十六进制位均合法的标准 GUID 段。
fn is_braced_guid(value: &str) -> bool {
    let Some(value) = value
        .strip_prefix('{')
        .and_then(|value| value.strip_suffix('}'))
    else {
        return false;
    };
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn valid_serial(value: &str) -> Option<String> {
    let value = normalized(value)?;
    crate::registry::stable_serial_from_instance(&value).and_then(|stable| normalized(&stable))
}

/// 库存来源只有在提供了可规范化的直接设备或存储身份时才是物理锚点。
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

/// 只有直接库存、容器标识或完整 VID/PID/有效序列号能够独立建立档案。
fn is_profile_anchor(record: &UsbEvidenceRecord) -> bool {
    (record.action == EvidenceAction::Present
        && record
            .device_instance
            .as_deref()
            .and_then(normalized)
            .is_some_and(|instance| {
                instance.starts_with(r"USB\") || instance.starts_with(r"USBSTOR\")
            }))
        || is_inventory_record(record)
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
            "设备实例完全一致",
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
        let (confidence, reason) = if is_inventory_record(record) {
            (AssociationConfidence::Confirmed, "库存存储身份完全一致")
        } else {
            (AssociationConfidence::Indirect, "间接存储身份完全一致")
        };
        aliases.push((DeviceKey::Storage(storage), confidence, reason));
    }
    aliases
}

fn strongest_alias(
    aliases: &[(DeviceKey, AssociationConfidence, &'static str)],
) -> (AssociationConfidence, &'static str) {
    aliases
        .iter()
        .max_by_key(|(_, confidence, _)| *confidence)
        .map(|(_, confidence, reason)| (*confidence, *reason))
        .expect("强标识列表不能为空")
}

fn exact_alias(aliases: &[(DeviceKey, AssociationConfidence, &'static str)]) -> Option<DeviceKey> {
    aliases
        .iter()
        .find_map(|(key, _, _)| matches!(key, DeviceKey::Exact(..)).then(|| key.clone()))
}

fn add_unique_owner(
    owners: &mut BTreeMap<String, Option<usize>>,
    value: Option<String>,
    profile_id: usize,
) {
    let Some(value) = value else {
        return;
    };
    match owners.entry(value) {
        Entry::Vacant(entry) => {
            entry.insert(Some(profile_id));
        }
        Entry::Occupied(mut entry) if *entry.get() != Some(profile_id) => {
            entry.insert(None);
        }
        Entry::Occupied(_) => {}
    }
}

fn indirect_owner(
    record: &UsbEvidenceRecord,
    storage_owners: &BTreeMap<String, Option<usize>>,
    volume_owners: &BTreeMap<String, Option<usize>>,
    drive_owners: &BTreeMap<String, Option<usize>>,
) -> IndirectAssociation {
    let mut candidates = BTreeSet::new();
    let mut matched_values = Vec::new();
    let mut has_value = false;
    let mut has_ambiguous_value = false;

    // 所有已提供的间接标识必须共同支持同一档案；任一歧义值都会阻止关联。
    for (value, owners, label) in [
        (
            record.storage_id.as_deref().and_then(canonical_identity),
            storage_owners,
            "存储标识",
        ),
        (
            record.volume_guid.as_deref().and_then(normalized),
            volume_owners,
            "卷标识",
        ),
        (
            record.drive_letter.as_deref().and_then(normalized),
            drive_owners,
            "盘符",
        ),
    ] {
        let Some(value) = value else {
            continue;
        };
        has_value = true;
        match owners.get(&value) {
            Some(Some(profile_id)) => {
                candidates.insert(*profile_id);
                matched_values.push(format!("{label} {value}"));
            }
            Some(None) => has_ambiguous_value = true,
            None => {}
        }
    }

    if has_ambiguous_value {
        IndirectAssociation::Unmatched("至少一个间接标识在多个设备档案间存在歧义".to_string())
    } else if candidates.len() > 1 {
        IndirectAssociation::Unmatched("间接标识分别指向多个设备档案".to_string())
    } else if let Some(profile_id) = candidates.into_iter().next() {
        IndirectAssociation::Matched(
            profile_id,
            format!("{} 在本次扫描中只映射到此设备", matched_values.join("、")),
        )
    } else if has_value {
        IndirectAssociation::Unmatched("提供的间接标识未映射到已确认设备档案".to_string())
    } else {
        IndirectAssociation::Unmatched("没有可用于间接关联的标识".to_string())
    }
}

fn build_profile(
    profile_id: usize,
    group: &Group,
    evidence: &[UsbEvidenceRecord],
    timeline: &[UsbTimelineEvent],
) -> UsbDeviceProfile {
    let mut indices = group.evidence_indices.clone();
    indices.sort_unstable();
    indices.dedup();

    let display_name = best_display_name(&indices, evidence);
    let category = first_raw_field(&indices, evidence, "设备类别");
    let vendor_name = first_raw_field(&indices, evidence, "VID 注册厂商");
    let (vid, pid, serial) = match &group.exact_key {
        Some(DeviceKey::Exact(vid, pid, serial)) => {
            (Some(vid.clone()), Some(pid.clone()), Some(serial.clone()))
        }
        _ => {
            let (vid, pid) = unique_vid_pid(&indices, evidence);
            (vid, pid, unique_serial(&indices, evidence))
        }
    };

    let device_instances = sorted_identifiers(&indices, evidence, |record| {
        record.device_instance.as_deref()
    });
    let container_ids =
        sorted_identifiers(&indices, evidence, |record| record.container_id.as_deref());
    let times: Vec<_> = indices
        .iter()
        .filter_map(|index| evidence[*index].time)
        .collect();
    let first_seen = times.iter().min().copied();
    let last_seen = times.iter().max().copied();

    let mut state_time = None;
    let mut state = ConnectionState::Unknown;
    for index in &indices {
        let record = &evidence[*index];
        let next_state = match record.action {
            EvidenceAction::Connected => ConnectionState::Connected,
            EvidenceAction::Disconnected => ConnectionState::Disconnected,
            _ => continue,
        };
        let Some(time) = record.time else {
            continue;
        };
        match state_time {
            None => {
                state_time = Some(time);
                state = next_state;
            }
            Some(latest) if time > latest => {
                state_time = Some(time);
                state = next_state;
            }
            Some(latest) if time == latest && state != next_state => {
                state = ConnectionState::Unknown;
            }
            _ => {}
        }
    }

    let evidence_ids: Vec<_> = indices.iter().map(|index| evidence[*index].id).collect();
    let highest_confidence = indices
        .iter()
        .filter_map(|index| timeline.get(*index).and_then(|event| event.confidence))
        .max()
        .unwrap_or(AssociationConfidence::Indirect);

    UsbDeviceProfile {
        id: profile_id,
        display_name,
        category,
        vendor_name,
        vid,
        pid,
        serial,
        device_instances,
        container_ids,
        first_seen,
        last_seen,
        state,
        highest_confidence,
        evidence_ids,
        conflict: group.conflict.clone(),
        details: Default::default(),
    }
}

/// 优先选择档案证据中的真实设备名称，仅在没有真实名称时保留占位名。
fn best_display_name(indices: &[usize], evidence: &[UsbEvidenceRecord]) -> String {
    let mut placeholder = None;
    for index in indices {
        for (key, value) in &evidence[*index].raw_fields {
            if key != "设备名称" {
                continue;
            }
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            if value.eq_ignore_ascii_case(UNKNOWN_DEVICE_NAME) {
                placeholder.get_or_insert_with(|| value.to_string());
            } else {
                return value.to_string();
            }
        }
    }
    placeholder.unwrap_or_else(|| UNKNOWN_DEVICE_NAME.to_string())
}

/// 仅当档案证据共同给出唯一一组完整 VID/PID 时才投影，避免跨记录拼接单边值。
fn unique_vid_pid(
    indices: &[usize],
    evidence: &[UsbEvidenceRecord],
) -> (Option<String>, Option<String>) {
    let pairs: BTreeSet<_> = indices
        .iter()
        .filter_map(|index| {
            let record = &evidence[*index];
            Some((
                record.vid.as_deref().and_then(normalized)?,
                record.pid.as_deref().and_then(normalized)?,
            ))
        })
        .collect();
    match pairs.len() {
        1 => {
            let (vid, pid) = pairs.into_iter().next().expect("已确认只有一组 VID/PID");
            (Some(vid), Some(pid))
        }
        _ => (None, None),
    }
}

/// 仅投影档案证据中唯一的有效序列号，占位值仍由 `valid_serial` 统一拒绝。
fn unique_serial(indices: &[usize], evidence: &[UsbEvidenceRecord]) -> Option<String> {
    let serials: BTreeSet<_> = indices
        .iter()
        .filter_map(|index| evidence[*index].serial.as_deref().and_then(valid_serial))
        .collect();
    (serials.len() == 1)
        .then(|| serials.into_iter().next())
        .flatten()
}

fn first_raw_field(
    indices: &[usize],
    evidence: &[UsbEvidenceRecord],
    name: &str,
) -> Option<String> {
    indices.iter().find_map(|index| {
        evidence[*index]
            .raw_fields
            .iter()
            .find(|(key, value)| key == name && !value.trim().is_empty())
            .map(|(_, value)| value.trim().to_string())
    })
}

fn sorted_identifiers<'a>(
    indices: &[usize],
    evidence: &'a [UsbEvidenceRecord],
    get: impl Fn(&'a UsbEvidenceRecord) -> Option<&'a str>,
) -> Vec<String> {
    indices
        .iter()
        .filter_map(|index| get(&evidence[*index]).and_then(normalized))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn compare_evidence(left: &UsbEvidenceRecord, right: &UsbEvidenceRecord) -> Ordering {
    left.time
        .cmp(&right.time)
        .then_with(|| left.source_locator.cmp(&right.source_locator))
        .then_with(|| left.source_record_id.cmp(&right.source_record_id))
        .then_with(|| left.device_instance.cmp(&right.device_instance))
        .then_with(|| left.action.as_str().cmp(right.action.as_str()))
        // 规定字段完全相同时继续比较剩余原始内容，避免输入顺序影响最终编号。
        .then_with(|| left.id.cmp(&right.id))
        .then_with(|| left.original_time.cmp(&right.original_time))
        .then_with(|| left.vid.cmp(&right.vid))
        .then_with(|| left.pid.cmp(&right.pid))
        .then_with(|| left.serial.cmp(&right.serial))
        .then_with(|| left.container_id.cmp(&right.container_id))
        .then_with(|| left.storage_id.cmp(&right.storage_id))
        .then_with(|| left.volume_guid.cmp(&right.volume_guid))
        .then_with(|| left.drive_letter.cmp(&right.drive_letter))
        .then_with(|| left.volume_label.cmp(&right.volume_label))
        .then_with(|| left.user_sid.cmp(&right.user_sid))
        .then_with(|| left.user_name.cmp(&right.user_name))
        .then_with(|| left.source_name.cmp(&right.source_name))
        .then_with(|| left.raw_fields.cmp(&right.raw_fields))
        .then_with(|| left.warning.cmp(&right.warning))
}
