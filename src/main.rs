#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> windows::core::Result<()> {
    usb_device_history::ui::run()
}
