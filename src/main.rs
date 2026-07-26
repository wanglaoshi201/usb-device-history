#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod elevation;

fn main() -> windows::core::Result<()> {
    if !elevation::ensure_administrator()? {
        return Ok(());
    }
    usb_device_history::ui::run()
}
