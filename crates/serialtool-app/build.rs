use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=SERIALTOOL_RELEASE_LABEL");
    println!("cargo:rerun-if-env-changed=SERIALTOOL_FEEDBACK_ENDPOINT");
    println!("cargo:rerun-if-env-changed=SERIALTOOL_FEEDBACK_APP_KEY");
    println!("cargo:rerun-if-env-changed=SERIALTOOL_GIT_SHA");
    println!("cargo:rerun-if-changed=../../assets/app.ico");
    println!("cargo:rerun-if-changed=app.manifest");

    let pkg_ver = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "1.9.0".to_string());
    let release_label = std::env::var("SERIALTOOL_RELEASE_LABEL")
        .ok()
        .map(|s| s.trim().trim_start_matches(['v', 'V']).to_string())
        .filter(|s| !s.is_empty());

    // Private packages preserve the historical shared endpoint. Ordinary local
    // builds get private feedback intake too, while log upload stays opt-in.
    let private_endpoint = std::env::var("SERIALTOOL_FEEDBACK_ENDPOINT")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let log_endpoint = private_endpoint.clone()
        .or_else(|| release_label.as_ref().map(|_| {
            "https://serialtool-intake.cor2m4tes.workers.dev".to_owned()
        }))
        .unwrap_or_default();
    let feedback_endpoint = private_endpoint.unwrap_or_else(||
        "https://app.cor2m4tes.com/serial-tool-feedback".to_owned()
    );
    println!("cargo:rustc-env=SERIALTOOL_LABELED_BUILD={}", release_label.is_some());
    let release_label = release_label.unwrap_or_else(|| pkg_ver.clone());
    let feedback_app_key = std::env::var("SERIALTOOL_FEEDBACK_APP_KEY")
        .ok()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let git_sha = std::env::var("SERIALTOOL_GIT_SHA")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(detect_git_short_sha)
        .unwrap_or_else(|| "unknown".to_string());

    println!("cargo:rustc-env=SERIALTOOL_RELEASE_LABEL={release_label}");
    // Cargo exports rustc-env to tests too. Keep the packaged value separate from
    // the platform client's optional runtime fallback, especially for mock clients.
    println!("cargo:rustc-env=SERIALTOOL_BUILTIN_FEEDBACK_ENDPOINT={feedback_endpoint}");
    println!("cargo:rustc-env=SERIALTOOL_BUILTIN_LOG_ENDPOINT={log_endpoint}");
    println!("cargo:rustc-env=SERIALTOOL_FEEDBACK_APP_KEY={feedback_app_key}");
    println!("cargo:rustc-env=SERIALTOOL_GIT_SHA={git_sha}");

    #[cfg(target_os = "windows")]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("../../assets/app.ico");
        res.set_manifest_file("app.manifest");
        res.set("ProductName", "Serial Tool");
        res.set("FileDescription", "Serial Tool — 通用串口与协议调试工具");
        res.set("ProductVersion", &release_label);
        res.set("FileVersion", &pkg_ver);
        res.set("OriginalFilename", "SerialTool.exe");
        res.set("InternalName", "SerialTool");
        res.compile().expect("embed Serial Tool icon, manifest and version resources");
    }
}

fn detect_git_short_sha() -> Option<String> {
    let out = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if sha.is_empty() { None } else { Some(sha) }
}
