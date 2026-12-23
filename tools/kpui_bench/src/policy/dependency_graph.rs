// @author kongweiguang
#![deny(unsafe_code)]

//! Cargo.lock blacklist checks with feature-aware workspace reachability for the smallvec exception.

use super::dependency_allowlist::{is_forbidden_kode_lock_package, kode_candidate_version};
use super::manifest::{DependencyKind, ManifestInfo, is_forbidden_crate_name};
use super::unsafe_scan::WorkspaceProfile;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

type ManifestEntry = (PathBuf, String, ManifestInfo);

/// Audits every locked blacklisted crate and validates the sole harfrust smallvec exception.
pub(crate) fn audit_dependency_graph(
    root: &Path,
    entries: &[ManifestEntry],
    profile: WorkspaceProfile,
    violations: &mut Vec<String>,
) {
    let lock_path = root.join("Cargo.lock");
    let lock_text = match fs::read_to_string(&lock_path) {
        Ok(text) => text,
        Err(error) => {
            violations.push(format!(
                "required Cargo.lock is missing or unreadable at {}: {error}",
                lock_path.display()
            ));
            return;
        }
    };
    let lock = parse_lockfile(&lock_text);
    let workspace = WorkspaceGraph::new(entries, lock.clone());
    super::dependency_allowlist::audit_direct_dependency_allowlist(entries, profile, violations);
    for package in &lock.packages {
        let kode_log_is_audited = profile == WorkspaceProfile::Kode
            && package.name == "log"
            && kode_log_is_only_below_ignore(&lock, entries);
        let profile_forbids = match profile {
            WorkspaceProfile::Kpui => is_forbidden_crate_name(&package.name),
            WorkspaceProfile::Kode => is_forbidden_kode_lock_package(&package.name),
        };
        if profile_forbids && !kode_log_is_audited && package.name != "smallvec" {
            violations.push(format!(
                "forbidden transitive package '{}' resolved in {}",
                package.name,
                lock_path.display()
            ));
        }
    }
    if profile == WorkspaceProfile::Kode {
        audit_kode_lock_policy(entries, &lock, &workspace, violations, &lock_path);
    }
    let smallvec_present = lock
        .packages
        .iter()
        .any(|package| package.name == "smallvec");
    if smallvec_present {
        match profile {
            WorkspaceProfile::Kpui => {
                audit_smallvec_exception(&lock, &workspace, violations, &lock_path);
            }
            WorkspaceProfile::Kode => {
                audit_kode_smallvec_exception(&lock, violations, &lock_path);
            }
        };
    }
}

/// Allows the inherited kpui portable-text exception in kode's lockfile with a constrained parent chain.
fn audit_kode_smallvec_exception(lock: &LockGraph, violations: &mut Vec<String>, lock_path: &Path) {
    let portable_uses_harfrust = lock
        .dependencies
        .get("kpui_text_portable")
        .is_some_and(|dependencies| dependencies.contains("harfrust"));
    let harfrust_uses_smallvec = lock
        .dependencies
        .get("harfrust")
        .is_some_and(|dependencies| dependencies.contains("smallvec"));
    if !portable_uses_harfrust
        || !harfrust_uses_smallvec
        || !smallvec_has_only_harfrust_parent(lock)
    {
        violations.push(format!(
            "forbidden transitive package 'smallvec' resolved outside the inherited kpui_text_portable -> harfrust path in {}",
            lock_path.display()
        ));
    }
}

/// Allows locked `smallvec` only below `harfrust` in `kpui_text_portable` and outside `kpui` defaults.
fn audit_smallvec_exception(
    lock: &LockGraph,
    workspace: &WorkspaceGraph<'_>,
    violations: &mut Vec<String>,
    lock_path: &Path,
) {
    let portable = workspace.external_reachable("kpui_text_portable", true, &[]);
    let default = workspace.external_reachable("kpui", true, &[]);
    let harfrust_has_smallvec = lock
        .dependencies
        .get("harfrust")
        .is_some_and(|deps| deps.contains("smallvec"));
    if !portable.contains("harfrust")
        || !harfrust_has_smallvec
        || !smallvec_has_only_harfrust_parent(lock)
    {
        violations.push(format!("forbidden transitive package 'smallvec' resolved outside the audited harfrust dependency of kpui_text_portable in {}", lock_path.display()));
    }
    if default.contains("smallvec") {
        violations.push(format!(
            "forbidden package 'smallvec' is reachable from kpui default features in {}",
            lock_path.display()
        ));
    }
}

