use std::collections::HashMap;

use crate::ScanReport;
use crate::presentation::{
    browser_row_values, network_row_values, source_status_text, usb_profile_details,
    usb_profile_row_values, usb_row_values, usb_timeline_details, usb_timeline_row_values,
    usb_unmatched_details, usb_unmatched_row_values,
};

/// PDF 排版所需的最小语义，不把字体和坐标规则混入证据内容生成。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportLineKind {
    Title,
    Heading,
    Body,
    TableHeader,
    TableRow,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportLine {
    pub kind: ReportLineKind,
    pub text: String,
}

impl ReportLine {
    pub fn new(kind: ReportLineKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
        }
    }
}

/// 生成一次扫描的完整、稳定顺序报告内容。
pub fn build_report_lines(report: &ScanReport) -> Vec<ReportLine> {
    let mut lines = vec![
        ReportLine::new(ReportLineKind::Title, "本机历史记录查看器扫描报告"),
        ReportLine::new(
            ReportLineKind::Body,
            format!(
                "扫描完成时间：{}",
                report.scanned_at.format("%Y-%m-%d %H:%M:%S")
            ),
        ),
        ReportLine::new(
            ReportLineKind::Warning,
            "证据边界：系统现有痕迹不代表完整插拔流水；安装、出现、挂载和文件访问不会被冒充为连接或断开。",
        ),
    ];

    heading(&mut lines, "计算机信息");
    if report.system.items.is_empty() {
        body(&mut lines, "未取得可显示的系统与硬件信息。");
    } else {
        let mut last_group = None;
        for item in &report.system.items {
            if last_group != Some(item.group) {
                body(&mut lines, format!("【{}】", item.group));
                last_group = Some(item.group);
            }
            body(&mut lines, format!("{}：{}", item.name, item.value));
        }
    }

    heading(&mut lines, "USB 设备档案");
    lines.push(ReportLine::new(
        ReportLineKind::TableHeader,
        "设备名称 | VID:PID | 序列号 | 首次痕迹 | 最后痕迹 | 证据数 | 当前状态 | 可信度",
    ));
    if report.usb.deep.profiles.is_empty() {
        body(&mut lines, "未发现可归并的 USB 设备档案。");
    }
    for profile in &report.usb.deep.profiles {
        lines.push(ReportLine::new(
            ReportLineKind::TableRow,
            usb_profile_row_values(profile).join(" | "),
        ));
        push_multiline(
            &mut lines,
            ReportLineKind::Body,
            &usb_profile_details(
                profile,
                &report.usb.deep.evidence,
                &report.usb.deep.timeline,
            ),
        );
    }

    heading(&mut lines, "当前可移动盘");
    if report.usb.current_removable_drives.is_empty() {
        body(&mut lines, "扫描时未发现当前可移动盘。");
    }
    for (drive, label, description) in &report.usb.current_removable_drives {
        body(
            &mut lines,
            format!(
                "{} | 卷标：{} | 描述：{}",
                drive,
                optional(label.as_deref()),
                optional(description.as_deref())
            ),
        );
    }

    heading(&mut lines, "USB 注册表兼容列表");
    lines.push(ReportLine::new(
        ReportLineKind::TableHeader,
        "类别 | 设备名称 | VID:PID | 序列号 | 厂商 | 安装时间 | 时间来源",
    ));
    if report.usb.devices.is_empty() {
        body(&mut lines, "未发现兼容列表记录。");
    }
    for device in &report.usb.devices {
        lines.push(ReportLine::new(
            ReportLineKind::TableRow,
            usb_row_values(device).join(" | "),
        ));
    }

    heading(&mut lines, "USB 证据时间线");
    lines.push(ReportLine::new(
        ReportLineKind::TableHeader,
        "时间 | 动作 | 标识 | 用户 | 可信度 | 来源 | 关联依据",
    ));
    let evidence_by_id = report
        .usb
        .deep
        .evidence
        .iter()
        .map(|record| (record.id, record))
        .collect::<HashMap<_, _>>();
    if report.usb.deep.timeline.is_empty() {
        body(&mut lines, "未发现 USB 时间线证据。");
    }
    for event in &report.usb.deep.timeline {
        let Some(evidence) = evidence_by_id.get(&event.evidence_id) else {
            continue;
        };
        lines.push(ReportLine::new(
            ReportLineKind::TableRow,
            usb_timeline_row_values(evidence, event).join(" | "),
        ));
        push_multiline(
            &mut lines,
            ReportLineKind::Body,
            &usb_timeline_details(evidence, event),
        );
    }

    heading(&mut lines, "未关联 USB 证据");
    if report.usb.deep.unmatched_evidence_ids.is_empty() {
        body(&mut lines, "没有未关联证据。");
    }
    for evidence_id in &report.usb.deep.unmatched_evidence_ids {
        let Some(evidence) = evidence_by_id.get(evidence_id) else {
            continue;
        };
        let event = report
            .usb
            .deep
            .timeline
            .iter()
            .find(|event| event.evidence_id == *evidence_id);
        lines.push(ReportLine::new(
            ReportLineKind::TableRow,
            usb_unmatched_row_values(evidence).join(" | "),
        ));
        if let Some(event) = event {
            push_multiline(
                &mut lines,
                ReportLineKind::Body,
                &usb_unmatched_details(evidence, event),
            );
        }
    }

    heading(&mut lines, "网络记录");
    lines.push(ReportLine::new(
        ReportLineKind::TableHeader,
        "时间 | 类型 | 动作 | 网络名称 | 网卡 | 原因 | 来源",
    ));
    if report.network.events.is_empty() {
        body(&mut lines, "未发现网络连接记录。");
    }
    for event in &report.network.events {
        lines.push(ReportLine::new(
            ReportLineKind::TableRow,
            network_row_values(event).join(" | "),
        ));
    }

    heading(&mut lines, "浏览器记录");
    lines.push(ReportLine::new(
        ReportLineKind::Warning,
        "浏览器历史表示浏览器曾记录该地址，不能证明网页已成功加载，也不能证明服务器曾返回完整内容。",
    ));
    lines.push(ReportLine::new(
        ReportLineKind::TableHeader,
        "时间 | 浏览器 | 配置 | 标题 | 域名 | URL | 来源",
    ));
    if report.browser.visits.is_empty() {
        body(&mut lines, "未发现浏览器访问记录。");
    }
    for visit in &report.browser.visits {
        lines.push(ReportLine::new(
            ReportLineKind::TableRow,
            browser_row_values(visit).join(" | "),
        ));
    }

    heading(&mut lines, "数据源状态");
    source_group(&mut lines, "系统与硬件", &report.system.sources);
    source_group(&mut lines, "USB", &report.usb.sources);
    source_group(&mut lines, "网络", &report.network.sources);
    source_group(&mut lines, "浏览器", &report.browser.sources);
    lines
}

