// Copyright 2026 Ken An. All Rights Reserved.

//! FilterPlugin diagnostics and synchronization with the actual submission files.
use crate::files;
use anyhow::{bail, Context, Result};
use globset::{GlobBuilder, GlobMatcher};
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub struct Filter {
    rules: Vec<(bool, GlobMatcher)>,
    pub uncertain: bool,
    pub sections: usize,
    pub duplicates: Vec<String>,
}

impl Filter {
    pub fn parse(text: &str) -> Self {
        let mut result = Self::default();
        let mut active = false;
        let mut seen = BTreeSet::new();
        for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
            if line.starts_with('[') {
                active = line == "[FilterPlugin]";
                if active {
                    result.sections += 1;
                }
                continue;
            }
            if !active || line.is_empty() || line.starts_with(';') {
                continue;
            }
            let (include, rule) = split_rule(line);
            if !seen.insert((include, rule.to_string())) {
                result.duplicates.push(line.to_string());
            }
            if rule.contains(['[', ']', '\\']) {
                result.uncertain = true;
                continue;
            }
            let glob = rule.trim_start_matches('/').replace("...", "**");
            match GlobBuilder::new(&glob).literal_separator(false).build() {
                Ok(glob) => result.rules.push((include, glob.compile_matcher())),
                Err(_) => result.uncertain = true,
            }
        }
        result
    }

    pub fn included(&self, path: &str, default: bool) -> bool {
        self.rules
            .iter()
            .fold(default, |value, (include, matcher)| {
                if matcher.is_match(path) {
                    *include
                } else {
                    value
                }
            })
    }
}

fn split_rule(line: &str) -> (bool, &str) {
    if let Some(rule) = line.strip_prefix('-') {
        (false, rule)
    } else {
        (true, line.strip_prefix('+').unwrap_or(line))
    }
}

pub fn coverage_errors(text: &str, names: &BTreeSet<String>) -> Vec<String> {
    let filter = Filter::parse(text);
    let mut result = Vec::new();
    if filter.sections == 0 {
        result.push("缺少 [FilterPlugin] 节。".into());
    }
    for name in names {
        let default = name.ends_with(".uplugin")
            || name
                .split_once('/')
                .is_some_and(|(top, _)| ["Content", "Resources", "Source"].contains(&top));
        if !filter.included(name, default) {
            result.push(format!("未包含或被排除：{name}"));
        }
    }
    result
}

// Only simplify literal file paths and literal directory/... rules. Wildcards,
// tagged/platform rules and the relative ordering of other rules are preserved.
fn literal_rule_target(rule: &str) -> Option<(&str, bool)> {
    let path = rule.trim_start_matches('/');
    let (path, directory) = path
        .strip_suffix("/...")
        .map_or((path, false), |path| (path, true));
    if path.is_empty()
        || path.contains(['*', '?', '[', ']', '{', '}', '\\'])
        || path.contains("...")
    {
        None
    } else {
        Some((path, directory))
    }
}

