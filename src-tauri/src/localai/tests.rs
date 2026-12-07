use super::install::*;
use super::*;
use std::collections::BTreeSet;
use std::io::{Cursor, Write};
use std::sync::atomic::AtomicU64;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, Request, Respond, ResponseTemplate,
};

fn sha(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}
fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn hash(bytes: &[u8]) -> FileHash {
    FileHash { sha256: sha(bytes), size: bytes.len() as u64 }
}
fn never_cancelled() -> AtomicBool {
    AtomicBool::new(false)
}
fn no_progress() -> impl Fn(u64) + Sync {
    |_| {}
}

/// Serves `body` and honours `Range: bytes=N-` the way Hugging Face does.
struct Ranged(Vec<u8>);
impl Respond for Ranged {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let start = request
            .headers
            .get("range")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("bytes="))
            .and_then(|v| v.strip_suffix('-'))
            .and_then(|v| v.parse::<usize>().ok());
        match start {
            Some(n) if n >= self.0.len() => ResponseTemplate::new(416),
            Some(n) => ResponseTemplate::new(206)
                .insert_header("content-range", format!("bytes {n}-{}/{}", self.0.len() - 1, self.0.len()))
                .set_body_bytes(self.0[n..].to_vec()),
            None => ResponseTemplate::new(200).set_body_bytes(self.0.clone()),
        }
    }
}
async fn serve_ranged(body: Vec<u8>) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/m.gguf")).respond_with(Ranged(body)).mount(&server).await;
    server
}
async fn serve_plain(route: &str, body: Vec<u8>) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
        .mount(&server)
        .await;
    server
}

fn model_bytes() -> Vec<u8> {
    (0..200_000u32).map(|i| (i % 251) as u8).collect()
}

// ---- the compiled pins -------------------------------------------------------------------------

