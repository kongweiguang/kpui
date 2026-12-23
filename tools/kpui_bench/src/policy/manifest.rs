// @author kongweiguang
#![deny(unsafe_code)]

//! Small dependency-free Cargo manifest reader and direct policy checks.

use super::unsafe_scan::WorkspaceProfile;
use std::path::PathBuf;

/// Carries the selected profile and manifest role through the shared direct-dependency audit.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ManifestAuditContext {
    pub(crate) family: bool,
    pub(crate) profile: WorkspaceProfile,
}

impl From<bool> for ManifestAuditContext {
    /// Keeps legacy four-argument policy tests on the strict kpui profile.
    fn from(family: bool) -> Self {
        Self {
            family,
            profile: WorkspaceProfile::Kpui,
        }
    }
}

/// Manifest facts needed to model feature-activated workspace dependency edges.
#[derive(Clone, Debug, Default)]
pub(crate) struct ManifestInfo {
    pub(crate) package_name: Option<String>,
    pub(crate) dependencies: Vec<DependencySpec>,
    pub(crate) features: std::collections::BTreeMap<String, Vec<String>>,
    pub(crate) declares_features: bool,
    pub(crate) rust_version_workspace: bool,
}

/// One dependency declaration, including optional and default-feature behavior.
#[derive(Clone, Debug)]
pub(crate) struct DependencySpec {
    pub(crate) alias: String,
    pub(crate) package_name: String,
    pub(crate) optional: bool,
    pub(crate) default_features: bool,
    pub(crate) requested_features: Vec<String>,
    pub(crate) kind: DependencyKind,
}

/// Cargo dependency section class used to exclude dev-only edges from runtime feature reachability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DependencyKind {
    Normal,
    Build,
    Development,
    Workspace,
}

/// Parses package, dependency, and feature sections without external TOML dependencies.
pub(crate) fn parse_manifest_text(text: &str) -> ManifestInfo {
    let mut parsed = ManifestInfo::default();
    let mut section = String::new();
    let mut table_dependency: Option<DependencyTable> = None;
    for raw in text.lines() {
        let line = strip_toml_comment(raw);
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            if let Some(table) = table_dependency.take() {
                parsed.dependencies.push(table.finish());
            }
            section = line.trim_matches(['[', ']']).trim().to_owned();
            if section == "features" || section.starts_with("features.") {
                parsed.declares_features = true;
            }
            table_dependency = dependency_table_section(&section)
                .map(|(kind, alias)| DependencyTable::new(alias.to_owned(), kind));
            continue;
        }
        let Some((raw_key, rhs)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim().trim_matches('"').to_owned();
        let rhs = rhs.trim();
        if section == "package" && key == "name" {
            parsed.package_name = quoted_value(rhs).map(str::to_owned);
        } else if section == "package" && key == "rust-version.workspace" {
            parsed.rust_version_workspace = rhs == "true";
        } else if section == "features" {
            parsed.features.insert(key, quoted_values(rhs));
        } else if let Some(table) = table_dependency.as_mut() {
            table.apply(&key, rhs);
        } else if let Some(kind) = dependency_kind(&section) {
            parsed.dependencies.push(parse_dependency(key, rhs, kind));
        }
    }
    if let Some(table) = table_dependency {
        parsed.dependencies.push(table.finish());
    }
    parsed
}

/// Fields collected from a multi-line dependency sub-table.
#[derive(Debug)]
struct DependencyTable {
    alias: String,
    package_name: Option<String>,
    optional: bool,
    default_features: bool,
    requested_features: Vec<String>,
    kind: DependencyKind,
}

impl DependencyTable {
    /// Creates a dependency table with Cargo's default feature behavior.
    fn new(alias: String, kind: DependencyKind) -> Self {
        Self {
            alias,
            package_name: None,
            optional: false,
            default_features: true,
            requested_features: Vec::new(),
            kind,
        }
    }