pub fn synchronize(
    original: &str,
    kept: &BTreeSet<String>,
    removed: &BTreeSet<String>,
) -> Result<String> {
    let mut preamble = Vec::new();
    let mut body = Vec::new();
    let mut other = Vec::new();
    let mut active = false;
    let mut seen_section = false;
    for line in original.trim_start_matches('\u{feff}').lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            seen_section = true;
            active = trimmed == "[FilterPlugin]";
            if !active {
                other.push(line);
            }
        } else if active {
            let (_, rule) = split_rule(trimmed);
            let obsolete = literal_rule_target(rule).is_some_and(|(path, directory)| {
                if directory {
                    !kept.iter().any(|n| n.starts_with(&format!("{path}/")))
                } else {
                    removed.contains(path) || (!trimmed.starts_with('-') && !kept.contains(path))
                }
            });
            if trimmed.is_empty() || trimmed.starts_with(';') || !obsolete {
                body.push(line);
            }
        } else if seen_section {
            other.push(line);
        } else {
            preamble.push(line);
        }
    }
    // Drop earlier identical rules, keeping the last one's precedence.
    let mut seen = BTreeSet::new();
    let mut retained = Vec::new();
    for line in body.into_iter().rev() {
        let trimmed = line.trim();
        let (include, rule) = split_rule(trimmed);
        if trimmed.is_empty() || trimmed.starts_with(';') || seen.insert((include, rule)) {
            retained.push(line);
        }
    }
    retained.reverse();
    let includes: BTreeSet<_> = retained
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !s.starts_with(['-', ';']))
        .map(|s| split_rule(s).1)
        .collect();
    let mut extras = BTreeSet::new();
    for name in kept {
        let rule = if let Some((top, _)) = name.split_once('/') {
            if ["Content", "Resources", "Source"].contains(&top) {
                continue;
            }
            format!("/{top}/...")
        } else {
            if name.ends_with(".uplugin") {
                continue;
            }
            format!("/{name}")
        };
        if rule.contains(['\n', '\r', '*', '?', '[', ']', ';', '{', '}']) {
            bail!("无法自动生成此路径的 FilterPlugin 规则：{rule}");
        }
        if !includes.contains(rule.as_str()) {
            extras.insert(rule);
        }
    }
    // Always include the configuration we create, even if the input had none.
    if !includes.contains("/Config/...") {
        extras.insert("/Config/...".into());
    }
    let mut lines: Vec<String> = preamble.into_iter().map(String::from).collect();
    lines.push("[FilterPlugin]".into());
    lines.extend(extras);
    lines.extend(retained.into_iter().map(String::from));
    if !other.is_empty() {
        lines.push(String::new());
        lines.extend(other.into_iter().map(String::from));
    }
    Ok(lines.join("\n") + "\n")
}

pub struct Preview {
    pub input: PathBuf,
    pub excludes: Vec<String>,
    pub root: PathBuf,
    pub original: String,
    pub generated: String,
    pub paths: Vec<PathBuf>,
    pub removed: BTreeSet<String>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
    pub generated_errors: Vec<String>,
}

pub fn preview(input: &Path, excludes: &[String]) -> Result<Preview> {
    let descriptor = files::descriptor(input)?;
    let root = descriptor
        .parent()
        .context("Plugin has no root")?
        .to_path_buf();
    let excluded = files::exclusion_globs(excludes)?;
    if excluded.is_match("Config") || excluded.is_match("Config/FilterPlugin.ini") {
        bail!("不能排除 Config/FilterPlugin.ini；请保留发布配置文件。");
    }
    let all = files::source_files(&root, &[])?;
    let paths = files::source_files(&root, excludes)?;
    if !paths.iter().any(|p| root.join(p) == descriptor) {
        bail!("不能排除插件的 .uplugin 描述符。");
    }
    let filter_path = Path::new("Config/FilterPlugin.ini");
    if !paths.iter().any(|p| p == filter_path) && all.iter().any(|p| p == filter_path) {
        bail!("不能排除 Config/FilterPlugin.ini；请保留发布配置文件。");
    }
    let kept: BTreeSet<_> = paths
        .iter()
        .map(|p| files::slash(p))
        .collect::<Result<_>>()?;
    let mut removed: BTreeSet<_> = all
        .iter()
        .map(|p| files::slash(p))
        .collect::<Result<BTreeSet<_>>>()?
        .difference(&kept)
        .cloned()
        .collect();
    // Exact configured files remain excluded even when already absent on disk.
    removed.extend(
        excludes
            .iter()
            .filter(|p| !p.contains(['*', '?', '[', ']', '{', '}']))
            .cloned(),
    );
    let original = read_filter(&root)?;
    let parsed = Filter::parse(&original);
    let mut warnings = Vec::new();
    if parsed.sections > 1 {
        warnings.push(format!(
            "发现 {} 个 [FilterPlugin] 节，将合并为一个。",
            parsed.sections
        ));
    }
    if !parsed.duplicates.is_empty() {
        warnings.push(format!(
            "发现 {} 条重复规则，将保留最后一次出现。",
            parsed.duplicates.len()
        ));
    }
    if parsed.uncertain {
        warnings.push("存在复杂或带标记的规则，保留原文；需以实际 UAT 输出为准。".into());
    }
    let errors = coverage_errors(&original, &kept);
    let generated = synchronize(&original, &kept, &removed)?;
    let mut generated_names = kept;
    generated_names.insert("Config/FilterPlugin.ini".into());
    let generated_errors = coverage_errors(&generated, &generated_names);
    Ok(Preview {
        input: input.to_path_buf(),
        excludes: excludes.to_vec(),
        root,
        original,
        generated,
        paths,
        removed,
        warnings,
        errors,
        generated_errors,
    })
}

