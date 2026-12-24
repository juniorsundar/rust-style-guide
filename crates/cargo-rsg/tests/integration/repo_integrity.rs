//! Repository-integrity tests for Markdown links, `#heading` anchors, and `agent-contract.md`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use cargo_rsg::baselines::Profile;
use cargo_rsg::contract::{AGENT_CONTRACT_MD, parse_contract, strip_relative_markdown_links};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve repository root")
}

#[test]
fn embedded_agent_contract_markers_zero_code_blocks_and_budgets() {
    let parsed = parse_contract(AGENT_CONTRACT_MD).expect("parse embedded agent-contract.md");

    assert!(
        parsed.repo_only_blocks >= 1,
        "expected at least one rsg:repo-only delimiter block"
    );
    assert!(
        parsed.profiles.contains_key(&Profile::Library),
        "missing rsg:profile:library block"
    );
    assert!(
        parsed.profiles.contains_key(&Profile::Async),
        "missing rsg:profile:async block"
    );

    for (index, line) in AGENT_CONTRACT_MD.lines().enumerate() {
        let trimmed = line.trim_start();
        assert!(
            !trimmed.starts_with("```") && !trimmed.starts_with("~~~"),
            "agent-contract.md must contain zero fenced code blocks (found on line {})",
            index + 1
        );
    }

    assert!(
        parsed.core_lines.len() <= 80,
        "Universal Core contract exceeds 80-line budget: {} lines",
        parsed.core_lines.len()
    );

    for (profile, lines) in &parsed.profiles {
        assert!(
            !lines.is_empty(),
            "profile `{}` block is empty",
            profile.as_str()
        );
        assert!(
            lines.len() <= 15,
            "profile `{}` exceeds 15-line budget: {} lines",
            profile.as_str(),
            lines.len()
        );
    }

    for line in &parsed.core_lines {
        let stripped = strip_relative_markdown_links(line);
        assert!(
            !stripped.contains(".md)"),
            "relative markdown link was not stripped: {stripped}"
        );
    }
}

#[test]
fn repo_markdown_relative_links_and_heading_anchors_are_valid() {
    let root = repo_root();
    let mut markdown_files = Vec::new();
    for top in ["README.md", "agent-contract.md"] {
        let path = root.join(top);
        assert!(
            path.is_file(),
            "missing root markdown file: {}",
            path.display()
        );
        markdown_files.push(path);
    }
    collect_markdown_files(&root.join("docs"), &mut markdown_files);
    markdown_files.sort();
    assert!(
        markdown_files.len() >= 10,
        "expected docs markdown files to be discovered"
    );

    let mut anchor_cache: HashMap<PathBuf, HashSet<String>> = HashMap::new();
    let mut errors = Vec::new();

    for file in &markdown_files {
        let content = fs::read_to_string(file).expect("read markdown file");
        let file_dir = file.parent().expect("markdown file has parent dir");

        for (line_no, target) in extract_markdown_link_targets(&content) {
            if is_external_link(&target) {
                continue;
            }

            let (raw_path, raw_anchor) = match target.split_once('#') {
                Some((path, anchor)) => (path, Some(anchor)),
                None => (target.as_str(), None),
            };

            let resolved_path = if raw_path.is_empty() {
                file.clone()
            } else {
                file_dir.join(raw_path)
            };

            let Ok(canonical_target) = resolved_path.canonicalize() else {
                errors.push(format!(
                    "{}:{}: broken relative link `{target}`",
                    display_rel(&root, file),
                    line_no
                ));
                continue;
            };

            if let Some(anchor) = raw_anchor {
                if !canonical_target.is_file() {
                    errors.push(format!(
                        "{}:{}: anchor link `{target}` does not point to a file",
                        display_rel(&root, file),
                        line_no
                    ));
                    continue;
                }

                let anchors = anchor_cache
                    .entry(canonical_target.clone())
                    .or_insert_with(|| {
                        let target_content =
                            fs::read_to_string(&canonical_target).expect("read link target file");
                        extract_heading_anchors(&target_content)
                    });

                if !anchors.contains(anchor) {
                    errors.push(format!(
                        "{}:{}: broken heading anchor `#{anchor}` in `{}`",
                        display_rel(&root, file),
                        line_no,
                        display_rel(&root, &canonical_target)
                    ));
                }
            }
        }
    }

    assert!(
        errors.is_empty(),
        "repository markdown link/anchor validation failed:\n{}",
        errors.join("\n")
    );
}