/// Applies kode-only lockfile rules for exceptions, production reachability, and pinned candidates.
fn audit_kode_lock_policy(
    entries: &[ManifestEntry],
    lock: &LockGraph,
    workspace: &WorkspaceGraph<'_>,
    violations: &mut Vec<String>,
    lock_path: &Path,
) {
    if lock
        .packages
        .iter()
        .any(|package| package.name == "serde_json")
    {
        let parents = lock_parents(lock, "serde_json");
        let direct_lsp_edge =
            has_direct_edge(entries, "kode_lsp", "serde_json", DependencyKind::Normal)
                || has_direct_edge(entries, "kode_lsp", "serde_json", DependencyKind::Build);
        if parents != BTreeSet::from(["kode_lsp".to_owned()]) || !direct_lsp_edge {
            violations.push(format!(
                "locked serde_json must have kode_lsp as its only direct production parent in {}",
                lock_path.display()
            ));
        }
    }
    if lock.packages.iter().any(|package| package.name == "vte") {
        let parents = lock_parents(lock, "vte");
        if parents != BTreeSet::from(["kode_terminal".to_owned()])
            || !has_direct_edge(entries, "kode_terminal", "vte", DependencyKind::Development)
        {
            violations.push(format!(
                "locked vte is allowed only as kode_terminal's direct dev-dependency in {}",
                lock_path.display()
            ));
        }
        let production_reaches_vte = workspace.manifests.keys().any(|package| {
            (package == "kode" || package.starts_with("kode_"))
                && workspace
                    .external_reachable(package, true, &[])
                    .contains("vte")
        });
        if production_reaches_vte {
            violations.push(format!(
                "forbidden production dependency 'vte' is reachable in {}",
                lock_path.display()
            ));
        }
    }
    for package in &lock.packages {
        if let Some(expected) = kode_candidate_version(&package.name)
            && package.version.as_deref() != Some(expected)
        {
            violations.push(format!(
                "kode dependency '{}' must resolve to approved GPLv3-compatible candidate version {expected}, found {} in {}",
                package.name,
                package.version.as_deref().unwrap_or("<missing>"),
                lock_path.display()
            ));
        }
    }
}

/// Returns whether a banned `log` lock package is used only by the documented ignore subgraph.
fn kode_log_is_only_below_ignore(lock: &LockGraph, entries: &[ManifestEntry]) -> bool {
    lock_parents(lock, "log") == BTreeSet::from(["ignore".to_owned()])
        && (has_direct_edge(entries, "kode_core", "ignore", DependencyKind::Normal)
            || has_direct_edge(entries, "kode_core", "ignore", DependencyKind::Build))
}

/// Finds direct lockfile parents by package name for narrow compatibility exceptions.
fn lock_parents(lock: &LockGraph, child: &str) -> BTreeSet<String> {
    lock.packages
        .iter()
        .filter(|package| package.dependencies.contains(child))
        .map(|package| package.name.clone())
        .collect()
}

/// Checks whether one manifest declares a dependency edge with the requested Cargo kind.
fn has_direct_edge(
    entries: &[ManifestEntry],
    parent: &str,
    child: &str,
    kind: DependencyKind,
) -> bool {
    entries.iter().any(|(_, _, manifest)| {
        manifest.package_name.as_deref() == Some(parent)
            && manifest.dependencies.iter().any(|dependency| {
                let package_name = dependency
                    .package_name
                    .strip_suffix(".workspace")
                    .unwrap_or(&dependency.package_name);
                let alias = dependency
                    .alias
                    .strip_suffix(".workspace")
                    .unwrap_or(&dependency.alias);
                dependency.kind == kind && (package_name == child || alias == child)
            })
    })
}

/// Ensures no other locked package can use the audited smallvec exception.
fn smallvec_has_only_harfrust_parent(lock: &LockGraph) -> bool {
    let parents = lock
        .packages
        .iter()
        .filter(|package| package.dependencies.contains("smallvec"))
        .map(|package| package.name.as_str())
        .collect::<Vec<_>>();
    !parents.is_empty() && parents.iter().all(|parent| *parent == "harfrust")
}

