// @author kongweiguang
#![deny(unsafe_code)]

//! Exact bilingual source and generated HTML route checks.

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

/// Checks all generated HTML routes when a Fumadocs `out/` export or legacy `VitePress` `dist/` exists.
pub(crate) fn verify_built_dist_routes(docs_dir: &Path, violations: &mut Vec<String>) -> usize {
    let fumadocs_out = docs_dir.parent().map(|parent| parent.join("out"));
    let dist = match fumadocs_out {
        Some(path) if path.is_dir() => path,
        _ => {
            let legacy = docs_dir.join(".vitepress").join("dist");
            if !legacy.is_dir() {
                return 0;
            }
            legacy
        }
    };
    for required in ["index.html", "en/index.html", "SKILL.md"] {
        let path = dist.join(required);
        if !path.is_file() {
            violations.push(format!(
                "missing built docs artifact: {}",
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
