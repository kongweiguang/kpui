// @author kongweiguang
#![deny(unsafe_code)]

//! Direct dependency admission rules for the framework and kode repository profiles.

use super::manifest::{DependencyKind, ManifestInfo, is_forbidden_crate_name};
use super::unsafe_scan::WorkspaceProfile;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

type ManifestEntry = (PathBuf, String, ManifestInfo);

/// Applies profile-specific direct dependency rules to every discovered package manifest.
pub(crate) fn audit_direct_dependency_allowlist(
    entries: &[ManifestEntry],
    profile: WorkspaceProfile,
    violations: &mut Vec<String>,
) {
    let local_packages = entries
        .iter()
        .filter_map(|(_, _, manifest)| manifest.package_name.clone())
        .collect::<BTreeSet<_>>();
    let workspace_aliases = workspace_dependency_aliases(entries);
    if profile == WorkspaceProfile::Kode {
        audit_kode_workspace_dependency_declarations(entries, &workspace_aliases, violations);
    }
    for (path, _, manifest) in entries {
        let Some(parent) = manifest.package_name.as_deref() else {
            continue;
        };
        for dependency in &manifest.dependencies {
            let child_name = resolved_dependency_name(dependency, &workspace_aliases);
            let child = child_name.as_str();
            match profile {
                WorkspaceProfile::Kpui => {
                    if dependency.kind != DependencyKind::Workspace
                        && !kpui_direct_dependency_allowed(parent, child, &local_packages)
                    {
                        violations.push(format!(
                            "direct dependency '{parent} -> {child}' is not admitted by the kpui profile in {}",
                            path.display()
                        ));
                    }
                }
                WorkspaceProfile::Kode => {
                    if child == "vte" {
                        if parent != "kode_terminal"
                            || dependency.kind != DependencyKind::Development
                        {
                            violations.push(format!(
                                "direct dependency '{parent} -> vte' is allowed only as a kode_terminal dev-dependency in {}",
                                path.display()
                            ));
                        }
                    } else if child == "serde_json" {
                        if parent != "kode_lsp" || !is_production_dependency(dependency.kind) {
                            violations.push(format!(
                                "serde_json is allowed only as a kode_lsp normal/build dependency in {}",
                                path.display()
                            ));
                        }
                        if dependency
                            .requested_features
                            .iter()
                            .any(|feature| is_serde_derive_feature(feature))
                        {
                            violations.push(format!(
                                "serde_json must not enable derive features in {}",
                                path.display()
                            ));
                        }
                    } else if is_production_dependency(dependency.kind) {
                        if !kode_direct_dependency_allowed(parent, child, &local_packages) {
                            violations.push(format!(
                                "direct dependency '{parent} -> {child}' is not admitted as a normal/build dependency by the kode profile in {}",
                                path.display()
                            ));
                        }
                    } else if dependency.kind == DependencyKind::Development
                        && !kode_dev_dependency_allowed(parent, child, &local_packages)
                    {
                        violations.push(format!(
                            "external dev-dependency '{parent} -> {child}' is not admitted by the kode profile in {}",
                            path.display()
                        ));
                    }
                }
            }
        }
    }
}

/// Rejects direct `serde` workspace declarations and derive feature requests before package inheritance.
fn audit_kode_workspace_dependency_declarations(
    entries: &[ManifestEntry],
    workspace_aliases: &BTreeMap<String, String>,
    violations: &mut Vec<String>,
) {
    for (path, _, manifest) in entries {
        for dependency in &manifest.dependencies {
            if dependency.kind != DependencyKind::Workspace {
                continue;
            }
            let child = resolved_dependency_name(dependency, workspace_aliases);
            if matches!(child.as_str(), "serde" | "serde_derive") {
                violations.push(format!(
                    "workspace dependency '{}' is not admitted by the kode profile in {}",
                    child,
                    path.display()
                ));
            }
            if child == "serde_json"
                && dependency
                    .requested_features
                    .iter()
                    .any(|feature| is_serde_derive_feature(feature))
            {
                violations.push(format!(
                    "serde_json workspace dependency must not enable derive features in {}",
                    path.display()
                ));
            }
        }
    }
}

/// Resolves workspace dependency aliases to their declared package names.
fn workspace_dependency_aliases(entries: &[ManifestEntry]) -> BTreeMap<String, String> {
    entries
        .iter()
        .flat_map(|(_, _, manifest)| manifest.dependencies.iter())
        .filter(|dependency| dependency.kind == DependencyKind::Workspace)
        .map(|dependency| (dependency.alias.clone(), dependency.package_name.clone()))
        .collect()
}

/// Resolves inherited workspace dependencies and normalizes dotted Cargo shorthand keys.
fn resolved_dependency_name(
    dependency: &super::manifest::DependencySpec,
    workspace_aliases: &BTreeMap<String, String>,
) -> String {
    let alias = dependency
        .alias
        .strip_suffix(".workspace")
        .unwrap_or(&dependency.alias);
    workspace_aliases.get(alias).cloned().unwrap_or_else(|| {
        dependency
            .package_name
            .strip_suffix(".workspace")
            .unwrap_or(&dependency.package_name)
            .to_owned()
    })
}