/// Parsed name-only dependency graph from Cargo's lockfile package tables.
#[derive(Clone, Debug, Default)]
struct LockGraph {
    packages: Vec<LockPackage>,
    dependencies: BTreeMap<String, BTreeSet<String>>,
}

/// One locked package and its directly referenced package names.
#[derive(Clone, Debug, Default)]
struct LockPackage {
    name: String,
    version: Option<String>,
    dependencies: BTreeSet<String>,
}

/// Parses Cargo.lock package names and dependency arrays without assuming a lockfile version.
fn parse_lockfile(text: &str) -> LockGraph {
    let mut graph = LockGraph::default();
    let mut current: Option<LockPackage> = None;
    let mut in_dependencies = false;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line == "[[package]]" {
            if let Some(package) = current.take() {
                graph
                    .dependencies
                    .insert(package.name.clone(), package.dependencies.clone());
                graph.packages.push(package);
            }
            current = Some(LockPackage::default());
            in_dependencies = false;
            continue;
        }
        if line.starts_with('[') {
            in_dependencies = false;
            continue;
        }
        if let Some(package) = current.as_mut() {
            if let Some((key, value)) = line.split_once('=') {
                if key.trim() == "name" {
                    package.name = value.trim().trim_matches('"').to_owned();
                } else if key.trim() == "version" {
                    package.version = Some(value.trim().trim_matches('"').to_owned());
                } else if key.trim() == "dependencies" {
                    in_dependencies = value.contains('[') && !value.contains(']');
                    package.dependencies.extend(lock_dependency_names(value));
                    if value.contains(']') {
                        in_dependencies = false;
                    }
                }
            } else if in_dependencies {
                package.dependencies.extend(lock_dependency_names(line));
                if line.contains(']') {
                    in_dependencies = false;
                }
            }
        }
    }
    if let Some(package) = current {
        graph
            .dependencies
            .insert(package.name.clone(), package.dependencies.clone());
        graph.packages.push(package);
    }
    graph
}

/// Extracts quoted package names from a lock dependency expression while dropping version/source suffixes.
fn lock_dependency_names(line: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find('"') {
        rest = &rest[start + 1..];
        let Some(end) = rest.find('"') else { break };
        let entry = &rest[..end];
        let name = entry.split_whitespace().next().unwrap_or("");
        if !name.is_empty() {
            names.push(name.to_owned());
        }
        rest = &rest[end + 1..];
    }
    names
}

/// Workspace manifest graph used to honor optional dependencies and Cargo feature activation.
struct WorkspaceGraph<'a> {
    manifests: BTreeMap<String, &'a ManifestInfo>,
    workspace_aliases: BTreeMap<String, String>,
    lock: LockGraph,
}

impl<'a> WorkspaceGraph<'a> {
    /// Builds package and workspace-alias indexes from all discovered manifests.
    fn new(entries: &'a [ManifestEntry], lock: LockGraph) -> Self {
        let mut manifests = BTreeMap::new();
        let mut workspace_aliases = BTreeMap::new();
        for (_, _, manifest) in entries {
            if let Some(name) = manifest.package_name.as_deref() {
                manifests.insert(name.to_owned(), manifest);
            }
            for dependency in &manifest.dependencies {
                if dependency.kind == DependencyKind::Workspace {
                    workspace_aliases
                        .insert(dependency.alias.clone(), dependency.package_name.clone());
                }
            }
        }
        Self {
            manifests,
            workspace_aliases,
            lock,
        }
    }

    /// Returns external transitive package names reachable from one package's selected features.
    fn external_reachable(
        &self,
        package: &str,
        defaults: bool,
        requested: &[String],
    ) -> BTreeSet<String> {
        let mut external_roots = Vec::new();
        let mut visited_local = BTreeSet::new();
        self.visit_local(
            package,
            defaults,
            requested,
            &mut visited_local,
            &mut external_roots,
        );
        let mut reached = BTreeSet::new();
        let mut queue: VecDeque<String> = external_roots.into();
        while let Some(name) = queue.pop_front() {
            if self.manifests.contains_key(&name) || !reached.insert(name.clone()) {
                continue;
            }
            if let Some(dependencies) = self.lock.dependencies.get(&name) {
                queue.extend(dependencies.iter().cloned());
            }
        }
        reached
    }