/// 按字符数稳定换行；不会丢失长 URL 或硬件序列号中的任何字符。
pub fn wrap_report_text(text: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(1);
    let mut result = Vec::new();
    let mut current = String::new();
    for character in text.chars() {
        current.push(character);
        if current.chars().count() == max_chars {
            result.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() || result.is_empty() {
        result.push(current);
    }
    result
}

fn heading(lines: &mut Vec<ReportLine>, text: impl Into<String>) {
    lines.push(ReportLine::new(ReportLineKind::Heading, text));
}

fn body(lines: &mut Vec<ReportLine>, text: impl Into<String>) {
    lines.push(ReportLine::new(ReportLineKind::Body, text));
}

fn push_multiline(lines: &mut Vec<ReportLine>, kind: ReportLineKind, text: &str) {
    lines.extend(
        text.lines()
            .map(|line| ReportLine::new(kind, line.trim_end_matches('\r'))),
    );
}

fn source_group(lines: &mut Vec<ReportLine>, group: &str, sources: &[crate::app::SourceStatus]) {
    body(lines, format!("【{group}】"));
    if sources.is_empty() {
        body(lines, "未记录数据源状态。");
    } else {
        lines.extend(
            sources
                .iter()
                .map(source_status_text)
                .map(|text| ReportLine::new(ReportLineKind::Body, text)),
        );
    }
}

fn optional(value: Option<&str>) -> &str {
    value
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("—")
}
