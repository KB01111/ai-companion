//! Offline verification of the same minisign packets consumed by the Tauri updater.
use base64::Engine;
fn verify(data: &[u8], key: &str, signature: &str, version: &str) -> Result<(), Box<dyn std::error::Error>> {
    let key = minisign_verify::PublicKey::decode(key)?;
    let signature = minisign_verify::Signature::decode(signature)?;
    key.verify(data, &signature, false)?;
    if signature.trusted_comment().split('\t').find_map(|part| part.strip_prefix("version:")) != Some(version) {
        return Err("updater signature must bind the announced release version".into());
    }
    Ok(())
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert_eq!(args.len(), 5, "usage: verify-update PUBLIC_KEY_FILE ARTIFACT SIGNATURE_FILE VERSION");
    let decode = |value: &str| {
        String::from_utf8(base64::engine::general_purpose::STANDARD.decode(value.trim()).expect("base64 packet"))
            .expect("UTF-8 minisign packet")
    };
    let key = decode(&std::fs::read_to_string(&args[1]).expect("public key file"));
    let signature = decode(&std::fs::read_to_string(&args[3]).expect("signature file"));
    verify(&std::fs::read(&args[2]).expect("artifact"), &key, &signature, &args[4])
        .expect("update signature verification failed");
}

#[cfg(test)]
mod tests {
    use super::*;
    // Public test vector from tauri-plugin-updater 2.14.1 (MIT/Apache-2.0), never a production key.
    const KEY: &str = "untrusted comment: minisign public key: A49EF4746FA6E6D7\nRWTX5qZvdPSepDGWg2bz8n6ArQnBMwgQK1geVosorcbLzcunD+KJ+cYe";
    const SIGNATURE: &str = "untrusted comment: signature from tauri secret key\nRUTX5qZvdPSepPF2zsjvP/L/TQtBLRnWRvaq+4omK1UEugtQp/USrGiI1v762sDy3id3aor7bRC9ETyeot6lMHHrWoZ5hjUM1Qc=\ntrusted comment: timestamp:1791649051\tfile:payload\tversion:2.0.0\nDDq2CLOEl5cQmC2eJRHlnZPVViOZsu1CjpPKQoei4A/XBfkDqGO0B+QMrcrHgEQ5qV3mne75tdFWhJpqUXh9AA==";
    #[test]
    fn validates_signed_bytes_and_version_and_rejects_tampering() {
        assert!(verify(b"test", KEY, SIGNATURE, "2.0.0").is_ok());
        assert!(verify(b"tampered", KEY, SIGNATURE, "2.0.0").is_err());
        assert!(verify(b"test", KEY, SIGNATURE, "3.0.0").is_err());
        assert!(verify(b"test", KEY, &SIGNATURE.replace("version:2.0.0", "version:3.0.0"), "3.0.0").is_err());
    }
}
