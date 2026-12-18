use std::path::Path;

use crate::filetype::FileType;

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

    /// Whether a run may go ahead; an unknown type is treated as needing keys.
    pub fn allows(&self, ty: Option<FileType>, extract: bool) -> bool {
        (!self.missing_keyset && !self.invalid_title_key)
            || (!extract && ty.is_some_and(FileType::inspects_without_keys))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_explicit_values_and_allows_keyless_info() {
        let invalid = KeyInputs::check("missing/dummy.keys", &"z".repeat(32));
        assert!(invalid.missing_keyset && invalid.invalid_title_key);
        assert!(invalid.allows(Some(FileType::Pfs0), false));
        assert!(!invalid.allows(Some(FileType::Nca), false));
        assert!(!invalid.allows(None, false));
        assert!(!invalid.allows(Some(FileType::Pfs0), true));
        assert!(KeyInputs::check("", "").allows(Some(FileType::Nca), false));
        assert!(!KeyInputs::check("", &"aF".repeat(16)).invalid_title_key);
        assert!(KeyInputs::check("", "abc").invalid_title_key);
    }
}