    /// Visits active local dependencies and records external roots for lockfile traversal.
    fn visit_local(
        &self,
        package: &str,
        defaults: bool,
        requested: &[String],
        visited: &mut BTreeSet<String>,
        external: &mut Vec<String>,
    ) {
        if !visited.insert(package.to_owned()) {
            return;
        }
        let Some(manifest) = self.manifests.get(package) else {
            external.push(package.to_owned());
            return;
        };
        let active = active_dependency_aliases(manifest, defaults, requested);
        for dependency in &manifest.dependencies {
            if !matches!(
                dependency.kind,
                DependencyKind::Normal | DependencyKind::Build
            ) || !active.contains(&dependency.alias)
            {
                continue;
            }
            let package_name = self
                .workspace_aliases
                .get(&dependency.alias)
                .unwrap_or(&dependency.package_name);
            let local = self.manifests.contains_key(package_name);
            if local {
                self.visit_local(
                    package_name,
                    dependency.default_features,
                    &dependency.requested_features,
                    visited,
                    external,
                );
            } else {
                external.push(package_name.clone());
            }
        }
    }
}

/// Computes activated dependency aliases by expanding default and explicitly requested features.
fn active_dependency_aliases(
    manifest: &ManifestInfo,
    defaults: bool,
    requested: &[String],
) -> BTreeSet<String> {
    let mut enabled = BTreeSet::new();
    let mut pending = requested.to_vec();
    if defaults && manifest.features.contains_key("default") {
        pending.push("default".to_owned());
    }
    while let Some(feature) = pending.pop() {
        if let Some(alias) = feature.strip_prefix("dep:") {
            enabled.insert(alias.to_owned());
        } else if let Some((alias, _)) = feature.split_once('/') {
            enabled.insert(alias.trim_end_matches('?').to_owned());
        } else if let Some(children) = manifest.features.get(&feature) {
            pending.extend(children.iter().cloned());
        } else if manifest
            .dependencies
            .iter()
            .any(|dependency| dependency.optional && dependency.alias == feature)
        {
            enabled.insert(feature);
        }
    }
    enabled.extend(
        manifest
            .dependencies
            .iter()
            .filter(|dependency| !dependency.optional)
            .map(|dependency| dependency.alias.clone()),
    );
    enabled
}

/// Parses lockfile edges and validates both allowed and rejected feature paths.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::manifest::parse_manifest_text;

    /// Ensures one smallvec edge under the permitted text-portable harfrust path is recognized.
    #[test]
    fn lockfile_graph_tracks_harfrust_smallvec_and_feature_paths() {
        let lock = parse_lockfile(
            "[[package]]\nname = \"harfrust\"\nversion = \"1\"\ndependencies = [\n \"smallvec 1\",\n]\n\n[[package]]\nname = \"smallvec\"\nversion = \"1\"\n",
        );
        assert!(lock.dependencies["harfrust"].contains("smallvec"));
        assert!(
            lock.packages
                .iter()
                .any(|package| package.name == "smallvec")
        );
        assert!(smallvec_has_only_harfrust_parent(&lock));
        let shared_smallvec = parse_lockfile(
            "[[package]]\nname = \"harfrust\"\ndependencies = [\n \"smallvec 1\",\n]\n\n[[package]]\nname = \"other-crate\"\ndependencies = [\n \"smallvec 1\",\n]\n",
        );
        assert!(!smallvec_has_only_harfrust_parent(&shared_smallvec));

        let manifest = parse_manifest_text(
            "[package]\nname = \"kpui\"\n[features]\ndefault = [\"desktop\"]\ndesktop = [\"dep:desktop_pkg\"]\ntext-portable = [\"dep:portable_pkg\"]\n[dependencies]\ndesktop_pkg = { version = \"1\", optional = true }\nportable_pkg = { version = \"1\", optional = true }\n",
        );
        assert!(active_dependency_aliases(&manifest, true, &[]).contains("desktop_pkg"));
        assert!(!active_dependency_aliases(&manifest, true, &[]).contains("portable_pkg"));

        let lsp_manifest = parse_manifest_text(
            "[package]\nname = \"kode_lsp\"\n[dependencies]\nserde_json.workspace = true\n",
        );
        let lsp_entries = [(
            PathBuf::from("kode_lsp/Cargo.toml"),
            String::new(),
            lsp_manifest,
        )];
        assert!(has_direct_edge(
            &lsp_entries,
            "kode_lsp",
            "serde_json",
            DependencyKind::Normal
        ));
    }
}