pub fn read_filter(root: &Path) -> Result<String> {
    let path = root.join("Config/FilterPlugin.ini");
    match fs::metadata(&path) {
        Ok(meta) => {
            if meta.len() > 8 * 1024 * 1024 {
                bail!("FilterPlugin.ini 超过 8 MiB，需人工整理。");
            }
            fs::read_to_string(path).context("FilterPlugin.ini 必须是 UTF-8 文本")
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error.into()),
    }
}

/// An explicit GUI action. Never deletes the user's excluded files.
pub fn write_back(expected: &Preview) -> Result<Option<PathBuf>> {
    let current = preview(&expected.input, &expected.excludes)?;
    if current.original != expected.original
        || current.generated != expected.generated
        || current.paths != expected.paths
        || current.removed != expected.removed
    {
        bail!("文件清单或 FilterPlugin.ini 已变化，请重新检查并预览。");
    }
    if !current.generated_errors.is_empty() {
        bail!(
            "生成配置仍存在问题，请先调整排除清单：{}",
            current.generated_errors.join("\n")
        );
    }
    let directory = current.root.join("Config");
    fs::create_dir_all(&directory)?;
    let path = directory.join("FilterPlugin.ini");
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let temporary = directory.join(format!("FilterPlugin.ini.{stamp}.tmp"));
    let backup = directory.join(format!("FilterPlugin.ini.{stamp}.bak"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    file.write_all(current.generated.as_bytes())?;
    file.sync_all()?;
    drop(file);
    let existed = path.exists();
    if existed {
        fs::rename(&path, &backup)?;
    }
    if let Err(error) = fs::rename(&temporary, &path) {
        if existed {
            let _ = fs::rename(&backup, &path);
        }
        return Err(error.into());
    }
    Ok(existed.then_some(backup))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn excluded_root_readme_leaves_no_rule_and_keeps_nested_documentation() {
        let original = "[FilterPlugin]\n/README.md\n-/README.md\n/Docs/...\n/Shaders/...\n";
        let kept = names(&["Docs/README.md", "Shaders/Heat.usf", "MyPlugin.uplugin"]);
        let output = synchronize(original, &kept, &names(&["README.md"])).unwrap();
        assert!(!output.lines().any(|s| s.contains("/README.md")));
        assert!(Filter::parse(&output).included("Docs/README.md", false));
        assert!(coverage_errors(&output, &kept).is_empty());
    }

    #[test]
    fn duplicate_sections_preserve_last_matching_rule_and_other_sections() {
        let original = "[FilterPlugin]\n/Docs/...\n-/Docs/Private/...\n[Other]\nKey=Value\n[FilterPlugin]\n+/Docs/...\n";
        let kept = names(&["Docs/Public.md", "Docs/Private/Notes.md"]);
        let output = synchronize(original, &kept, &BTreeSet::new()).unwrap();
        let filter = Filter::parse(&output);
        assert_eq!(filter.sections, 1);
        assert!(filter.duplicates.is_empty());
        assert!(filter.included("Docs/Private/Notes.md", false));
        assert!(output.contains("[Other]\nKey=Value"));
    }

    #[test]
    fn retained_exclusion_conflicts_are_reported_instead_of_overridden() {
        let original = "[FilterPlugin]\n/Content/...\n-/Content/Internal/...\n";
        let kept = names(&["Content/Internal/Hidden.uasset", "Shaders/Heat.usf"]);
        let output = synchronize(original, &kept, &BTreeSet::new()).unwrap();
        let problems = coverage_errors(&output, &kept);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("Content/Internal/Hidden.uasset"));
        assert!(output.contains("/Shaders/..."));
    }
}
