pub struct InfoRow {
    pub label: String,
    pub value: String,
}

pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub verification: Option<&'static str>,
}

#[derive(Default)]
pub struct Summary {
    pub rows: Vec<InfoRow>,
    pub files: Vec<FileEntry>,
}

impl Summary {
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.files.is_empty()
    }

    /// Whether hactool counted files without listing them, as it does for large archives.
    pub fn files_unlisted(&self) -> bool {
        self.files.is_empty()
            && self.rows.iter().any(|r| {
                let count = match r.value.strip_suffix(" files") {
                    Some(count) => count,
                    None if r.label == "Number of files" => &r.value,
                    None => return false,
                };
                count.parse::<u64>().is_ok_and(|n| n > 0)
            })
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum SizeOrder {
    #[default]
    Listed,
    Largest,
    Smallest,
}

impl SizeOrder {
    pub fn next(self) -> Self {
        match self {
            Self::Listed => Self::Largest,
            Self::Largest => Self::Smallest,
            Self::Smallest => Self::Listed,
        }
    }
}

fn entry(line: &str) -> Option<FileEntry> {
    let line = line.strip_prefix("Files:").unwrap_or(line).trim();
    let (line, verification) = match line.rsplit_once(' ') {
        Some((entry, "(GOOD)")) => (entry, Some("GOOD")),
        Some((entry, "(FAIL)")) => (entry, Some("FAIL")),
        _ => (line, None),
    };
    let (name, offsets) = line.rsplit_once(' ')?;
    let (start, end) = offsets.split_once('-')?;
    let size = u64::from_str_radix(end, 16)
        .ok()?
        .checked_sub(u64::from_str_radix(start, 16).ok()?)?;
    name.contains(":/").then(|| FileEntry {
        path: name.trim_end().into(),
        size,
        verification,
    })
}

pub fn summarize<'a>(lines: impl Iterator<Item = &'a str>) -> Summary {
    let mut summary = Summary::default();
    let mut section = None;
    let mut partition = "";
    for line in lines.map(str::trim) {
        if let Some(file) = entry(line) {
            summary.files.push(file);
            continue;
        }
        let Some((label, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            if label
                .strip_prefix("Section ")
                .is_some_and(|n| n.parse::<u8>().is_ok())
            {
                section = Some(label);
            } else if label.contains(" Partition") {
                partition = label;
            }
            continue;
        }
        let label = match label {
            "Title ID" | "Content Type" | "Cartridge Type" => label,
            "Number of files" if !partition.is_empty() => partition,
            "Number of files" => label,
            "Partition Type" => section.take().unwrap_or(label),
            _ => continue,
        };
        summary.rows.push(InfoRow {
            label: label.into(),
            value: if label == partition {
                format!("{value} files")
            } else {
                value.into()
            },
        });
    }
    // The list's own count says it; the row stays for archives hactool won't list.
    if !summary.files.is_empty() {
        summary.rows.retain(|r| r.label != "Number of files");
    }
    summary
}

/// Indices of `files` matching `query`, in display order. The match is a case-insensitive
/// substring, so `*.nca` and `.nca` both work.
pub fn visible(files: &[FileEntry], query: &str, order: SizeOrder) -> Vec<usize> {
    let query = query.trim().trim_start_matches('*').to_lowercase();
    let mut indices: Vec<usize> = (0..files.len())
        .filter(|&i| query.is_empty() || files[i].path.to_lowercase().contains(&query))
        .collect();
    match order {
        SizeOrder::Listed => {}
        SizeOrder::Largest => indices.sort_by_key(|&i| std::cmp::Reverse(files[i].size)),
        SizeOrder::Smallest => indices.sort_by_key(|&i| files[i].size),
    }
    indices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_sections_and_file_ranges() {
        let summary = summarize(
            [
                "Title ID: 0123",
                "    Section 2:",
                "        Partition Type: RomFS",
                "Files:   secure:/a file.nca       000000000010-000000000030 (GOOD)",
                "         secure:/bad              0020-0010",
            ]
            .into_iter(),
        );
        assert_eq!(summary.rows.len(), 2);
        assert_eq!(summary.rows[1].label, "Section 2");
        assert_eq!(summary.rows[1].value, "RomFS");
        assert_eq!(summary.files.len(), 1);
        assert_eq!(summary.files[0].path, "secure:/a file.nca");
        assert_eq!(summary.files[0].size, 32);
        assert_eq!(summary.files[0].verification, Some("GOOD"));
        assert!(!summary.files_unlisted());

        let listed = summarize(
            [
                "Number of files: 1",
                "Files:   pfs0:/a.nca  000000000000-000000000010",
            ]
            .into_iter(),
        );
        assert!(listed.rows.is_empty());
        assert_eq!(listed.files.len(), 1);

        let large = summarize(["Title ID: 0100000000001000", "Number of files: 242"].into_iter());
        assert!(large.files_unlisted());
        let empty = summarize(["Title ID: 0100000000001000", "Number of files: 0"].into_iter());
        assert!(!empty.files_unlisted());
    }

    #[test]
    fn filters_by_name_or_extension_and_sorts_by_size() {
        let files: Vec<FileEntry> = [("pfs0:/a.nca", 5), ("pfs0:/b.tik", 9), ("pfs0:/C.NCA", 7)]
            .into_iter()
            .map(|(path, size)| FileEntry {
                path: path.into(),
                size,
                verification: None,
            })
            .collect();
        assert_eq!(visible(&files, "*.nca", SizeOrder::Listed), [0, 2]);
        assert_eq!(visible(&files, "B.T", SizeOrder::Listed), [1]);
        assert_eq!(visible(&files, "", SizeOrder::Largest), [1, 2, 0]);
        assert_eq!(visible(&files, "nca", SizeOrder::Smallest), [0, 2]);
        assert!(visible(&files, "xyz", SizeOrder::Listed).is_empty());
    }
}
