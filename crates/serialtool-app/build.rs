fn main() {
    println!("cargo:rerun-if-env-changed=SERIALTOOL_RELEASE_LABEL");
    println!("cargo:rerun-if-env-changed=SERIALTOOL_FEEDBACK_ENDPOINT");
    println!("cargo:rerun-if-env-changed=SERIALTOOL_FEEDBACK_APP_KEY");
    println!("cargo:rerun-if-changed=../../assets/app.ico");
    println!("cargo:rerun-if-changed=app.manifest");

    #[cfg(target_os = "windows")]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("../../assets/app.ico");
        res.set_manifest_file("app.manifest");
        res.set("ProductName", "Serial Tool");
        res.set("FileDescription", "Serial Tool");
        if let Err(err) = res.compile() {
            println!("cargo:warning=winres compile failed: {err}");
        }
    }
}