/// Selects manifest edges that can contribute to a production build.
const fn is_production_dependency(kind: DependencyKind) -> bool {
    matches!(kind, DependencyKind::Normal | DependencyKind::Build)
}

/// Allows kpui workspace packages and only the documented direct external package families.
fn kpui_direct_dependency_allowed(
    parent: &str,
    child: &str,
    local_packages: &BTreeSet<String>,
) -> bool {
    if local_packages.contains(child) {
        return true;
    }
    if parent == "kpui_text_portable" {
        return matches!(
            child,
            "harfrust" | "skrifa" | "unicode-bidi" | "unicode-linebreak" | "unicode-segmentation"
        );
    }
    child == "windows-sys"
        && matches!(
            parent,
            "kpui_platform_windows" | "kpui_hal_d3d11" | "kpui_text_windows"
        )
}

/// Matches kode's frozen direct production edge table, including the future LSP package.
fn kode_direct_dependency_allowed(
    parent: &str,
    child: &str,
    local_packages: &BTreeSet<String>,
) -> bool {
    match parent {
        "kode_buffer" => matches!(
            child,
            "windows-sys" | "memchr" | "encoding_rs" | "chardetng" | "regex-automata"
        ),
        "kode_core" => matches!(child, "kpui" | "kode_buffer" | "ignore"),
        "kode_editor" => matches!(
            child,
            "kpui" | "kode_core" | "kode_buffer" | "regex-automata" | "memchr"
        ),
        "kode_terminal" => matches!(child, "kpui" | "windows-sys"),
        "kode_git" => matches!(child, "kpui" | "kode_buffer" | "kode_core"),
        "kode_preview" => matches!(
            child,
            "kpui" | "kode_buffer" | "pulldown-cmark" | "png" | "zune-jpeg"
        ),
        "kode_lsp" => matches!(child, "kode_buffer" | "kode_core" | "serde_json"),
        "kode" => child == "kpui" || (child.starts_with("kode_") && local_packages.contains(child)),
        _ => false,
    }
}

/// Allows kode workspace test helpers and the two existing kpui test-harness consumers.
fn kode_dev_dependency_allowed(
    parent: &str,
    child: &str,
    local_packages: &BTreeSet<String>,
) -> bool {
    local_packages.contains(child)
        || (child == "kpui_test" && matches!(parent, "kode" | "kode_editor"))
}

/// Identifies direct feature requests that could activate serde's derive procedural macro.
fn is_serde_derive_feature(feature: &str) -> bool {
    feature == "derive"
        || feature == "serde_derive"
        || feature == "dep:serde_derive"
        || feature.ends_with("/derive")
}

/// Adds kode-specific names while reserving `serde_json`, `vte`, and `smallvec` for narrow checks.
pub(super) fn is_forbidden_kode_lock_package(name: &str) -> bool {
    if matches!(name, "serde_json" | "smallvec" | "vte") {
        return false;
    }
    is_forbidden_crate_name(name) || matches!(name, "limn-hl" | "fancy-regex" | "regex")
}

