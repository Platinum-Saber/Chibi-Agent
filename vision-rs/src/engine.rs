//! ONNX Runtime, loaded at run time from the same onnxruntime.dll the voice uses (voice-rs/src/f5).

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context};
use ort::session::Session;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ep {
    Cpu,
    Cuda,
}

impl std::str::FromStr for Ep {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> anyhow::Result<Ep> {
        match s {
            "cpu" => Ok(Ep::Cpu),
            "cuda" => Ok(Ep::Cuda),
            _ => Err(anyhow!("--ep cpu|cuda, not {s}")),
        }
    }
}

static ENV: std::sync::OnceLock<Result<ort::environment::Environment, String>> = std::sync::OnceLock::new();

/// One ONNX Runtime per process. `dll_dirs` go on PATH first so the CUDA EP finds its DLLs.
pub fn ort_env(dll: &Path, dll_dirs: &[PathBuf]) -> anyhow::Result<&'static ort::environment::Environment> {
    ENV.get_or_init(|| {
        let mut path: Vec<PathBuf> = dll_dirs.to_vec();
        if let Some(d) = dll.parent() {
            path.insert(0, d.to_path_buf());
        }
        if let Some(old) = std::env::var_os("PATH") {
            path.extend(std::env::split_paths(&old));
        }
        if let Ok(p) = std::env::join_paths(path) {
            std::env::set_var("PATH", p);
        }
        ort::init_from(dll).map_err(|e| format!("{e}"))?.with_name("raphael-vision").build().map_err(|e| format!("{e}"))
    })
    .as_ref()
    .map_err(|e| anyhow!("ONNX Runtime from {}: {e}", dll.display()))
}

/// The models are tiny (4 MB each): one intra-op thread each keeps the CPU free for the rest of
/// her; `threads` raises it for the bench.
pub fn session(env: &ort::environment::Environment, path: &Path, ep: Ep, threads: usize) -> anyhow::Result<Session> {
    let mut b = Session::builder(env)?.with_intra_threads(threads).map_err(|e| anyhow!("{e}"))?;
    if ep == Ep::Cuda {
        b = b.with_execution_providers([ort::ep::CUDA::default().build().error_on_failure()]).map_err(|e| anyhow!("{e}"))?;
    }
    let s = b.commit_from_file(path).with_context(|| format!("loading {}", path.display()))?;
    if std::env::args().any(|a| a == "--info") {
        eprintln!("{}:", path.file_name().unwrap_or_default().to_string_lossy());
        for i in s.inputs() {
            eprintln!("  in  {i:?}");
        }
        for o in s.outputs() {
            eprintln!("  out {o:?}");
        }
    }
    Ok(s)
}
