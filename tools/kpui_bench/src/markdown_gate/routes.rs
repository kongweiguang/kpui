// @author kongweiguang
#![deny(unsafe_code)]

//! Exact bilingual source and generated HTML route checks.

use std::fs;
use std::path::Path;

/// Required bilingual documentation routes for the developer-first UI framework docs site.
pub(crate) const REQUIRED_DOC_ROUTES: [&str; 16] = [
    "start/overview.md",
    "start/quickstart.md",
    "start/concepts.md",
    "start/ai-workflow.md",
    "ui/views-and-state.md",
    "ui/styling-and-themes.md",
    "ui/layout-and-lists.md",
    "ui/text-input-and-ime.md",
    "components/kit-controls.md",
    "components/headless-and-interaction.md",
    "components/dock-data-canvas.md",
    "components/extensibility-and-plugins.md",
    "reference/testing-and-diagnostics.md",
    "reference/rendering-and-performance.md",
    "reference/architecture-and-crates.md",
    "reference/changelog.md",
];

/// Requires each source route in both the Chinese root and English subtree.
pub(crate) fn verify_source_routes(docs_dir: &Path, violations: &mut Vec<String>) -> usize {
    let mut verified = 0;
    for route in REQUIRED_DOC_ROUTES {
        for (locale, path) in [
            ("zh-CN", docs_dir.join(route)),
            ("en", docs_dir.join("en").join(route)),
        ] {
            if path.is_file() {
                verified += 1;
            } else {
                violations.push(format!(
                    "missing {locale} required route: {}",
                    path.display()
                ));
            }
        }
    }
    verified
}

/// Checks generated routes in a built export and can require an existing, non-empty dist.
pub(crate) fn verify_built_dist_routes(
    docs_dir: &Path,
    require_dist: bool,
    violations: &mut Vec<String>,
) -> usize {
    let fumadocs_out = docs_dir.parent().map(|parent| parent.join("out"));
    let dist = fumadocs_out.filter(|path| path.is_dir()).or_else(|| {
        let legacy = docs_dir.join(".vitepress").join("dist");
        legacy.is_dir().then_some(legacy)
    });
    let Some(dist) = dist else {
        if require_dist {
            violations.push(format!(
                "required built docs dist is missing: expected {} or {}",
                docs_dir.parent().map_or_else(
                    || Path::new("out").display().to_string(),
                    |parent| { parent.join("out").display().to_string() }
                ),
                docs_dir.join(".vitepress").join("dist").display()
            ));
        }
        return 0;
    };
    let entries = match fs::read_dir(&dist) {
        Ok(entries) => entries,
        Err(error) => {
            violations.push(format!(
                "cannot read built docs dist {}: {error}",
                dist.display()
            ));
            return 0;
        }
    };
    if entries.count() == 0 {
        if require_dist {
            violations.push(format!(
                "required built docs dist is empty: {}",
                dist.display()
            ));
        } else {
            return 0;
        }
    }
    for required in ["index.html", "en/index.html", "SKILL.md"] {
        let path = dist.join(required);
        let is_valid = path.is_file()
            && (required != "SKILL.md"
                || fs::metadata(&path).is_ok_and(|metadata| metadata.len() > 0));
        if !is_valid {
            violations.push(format!(
                "missing or empty built docs artifact: {}",
                path.display()
            ));
        }
    }
    let mut verified = 0;
    for markdown_route in REQUIRED_DOC_ROUTES {
        let stem = markdown_route.trim_end_matches(".md");
        let flat_html = format!("{stem}.html");
        let dir_html = format!("{stem}/index.html");
        for (locale, locale_root) in [("zh-CN", dist.as_path()), ("en", &dist.join("en"))] {
            if locale_root.join(&dir_html).is_file() || locale_root.join(&flat_html).is_file() {
                verified += 1;
            } else {
                violations.push(format!(
                    "missing built {locale} HTML route: {} (or {})",
                    locale_root.join(&dir_html).display(),
                    locale_root.join(&flat_html).display()
                ));
            }
        }
    }
    verified
}
