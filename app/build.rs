fn main() {
    println!("cargo:rerun-if-changed=resources/trcc.manifest.xml");
    println!("cargo:rerun-if-changed=resources/trcc.ico");
    println!("cargo:rerun-if-env-changed=TRCC_DEV_ASINVOKER");
    // Dev builds can opt out of admin (UI and LCD work, sensors drop to the basic fallback):
    // `TRCC_DEV_ASINVOKER=1 cargo build`.
    let manifest = std::fs::read_to_string("resources/trcc.manifest.xml").unwrap();
    let manifest = if std::env::var_os("TRCC_DEV_ASINVOKER").is_some() {
        manifest.replace("requireAdministrator", "asInvoker")
    } else {
        manifest
    };
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("trcc.manifest.xml"), manifest).unwrap();
    // Icon id 1: GPUI loads it for the window and taskbar; Explorer shows it for the exe.
    let ico = std::path::Path::new("resources/trcc.ico").canonicalize().unwrap();
    let ico = ico.to_string_lossy().trim_start_matches(r"\\?\").replace('\\', "/");
    std::fs::write(
        out.join("trcc.rc"),
        format!("#define RT_MANIFEST 24\n1 RT_MANIFEST \"trcc.manifest.xml\"\n1 ICON \"{ico}\"\n"),
    )
    .unwrap();
    embed_resource::compile(out.join("trcc.rc"), embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
