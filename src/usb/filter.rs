//! USB 深度分析三类视图共享的只读筛选规则。

use chrono::{DateTime, Local, NaiveDate, Utc};

use crate::filter::parse_date;
use crate::presentation::{
    usb_profile_row_values, usb_timeline_row_values, usb_unmatched_row_values,
};

use super::model::{
    AssociationConfidence, EvidenceAction, UsbDeepReport, UsbDeviceProfile, UsbEvidenceRecord,
    UsbTimelineEvent,
};

/// USB 深度视图筛选；全部已设置条件按 AND 组合。
#[derive(Debug, Clone, Default)]
pub struct UsbDeepFilter {
    query: String,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub action: Option<EvidenceAction>,
    pub minimum_confidence: Option<AssociationConfidence>,
}

impl UsbDeepFilter {
    /// 解析共享搜索条件；日期规则复用普通历史页的统一校验。
    pub fn parse(
        query: &str,
        from: &str,
        to: &str,
        action: Option<EvidenceAction>,
        minimum_confidence: Option<AssociationConfidence>,
    ) -> Result<Self, String> {
        let from = parse_date(from, "开始日期")?;
        let to = parse_date(to, "结束日期")?;
        if matches!((from, to), (Some(from), Some(to)) if from > to) {
            return Err("开始日期不能晚于结束日期。".to_string());
        }
        Ok(Self {
            query: query.trim().to_lowercase(),
            from,
            to,
            action,
            minimum_confidence,
        })
    }

    /// 档案条件作用于档案字段及其证据；动作和日期必须至少命中一条关联证据。
    pub fn matches_profile(
        &self,
        profile: &UsbDeviceProfile,
        evidence: &[UsbEvidenceRecord],
    ) -> bool {
        let related: Vec<_> = evidence
            .iter()
            .filter(|record| profile.evidence_ids.contains(&record.id))
            .collect();
        let row = usb_profile_row_values(profile);
        let query_matches = self.query.is_empty()
            || row.iter().any(|value| self.contains(value))
            || related
                .iter()
                .any(|record| self.matches_evidence_text(record));
        let action_matches = self
            .action
            .is_none_or(|action| related.iter().any(|record| record.action == action));
        let date_matches = if self.from.is_none() && self.to.is_none() {
            true
        } else {
            related
                .iter()
                .any(|record| self.matches_date(record.time.as_ref()))
        };
        query_matches
            && action_matches
            && date_matches
            && self.matches_confidence(Some(profile.highest_confidence))
    }

    /// 判断一条已关联时间线证据是否满足全部筛选条件。
    pub fn matches_timeline(&self, evidence: &UsbEvidenceRecord, event: &UsbTimelineEvent) -> bool {
        self.matches_event(evidence, event, &usb_timeline_row_values(evidence, event))
    }

    /// 判断一条未匹配证据是否满足全部筛选条件。
    pub fn matches_unmatched(
        &self,
        evidence: &UsbEvidenceRecord,
        event: &UsbTimelineEvent,
    ) -> bool {
        self.matches_event(evidence, event, &usb_unmatched_row_values(evidence))
    }

    /// 返回档案索引，不复制档案或原始证据。
    pub fn profile_indices(&self, report: &UsbDeepReport) -> Vec<usize> {
        report
            .profiles
            .iter()
            .enumerate()
            .filter_map(|(index, profile)| {
                self.matches_profile(profile, &report.evidence)
                    .then_some(index)
            })
            .collect()
    }

    /// 返回 `report.timeline` 中满足条件的已关联事件索引。
    pub fn timeline_indices(&self, report: &UsbDeepReport) -> Vec<usize> {
        report
            .timeline
            .iter()
            .enumerate()
            .filter_map(|(index, event)| {
                let evidence = evidence_by_id(report, event.evidence_id)?;
                (event.profile_id.is_some() && self.matches_timeline(evidence, event))
                    .then_some(index)
            })
            .collect()
    }

    /// 返回 `report.timeline` 中满足条件的未匹配事件索引。
    pub fn unmatched_indices(&self, report: &UsbDeepReport) -> Vec<usize> {
        report
            .timeline
            .iter()
            .enumerate()
            .filter_map(|(index, event)| {
                let evidence = evidence_by_id(report, event.evidence_id)?;
                (event.profile_id.is_none() && self.matches_unmatched(evidence, event))
                    .then_some(index)
            })
            .collect()
    }

    fn matches_event<const N: usize>(
        &self,
        evidence: &UsbEvidenceRecord,
        event: &UsbTimelineEvent,
        visible: &[String; N],
    ) -> bool {
        let query_matches = self.query.is_empty()
            || visible.iter().any(|value| self.contains(value))
            || self.matches_evidence_text(evidence)
            || self.contains(&event.association_reason)
            || event
                .conflict
                .as_deref()
                .is_some_and(|value| self.contains(value));
        query_matches
            && self.action.is_none_or(|action| evidence.action == action)
            && self.matches_date(evidence.time.as_ref())
            && self.matches_confidence(event.confidence)
    }

    fn matches_evidence_text(&self, evidence: &UsbEvidenceRecord) -> bool {
        [
            evidence.vid.as_deref(),
            evidence.pid.as_deref(),
            evidence.serial.as_deref(),
            evidence.device_instance.as_deref(),
            evidence.container_id.as_deref(),
            evidence.storage_id.as_deref(),
            evidence.volume_guid.as_deref(),
            evidence.drive_letter.as_deref(),
            evidence.volume_label.as_deref(),
            evidence.user_sid.as_deref(),
            evidence.user_name.as_deref(),
            Some(evidence.source_name.as_str()),
            Some(evidence.source_locator.as_str()),
            evidence.source_record_id.as_deref(),
            evidence.warning.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|value| self.contains(value))
            || evidence
                .raw_fields
                .iter()
                .any(|(name, value)| self.contains(name) || self.contains(value))
    }

    fn contains(&self, value: &str) -> bool {
        value.to_lowercase().contains(&self.query)
    }

    /// 设置日期条件后，无时间证据保守排除；比较使用与界面一致的本地日期且包含端点。
    fn matches_date(&self, time: Option<&DateTime<Utc>>) -> bool {
        if self.from.is_none() && self.to.is_none() {
            return true;
        }
        let Some(date) = time.map(|value| value.with_timezone(&Local).date_naive()) else {
            return false;
        };
        self.from.is_none_or(|from| date >= from) && self.to.is_none_or(|to| date <= to)
    }

    fn matches_confidence(&self, confidence: Option<AssociationConfidence>) -> bool {
        self.minimum_confidence
            .is_none_or(|minimum| confidence.is_some_and(|value| value >= minimum))
    }
}

fn evidence_by_id(report: &UsbDeepReport, id: u64) -> Option<&UsbEvidenceRecord> {
    id.checked_sub(1)
        .and_then(|index| report.evidence.get(index as usize))
        .filter(|record| record.id == id)
        .or_else(|| report.evidence.iter().find(|record| record.id == id))
}
