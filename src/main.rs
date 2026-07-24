fn main() {
    let report = usb_device_history::collect_usb_report();
    println!("USB devices found: {}", report.devices.len());
    if report.is_partial() {
        println!("Some data sources could not be read.");
    }
}