#[test]
fn the_compiled_pins_name_official_sources_and_complete_digests() {
    let m = manifest();
    let r = &m.runtime;
    assert_eq!(r.version, "b12556");
    assert_eq!(
        r.url,
        format!(
            "https://github.com/ggml-org/llama.cpp/releases/download/{0}/llama-{0}-bin-win-vulkan-x64.zip",
            r.version
        )
    );
    // Written down from the release's own asset digest. A changed pin must change these on purpose.
    assert_eq!(r.sha256, "73f3346fbbad14db8f5a5b35c4e9dbae7debf306309bfc77aca4a17096cb2f93");
    assert_eq!(r.license, "MIT");
    assert!(r.files.contains_key(SERVER) && r.files.contains_key("llama-server-impl.dll"));
    assert!(r.files.contains_key("ggml-vulkan.dll") && r.files.contains_key("ggml-cpu-x64.dll"));
    assert!(r.files.values().all(|f| f.sha256.len() == 64 && f.size > 0));
    assert!(start_url_allowed(&r.url));

    assert!(m.models.len() >= 2 && m.models.iter().any(|p| p.id == m.default_model));
    let mut ids = BTreeSet::new();
    for pin in &m.models {
        assert!(ids.insert(&pin.id), "duplicate model id {}", pin.id);
        assert!(pin.repo.starts_with("unsloth/"), "{}", pin.repo);
        assert_eq!(pin.revision.len(), 40, "pin a commit, not a branch: {}", pin.revision);
        assert!(pin.revision.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(pin.sha256.len(), 64);
        assert!(pin.size > 100_000_000 && pin.memory_gb > 0);
        assert!(pin.file.ends_with(".gguf") && !pin.file.contains(['/', '\\', ':']), "{}", pin.file);
        assert_eq!(pin.license, "Apache-2.0");
        assert!(start_url_allowed(&pin.url()), "{}", pin.url());
    }
    let recommended = m.model(&m.default_model).unwrap();
    assert_eq!(recommended.sha256, "3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597");
    assert_eq!(recommended.size, 2_497_281_120);
    // Prime's baseline prompt is about 40 KB and its admission check counts bytes as tokens, so a
    // smaller window refuses every run ("context exceeds the host token budget"). The window is
    // per model because the server never goes past what a model was trained for.
    assert!(recommended.context >= 49_152, "the recommended model's window must admit Prime's own prompt");
    assert!(m.models.iter().all(|p| (32_768..=262_144).contains(&p.context)), "a window of a sensible size");
    assert_eq!(context_window(&recommended.id), Some(recommended.context));
    assert_eq!(context_window("a-model-of-the-users-own"), None);
    assert_eq!(
        crate::agent::providers::known_context(crate::agent::providers::ProviderId::LocalAi, &recommended.id),
        Some(recommended.context)
    );
    assert!(m.model("not-a-model").is_err());
}

#[test]
fn downloads_may_only_come_from_github_and_hugging_face() {
    for host in [
        "github.com",
        "objects.githubusercontent.com",
        "release-assets.githubusercontent.com",
        "huggingface.co",
        "cdn-lfs.huggingface.co",
        "us.aws.cdn.hf.co",
        "cas-bridge.xethub.hf.co",
    ] {
        assert!(host_allowed(host), "{host}");
    }
    for host in ["evil.com", "hf.co.evil.com", "nothf.co", "githubusercontent.com", "huggingface.co.evil.com", ""] {
        assert!(!host_allowed(host), "{host}");
    }
    assert!(start_url_allowed("https://huggingface.co/unsloth/x/resolve/abc/m.gguf"));
    assert!(!start_url_allowed("http://huggingface.co/unsloth/x/resolve/abc/m.gguf"));
    assert!(!start_url_allowed("https://example.com/m.gguf"));
    assert!(!start_url_allowed("not a url"));
}

// ---- the server's command line -----------------------------------------------------------------

#[test]
fn the_server_listens_on_this_pc_and_reads_its_key_from_a_file() {
    let args =
        server_arguments(Path::new(r"C:\data\m.gguf"), Path::new(r"C:\data\server.key"), "qwen3-4b", 8321, 16384, true);
    let at = |flag: &str| args.iter().position(|a| a == flag).map(|i| args[i + 1].as_str());
    assert_eq!(at("--host"), Some("127.0.0.1"));
    assert_eq!(at("--port"), Some("8321"));
    assert_eq!(at("--api-key-file"), Some(r"C:\data\server.key"));
    assert_eq!(at("--alias"), Some("qwen3-4b"));
    assert_eq!(at("--ctx-size"), Some("16384"));
    assert_eq!(at("--parallel"), Some("1"));
    assert!(args.iter().any(|a| a == "--no-webui") && args.iter().any(|a| a == "--no-slots"));
    assert_eq!(at("--cache-type-k"), Some("q8_0"));
    assert_eq!(at("--cache-type-v"), Some("q8_0"));
    assert_eq!(at("--flash-attn"), Some("on"), "a quantized value cache needs flash attention");
    // The key itself never goes on the command line, where other programs could read it.
    assert!(!args.iter().any(|a| a == "--api-key"));
    assert!(!args.iter().any(|a| a == "--n-gpu-layers"), "the graphics card is used by default");
    let cpu = server_arguments(Path::new("m"), Path::new("k"), "a", 1024, 8192, false);
    let i = cpu.iter().position(|a| a == "--n-gpu-layers").unwrap();
    assert_eq!(cpu[i + 1], "0");
}

#[test]
fn the_default_port_needs_no_address_override_and_keys_are_unique() {
    assert_eq!(endpoint_override(DEFAULT_PORT), None);
    assert_eq!(ProviderIdDefault::endpoint(), format!("http://127.0.0.1:{DEFAULT_PORT}/v1"));
    assert_eq!(endpoint_override(40123).as_deref(), Some("http://127.0.0.1:40123/v1"));
    crate::security::endpoint::validate_endpoint(&endpoint_override(40123).unwrap()).unwrap();
    let (a, b) = (new_client_key(), new_client_key());
    assert_ne!(a, b);
    assert!(a.len() > 60 && a.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'));
}
struct ProviderIdDefault;
impl ProviderIdDefault {
    fn endpoint() -> String {
        crate::agent::providers::ProviderId::LocalAi.default_endpoint().to_string()
    }
}

// ---- downloads ---------------------------------------------------------------------------------

#[tokio::test]
async fn a_download_is_kept_only_when_its_checksum_and_length_match() {
    let body = model_bytes();
    let server = serve_plain("/m.gguf", body.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("m.gguf.part");
    let seen = AtomicU64::new(0);
    fetch(
        &reqwest::Client::new(),
        &format!("{}/m.gguf", server.uri()),
        &part,
        &sha(&body),
        body.len() as u64,
        &never_cancelled(),
        &|n| seen.store(n, Ordering::Relaxed),
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(&part).unwrap(), body);
    assert_eq!(seen.load(Ordering::Relaxed), body.len() as u64, "progress reaches the full size");

    // Right length, wrong bytes: only the checksum can tell. The file is deleted.
    let mut swapped = body.clone();
    swapped[10] ^= 1;
    let server = serve_plain("/m.gguf", swapped).await;
    let bad = dir.path().join("bad.part");
    let error = fetch(
        &reqwest::Client::new(),
        &format!("{}/m.gguf", server.uri()),
        &bad,
        &sha(&body),
        body.len() as u64,
        &never_cancelled(),
        &no_progress(),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, AppError::Security(_)), "{error}");
    assert!(!bad.exists());
}

#[tokio::test]
async fn a_body_longer_than_pinned_is_refused_and_deleted() {
    let pinned = model_bytes();
    let mut longer = pinned.clone();
    longer.extend_from_slice(b"extra");
    let server = serve_plain("/m.gguf", longer).await;
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("long.part");
    let error = fetch(
        &reqwest::Client::new(),
        &format!("{}/m.gguf", server.uri()),
        &part,
        &sha(&pinned),
        pinned.len() as u64,
        &never_cancelled(),
        &no_progress(),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, AppError::Io(_) | AppError::Security(_)), "{error}");
    assert!(!part.exists() || std::fs::metadata(&part).unwrap().len() <= pinned.len() as u64);
}

#[tokio::test]
async fn an_interrupted_download_continues_from_what_it_already_has() {
    let body = model_bytes();
    let server = serve_ranged(body.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("m.gguf.part");
    std::fs::write(&part, &body[..77_777]).unwrap();
    let first = AtomicU64::new(u64::MAX);
    fetch(
        &reqwest::Client::new(),
        &format!("{}/m.gguf", server.uri()),
        &part,
        &sha(&body),
        body.len() as u64,
        &never_cancelled(),
        &|n| {
            let _ = first.compare_exchange(u64::MAX, n, Ordering::Relaxed, Ordering::Relaxed);
        },
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(&part).unwrap(), body, "the finished file equals the pinned one");
    assert_eq!(first.load(Ordering::Relaxed), 77_777, "progress starts at what was already there");
    let ranged = server.received_requests().await.unwrap();
    assert_eq!(ranged.len(), 1);
    assert_eq!(ranged[0].headers.get("range").unwrap().to_str().unwrap(), "bytes=77777-");
}

#[tokio::test]
async fn a_partial_file_that_is_not_the_pinned_prefix_fails_the_checksum_and_is_deleted() {
    let body = model_bytes();
    let server = serve_ranged(body.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("m.gguf.part");
    let mut wrong = body[..50_000].to_vec();
    wrong[7] ^= 0xff;
    std::fs::write(&part, &wrong).unwrap();
    let error = fetch(
        &reqwest::Client::new(),
        &format!("{}/m.gguf", server.uri()),
        &part,
        &sha(&body),
        body.len() as u64,
        &never_cancelled(),
        &no_progress(),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, AppError::Security(_)), "{error}");
    assert!(!part.exists(), "a corrupted partial download is not kept");
}

#[tokio::test]
async fn a_server_that_ignores_the_range_restarts_the_download() {
    let body = model_bytes();
    let server = serve_plain("/m.gguf", body.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("m.gguf.part");
    std::fs::write(&part, b"stale partial bytes").unwrap();
    fetch(
        &reqwest::Client::new(),
        &format!("{}/m.gguf", server.uri()),
        &part,
        &sha(&body),
        body.len() as u64,
        &never_cancelled(),
        &no_progress(),
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(&part).unwrap(), body);
}

#[tokio::test]
async fn a_complete_part_file_is_accepted_without_the_network() {
    let body = model_bytes();
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("m.gguf.part");
    std::fs::write(&part, &body).unwrap();
    // Nothing listens on this address: reaching the network would fail.
    fetch(
        &reqwest::Client::new(),
        "http://127.0.0.1:9/m.gguf",
        &part,
        &sha(&body),
        body.len() as u64,
        &never_cancelled(),
        &no_progress(),
    )
    .await
    .unwrap();
    // A complete file with the wrong bytes is discarded and downloaded again.
    let mut wrong = body.clone();
    wrong[0] ^= 1;
    std::fs::write(&part, &wrong).unwrap();
    let server = serve_ranged(body.clone()).await;
    fetch(
        &reqwest::Client::new(),
        &format!("{}/m.gguf", server.uri()),
        &part,
        &sha(&body),
        body.len() as u64,
        &never_cancelled(),
        &no_progress(),
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(&part).unwrap(), body);
}

#[tokio::test]
async fn cancelling_keeps_the_partial_file_so_it_can_continue() {
    let body = model_bytes();
    let server = serve_ranged(body.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("m.gguf.part");
    let cancel = AtomicBool::new(true);
    let error = fetch(
        &reqwest::Client::new(),
        &format!("{}/m.gguf", server.uri()),
        &part,
        &sha(&body),
        body.len() as u64,
        &cancel,
        &no_progress(),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, AppError::InvalidInput(_)) && error.to_string().contains("cancelled"), "{error}");
    assert!(part.exists(), "a cancelled download is kept");
    cancel.store(false, Ordering::Relaxed);
    fetch(
        &reqwest::Client::new(),
        &format!("{}/m.gguf", server.uri()),
        &part,
        &sha(&body),
        body.len() as u64,
        &cancel,
        &no_progress(),
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(&part).unwrap(), body);
}

#[tokio::test]
async fn a_failed_request_is_reported_plainly_and_a_wrong_status_downloads_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("x.part");
    let error = fetch(
        &reqwest::Client::new(),
        "http://127.0.0.1:9/m.gguf",
        &part,
        &"0".repeat(64),
        10,
        &never_cancelled(),
        &no_progress(),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, AppError::Io(_)) && error.to_string().contains("connection"), "{error}");
    let server = MockServer::start().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(404)).mount(&server).await;
    let error = fetch(
        &reqwest::Client::new(),
        &format!("{}/m.gguf", server.uri()),
        &part,
        &"0".repeat(64),
        10,
        &never_cancelled(),
        &no_progress(),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, AppError::Io(_)), "{error}");
    assert!(!part.exists() || std::fs::metadata(&part).unwrap().len() == 0);
}

