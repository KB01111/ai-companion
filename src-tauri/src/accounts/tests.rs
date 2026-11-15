use super::*;
use std::io::Cursor;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn hash(bytes: &[u8]) -> FileHash {
    FileHash { sha256: hex::encode(Sha256::digest(bytes)), size: bytes.len() as u64 }
}
/// A pin for a made-up release served by the mock server.
fn pin(server: &MockServer, bytes: &[u8], program: &[u8], license: &[u8]) -> Manifest {
    Manifest {
        version: "0.0.1".into(),
        url: format!("{}/release.zip", server.uri()),
        sha256: hash(bytes).sha256,
        size: bytes.len() as u64,
        files: BTreeMap::from([(EXECUTABLE.to_string(), hash(program)), ("LICENSE".to_string(), hash(license))]),
    }
}
async fn serve(bytes: Vec<u8>) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/release.zip"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes))
        .mount(&server)
        .await;
    server
}

#[test]
fn the_compiled_pin_names_one_official_release_and_the_program_inside_it() {
    let m = manifest();
    let prefix = format!("https://github.com/router-for-me/CLIProxyAPI/releases/download/v{}/", m.version);
    assert!(m.url.starts_with(&prefix) && m.url.ends_with("_windows_amd64.zip"), "{}", m.url);
    // Digests written down from the release's own checksums.txt and from the program inside it. A
    // changed pin must change these on purpose, with the new release checked by hand.
    assert_eq!(m.version, "8.0.67");
    assert_eq!(m.sha256, "7863ad44d3b75c7c4af7bcae3d87e28c9bb2985a47295dba6d110e33c9e51077");
    assert_eq!(m.files[EXECUTABLE].sha256, "562f90dfc7f4948d5036996bb7c7a6e6ab699cc353adc00ebb5206010036e57e");
    assert!(m.size > 1_000_000);
    assert_eq!(m.files.keys().map(String::as_str).collect::<Vec<_>>(), ["LICENSE", EXECUTABLE]);
    assert!(m.files.values().all(|f| f.sha256.len() == 64 && f.size > 0));
}

