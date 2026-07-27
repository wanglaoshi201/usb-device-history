fn main() {
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-changed=assets/app.manifest");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon("assets/app.ico")
        .set_manifest_file("assets/app.manifest")
        .set("FileDescription", "本机历史记录查看器")
        .set("ProductName", "本机历史记录查看器")
        .set("CompanyName", "王森")
        .set("LegalCopyright", "Copyright © 2026 王森")
        .set("FileVersion", "1.2.0.0")
        .set("ProductVersion", "1.2.0.0");
    resource
        .compile()
        .expect("无法编译 Windows 应用图标、清单或版本资源");
}