// ---- the installed server and model ------------------------------------------------------------

fn pinned_runtime(server: &MockServer, bytes: &[u8], program: &[u8], library: &[u8]) -> Runtime {
    Runtime {
        name: "llama.cpp".into(),
        version: "b1".into(),
        url: format!("{}/r.zip", server.uri()),
        sha256: sha(bytes),
        size: bytes.len() as u64,
        license: "MIT".into(),
        files: BTreeMap::from([(SERVER.to_string(), hash(program)), ("llama.dll".to_string(), hash(library))]),
    }
}
fn installed_names(profile: &Path, r: &Runtime) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(runtime_dir(profile, r))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn install_takes_only_the_pinned_files_and_verify_notices_any_change() {
    let (program, library) = (b"MZ pretend server".as_slice(), b"MZ pretend library".as_slice());
    let bytes = archive(&[(SERVER, program), ("llama.dll", library), ("llama-cli.exe", b"not installed")]);
    let server = serve_plain("/r.zip", bytes.clone()).await;
    let r = pinned_runtime(&server, &bytes, program, library);
    let profile = tempfile::tempdir().unwrap();
    assert!(matches!(verify_runtime(profile.path(), &r), Err(AppError::NotConfigured(_))));

    install_runtime(profile.path(), &r, &reqwest::Client::new(), &never_cancelled(), &no_progress()).await.unwrap();
    let executable = verify_runtime(profile.path(), &r).unwrap();
    assert_eq!(std::fs::read(&executable).unwrap(), program);
    assert_eq!(installed_names(profile.path(), &r), [SERVER, "llama.dll"], "the other programs stay in the archive");
    let left: Vec<_> =
        std::fs::read_dir(root(profile.path()).join("runtime")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left, ["b1"], "no download or staging folder is left behind");

    // Installing again over a good copy works, for repair.
    install_runtime(profile.path(), &r, &reqwest::Client::new(), &never_cancelled(), &no_progress()).await.unwrap();

    std::fs::write(&executable, b"MZ pretend sErver").unwrap();
    assert!(matches!(verify_runtime(profile.path(), &r), Err(AppError::Security(_))), "same size, different bytes");
    std::fs::write(&executable, program).unwrap();
    verify_runtime(profile.path(), &r).unwrap();
    std::fs::write(runtime_dir(profile.path(), &r).join("extra.dll"), b"x").unwrap();
    assert!(matches!(verify_runtime(profile.path(), &r), Err(AppError::Security(_))), "an added file is refused");
    std::fs::remove_file(runtime_dir(profile.path(), &r).join("extra.dll")).unwrap();
    std::fs::remove_file(runtime_dir(profile.path(), &r).join("llama.dll")).unwrap();
    assert!(matches!(verify_runtime(profile.path(), &r), Err(AppError::Security(_))), "a missing file is refused");
}

