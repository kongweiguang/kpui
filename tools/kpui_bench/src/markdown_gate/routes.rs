// @author kongweiguang
#![deny(unsafe_code)]

//! Exact bilingual source and generated HTML route checks.

use std::path::Path;

/// Required bilingual guide and reference routes in the Wave-1 docs contract.
pub(crate) const REQUIRED_DOC_ROUTES: [&str; 16] = [
    "guide/what-is-kpui.md",
    "guide/quickstart.md",
    "guide/mental-model.md",
    "guide/ai-skill.md",
    "core/slot-and-state.md",
    "core/layout-and-virtualization.md",
    "core/text-and-ime.md",
    "core/scene-and-rendering.md",
    "extensions/overview.md",
    "extensions/headless-base-and-kit.md",
    "extensions/custom-canvas-and-shaders.md",
    "extensions/plugin-sandbox.md",
    "reference/testing-and-linter.md",
    "reference/binary-size-and-perf.md",
    "reference/crates-and-features.md",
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

/// Checks all generated HTML routes when a built `VitePress` distribution is present.
pub(crate) fn verify_built_dist_routes(docs_dir: &Path, violations: &mut Vec<String>) -> usize {
    let dist = docs_dir.join(".vitepress").join("dist");
    if !dist.is_dir() {
        return 0;
    }
    for required in ["index.html", "en/index.html", "llms.txt"] {
        let path = dist.join(required);
        if !path.is_file() {
            violations.push(format!(
                "missing built VitePress artifact: {}",
                path.display()
            ));
        }
    }
    let mut verified = 0;
    for markdown_route in REQUIRED_DOC_ROUTES {
        let html = markdown_route.trim_end_matches(".md").to_owned() + ".html";
        for (locale, path) in [
            ("zh-CN", dist.join(&html)),
            ("en", dist.join("en").join(&html)),
        ] {
            if path.is_file() {
                verified += 1;
            } else {
                violations.push(format!(
                    "missing built {locale} HTML route: {}",
                    path.display()
                ));
            }
        }
    }
    verified
}
