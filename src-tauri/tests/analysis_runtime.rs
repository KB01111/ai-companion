use helios_ai_lib::analysis::runtime;
use tokio_util::sync::CancellationToken;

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
        limits: Some(SandboxLimits::analysis(verified.root.clone(), &scratch)),
        command: format!(
            "\"{}\" -I -B \"{}\" \"{}\"",
            verified.root.join("python.exe").display(),
            scratch.join("probe.py").display(),
            scratch.display()
        ),
        backend: SandboxBackendChoice::ProcessContainer,
        workspace_root: None,
        working_directory: Some(verified.root.clone()),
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
    assert!(scratch.join("started").exists());
    std::fs::remove_file(scratch.join(".limits-ready")).unwrap();
    std::fs::remove_file(scratch.join("started")).unwrap();
    let token = CancellationToken::new();
    let stopper = token.clone();
    let started = scratch.join("started");
    let stop = tokio::spawn(async move {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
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
#[ignore = "Required full-package host qualification: stock CPython _ctypes/OLE currently cannot load under MXC Win32k prohibition. Run explicitly; never count as passed."]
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