#[test]
fn three_way_version_parity_is_locked() {
    let root = repo_root();
    let package_version = env!("CARGO_PKG_VERSION");

    let root_manifest: toml::Value =
        toml::from_str(&fs::read_to_string(root.join("Cargo.toml")).expect("read root Cargo.toml"))
            .expect("parse root Cargo.toml");
    let root_meta_version = root_manifest
        .get("workspace")
        .and_then(|value| value.get("metadata"))
        .and_then(|value| value.get("rust-style-guide"))
        .and_then(|value| value.get("version"))
        .and_then(toml::Value::as_str)
        .expect("root workspace.metadata.rust-style-guide.version");

    let verify_manifest: toml::Value = toml::from_str(
        &fs::read_to_string(root.join("verify/Cargo.toml")).expect("read verify/Cargo.toml"),
    )
    .expect("parse verify/Cargo.toml");
    let verify_meta_version = verify_manifest
        .get("workspace")
        .and_then(|value| value.get("metadata"))
        .and_then(|value| value.get("rust-style-guide"))
        .and_then(|value| value.get("version"))
        .and_then(toml::Value::as_str)
        .expect("verify workspace.metadata.rust-style-guide.version");

    assert_eq!(package_version, "0.1.0");
    assert_eq!(root_meta_version, package_version);
    assert_eq!(verify_meta_version, package_version);
}

fn collect_markdown_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if !dir.is_dir() {
        return;
    }
    let entries = fs::read_dir(dir).expect("read docs dir");
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            collect_markdown_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
}

fn is_external_link(target: &str) -> bool {
    let trimmed = target.trim();
    trimmed.is_empty()
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("mailto:")
}

fn extract_markdown_link_targets(content: &str) -> Vec<(usize, String)> {
    let mut targets = Vec::new();
    let mut in_fence = false;

    for (idx, line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }

        let mut rest = line;
        let mut in_inline_code = false;

        while !rest.is_empty() {
            if let Some(after_tick) = rest.strip_prefix('`') {
                in_inline_code = !in_inline_code;
                rest = after_tick;
                continue;
            }
            if !in_inline_code && let Some((target, after_link)) = parse_link_target(rest) {
                targets.push((line_no, target.to_owned()));
                rest = after_link;
                continue;
            }
            let mut chars = rest.chars();
            if chars.next().is_some() {
                rest = chars.as_str();
            } else {
                break;
            }
        }
    }

    targets
}

fn parse_link_target(input: &str) -> Option<(&str, &str)> {
    let after_open = input.strip_prefix('[')?;
    let (_label, after_bracket) = after_open.split_once(']')?;
    let after_paren = after_bracket.strip_prefix('(')?;
    let (raw_target, after_link) = after_paren.split_once(')')?;
    let trimmed = raw_target.trim();
    let target = trimmed
        .split_whitespace()
        .next()
        .unwrap_or(trimmed)
        .trim_matches(|ch| ch == '<' || ch == '>');
    Some((target, after_link))
}

fn extract_heading_anchors(content: &str) -> HashSet<String> {
    let mut anchors = HashSet::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut in_fence = false;

    for line in content.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || !trimmed.starts_with('#') {
            continue;
        }

        let rest = trimmed.trim_start_matches('#');
        let hashes = trimmed.len() - rest.len();
        if hashes == 0 || hashes > 6 {
            continue;
        }
        if !rest.starts_with(' ') && !rest.starts_with('\t') {
            continue;
        }

        let heading_text = rest.trim().trim_end_matches('#').trim();
        let base_slug = github_heading_slug(heading_text);
        if base_slug.is_empty() {
            continue;
        }

        let entry = counts.entry(base_slug.clone()).or_insert(0);
        let slug = if *entry == 0 {
            base_slug
        } else {
            format!("{base_slug}-{}", *entry)
        };
        *entry += 1;
        anchors.insert(slug);
    }

    anchors
}

fn github_heading_slug(heading: &str) -> String {
    let mut slug = String::with_capacity(heading.len());
    for ch in heading.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                slug.push(lower);
            }
        } else if ch == ' ' || ch == '-' || ch == '_' {
            slug.push(if ch == ' ' { '-' } else { ch });
        }
    }
    slug
}

fn display_rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}