    /// Applies one parsed field from the dependency sub-table.
    fn apply(&mut self, key: &str, rhs: &str) {
        match key {
            "package" => self.package_name = quoted_value(rhs).map(str::to_owned),
            "optional" => self.optional = rhs.trim() == "true",
            "default-features" => self.default_features = rhs.trim() != "false",
            "features" => self.requested_features = quoted_values(rhs),
            _ => {}
        }
    }

    /// Converts a complete table into the common dependency representation.
    fn finish(self) -> DependencySpec {
        DependencySpec {
            package_name: self.package_name.unwrap_or_else(|| self.alias.clone()),
            alias: self.alias,
            optional: self.optional,
            default_features: self.default_features,
            requested_features: self.requested_features,
            kind: self.kind,
        }
    }
}

/// Finds dependency sub-table aliases, including target-specific headers.
fn dependency_table_section(section: &str) -> Option<(DependencyKind, &str)> {
    for (marker, kind) in [
        ("workspace.dependencies.", DependencyKind::Workspace),
        ("dependencies.", DependencyKind::Normal),
        ("dev-dependencies.", DependencyKind::Development),
        ("build-dependencies.", DependencyKind::Build),
    ] {
        if let Some(index) = section.rfind(marker) {
            let suffix = section[index + marker.len()..].trim_matches('"');
            if !suffix.is_empty() {
                return Some((kind, suffix.split('.').next().unwrap_or(suffix)));
            }
        }
    }
    None
}

/// Applies direct dependency, family-feature, MSRV, and workspace-lint policy to one manifest.
pub(crate) fn audit_manifest_text(
    path: &str,
    text: &str,
    context: impl Into<ManifestAuditContext>,
    violations: &mut Vec<String>,
) {
    let context = context.into();
    let parsed = parse_manifest_text(text);
    if context.family && parsed.declares_features {
        violations.push(format!("family crate must NOT define [features]: {path}"));
    }
    for dependency in &parsed.dependencies {
        let deferred = context.profile == WorkspaceProfile::Kode
            && is_kode_allowlist_dependency(&dependency.alias, &dependency.package_name);
        if !deferred && is_forbidden_crate_name(&dependency.alias) {
            violations.push(format!(
                "forbidden dependency '{}' in {}",
                dependency.alias, path
            ));
        }
        if !deferred
            && dependency.package_name != dependency.alias
            && is_forbidden_crate_name(&dependency.package_name)
        {
            violations.push(format!(
                "forbidden renamed dependency package = '{}' (alias '{}') in {path}",
                dependency.package_name, dependency.alias
            ));
        }
    }
    if parsed.package_name.is_some() {
        if !parsed.rust_version_workspace {
            violations.push(format!("missing `rust-version.workspace = true` in {path}"));
        }
        if !has_workspace_lints(text) {
            violations.push(format!("missing `[lints] workspace = true` in {path}"));
        }
    }
}

/// Defers kode's two reviewed `serde_json` and `vte` edges to edge-aware dependency admission.
fn is_kode_allowlist_dependency(alias: &str, package_name: &str) -> bool {
    [alias, package_name].iter().any(|name| {
        let name = name.trim().trim_matches('"');
        let name = name.strip_suffix(".workspace").unwrap_or(name);
        matches!(name.replace('-', "_").as_str(), "serde_json" | "vte")
    })
}

/// Requires the facade `diagnostics` feature to enable the diagnostics crate's full linter.
pub(crate) fn audit_kpui_diagnostics_feature(
    manifests: &[(PathBuf, String, ManifestInfo)],
    violations: &mut Vec<String>,
) {
    let facade = manifests
        .iter()
        .find(|(_, _, manifest)| manifest.package_name.as_deref() == Some("kpui"));
    let Some((path, _, manifest)) = facade else {
        violations.push("workspace manifest scan did not find package `kpui` for diagnostics feature validation".to_owned());
        return;
    };
    if !manifest.features.get("diagnostics").is_some_and(|values| {
        values
            .iter()
            .any(|value| value == "kpui_diagnostics/full-linter")
    }) {
        violations.push(format!(
            "kpui diagnostics feature must forward `kpui_diagnostics/full-linter`: {}",
            path.display()
        ));
    }
}

