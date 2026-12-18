use std::path::Path;

#[derive(Default)]
pub struct KeyInputs {
    pub missing_keyset: bool,
    pub invalid_title_key: bool,
}

impl KeyInputs {
    pub fn check(keyset: &str, title_key: &str) -> Self {
        Self {
            missing_keyset: !keyset.is_empty() && !Path::new(keyset).is_file(),
            invalid_title_key: !title_key.is_empty()
                && (title_key.len() != 32 || !title_key.bytes().all(|b| b.is_ascii_hexdigit())),
        }
    }

    pub fn allows(&self, format: &str, extract: bool) -> bool {
        (!self.missing_keyset && !self.invalid_title_key)
            || (!extract && inspects_without_keys(format))
    }
}

/// Formats hactool can inspect without a keyset or title key.
pub fn inspects_without_keys(format: &str) -> bool {
    matches!(
        format,
        "pfs0" | "hfs0" | "romfs" | "npdm" | "kip1" | "nso0" | "ini1"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_explicit_values_and_allows_keyless_info() {
        let invalid = KeyInputs::check("missing/dummy.keys", &"z".repeat(32));
        assert!(invalid.missing_keyset && invalid.invalid_title_key);
        assert!(invalid.allows("pfs0", false));
        assert!(!invalid.allows("nca", false));
        assert!(!invalid.allows("pfs0", true));
        assert!(KeyInputs::check("", "").allows("nca", false));
        assert!(!KeyInputs::check("", &"aF".repeat(16)).invalid_title_key);
        assert!(KeyInputs::check("", "abc").invalid_title_key);
    }
}
