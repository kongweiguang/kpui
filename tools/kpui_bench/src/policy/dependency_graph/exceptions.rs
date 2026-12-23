// @author kongweiguang
#![deny(unsafe_code)]

//! Narrow lockfile exceptions whose validity depends on every parent path.

use super::super::manifest::DependencyKind;
use super::{LockGraph, ManifestEntry};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Checks that every lockfile path from `log` to a workspace crate crosses only `ignore` first.
pub(super) fn kode_log_is_only_below_ignore(lock: &LockGraph, entries: &[ManifestEntry]) -> bool {
    let kode_core_uses_ignore =
        has_direct_edge(entries, "kode_core", "ignore", DependencyKind::Normal)
            || has_direct_edge(entries, "kode_core", "ignore", DependencyKind::Build);
    if !kode_core_uses_ignore
        || workspace_directly_references(entries, "log")
        || workspace_directly_references(entries, "globset")
    {
        return false;
    }

    let workspace_packages = entries
        .iter()
        .filter_map(|(_, _, manifest)| manifest.package_name.clone())
        .collect::<BTreeSet<_>>();
    let mut pending = lock_parents(lock, "log")
        .into_iter()
        .map(|name| (name, false))
        .collect::<VecDeque<_>>();
    if pending.is_empty() {
        return false;
    }
    let mut visited = BTreeSet::new();
    let mut reached_kode_core = false;
    while let Some((name, passed_ignore)) = pending.pop_front() {
        let passed_ignore = passed_ignore || name == "ignore";
        if !visited.insert((name.clone(), passed_ignore)) {
            continue;
        }
        if workspace_packages.contains(&name) {
            if name != "kode_core" || !passed_ignore {
                return false;
            }
            reached_kode_core = true;
            continue;
        }
        let parents = lock_parents(lock, &name);
        if parents.is_empty() {
            return false;
        }
        pending.extend(parents.into_iter().map(|parent| (parent, passed_ignore)));
    }
    reached_kode_core
}

/// Checks that locked serde packages have only the reviewed effective optional parent sets.
pub(super) fn kode_serde_lock_parents_are_allowed(lock: &LockGraph, child: &str) -> bool {
    let allowed_parents: &[&str] = match child {
        "serde" => &["serde_json"],
        "serde_core" => &["serde", "serde_json"],
        "serde_derive" => &["serde", "serde_core"],
        _ => return false,
    };
    let mut parents = lock_parents(lock, child);
    if child == "serde_core" && bstr_optional_serde_edge_is_scoped(lock) {
        parents.remove("bstr");
    }
    !parents.is_empty()
        && parents
            .iter()
            .all(|parent| allowed_parents.contains(&parent.as_str()))
}

/// Excludes `bstr`'s inactive `serde_core` edge only for the pinned `ignore` dependency subgraph.
fn bstr_optional_serde_edge_is_scoped(lock: &LockGraph) -> bool {
    [
        ("bstr", "1.14.0"),
        ("globset", "0.4.22"),
        ("ignore", "0.4.35"),
    ]
    .iter()
    .all(|(name, version)| {
        lock.packages
            .iter()
            .filter(|package| package.name == *name)
            .count()
            == 1
            && lock.packages.iter().any(|package| {
                package.name == *name && package.version.as_deref() == Some(*version)
            })
    }) && lock_parents(lock, "bstr") == BTreeSet::from(["globset".to_owned()])
        && lock_parents(lock, "globset") == BTreeSet::from(["ignore".to_owned()])
        && lock_parents(lock, "ignore") == BTreeSet::from(["kode_core".to_owned()])
}

/// Finds direct lockfile parents by package name for narrow compatibility exceptions.
pub(super) fn lock_parents(lock: &LockGraph, child: &str) -> BTreeSet<String> {
    lock.packages
        .iter()
        .filter(|package| package.dependencies.contains(child))
        .map(|package| package.name.clone())
        .collect()
}

/// Checks whether one package manifest declares a dependency edge with the requested Cargo kind.
pub(super) fn has_direct_edge(
    entries: &[ManifestEntry],
    parent: &str,
    child: &str,
    kind: DependencyKind,
) -> bool {
    let aliases = workspace_dependency_aliases(entries);
    entries.iter().any(|(_, _, manifest)| {
        manifest.package_name.as_deref() == Some(parent)
            && manifest.dependencies.iter().any(|dependency| {
                dependency.kind == kind && dependency_target(dependency, &aliases) == child
            })
    })
}

/// Ensures no workspace package or shared workspace declaration directly names a forbidden child.
fn workspace_directly_references(entries: &[ManifestEntry], child: &str) -> bool {
    let aliases = workspace_dependency_aliases(entries);
    entries.iter().any(|(_, _, manifest)| {
        manifest.dependencies.iter().any(|dependency| {
            dependency_target(dependency, &aliases) == child
                && (manifest.package_name.is_some() || dependency.kind == DependencyKind::Workspace)
        })
    })
}

