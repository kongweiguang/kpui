// @author kongweiguang
#![deny(unsafe_code)]

//! Agent Skill bundle validation for `skills/kpui/SKILL.md`, `references/*.md`, and rustdoc snippets.

use crate::markdown_gate::{fences, rustdoc};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Required frontmatter keys in `SKILL.md` for Agent Skills discovery.
pub(crate) const REQUIRED_FRONTMATTER_KEYS: [&str; 2] = ["name", "description"];

/// Validates the Agent Skill bundle next to `docs_dir`, returning `(files_verified, rustdoc_compiled)`.
pub(crate) fn verify_skill_bundle(
    docs_dir: &Path,
    violations: &mut Vec<String>,
) -> (usize, usize) {
    let skill_dir = resolve_skill_dir(docs_dir);
    let skill_md = skill_dir.join("SKILL.md");
    let text = match fs::read_to_string(&skill_md) {
        Ok(content) => content,
        Err(error) => {
            violations.push(format!(
                "missing or unreadable Agent Skill {}: {error}",
                skill_md.display()
            ));
            return (0, 0);
        }
    };

    audit_skill_frontmatter(&skill_md, &text, violations);
    verify_reference_links(&skill_dir, &skill_md, &text, violations);

    let mut files = vec![skill_md];
    let refs_dir = skill_dir.join("references");
    if refs_dir.is_dir() {
        let mut ref_files = collect_markdown_children(&refs_dir, violations);
        ref_files.sort();
        files.extend(ref_files);
    }

    let mut compiled = 0;
    for path in &files {
        match fs::read_to_string(path) {
            Ok(content) => {
                let label = path.display().to_string();
                if fences::audit_markdown_content(&label, &content, violations)
                    && let Err(error) = rustdoc::run_rustdoc_compile_test(path)
                {
                    violations.push(error);
                } else if fences::contains_checked_rust_fence(&content) {
                    compiled += 1;
                }
            }
            Err(error) => violations.push(format!("failed reading {}: {error}", path.display())),
        }
    }
    (files.len(), compiled)
}

/// Resolves `skills/kpui` either beside `docs/` (repo layout) or inside `docs/` (isolated fixtures).
fn resolve_skill_dir(docs_dir: &Path) -> PathBuf {
    if let Some(parent) = docs_dir.parent() {
        let sibling = parent.join("skills").join("kpui");
        if sibling.is_dir() {
            return sibling;
        }
    }
    docs_dir.join("skills").join("kpui")
}

/// Parses the opening YAML frontmatter block and rejects missing, duplicate, empty, or wrong values.
pub(crate) fn audit_skill_frontmatter(path: &Path, text: &str, violations: &mut Vec<String>) {
    let label = path.display().to_string();
    let Some(block) = extract_frontmatter(text) else {
        violations.push(format!(
            "Agent Skill missing valid YAML frontmatter block in {label}"
        ));
        return;
    };

    let mut values = BTreeMap::<&str, Vec<String>>::new();
    let lines: Vec<&str> = block.lines().collect();
    let mut index = 0;
    while index < lines.len() {
        let raw = lines[index];
        if raw.starts_with(' ') || raw.starts_with('\t') || raw.trim().is_empty() {
            index += 1;
            continue;
        }
        let Some((raw_key, raw_value)) = raw.split_once(':') else {
            index += 1;
            continue;
        };
        let key = raw_key.trim();
        let trimmed = raw_value.trim();
        let value = if matches!(trimmed, ">" | ">-" | "|" | "|-") {
            let (folded, next_index) = read_indented_block(&lines, index + 1);
            index = next_index;
            folded
        } else {
            index += 1;
            trimmed.to_owned()
        };
        if REQUIRED_FRONTMATTER_KEYS.contains(&key) {
            values.entry(key).or_default().push(value);
        }
    }

    for key in REQUIRED_FRONTMATTER_KEYS {
        match values.get(key) {
            None => violations.push(format!(
                "Agent Skill missing required frontmatter field '{key}' in {label}"
            )),
            Some(entries) if entries.len() > 1 => violations.push(format!(
                "Agent Skill duplicate frontmatter field '{key}' in {label}"
            )),
            Some(entries) if entries[0].trim().is_empty() => violations.push(format!(
                "Agent Skill frontmatter field '{key}' is empty in {label}"
            )),
            Some(_) => {}
        }
    }

    if let Some(names) = values.get("name")
        && names.len() == 1
        && names[0].trim() != "kpui"
    {
        violations.push(format!(
            "Agent Skill frontmatter name must be 'kpui' in {label}"
        ));
    }
}

/// Extracts the YAML body between the opening `---` on line 1 and its closing `---` delimiter.
fn extract_frontmatter(text: &str) -> Option<&str> {
    let rest = text
        .strip_prefix("---\r\n")
        .or_else(|| text.strip_prefix("---\n"))?;
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == "---" {
            return Some(&rest[..offset]);
        }
        offset += line.len();
    }
    None
}

/// Collects an indented YAML scalar block and returns the joined value plus the next line index.
fn read_indented_block(lines: &[&str], start: usize) -> (String, usize) {
    let mut parts = Vec::new();
    let mut index = start;
    while index < lines.len() {
        let line = lines[index];
        if line.starts_with(' ') || line.starts_with('\t') {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed);
            }
            index += 1;
        } else {
            break;
        }
    }
    (parts.join(" "), index)
}

/// Verifies every relative `references/...` Markdown link in `SKILL.md` points to a non-empty file.
pub(crate) fn verify_reference_links(
    skill_dir: &Path,
    skill_md: &Path,
    text: &str,
    violations: &mut Vec<String>,
) {
    let mut rest = text;
    while let Some(open) = rest.find("](references/") {
        let after = &rest[open + 2..];
        let Some(close) = after.find(')') else {
            break;
        };
        let target = after[..close].split('#').next().unwrap_or("");
        let resolved = skill_dir.join(target);
        match fs::metadata(&resolved) {
            Ok(meta) if meta.is_file() && meta.len() > 0 => {}
            _ => violations.push(format!(
                "broken or empty Agent Skill reference '{target}' linked from {}",
                skill_md.display()
            )),
        }
        rest = &after[close + 1..];
    }
}

/// Lists direct `.md` files inside a reference directory without recursing into unrelated folders.
fn collect_markdown_children(dir: &Path, violations: &mut Vec<String>) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            violations.push(format!(
                "cannot read Agent Skill references dir {}: {error}",
                dir.display()
            ));
            return files;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        {
            files.push(path);
        }
    }
    files
}