#[tokio::test]
async fn an_archive_that_does_not_match_the_pin_installs_nothing() {
    let (program, library) = (b"MZ pretend server".as_slice(), b"MZ pretend library".as_slice());
    let pinned = archive(&[(SERVER, program), ("llama.dll", library)]);
    let mut swapped = pinned.clone();
    let last = swapped.len() - 1;
    swapped[last] ^= 1;
    let server = serve_plain("/r.zip", swapped).await;
    let r = pinned_runtime(&server, &pinned, program, library);
    let profile = tempfile::tempdir().unwrap();
    let error = install_runtime(profile.path(), &r, &reqwest::Client::new(), &never_cancelled(), &no_progress())
        .await
        .unwrap_err();
    assert!(matches!(error, AppError::Security(_)), "{error}");
    assert!(!runtime_dir(profile.path(), &r).exists());

    // A good archive whose program differs from the pinned program is refused too.
    let other = archive(&[(SERVER, b"MZ another server".as_slice()), ("llama.dll", library)]);
    let server = serve_plain("/r.zip", other.clone()).await;
    let r = pinned_runtime(&server, &other, program, library);
    assert!(matches!(
        install_runtime(profile.path(), &r, &reqwest::Client::new(), &never_cancelled(), &no_progress()).await,
        Err(AppError::Security(_))
    ));
    assert!(!runtime_dir(profile.path(), &r).exists());
}

