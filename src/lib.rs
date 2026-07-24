//! 本机历史记录查看器的数据采集库。
//!
//! GUI 和测试通过这里复用同一套只读解析逻辑，避免界面层重复解析 Windows 数据源。

pub mod app;
pub mod setupapi;
