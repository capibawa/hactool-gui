pub struct InfoRow {
    pub label: String,
    pub value: String,
}

fn entry(line: &str) -> Option<InfoRow> {
    let line = line.strip_prefix("Files:").unwrap_or(line).trim();
    let (line, verification) = match line.rsplit_once(' ') {
        Some((entry, result @ ("(GOOD)" | "(FAIL)"))) => (entry, Some(result)),
        _ => (line, None),
    };
    let (name, offsets) = line.rsplit_once(' ')?;
    let (start, end) = offsets.split_once('-')?;
    let size = u64::from_str_radix(end, 16)
        .ok()?
        .checked_sub(u64::from_str_radix(start, 16).ok()?)?;
    name.contains(":/").then(|| InfoRow {
        label: name.trim_end().into(),
        value: match verification {
            Some(result) => format!("{size} bytes {result}"),
            None => format!("{size} bytes"),
        },
    })
}

pub fn summarize<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<InfoRow> {
    let mut rows = Vec::new();
    let mut section = None;
    let mut partition = "";
    for line in lines.map(str::trim) {
        if let Some(row) = entry(line) {
            rows.push(row);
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
        rows.push(InfoRow {
            label: label.into(),
            value: if label == partition {
                format!("{value} files")
            } else {
                value.into()
            },
        });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_sections_and_file_ranges() {
        let rows = summarize(
            [
                "Title ID: 0123",
                "    Section 2:",
                "        Partition Type: RomFS",
                "Files:   secure:/a file.nca       000000000010-000000000030 (GOOD)",
                "         secure:/bad              0020-0010",
            ]
            .into_iter(),
        );
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].label, "Section 2");
        assert_eq!(rows[1].value, "RomFS");
        assert_eq!(rows[2].label, "secure:/a file.nca");
        assert_eq!(rows[2].value, "32 bytes (GOOD)");
    }
}