fn small_pin(body: &[u8]) -> ModelPin {
    ModelPin {
        id: "tiny".into(),
        label: "Tiny".into(),
        description: String::new(),
        repo: "unsloth/tiny".into(),
        revision: "0".repeat(40),
        file: "tiny.gguf".into(),
        sha256: sha(body),
        size: body.len() as u64,
        license: "Apache-2.0".into(),
        memory_gb: 1,
        context: 32768,
    }
}

#[test]
fn a_model_is_trusted_by_its_stamp_and_checked_in_full_when_the_file_changed() {
    let profile = tempfile::tempdir().unwrap();
    let body = model_bytes();
    let pin = small_pin(&body);
    assert!(matches!(verify_model(profile.path(), &pin, None), Err(AppError::NotConfigured(_))));

    std::fs::create_dir_all(models_dir(profile.path())).unwrap();
    let file = model_path(profile.path(), &pin);
    std::fs::write(&file, &body).unwrap();
    let (_, stamp) = verify_model(profile.path(), &pin, None).unwrap();
    assert_eq!(stamp.size, body.len() as u64);
    // With the stamp it just saw, the file is not read again: a changed byte at the same size and
    // time would pass, which is why the stamp includes the modification time.
    verify_model(profile.path(), &pin, Some(stamp)).unwrap();

    let mut changed = body.clone();
    changed[100] ^= 1;
    std::fs::write(&file, &changed).unwrap();
    // A rewrite inside the filesystem's timestamp granularity can keep the old modification time
    // (this happened under parallel test load); a real rewrite moves it, so make that explicit.
    std::fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
    let error = verify_model(profile.path(), &pin, Some(stamp)).unwrap_err();
    assert!(matches!(error, AppError::Security(_)), "a rewritten file is read in full: {error}");
    std::fs::write(&file, &body[..body.len() - 1]).unwrap();
    assert!(matches!(verify_model(profile.path(), &pin, None), Err(AppError::Security(_))), "wrong size");
}

