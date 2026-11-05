pub(super) fn fixture_python() -> String {
    let mut paths = vec![
        std::path::PathBuf::from("C:/Python314/python.exe"),
        std::path::PathBuf::from("C:/Python313/python.exe"),
        std::path::PathBuf::from("/usr/bin/python3"),
    ];
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            if dir.to_string_lossy().to_ascii_lowercase().contains("windowsapps") {
                continue;
            }
            for name in ["python.exe", "python3"] {
                paths.push(dir.join(name));
            }
        }
    }
    paths
        .into_iter()
        .find(|p| p.is_file())
        .and_then(|p| std::fs::canonicalize(p).ok())
        .expect("MCP fixtures require a real installed Python interpreter; Store aliases are excluded")
        .to_string_lossy()
        .into_owned()
}