/// Resolves inherited dependency aliases to the actual locked package name.
fn dependency_target(
    dependency: &super::super::manifest::DependencySpec,
    aliases: &BTreeMap<String, String>,
) -> String {
    let alias = dependency
        .alias
        .strip_suffix(".workspace")
        .unwrap_or(&dependency.alias);
    aliases.get(alias).cloned().unwrap_or_else(|| {
        dependency
            .package_name
            .strip_suffix(".workspace")
            .unwrap_or(&dependency.package_name)
            .to_owned()
    })
}

/// Collects shared workspace dependency aliases from every manifest entry.
fn workspace_dependency_aliases(entries: &[ManifestEntry]) -> BTreeMap<String, String> {
    entries
        .iter()
        .flat_map(|(_, _, manifest)| manifest.dependencies.iter())
        .filter(|dependency| dependency.kind == DependencyKind::Workspace)
        .map(|dependency| (dependency.alias.clone(), dependency.package_name.clone()))
        .collect()
}

/// Ensures no other locked package can use the audited `smallvec` exception.
pub(super) fn smallvec_has_only_harfrust_parent(lock: &LockGraph) -> bool {
    let parents = lock
        .packages
        .iter()
        .filter(|package| package.dependencies.contains("smallvec"))
        .map(|package| package.name.as_str())
        .collect::<Vec<_>>();
    !parents.is_empty() && parents.iter().all(|parent| *parent == "harfrust")
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use crate::policy::manifest::parse_manifest_text;

    /// Keeps the inherited smallvec exception limited to harfrust and verifies feature activation.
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
    }

    /// Accepts the real `ignore -> globset -> log` path and the required `kode_core` ignore edge.
    #[test]
    fn kode_log_accepts_ignore_globset_log_ancestor_paths() {
        let lock = ignore_lock(None);
        let entries = [fixture("kode_core", "ignore = \"=0.4.35\"")];
        assert_eq!(
            lock_parents(&lock, "log"),
            BTreeSet::from(["globset".to_owned(), "ignore".to_owned()])
        );
        assert_eq!(
            lock_parents(&lock, "globset"),
            BTreeSet::from(["ignore".to_owned()])
        );
        assert!(kode_log_is_only_below_ignore(&lock, &entries));
    }

    /// Rejects direct `log` and `globset` edges from `kode_core` and unrelated workspace packages.
    #[test]
    fn kode_log_rejects_workspace_log_and_globset_edges() {
        for (package, child) in [
            ("kode_core", "log"),
            ("unrelated_crate", "log"),
            ("unrelated_crate", "globset"),
        ] {
            let base = fixture("kode_core", "ignore = \"=0.4.35\"");
            let edge = fixture(package, &format!("{child} = \"1\""));
            let entries = [base, edge];
            let lock = ignore_lock(Some((package, child)));
            assert!(
                !kode_log_is_only_below_ignore(&lock, &entries),
                "{package} -> {child} was accepted"
            );
        }
    }

    /// Allows only the real optional `serde`, `serde_core`, and `serde_derive` lock parent sets.
    #[test]
    fn kode_serde_optional_lock_parent_sets_are_allowed() {
        let lock = serde_lock(None);
        assert_eq!(
            lock_parents(&lock, "serde_core"),
            BTreeSet::from([
                "bstr".to_owned(),
                "serde".to_owned(),
                "serde_json".to_owned()
            ])
        );
        assert!(kode_serde_lock_parents_are_allowed(&lock, "serde"));
        assert!(kode_serde_lock_parents_are_allowed(&lock, "serde_core"));
        assert!(kode_serde_lock_parents_are_allowed(&lock, "serde_derive"));
        assert!(!kode_serde_lock_parents_are_allowed(&lock, "serde_json"));

        let entries = serde_manifest_entries();
        let workspace = WorkspaceGraph::new(&entries, lock.clone());
        let mut violations = Vec::new();
        audit_kode_lock_policy(
            &entries,
            &lock,
            &workspace,
            &mut violations,
            Path::new("Cargo.lock"),
        );
        assert!(violations.is_empty(), "{}", violations.join("\n"));
    }

    /// Rejects locked serde packages with unrelated parents and enforces `kode_lsp` as `serde_json` owner.
    #[test]
    fn kode_serde_lock_rejects_unrelated_parents_and_non_lsp_json_owner() {
        for child in ["serde", "serde_core", "serde_derive"] {
            let lock = serde_lock(Some(("unrelated_crate", child)));
            assert!(!kode_serde_lock_parents_are_allowed(&lock, child));
        }
        let entries = serde_manifest_entries();
        let lock = serde_lock(Some(("unrelated_crate", "serde_json")));
        let workspace = WorkspaceGraph::new(&entries, lock.clone());
        let mut violations = Vec::new();
        audit_kode_lock_policy(
            &entries,
            &lock,
            &workspace,
            &mut violations,
            Path::new("Cargo.lock"),
        );
        assert!(
            violations
                .iter()
                .any(|error| error.contains("kode_lsp as its only direct production parent")),
            "{}",
            violations.join("\n")
        );
    }

    /// Keeps `kpui`'s lockfile blacklist unconditional for the four prohibited package names.
    #[test]
    fn kpui_lockfile_still_rejects_serde_json_serde_derive_serde_and_log() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock must be available")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("kpui-bench-policy-{nonce}"));
        fs::create_dir_all(&root).expect("temporary policy directory must be created");
        fs::write(
            root.join("Cargo.lock"),
            "[[package]]\nname = \"serde\"\nversion = \"1\"\n\n[[package]]\nname = \"serde_json\"\nversion = \"1\"\n\n[[package]]\nname = \"serde_derive\"\nversion = \"1\"\n\n[[package]]\nname = \"log\"\nversion = \"0.4\"\n",
        )
        .expect("temporary lockfile must be written");
        let mut violations = Vec::new();
        audit_dependency_graph(&root, &[], WorkspaceProfile::Kpui, &mut violations);
        for name in ["serde", "serde_json", "serde_derive", "log"] {
            assert!(
                violations.iter().any(|error| error.contains(name)),
                "{name} was accepted"
            );
        }
        fs::remove_dir_all(root).expect("temporary policy directory must be removed");
    }

    /// Builds the lock edges produced by the `ignore` 0.4.35 and `globset` 0.4.22 releases.
    fn ignore_lock(extra_parent: Option<(&str, &str)>) -> LockGraph {
        let mut text = String::from(
            "[[package]]\nname = \"kode_core\"\ndependencies = [\n \"ignore\",\n]\n\n[[package]]\nname = \"ignore\"\ndependencies = [\n \"globset\",\n \"log\",\n]\n\n[[package]]\nname = \"globset\"\ndependencies = [\n \"log\",\n]\n\n[[package]]\nname = \"log\"\n",
        );
        if let Some((parent, child)) = extra_parent {
            text.push_str(&format!(
                "\n[[package]]\nname = \"{parent}\"\ndependencies = [\n \"{child}\",\n]\n"
            ));
        }
        parse_lockfile(&text)
    }

    /// Builds the optional serde lock graph recorded by `serde_json` 1.0.154.
    fn serde_lock(extra_parent: Option<(&str, &str)>) -> LockGraph {
        let mut text = String::from(
            r#"[[package]]
name = "kode_core"
dependencies = ["ignore"]

[[package]]
name = "ignore"
version = "0.4.35"
dependencies = ["globset"]

[[package]]
name = "globset"
version = "0.4.22"
dependencies = ["bstr"]

[[package]]
name = "bstr"
version = "1.14.0"
dependencies = ["serde_core"]

[[package]]
name = "kode_lsp"
dependencies = ["serde_json"]

[[package]]
name = "serde_json"
version = "1.0.154"
dependencies = ["serde", "serde_core"]

[[package]]
name = "serde"
dependencies = ["serde_core"]

[[package]]
name = "serde_core"
dependencies = ["serde_derive"]

[[package]]
name = "serde_derive"
"#,
        );
        if let Some((parent, child)) = extra_parent {
            text.push_str(&format!(
                "\n[[package]]\nname = \"{parent}\"\ndependencies = [\n \"{child}\",\n]\n"
            ));
        }
        parse_lockfile(&text)
    }

    /// Creates a workspace manifest pair for the allowed `kode_lsp` `serde_json` edge.
    fn serde_manifest_entries() -> Vec<ManifestEntry> {
        let root = parse_manifest_text(
            "[workspace.dependencies]\nserde_json = { version = \"=1.0.154\", default-features = false, features = [\"std\"] }\n",
        );
        let lsp = parse_manifest_text(
            "[package]\nname = \"kode_lsp\"\n[dependencies]\nserde_json.workspace = true\n",
        );
        vec![
            (PathBuf::from("Cargo.toml"), String::new(), root),
            (PathBuf::from("kode_lsp/Cargo.toml"), String::new(), lsp),
        ]
    }

    /// Builds one package manifest fixture with direct dependency declarations.
    fn fixture(package: &str, dependencies: &str) -> ManifestEntry {
        let text = format!("[package]\nname = \"{package}\"\n[dependencies]\n{dependencies}\n");
        (
            PathBuf::from(format!("{package}/Cargo.toml")),
            text.clone(),
            parse_manifest_text(&text),
        )
    }
}