#[tokio::test]
async fn installing_a_model_replaces_a_changed_copy_and_leaves_no_partial_file() {
    let body = model_bytes();
    let server = serve_ranged(body.clone()).await;
    let profile = tempfile::tempdir().unwrap();
    let mut pin = small_pin(&body);
    pin.file = "m.gguf".into();
    // A different file with the same name is in the way.
    std::fs::create_dir_all(models_dir(profile.path())).unwrap();
    std::fs::write(model_path(profile.path(), &pin), b"something else").unwrap();
    let path = models_dir(profile.path()).join("m.gguf.part");
    fetch(
        &reqwest::Client::new(),
        &format!("{}/m.gguf", server.uri()),
        &path,
        &pin.sha256,
        pin.size,
        &never_cancelled(),
        &no_progress(),
    )
    .await
    .unwrap();
    // `install_model` itself downloads from the pinned Hugging Face address, so its last step is
    // exercised here by hand: the finished part file replaces the file in the way.
    std::fs::remove_file(model_path(profile.path(), &pin)).unwrap();
    std::fs::rename(&path, model_path(profile.path(), &pin)).unwrap();
    let (_, stamp) = verify_model(profile.path(), &pin, None).unwrap();
    assert_eq!(Some(stamp), super::stamp_for_tests(&model_path(profile.path(), &pin)));
    assert!(!path.exists());
}

// ---- the manager -------------------------------------------------------------------------------

#[tokio::test]
async fn an_unset_server_reports_itself_and_refuses_to_start() {
    let profile = tempfile::tempdir().unwrap();
    let local = LocalAi::default();
    let status = local.status(profile.path()).await;
    let m = manifest();
    assert_eq!(status.server_version, m.runtime.version);
    assert_eq!(status.server_bytes, m.runtime.size);
    assert!(
        !status.installed
            && !status.configured
            && !status.running
            && status.port.is_none()
            && status.progress.is_none()
    );
    assert!(status.gpu, "the graphics card is used unless the user turns it off");
    assert_eq!(status.models.len(), m.models.len());
    assert!(status.models.iter().all(|x| !x.downloaded && !x.partial && !x.selected));
    assert_eq!(status.models.iter().filter(|x| x.recommended).count(), 1);
    assert!(matches!(local.start(profile.path(), "key").await, Err(AppError::NotConfigured(_))));
    assert!(matches!(local.use_model(profile.path(), &m.default_model, "key").await, Err(AppError::NotConfigured(_))));
    assert!(matches!(local.use_model(profile.path(), "nonsense", "key").await, Err(AppError::InvalidInput(_))));
    assert!(matches!(local.install_model(profile.path(), "nonsense").await, Err(AppError::InvalidInput(_))));
    assert!(matches!(local.set_up(profile.path(), Some("nonsense"), "key").await, Err(AppError::InvalidInput(_))));
    local.remove_model(profile.path(), &m.default_model).await.unwrap();
    local.remove(profile.path()).await.unwrap();
    assert!(!root(profile.path()).exists());
}

#[tokio::test]
async fn a_second_task_is_refused_while_one_runs_and_status_still_answers() {
    let profile = tempfile::tempdir().unwrap();
    let local = LocalAi::default();
    let _held = local.running.try_lock().unwrap();
    assert!(matches!(local.stop(profile.path()).await, Err(AppError::InvalidInput(_))));
    assert!(matches!(local.start(profile.path(), "k").await, Err(AppError::InvalidInput(_))));
    assert!(matches!(local.remove(profile.path()).await, Err(AppError::InvalidInput(_))));
    local.activity.begin(LocalAiPhase::Model, Some("qwen3-4b-instruct-2507"), 100);
    local.activity.advance(40);
    let status = local.status(profile.path()).await;
    let progress = status.progress.expect("progress is visible while the lock is taken");
    assert_eq!((progress.phase, progress.done_bytes, progress.total_bytes), (LocalAiPhase::Model, 40, 100));
    local.cancel();
    assert!(local.activity.cancel.load(Ordering::Relaxed));
    local.activity.end();
    assert!(local.status(profile.path()).await.progress.is_none());
}

