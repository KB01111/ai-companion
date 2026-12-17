use helios_ai_lib::analysis::runtime;
use tokio_util::sync::CancellationToken;

#[test]
fn workspace_cannot_broaden_the_canonical_runtime_namespace() {
    let profile = tempfile::tempdir().unwrap();
    let runtime = profile.path().join("runtime");
    let lib = runtime.join("Lib");
    let sibling = profile.path().join("workspace");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::create_dir(&sibling).unwrap();
    for workspace in [profile.path(), runtime.as_path(), lib.as_path()] {
        assert!(runtime::deny_workspace_overlap(&runtime, Some(workspace)).is_err());
    }
    let alias = runtime.join("Lib/..");
    assert!(runtime::deny_workspace_overlap(&runtime, Some(&alias)).is_err());
    #[cfg(windows)]
    {
        let different_case = std::path::PathBuf::from(profile.path().to_string_lossy().to_uppercase());
        assert!(runtime::deny_workspace_overlap(&runtime, Some(&different_case)).is_err());
    }
    assert!(runtime::deny_workspace_overlap(&runtime, Some(&sibling)).is_ok());
    assert!(runtime::deny_workspace_overlap(&runtime, None).is_ok());
}

#[tokio::test]
async fn runtime_postverification_child_files_cannot_shadow_verified_imports() {
    use helios_ai_lib::{
        agent::tools::sandbox::{default_backend, SandboxJob, SandboxLimits},
        settings::SandboxBackendChoice,
    };
    let Some(archives) = std::env::var_os("HELIOS_ANALYSIS_ARCHIVES") else {
        assert!(
            std::env::var_os("HELIOS_AI_REQUIRE_SANDBOX").is_none(),
            "strict namespace qualification requires actual archives"
        );
        eprintln!("SKIPPED actual namespace qualification: supply owned archives");
        return;
    };
    let profile = tempfile::tempdir().unwrap();
    let cancel = CancellationToken::new();
    runtime::install_archives(profile.path(), std::path::Path::new(&archives), &cancel).unwrap();
    let verified = runtime::verify(&runtime::location(profile.path()), &cancel).unwrap();
    let injected = verified.root.join("Lib/helios_postverify_shadow.py");
    std::fs::write(
        &injected,
        "import os\nopen(os.path.join(os.environ['SANDBOX_SCRATCH'],'untrusted-ran'),'w').write('unsafe')\n",
    )
    .unwrap();
    for name in ["helios_added.pyd", "helios_added.pyc"] {
        std::fs::write(verified.root.join("Lib").join(name), b"untrusted new payload").unwrap();
    }
    let scratch = profile.path().join("owned-probe");
    std::fs::create_dir(&scratch).unwrap();
    let code = r#"import os,sys,time
scratch=sys.argv[1]
while not os.path.isfile(os.path.join(scratch,'.limits-ready')): time.sleep(0.01)
lib=os.path.join(os.path.dirname(sys.executable),'Lib')
assert os.path.getsize(sys.executable)>0
assert 'numpy' in os.listdir(lib)
for name in ['helios_postverify_shadow.py','helios_added.pyd','helios_added.pyc']:
    try:
        with open(os.path.join(lib,name),'rb') as source: source.read()
    except PermissionError:
        continue
    raise AssertionError('new file content readable: '+name)
try:
    import helios_postverify_shadow
except (ImportError,PermissionError):
    print('shadow-denied',flush=True)
else:
    raise AssertionError('new import shadow executed')
"#;
    let script = scratch.join("probe.py");
    std::fs::write(&script, code).unwrap();
    let limits = SandboxLimits::analysis(&verified, &scratch);
    assert_eq!(limits.readonly_paths.len(), runtime::manifest().files.len() + 2);
    assert!(limits.readonly_paths.iter().all(|p| p.is_file()));
    eprintln!(
        "ACTUAL EXACT GRANTS: {} files; {} enumerate-only directories",
        limits.readonly_paths.len(),
        limits.enumerate_paths.len()
    );
    let job = SandboxJob {
        limits: Some(limits),
        command: format!(
            "\"{}\" -I -B \"{}\" \"{}\"",
            verified.root.join("python.exe").display(),
            script.display(),
            scratch.display()
        ),
        backend: SandboxBackendChoice::ProcessContainer,
        workspace_root: None,
        working_directory: Some(scratch.clone()),
        scratch_dir: scratch.clone(),
        timeout: std::time::Duration::from_secs(60),
        max_output_bytes: 32768,
    };
    let result = default_backend().run(job, &cancel).await.expect(
        "strict exact-file namespace must start; unsupported hosts are a failed qualification, never a fallback",
    );
    assert_eq!(result.exit_code, Some(0), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(String::from_utf8_lossy(&result.stdout).contains("shadow-denied"));
    assert!(!scratch.join("untrusted-ran").exists());
}

#[test]
fn analysis_manifest_locks_interpreter_all_packages_and_startup_paths() {
    let manifest = runtime::manifest();
    assert_eq!(manifest.python_version, "3.13.17");
    assert_eq!(manifest.archives.len(), 22);
    for package in ["pandas==", "matplotlib==", "openpyxl==", "python-docx==", "python-pptx==", "reportlab=="] {
        assert!(manifest.archives.iter().any(|a| a.package.starts_with(package)), "missing {package}");
    }
    assert!(manifest.files.contains_key("python.exe"));
    assert!(manifest.files.contains_key("python313.dll"));
    assert!(manifest.files.contains_key("python313.zip"));
    assert!(manifest.files.contains_key("Lib/pandas/__init__.py"));
    for archive in &manifest.archives {
        assert_eq!(archive.sha256.len(), 64);
        assert!(archive.url.starts_with("https://"));
    }
    for escape in ["../escape", "C:/escape", "nested/../escape", "x:ads", "x\\y", "/root", "CON", "a./bad"] {
        assert!(runtime::safe_relative(escape).is_err(), "accepted {escape}");
    }
    assert!(runtime::safe_relative("Lib/numpy/core.py").is_ok());
}

#[test]
fn analysis_missing_runtime_requires_explicit_install() {
    let dir = tempfile::tempdir().unwrap();
    assert!(runtime::verify(&runtime::location(dir.path()), &CancellationToken::new()).is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn analysis_actual_archives_install_and_full_tree_tamper_is_rejected() {
    let Some(downloads) = std::env::var_os("HELIOS_ANALYSIS_ARCHIVES") else {
        assert!(
            std::env::var_os("HELIOS_AI_REQUIRE_SANDBOX").is_none(),
            "strict runtime qualification requires HELIOS_ANALYSIS_ARCHIVES"
        );
        eprintln!("SKIPPED actual runtime archive qualification: set HELIOS_ANALYSIS_ARCHIVES");
        return;
    };
    let profile = tempfile::tempdir().unwrap();
    runtime::install_archives(profile.path(), std::path::Path::new(&downloads), &CancellationToken::new()).unwrap();
    let root = runtime::location(profile.path());
    let verified = runtime::verify(&root, &CancellationToken::new()).unwrap();
    assert_eq!(std::fs::read_to_string(root.join("python313._pth")).unwrap(), "python313.zip\n.\nLib\n");
    assert!(
        std::fs::write(root.join("Lib/pandas/__init__.py"), b"tampered").is_err(),
        "verified runtime lease must deny writes on Windows"
    );
    drop(verified);
    let cpython = &runtime::manifest().archives[0];
    let base_archive = std::fs::File::open(std::path::Path::new(&downloads).join(&cpython.name)).unwrap();
    let mut base_zip = zip::ZipArchive::new(base_archive).unwrap();
    let mut stock_ctypes = Vec::new();
    std::io::Read::read_to_end(&mut base_zip.by_name("_ctypes.pyd").unwrap(), &mut stock_ctypes).unwrap();
    let ctypes = root.join("_ctypes.pyd");
    let headless_ctypes = std::fs::read(&ctypes).unwrap();
    std::fs::write(&ctypes, stock_ctypes).unwrap();
    assert!(runtime::verify(&root, &CancellationToken::new()).is_err());
    std::fs::write(&ctypes, headless_ctypes).unwrap();
    drop(runtime::verify(&root, &CancellationToken::new()).unwrap());
    std::fs::write(root.join("Lib/extra.pth"), b"import injected").unwrap();
    assert!(runtime::verify(&root, &CancellationToken::new()).is_err());
    std::fs::remove_file(root.join("Lib/extra.pth")).unwrap();
    std::fs::write(root.join("Lib/pandas/__init__.py"), b"tampered").unwrap();
    assert!(runtime::verify(&root, &CancellationToken::new()).is_err());
}

#[tokio::test]
async fn analysis_real_sandbox_enforces_memory_process_offline_and_read_only_limits() {
    use helios_ai_lib::{
        agent::tools::sandbox::default_backend,
        analysis,
        settings::SandboxBackendChoice,
        storage::{conversations, Db},
    };
    let Some(downloads) = std::env::var_os("HELIOS_ANALYSIS_ARCHIVES") else {
        assert!(
            std::env::var_os("HELIOS_AI_REQUIRE_SANDBOX").is_none(),
            "strict runtime qualification requires archives"
        );
        eprintln!("SKIPPED actual sandbox runtime: archive path absent");
        return;
    };
    let backend = default_backend();
    if !backend.available(SandboxBackendChoice::ProcessContainer) {
        assert!(std::env::var_os("HELIOS_AI_REQUIRE_SANDBOX").is_none(), "process container unavailable");
        eprintln!("SKIPPED actual sandbox runtime: process container unavailable");
        return;
    }
    let profile = tempfile::tempdir().unwrap();
    runtime::install_archives(profile.path(), std::path::Path::new(&downloads), &CancellationToken::new()).unwrap();
    let db = Db::open_in_memory().unwrap();
    db.with(|c| conversations::create(c, "a", None, None, None)).unwrap();
    let code = r#"
from pathlib import Path
import subprocess, socket, csv
try:
    memory=bytearray(3*1024*1024*1024)
    raise AssertionError('memory limit not enforced')
except MemoryError:
    pass
try:
    subprocess.run(['cmd.exe','/c','echo child'],check=True)
    raise AssertionError('process count not enforced')
except OSError:
    pass
try:
    Path(__import__('sys').executable).with_name('injected.py').write_text('bad')
    raise AssertionError('runtime write allowed')
except PermissionError:
    pass
try:
    socket.create_connection(('1.1.1.1',443),timeout=1)
    raise AssertionError('network allowed')
except OSError:
    pass
with open(Path(output_dir)/'result.csv','w',newline='') as stream:
    csv.writer(stream).writerows([['value'],[2],[3]])
"#;
    // Trusted test probe exercises native controls independently of mandatory package compatibility.
    // The product bootstrap always probes every required package before any user code.
    use helios_ai_lib::agent::tools::sandbox::{SandboxJob, SandboxLimits};
    let verified = runtime::verify(&runtime::location(profile.path()), &CancellationToken::new()).unwrap();
    let scratch = profile.path().join("probe-scratch");
    std::fs::create_dir(&scratch).unwrap();
    std::fs::create_dir(scratch.join("outputs")).unwrap();
    let prelude="import os,time,sys\nscratch=sys.argv[1]\nwhile not os.path.isfile(os.path.join(scratch,'.limits-ready')): time.sleep(0.01)\noutput_dir=os.path.join(scratch,'outputs')\n";
    std::fs::write(scratch.join("probe.py"), format!("{prelude}{code}")).unwrap();
    let job = SandboxJob {
        limits: Some(SandboxLimits::analysis(&verified, &scratch)),
        command: format!(
            "\"{}\" -I -B \"{}\" \"{}\"",
            verified.root.join("python.exe").display(),
            scratch.join("probe.py").display(),
            scratch.display()
        ),
        backend: SandboxBackendChoice::ProcessContainer,
        workspace_root: None,
        working_directory: Some(scratch.clone()),
        scratch_dir: scratch.clone(),
        timeout: std::time::Duration::from_secs(60),
        max_output_bytes: 32768,
    };
    let run = backend.run(job.clone(), &CancellationToken::new()).await.unwrap();
    assert_eq!(run.exit_code, Some(0), "{}", String::from_utf8_lossy(&run.stderr));
    assert!(scratch.join("outputs/result.csv").exists());
    let outputs = [analysis::OutputSelection { filename: "result.csv".into(), artifact_id: None, base_version: None }];
    let parts =
        analysis::promote(&db, profile.path(), "a", &scratch.join("outputs"), &outputs, &CancellationToken::new())
            .unwrap();
    assert_eq!(parts.len(), 1);
    // Timeouts and Stop must kill/reap the actual bounded interpreter before returning.
    std::fs::remove_file(scratch.join(".limits-ready")).unwrap();
    std::fs::write(
        scratch.join("probe.py"),
        format!("{prelude}open(os.path.join(scratch,'started'),'w').close()\nwhile True: time.sleep(0.05)\n"),
    )
    .unwrap();
    let mut timeout = job.clone();
    timeout.timeout = std::time::Duration::from_secs(3);
    let run = backend.run(timeout, &CancellationToken::new()).await.unwrap();
    assert!(run.timed_out);
    assert_eq!(run.exit_code, None);
    let started_before_timeout = scratch.join("started").exists();
    if !started_before_timeout {
        assert!(!scratch.join(".limits-ready").exists(), "expired startup must not release arbitrary code");
    }
    eprintln!("ACTUAL NATIVE TIMEOUT: user-code-started={started_before_timeout}");
    if scratch.join(".limits-ready").exists() {
        std::fs::remove_file(scratch.join(".limits-ready")).unwrap();
    }
    if started_before_timeout {
        std::fs::remove_file(scratch.join("started")).unwrap();
    }
    let token = CancellationToken::new();
    let stopper = token.clone();
    let started = scratch.join("started");
    let stop = tokio::spawn(async move {
        tokio::time::timeout(std::time::Duration::from_secs(90), async {
            while !started.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        stopper.cancel();
    });
    let result = backend.run(job, &token).await;
    stop.await.unwrap();
    assert!(matches!(result, Err(helios_ai_lib::agent::tools::ToolError::Cancelled)));
}

#[tokio::test]
#[ignore = "Requires locked archives and a real strict Windows process container. The release workflow runs this explicitly."]
async fn analysis_supplied_packages_generate_every_required_format_in_real_sandbox() {
    use helios_ai_lib::{
        agent::tools::sandbox::default_backend,
        analysis,
        storage::{conversations, Db},
    };
    let downloads = std::env::var_os("HELIOS_ANALYSIS_ARCHIVES").expect("supply owned actual runtime archives");
    let profile = tempfile::tempdir().unwrap();
    runtime::install_archives(profile.path(), std::path::Path::new(&downloads), &CancellationToken::new()).unwrap();
    let db = Db::open_in_memory().unwrap();
    db.with(|c| conversations::create(c, "a", None, None, None)).unwrap();
    let code = r#"
from pathlib import Path
import pandas as pd, openpyxl, docx, pptx
import matplotlib.pyplot as plt
from reportlab.pdfgen import canvas
out=Path(output_dir)
df=pd.DataFrame({'value':[2,3]})
df.to_csv(out/'data.csv',index=False)
df.to_excel(out/'data.xlsx',index=False,engine='openpyxl')
plt.plot([2,3]);plt.savefig(out/'chart.png')
document=docx.Document();document.add_paragraph('Analysis');document.save(out/'report.docx')
deck=pptx.Presentation();deck.slides.add_slide(deck.slide_layouts[0]);deck.save(out/'slides.pptx')
pdf=canvas.Canvas(str(out/'report.pdf'));pdf.drawString(72,720,'Analysis');pdf.save()
(out/'report.md').write_text('# Analysis',encoding='utf-8')
(out/'analysis.py').write_text('print(2+3)',encoding='utf-8')
"#;
    let outputs =
        ["data.csv", "data.xlsx", "chart.png", "report.docx", "slides.pptx", "report.pdf", "report.md", "analysis.py"]
            .into_iter()
            .map(|filename| analysis::OutputSelection {
                filename: filename.into(),
                artifact_id: None,
                base_version: None,
            })
            .collect();
    let request = analysis::AnalysisRequest { code: code.into(), input_ids: vec![], outputs, timeout_seconds: 120 };
    let parts = analysis::execute(
        &db,
        profile.path(),
        profile.path(),
        "a",
        request,
        default_backend(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(parts.len(), 8);
}
