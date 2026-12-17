fn main() {
    // Windows: the shipped program is built with MSVC. There WebView2's loader is linked in
    // statically and the EXE's own imported DLLs are looked up in System32 only, never beside
    // the program (a copy elsewhere with a planted DLL; review of consolidation step 4). The GNU
    // build imports WebView2Loader.dll and its linker has no such flag, so it is for type
    // checks only (scripts/check-windows.sh): a GNU release build fails here.
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if windows && env == "msvc" {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
    if windows && env != "msvc" && std::env::var("PROFILE").as_deref() == Ok("release") {
        panic!("Pyrovision ships the Windows program built with MSVC (x86_64-pc-windows-msvc); the {env} build is for type checks only");
    }
    tauri_build::build()
}