/// Returns whether a normalized or hyphenated crate name belongs to the unconditional blacklist.
pub(crate) fn is_forbidden_crate_name(raw_name: &str) -> bool {
    const EXACT: [&str; 23] = [
        "wgpu",
        "naga",
        "winit",
        "tokio",
        "futures",
        "serde",
        "serde_json",
        "serde_derive",
        "anyhow",
        "thiserror",
        "tracing",
        "log",
        "taffy",
        "stylo",
        "parking_lot",
        "once_cell",
        "smallvec",
        "arc_swap",
        "accesskit",
        "cosmic_text",
        "font_kit",
        "ash",
        "glutin",
    ];
    const MORE: [&str; 1] = ["softbuffer"];
    let name = raw_name.trim().trim_matches('"').replace('-', "_");
    EXACT.contains(&name.as_str()) || MORE.contains(&name.as_str()) || name.starts_with("icu_")
}

/// Derives dependency aliases, package renames, and feature flags from one Cargo value.
fn parse_dependency(alias: String, rhs: &str, kind: DependencyKind) -> DependencySpec {
    let package_name = inline_string(rhs, "package").unwrap_or_else(|| alias.clone());
    let optional = inline_bool(rhs, "optional").unwrap_or(false);
    let default_features = inline_bool(rhs, "default-features").unwrap_or(true);
    let requested_features = inline_string_array(rhs, "features").unwrap_or_default();
    DependencySpec {
        alias,
        package_name,
        optional,
        default_features,
        requested_features,
        kind,
    }
}

/// Removes a TOML comment marker only when it occurs outside a quoted string.
fn strip_toml_comment(line: &str) -> &str {
    let mut quoted = false;
    let bytes = line.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'"' && (index == 0 || bytes[index - 1] != b'\\') {
            quoted = !quoted;
        } else if *byte == b'#' && !quoted {
            return line[..index].trim();
        }
    }
    line.trim()
}

/// Maps Cargo section names to dependency kinds, including target-specific dependency sections.
fn dependency_kind(section: &str) -> Option<DependencyKind> {
    if section == "workspace.dependencies" {
        Some(DependencyKind::Workspace)
    } else if section == "dependencies" || section.ends_with(".dependencies") {
        Some(DependencyKind::Normal)
    } else if section == "build-dependencies" || section.ends_with(".build-dependencies") {
        Some(DependencyKind::Build)
    } else if section == "dev-dependencies" || section.ends_with(".dev-dependencies") {
        Some(DependencyKind::Development)
    } else {
        None
    }
}

