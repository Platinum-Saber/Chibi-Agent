// With the `ct2` feature, CTranslate2 links cuBLAS and cuDNN through import libraries, which would make
// Windows refuse to start raphael-voice.exe unless their DLLs were on PATH at launch. Delay-loading them
// lets the voice process put its CUDA folders on PATH first (voice/mod.rs), and lets the other modes
// (--f5-worker, benches) run without them.
fn main() {
    if std::env::var("CARGO_FEATURE_CT2").is_ok() && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for dll in ["cublas64_12.dll", "cublasLt64_12.dll", "cudnn64_9.dll"] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}");
        }
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
