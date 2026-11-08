//! Embedded builds contain no interpreter discovery, uv bootstrap, dependency installation,
//! ambient executable probes, or default-package promises. The host owns the packaged runtime.
use std::{path::PathBuf, sync::Arc};
#[path = "runtime_code.rs"]
mod runtime_code;
pub use runtime_code::{
    build_rlm_bootstrap_code, parse_unavailable_python_skills, UnavailablePythonSkills,
    PYTHON_SKILL_IMPORT_ERROR_REPORT_MARKER,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelPythonSkill {
    pub name: String,
    pub import_name: String,
    pub package_path: PathBuf,
    pub pyproject_path: PathBuf,
}
pub type KernelBootstrapProgressHandler = Arc<dyn Fn(&str) + Send + Sync>;
#[derive(Default)]
pub struct EnsureKernelPythonOptions {
    pub python_skills: Vec<KernelPythonSkill>,
    pub on_progress: Option<KernelBootstrapProgressHandler>,
}
pub const DEFAULT_RLM_EXTRA_PACKAGES: [(&str, &str, &str); 0] = [];
pub fn default_rlm_extra_import_labels() -> Vec<&'static str> {
    Vec::new()
}
pub fn default_rlm_extra_import_names() -> Vec<&'static str> {
    Vec::new()
}
pub fn default_rlm_extra_uv_args() -> Vec<&'static str> {
    Vec::new()
}
pub fn invalidate_runtime_probe_cache() {}
pub async fn ensure_kernel_python(_: EnsureKernelPythonOptions) -> anyhow::Result<PathBuf> {
    anyhow::bail!("Embedded Prime forbids host Python discovery and runtime provisioning; install the verified packaged runtime")
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn embedded_bootstrap_cannot_discover_or_provision_host_python() {
        let error = super::ensure_kernel_python(super::EnsureKernelPythonOptions::default())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("forbids host Python"));
        assert!(super::default_rlm_extra_import_labels().is_empty());
    }
}