/// Returns the exact reviewed registry release for each admitted kode external dependency.
pub(super) fn kode_candidate_version(name: &str) -> Option<&'static str> {
    match name {
        "memchr" => Some("2.8.4"),
        "encoding_rs" => Some("0.8.44"),
        "chardetng" => Some("0.1.17"),
        "regex-automata" => Some("0.4.19"),
        "ignore" => Some("0.4.35"),
        "serde_json" => Some("1.0.154"),
        "png" => Some("0.18.1"),
        "zune-jpeg" => Some("0.5.15"),
        "pulldown-cmark" => Some("0.13.4"),
        "windows-sys" => Some("0.61.2"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::manifest::parse_manifest_text;

    /// Accepts frozen kode edges and the restricted `kode_lsp` `serde_json` feature set.
    #[test]
    fn kode_allowlist_accepts_valid_direct_edges() {
        let entries = [
            fixture("kode_buffer", "memchr = \"=2.8.4\""),
            fixture(
                "kode_lsp",
                "serde_json = { version = \"=1.0.154\", default-features = false, features = [\"std\"] }",
            ),
            fixture(
                "kode_preview",
                "png = \"=0.18.1\"\nzune-jpeg = \"=0.5.15\"\npulldown-cmark = \"=0.13.4\"",
            ),
            fixture(
                "kode",
                "kode_buffer.workspace = true\nkpui.workspace = true\n[dev-dependencies]\nkpui_test.workspace = true",
            ),
            fixture("kode_terminal", "[dev-dependencies]\nvte = \"=0.15.0\""),
        ];
        let mut violations = Vec::new();
        audit_direct_dependency_allowlist(&entries, WorkspaceProfile::Kode, &mut violations);
        assert!(violations.is_empty(), "{}", violations.join("\n"));
    }

    /// Rejects direct edges forbidden by the owner table, including KUI-only package boundaries.
    #[test]
    fn kode_allowlist_rejects_unapproved_direct_edges() {
        let entries = [
            fixture("kode_buffer", "log = \"=0.4.29\""),
            fixture("kpui_kernel", "ignore = \"=0.4.24\""),
            fixture("kode_lsp", "serde_derive = \"=1.0.228\""),
            fixture("kode_lsp", "serde = \"=1.0.230\""),
            fixture("kode_core", "vte = \"=0.15.0\""),
            fixture("kode_editor", "limn-hl = \"=0.1.0\""),
            fixture("kode_editor", "fancy-regex = \"=0.14.0\""),
            fixture(
                "kode_core",
                "serde_json = { version = \"=1.0.154\", default-features = false, features = [\"std\"] }",
            ),
            fixture(
                "kode_lsp",
                "serde_json = { version = \"=1.0.154\", default-features = false, features = [\"derive\"] }",
            ),
        ];
        let mut violations = Vec::new();
        audit_direct_dependency_allowlist(&entries, WorkspaceProfile::Kode, &mut violations);
        assert_eq!(violations.len(), entries.len());
    }

    /// Rejects derive feature spellings in the root workspace dependency table.
    #[test]
    fn kode_workspace_serde_json_rejects_all_derive_feature_forms() {
        for feature in ["derive", "serde_derive", "dep:serde_derive", "serde/derive"] {
            let root = format!(
                r#"[workspace.dependencies]
serde_json = {{ version = "=1.0.154", default-features = false, features = ["{feature}"] }}
"#
            );
            let entries = [workspace_fixture(&root)];
            let mut violations = Vec::new();
            audit_direct_dependency_allowlist(&entries, WorkspaceProfile::Kode, &mut violations);
            assert!(
                violations.iter().any(|error| error.contains("derive")),
                "feature {feature} was accepted"
            );
        }
    }

    /// Rejects direct `serde` packages and workspace declarations without package inheritance.
    #[test]
    fn kode_rejects_direct_serde_and_serde_derive_edges() {
        let entries = [
            fixture("kode_lsp", r#"serde = "=1.0.230""#),
            fixture("kode_lsp", r#"serde_derive = "=1.0.230""#),
            fixture("kode_core", r#"serde = "=1.0.230""#),
            workspace_fixture(
                r#"[workspace.dependencies]
serde = "=1.0.230"
serde_derive = "=1.0.230"
"#,
            ),
        ];
        let mut violations = Vec::new();
        audit_direct_dependency_allowlist(&entries, WorkspaceProfile::Kode, &mut violations);
        assert!(violations.len() >= 5, "{}", violations.join("\n"));
    }

    /// Keeps `serde`, `serde_json`, `serde_derive`, and `log` rejected under the strict framework profile.
    #[test]
    fn kpui_profile_rejects_serde_json_serde_derive_serde_and_log() {
        let entries = [fixture(
            "kpui_kernel",
            r#"serde = "1"
serde_json = "1"
serde_derive = "1"
log = "0.4""#,
        )];
        let mut violations = Vec::new();
        audit_direct_dependency_allowlist(&entries, WorkspaceProfile::Kpui, &mut violations);
        for name in ["serde", "serde_json", "serde_derive", "log"] {
            assert!(
                violations.iter().any(|error| error.contains(name)),
                "{name} was accepted"
            );
        }
    }

    /// Keeps the framework profile closed to dependencies admitted only for kode packages.
    #[test]
    fn kpui_profile_rejects_kode_only_direct_dependencies() {
        let entries = [
            fixture(
                "kpui_kernel",
                "serde_json = \"=1.0.154\"\nmemchr = \"=2.8.4\"\nignore = \"=0.4.35\"",
            ),
            fixture("kpui_style", "[dev-dependencies]\nmemchr = \"=2.8.4\""),
        ];
        let mut violations = Vec::new();
        audit_direct_dependency_allowlist(&entries, WorkspaceProfile::Kpui, &mut violations);
        assert_eq!(violations.len(), 4);
        assert!(violations.iter().any(|error| error.contains("serde_json")));
        assert!(violations.iter().any(|error| error.contains("memchr")));
        assert!(violations.iter().any(|error| error.contains("ignore")));
    }

    /// Builds a root manifest fixture with shared workspace dependency declarations.
    fn workspace_fixture(text: &str) -> ManifestEntry {
        (
            PathBuf::from("Cargo.toml"),
            text.to_owned(),
            parse_manifest_text(text),
        )
    }

    /// Builds one package manifest fixture with production dependency declarations.
    fn fixture(package: &str, dependencies: &str) -> ManifestEntry {
        let text = format!("[package]\nname = \"{package}\"\n[dependencies]\n{dependencies}\n");
        (
            PathBuf::from(format!("{package}/Cargo.toml")),
            text.clone(),
            parse_manifest_text(&text),
        )
    }
}