#[tokio::test]
async fn the_status_reflects_downloaded_and_partial_models_and_the_chosen_one() {
    let profile = tempfile::tempdir().unwrap();
    let m = manifest();
    let (chosen, partial) = (&m.models[0], &m.models[1]);
    std::fs::create_dir_all(models_dir(profile.path())).unwrap();
    // A file of the wrong size is not "downloaded".
    std::fs::write(model_path(profile.path(), chosen), b"short").unwrap();
    std::fs::write(models_dir(profile.path()).join(format!("{}.part", partial.file)), b"some").unwrap();
    std::fs::write(
        state_path(profile.path()),
        format!(r#"{{"port":8321,"model":"{}","gpu":false,"auto_start":true}}"#, chosen.id),
    )
    .unwrap();
    let local = LocalAi::default();
    let status = local.status(profile.path()).await;
    assert!(status.configured && !status.gpu && status.port == Some(8321));
    let by = |id: &str| status.models.iter().find(|x| x.id == id).unwrap();
    assert!(!by(&chosen.id).downloaded && by(&chosen.id).selected);
    assert!(!by(&partial.id).downloaded && by(&partial.id).partial && !by(&partial.id).selected);
    assert!(wants_auto_start(profile.path()) == supported());

    local.remove_model(profile.path(), &partial.id).await.unwrap();
    assert!(!local.status(profile.path()).await.models.iter().find(|x| x.id == partial.id).unwrap().partial);
    local.remove_model(profile.path(), &chosen.id).await.unwrap();
    let (port, model, _) = super::state_for_tests(profile.path());
    assert_eq!((port, model), (Some(8321), None), "removing the chosen model clears the choice");
    assert!(!wants_auto_start(profile.path()), "nothing is left to start");
}

#[tokio::test]
async fn abandoning_a_setup_forgets_its_port_so_set_up_is_offered_again() {
    let profile = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root(profile.path())).unwrap();
    std::fs::write(state_path(profile.path()), r#"{"port":8321,"model":"qwen3-4b-instruct-2507","auto_start":true}"#)
        .unwrap();
    let local = LocalAi::default();
    assert!(local.status(profile.path()).await.configured);
    local.abandon_setup(profile.path()).await.unwrap();
    let status = local.status(profile.path()).await;
    assert!(!status.configured && status.port.is_none());
    assert!(!wants_auto_start(profile.path()));
}

#[tokio::test]
async fn forgetting_credentials_deletes_the_key_but_keeps_the_downloads() {
    let profile = tempfile::tempdir().unwrap();
    let pin = &manifest().models[0];
    std::fs::create_dir_all(models_dir(profile.path())).unwrap();
    std::fs::write(model_path(profile.path(), pin), b"model bytes").unwrap();
    write_key(profile.path(), "helios-secret").unwrap();
    std::fs::write(state_path(profile.path()), r#"{"port":8321,"model":"qwen3-1.7b","auto_start":true}"#).unwrap();
    let local = LocalAi::default();
    local.forget_credentials(profile.path()).await.unwrap();
    assert!(!key_path(profile.path()).exists());
    assert!(model_path(profile.path(), pin).exists(), "a model is not a credential");
    let status = local.status(profile.path()).await;
    assert!(!status.configured && !wants_auto_start(profile.path()));
    // Nothing to forget is fine too.
    local.forget_credentials(tempfile::tempdir().unwrap().path()).await.unwrap();
}

#[test]
fn a_damaged_or_odd_state_file_falls_back_to_safe_defaults() {
    let profile = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root(profile.path())).unwrap();
    let write = |text: &str| std::fs::write(state_path(profile.path()), text).unwrap();
    write("{");
    let s = load_state(profile.path());
    assert!(s.port.is_none() && s.model.is_none() && s.gpu && !s.auto_start && s.verified.is_empty());
    write(r#"{"port":80}"#);
    assert!(load_state(profile.path()).port.is_none(), "a privileged port is not trusted");
    write(
        r#"{"port":50000,"model":"a-model-no-catalog-has","verified":{"a-model-no-catalog-has":{"size":1,"modified_ms":2}}}"#,
    );
    let s = load_state(profile.path());
    assert_eq!(s.port, Some(50000));
    assert!(s.model.is_none() && s.verified.is_empty(), "a model the catalog dropped is forgotten");
    assert!(s.gpu, "missing fields take their defaults");
    let id = manifest().models[0].id.clone();
    let mut s = SavedState::default();
    s.verified.insert(id.clone(), Stamp { size: 1, modified_ms: 2 });
    save_state(profile.path(), &s).unwrap();
    assert_eq!(load_state(profile.path()).verified[&id], Stamp { size: 1, modified_ms: 2 });
}

#[test]
fn the_log_tail_is_short_and_empty_without_a_log() {
    let profile = tempfile::tempdir().unwrap();
    assert_eq!(log_tail(profile.path()), "");
    std::fs::create_dir_all(root(profile.path())).unwrap();
    let lines: Vec<String> = (0..30).map(|i| format!("line {i}")).collect();
    std::fs::write(log_path(profile.path()), lines.join("\n\n")).unwrap();
    let tail = log_tail(profile.path());
    assert!(tail.contains("line 29") && tail.contains("line 22") && !tail.contains("line 21"), "{tail}");
}

/// Downloads and runs the real pinned llama.cpp and the smallest pinned model, on purpose:
/// `cargo test --lib localai::tests::live -- --ignored --nocapture`
#[tokio::test]
#[ignore = "downloads about 1.2 GB and runs the real llama.cpp server"]
async fn live_set_up_serves_the_local_ai_provider_on_this_pc_only() {
    use crate::agent::providers::{ProviderHandle, ProviderId};
    let profile = tempfile::tempdir().unwrap();
    let local = LocalAi::default();
    let key = new_client_key();
    let small = manifest().models.iter().min_by_key(|m| m.size).unwrap().id.clone();
    let port = local.set_up(profile.path(), Some(&small), &key).await.unwrap();
    let status = local.status(profile.path()).await;
    assert!(status.installed && status.configured && status.running && !status.damaged, "{status:?}");
    assert_eq!(status.port, Some(port));
    assert!(status.models.iter().any(|m| m.id == small && m.downloaded && m.selected));

    let endpoint = format!("http://127.0.0.1:{port}/v1");
    let handle = ProviderHandle::new(ProviderId::LocalAi, &key, Some(&endpoint)).unwrap();
    println!("verify: {}", handle.verify().await.unwrap());
    let models = handle.list_models().await.unwrap();
    println!("models: {models:?}");
    assert!(models.iter().any(|m| m.id == small), "the server lists the model under its pinned id");
    let wrong = ProviderHandle::new(ProviderId::LocalAi, "not-the-key", Some(&endpoint)).unwrap();
    assert!(wrong.verify().await.is_err(), "another key must be refused");

    // Listening on this PC only: the machine's own network address must not answer.
    if let Ok(address) = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| {
        s.connect("192.0.2.1:9")?;
        s.local_addr()
    }) {
        if !address.ip().is_loopback() {
            let reach = std::net::TcpStream::connect_timeout(&(address.ip(), port).into(), Duration::from_secs(2));
            assert!(reach.is_err(), "the server answered on {}", address.ip());
            println!("not reachable on {}", address.ip());
        }
    }

    // The key is in a file, not on the command line.
    assert_eq!(std::fs::read_to_string(key_path(profile.path())).unwrap(), key);

    // CPU-only restart works and still answers.
    local.set_gpu(profile.path(), false, &key).await.unwrap();
    assert!(local.status(profile.path()).await.running);
    handle.verify().await.unwrap();

    local.stop(profile.path()).await.unwrap();
    assert!(!local.status(profile.path()).await.running);
    assert!(wrong.verify().await.is_err(), "nothing answers once stopped");
    local.start(profile.path(), &key).await.unwrap();
    assert!(local.status(profile.path()).await.running, "a set-up server starts again without a download");
    local.remove(profile.path()).await.unwrap();
    assert!(!root(profile.path()).exists());
}
