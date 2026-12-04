use std::env;
use std::fs;
use std::path::Path;

const APP_MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <!-- Windows 10 and Windows 11 (required for WS_EX_LAYERED on WS_CHILD windows) -->
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
      <!-- Windows 8.1 -->
      <supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}"/>
      <!-- Windows 8 -->
      <supportedOS Id="{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>"#;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app_icon.ico");
    println!("cargo:rerun-if-changed=assets/ambient.mp3");

    // Optionally embed assets/ambient.mp3 if present; otherwise compile cleanly with built-in synth
    let out_dir = env::var("OUT_DIR").expect("OUT_DIR not set");
    let mp3_src = Path::new("assets/ambient.mp3");
    let gen_rs = Path::new(&out_dir).join("embedded_mp3.rs");
    if mp3_src.exists() {
        let abs = fs::canonicalize(mp3_src).unwrap_or_else(|_| mp3_src.to_path_buf());
        let escaped = abs.display().to_string().replace('\\', "\\\\");
        let _ = fs::write(gen_rs, format!("static EMBEDDED_MP3: &[u8] = include_bytes!(\"{escaped}\");\n"));
    } else {
        let _ = fs::write(gen_rs, "static EMBEDDED_MP3: &[u8] = &[];\n");
    }

    let mut res = winresource::WindowsResource::new();
    res.set_manifest(APP_MANIFEST);
    let icon_path = Path::new("assets/app_icon.ico");
    if icon_path.exists() {
        res.set_icon("assets/app_icon.ico");
    }
    res.set("ProductName", "Resident Evil: Revelations 2 Eye Wallpaper");
    res.set("FileDescription", "Interactive ASCII Eye Desktop Wallpaper");
    let _ = res.compile();
}