/// Reads a top-level quoted TOML string from an inline value.
fn quoted_value(value: &str) -> Option<&str> {
    let value = value.trim();
    let start = value.find('"')? + 1;
    let rest = &value[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// Extracts all simple quoted string values from an array expression.
fn quoted_values(value: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut rest = value;
    while let Some(start) = rest.find('"') {
        rest = &rest[start + 1..];
        let Some(end) = rest.find('"') else { break };
        result.push(rest[..end].to_owned());
        rest = &rest[end + 1..];
    }
    result
}

/// Reads a quoted string field from an inline dependency table.
fn inline_string(rhs: &str, key: &str) -> Option<String> {
    let after = inline_field(rhs, key)?;
    quoted_value(after).map(str::to_owned)
}

/// Reads a boolean field from an inline dependency table.
fn inline_bool(rhs: &str, key: &str) -> Option<bool> {
    let after = inline_field(rhs, key)?;
    let value = after.trim_start().strip_prefix('=')?.trim_start();
    if value.starts_with("true") {
        Some(true)
    } else if value.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

/// Reads string members from an inline dependency table's `features` array.
fn inline_string_array(rhs: &str, key: &str) -> Option<Vec<String>> {
    let after = inline_field(rhs, key)?;
    let start = after.find('[')?;
    let end = after[start + 1..].find(']')? + start + 1;
    Some(quoted_values(&after[start + 1..end]))
}

/// Locates an inline table field at a comma or brace boundary to avoid matching value substrings.
fn inline_field<'a>(rhs: &'a str, key: &str) -> Option<&'a str> {
    let target = format!("{key} =");
    rhs.match_indices(&target).find_map(|(index, _)| {
        let before = rhs[..index].trim_end();
        (before.ends_with('{') || before.ends_with(',')).then_some(&rhs[index + key.len()..])
    })
}

/// Checks for an exact workspace lint inheritance declaration in its section.
fn has_workspace_lints(text: &str) -> bool {
    let mut in_lints = false;
    for raw in text.lines() {
        let line = strip_toml_comment(raw);
        if line.starts_with('[') && line.ends_with(']') {
            in_lints = line.trim_matches(['[', ']']).trim() == "lints";
        } else if in_lints
            && line
                .split_once('=')
                .is_some_and(|(key, value)| key.trim() == "workspace" && value.trim() == "true")
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Defers kode's reviewed `serde_json` and `vte` edges to profile-aware allowlist checks.
    #[test]
    fn kode_manifest_defers_serde_json_and_vte_to_dependency_allowlist() {
        let text = r#"[package]
name = "kode_lsp"
rust-version.workspace = true
[lints]
workspace = true
[dependencies]
serde_json.workspace = true
vte = "=0.15.0"
"#;
        let mut violations = Vec::new();
        audit_manifest_text(
            "crates/kode_lsp/Cargo.toml",
            text,
            ManifestAuditContext {
                family: false,
                profile: WorkspaceProfile::Kode,
            },
            &mut violations,
        );
        assert!(violations.is_empty(), "{}", violations.join("\n"));

        let kpui_text = text.replace("serde_json.workspace = true", r#"serde_json = "=1.0.154""#);
        let mut kpui_violations = Vec::new();
        audit_manifest_text(
            "crates/kode_lsp/Cargo.toml",
            &kpui_text,
            ManifestAuditContext {
                family: false,
                profile: WorkspaceProfile::Kpui,
            },
            &mut kpui_violations,
        );
        assert!(
            kpui_violations
                .iter()
                .any(|error| error.contains("serde_json"))
        );
    }

    /// Confirms renamed packages and direct smallvec aliases are caught even when the key looks safe.
    #[test]
    fn direct_blacklist_checks_alias_and_real_package() {
        let text = "# @author kongweiguang\n[package]\nname = \"fixture\"\nrust-version.workspace = true\n[lints]\nworkspace = true\n[dependencies]\njson_alias = { package = \"serde_json\", version = \"1\" }\nsmallvec = \"1\"\n";
        let mut errors = Vec::new();
        audit_manifest_text("Cargo.toml", text, false, &mut errors);
        assert!(errors.iter().any(|error| error.contains("serde_json")));
        assert!(errors.iter().any(|error| error.contains("smallvec")));
    }

    /// Confirms renamed package values in multi-line dependency tables cannot evade scanning.
    #[test]
    fn dependency_subtables_preserve_alias_and_package_names() {
        let text = "[dependencies.bad_alias]\nversion = \"1\"\npackage = \"serde_json\"\noptional = true\n";
        let parsed = parse_manifest_text(text);
        assert_eq!(parsed.dependencies.len(), 1);
        assert_eq!(parsed.dependencies[0].alias, "bad_alias");
        assert_eq!(parsed.dependencies[0].package_name, "serde_json");
        assert!(parsed.dependencies[0].optional);
        let mut errors = Vec::new();
        audit_manifest_text("Cargo.toml", text, false, &mut errors);
        assert!(errors.iter().any(|error| error.contains("serde_json")));
    }

    /// Confirms the diagnostics forwarding declaration is read from an exact feature entry.
    #[test]
    fn diagnostics_feature_requires_full_linter_forwarding() {
        let parsed = parse_manifest_text(
            "[package]\nname = \"kpui\"\n[features]\ndiagnostics = [\"kpui_diagnostics/full-linter\"]\n",
        );
        assert!(
            parsed.features["diagnostics"].contains(&"kpui_diagnostics/full-linter".to_owned())
        );
    }
}