#[test]
fn the_written_configuration_keeps_the_server_on_this_pc_with_extras_off() {
    let config = render_config(8317, "helios-abc", Path::new(r#"C:\Users\A "B"\data\accounts"#)).unwrap();
    for line in [
        "config-version: 8",
        "  host: \"127.0.0.1\"",
        "  port: 8317",
        "  allow-remote: false",
        "  secret-key: \"\"",
        "  disable-control-panel: true",
        "    - \"helios-abc\"",
        r#"  auth-dir: "C:\\Users\\A \"B\"\\data\\accounts""#,
        "    request-log: false",
        "    usage-statistics-enabled: false",
    ] {
        assert!(config.lines().any(|l| l == line), "missing {line:?} in\n{config}");
    }
    let plugins = config.split("plugins:\n").nth(1).unwrap();
    assert!(plugins.starts_with("  enabled: false"), "{plugins}");
    let discovery = config.split("discovery:\n").nth(1).unwrap();
    assert!(discovery.starts_with("    enabled: false"), "{discovery}");
}

#[test]
fn the_default_port_needs_no_address_override_and_keys_are_unique() {
    assert_eq!(endpoint_override(DEFAULT_PORT), None);
    assert_eq!(endpoint_override(40123).as_deref(), Some("http://127.0.0.1:40123/v1"));
    crate::security::endpoint::validate_endpoint(&endpoint_override(40123).unwrap()).unwrap();
    let (a, b) = (new_client_key(), new_client_key());
    assert_ne!(a, b);
    assert!(a.len() > 60 && a.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'));
}

#[test]
fn only_the_service_name_is_read_from_saved_sign_ins() {
    let profile = tempfile::tempdir().unwrap();
    let directory = sign_in_directory(profile.path());
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("a.json"), r#"{"type":"codex","access_token":"private"}"#).unwrap();
    std::fs::write(directory.join("b.json"), r#"{"type":"Claude","refresh_token":"private"}"#).unwrap();
    std::fs::write(directory.join("c.json"), r#"{"type":"codex"}"#).unwrap();
    std::fs::write(directory.join("broken.json"), "{").unwrap();
    std::fs::write(directory.join("notes.txt"), r#"{"type":"xai"}"#).unwrap();
    assert_eq!(signed_in(profile.path()), ["claude", "codex"]);
    assert!(signed_in(tempfile::tempdir().unwrap().path()).is_empty());
}

#[tokio::test]
async fn install_takes_only_the_pinned_files_and_verify_notices_any_change() {
    let (program, license) = (b"MZ pretend program".as_slice(), b"MIT".as_slice());
    let bytes = archive(&[(EXECUTABLE, program), ("LICENSE", license), ("README.md", b"not installed")]);
    let server = serve(bytes.clone()).await;
    let m = pin(&server, &bytes, program, license);
    let profile = tempfile::tempdir().unwrap();
    assert!(matches!(verify_with(profile.path(), &m), Err(AppError::NotConfigured(_))));

    install_with(profile.path(), &m, &reqwest::Client::new()).await.unwrap();
    let executable = verify_with(profile.path(), &m).unwrap();
    assert_eq!(std::fs::read(&executable).unwrap(), program);
    let installed = program_files(profile.path(), &m);
    assert_eq!(installed, ["LICENSE", EXECUTABLE], "the readme stays in the archive");
    let left: Vec<_> = std::fs::read_dir(root(profile.path())).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left, ["0.0.1"], "no download or staging folder is left behind");

    // Installing again over a good copy works, for repair.
    install_with(profile.path(), &m, &reqwest::Client::new()).await.unwrap();

    std::fs::write(&executable, b"MZ pretend progrAm").unwrap();
    assert!(matches!(verify_with(profile.path(), &m), Err(AppError::Security(_))), "same size, different bytes");
    std::fs::write(&executable, program).unwrap();
    verify_with(profile.path(), &m).unwrap();
    std::fs::write(program_dir(profile.path(), &m).join("extra.dll"), b"x").unwrap();
    assert!(matches!(verify_with(profile.path(), &m), Err(AppError::Security(_))), "an added file is refused");
}

fn program_dir(profile: &Path, m: &Manifest) -> PathBuf {
    program(profile, m)
}
fn program_files(profile: &Path, m: &Manifest) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(program_dir(profile, m))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn a_download_that_does_not_match_the_pin_installs_nothing() {
    let (program, license) = (b"MZ pretend program".as_slice(), b"MIT".as_slice());
    let pinned = archive(&[(EXECUTABLE, program), ("LICENSE", license)]);
    // Same length as the pinned archive, different content: only the checksum can tell.
    let mut swapped = pinned.clone();
    let last = swapped.len() - 1;
    swapped[last] ^= 1;
    let server = serve(swapped).await;
    let m = pin(&server, &pinned, program, license);
    let profile = tempfile::tempdir().unwrap();
    let error = install_with(profile.path(), &m, &reqwest::Client::new()).await.unwrap_err();
    assert!(matches!(error, AppError::Security(_)), "{error}");
    assert!(!program_dir(profile.path(), &m).exists());
    assert_eq!(std::fs::read_dir(root(profile.path())).unwrap().count(), 0, "the rejected download is deleted");

    // A good archive whose program differs from the pinned program is refused too.
    let other = archive(&[(EXECUTABLE, b"MZ another program".as_slice()), ("LICENSE", license)]);
    let server = serve(other.clone()).await;
    let m = pin(&server, &other, program, license);
    assert!(matches!(install_with(profile.path(), &m, &reqwest::Client::new()).await, Err(AppError::Security(_))));
    assert!(!program_dir(profile.path(), &m).exists());
}

#[tokio::test]
async fn an_unset_server_reports_itself_and_refuses_to_start_or_sign_in() {
    let profile = tempfile::tempdir().unwrap();
    let proxy = AccountProxy::default();
    let status = proxy.status(profile.path()).await;
    assert_eq!(status.version, manifest().version);
    assert_eq!(status.download_bytes, manifest().size);
    assert!(!status.installed && !status.configured && !status.running && status.port.is_none());
    assert!(matches!(proxy.start(profile.path(), "key").await, Err(AppError::NotConfigured(_))));
    assert!(matches!(
        proxy.sign_in(profile.path(), "key", AccountService::Claude).await,
        Err(AppError::NotConfigured(_))
    ));
    proxy.remove(profile.path()).await.unwrap();
}

#[tokio::test]
async fn abandoning_a_setup_forgets_its_port_so_set_up_is_offered_again() {
    let profile = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root(profile.path())).unwrap();
    std::fs::write(state_path(profile.path()), r#"{"port":8317}"#).unwrap();
    let proxy = AccountProxy::default();
    assert!(proxy.status(profile.path()).await.configured);
    proxy.abandon_setup(profile.path()).await.unwrap();
    let status = proxy.status(profile.path()).await;
    assert!(!status.configured && status.port.is_none());
}

#[test]
fn each_service_uses_cliproxyapi_s_own_sign_in_switch() {
    use AccountService::*;
    assert_eq!(
        [ChatGpt, Claude, Grok, Meta].map(AccountService::flag),
        ["-codex-login", "-claude-login", "-xai-login", "-meta-login"]
    );
    assert_eq!(serde_json::from_str::<AccountService>("\"chatgpt\"").unwrap(), ChatGpt);
}

/// Downloads and runs the real pinned CLIProxyAPI. Run on purpose:
/// `cargo test --lib accounts::tests::live -- --ignored --nocapture`
#[tokio::test]
#[ignore = "downloads and runs the real pinned CLIProxyAPI"]
async fn live_set_up_serves_the_accounts_provider_on_this_pc_only() {
    use crate::agent::providers::{ProviderHandle, ProviderId};
    let profile = tempfile::tempdir().unwrap();
    let proxy = AccountProxy::default();
    let key = new_client_key();
    let port = proxy.set_up(profile.path(), &key).await.unwrap();
    let status = proxy.status(profile.path()).await;
    assert!(status.installed && status.configured && status.running, "{status:?}");
    assert_eq!(status.port, Some(port));

    let endpoint = format!("http://127.0.0.1:{port}/v1");
    let handle = ProviderHandle::new(ProviderId::Accounts, &key, Some(&endpoint)).unwrap();
    println!("verify: {}", handle.verify().await.unwrap());
    println!("models with no account signed in: {}", handle.list_models().await.unwrap().len());
    let wrong = ProviderHandle::new(ProviderId::Accounts, "not-the-key", Some(&endpoint)).unwrap();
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

    proxy.stop().await;
    assert!(!proxy.status(profile.path()).await.running);
    assert!(wrong.verify().await.is_err(), "nothing answers once stopped");
    proxy.start(profile.path(), &key).await.unwrap();
    assert!(proxy.status(profile.path()).await.running, "a set-up server starts again without a download");
    proxy.remove(profile.path()).await.unwrap();
    assert!(!root(profile.path()).exists());
}
