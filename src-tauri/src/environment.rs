//! Environment-name compatibility for installations created before the Helios rename.

use std::ffi::OsString;

pub fn resolve_alias(
    suffix: &str,
    preferred: Option<OsString>,
    legacy: Option<OsString>,
) -> Result<Option<OsString>, String> {
    match (preferred, legacy) {
        (Some(a), Some(b)) if a != b => {
            Err(format!("Conflicting HELIOS_AI_{suffix} and AI_COMPANION_{suffix}; set only one or use equal values."))
        }
        (Some(value), _) | (_, Some(value)) => Ok(Some(value)),
        (None, None) => Ok(None),
    }
}

pub fn read(suffix: &str) -> Result<Option<OsString>, String> {
    resolve_alias(
        suffix,
        std::env::var_os(format!("HELIOS_AI_{suffix}")),
        std::env::var_os(format!("AI_COMPANION_{suffix}")),
    )
}

pub fn read_string(suffix: &str) -> Result<Option<String>, String> {
    read(suffix)?
        .map(|value| value.into_string().map_err(|_| format!("HELIOS_AI_{suffix} must be valid Unicode.")))
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn accepts_new_legacy_and_equal_values_without_changing_them() {
        let value = OsString::from("C:/isolated profile");
        assert_eq!(resolve_alias("DATA_DIR", Some(value.clone()), None).unwrap(), Some(value.clone()));
        assert_eq!(resolve_alias("DATA_DIR", None, Some(value.clone())).unwrap(), Some(value.clone()));
        assert_eq!(resolve_alias("DATA_DIR", Some(value.clone()), Some(value.clone())).unwrap(), Some(value));
        assert_eq!(resolve_alias("DATA_DIR", None, None).unwrap(), None);
    }

    #[test]
    fn conflicting_aliases_are_rejected_without_exposing_values() {
        let error =
            resolve_alias("CREDENTIAL_NAMESPACE", Some("private-new".into()), Some("private-old".into())).unwrap_err();
        assert!(error.contains("HELIOS_AI_CREDENTIAL_NAMESPACE"));
        assert!(error.contains("AI_COMPANION_CREDENTIAL_NAMESPACE"));
        assert!(!error.contains("private-new") && !error.contains("private-old"));
    }
}
