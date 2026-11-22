// Copyright 2026 Ken An. All Rights Reserved.

//! Platform descriptor checks. Different modules need not have identical lists.
//! Platform fields alone do not establish target/configuration/architecture compatibility.
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    Manual,
}

pub struct Issue {
    pub level: Level,
    pub rule: &'static str,
    pub scope: String,
    pub detail: String,
    pub suggestion: &'static str,
}

#[derive(Default)]
pub struct Analysis {
    pub issues: Vec<Issue>,
    pub summary: Vec<String>,
}

impl Analysis {
    pub fn errors(&self) -> impl Iterator<Item = &Issue> {
        self.issues.iter().filter(|i| i.level == Level::Error)
    }
    fn add(
        &mut self,
        level: Level,
        rule: &'static str,
        scope: &str,
        detail: impl Into<String>,
        suggestion: &'static str,
    ) {
        self.issues.push(Issue {
            level,
            rule,
            scope: scope.into(),
            detail: detail.into(),
            suggestion,
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleBuildRule {
    /// UE5.8 UBT distinguishes an absent allow list from an explicitly empty one.
    ListPresence,
    /// Runtime/older explicit-platform style; only used when confirmed in source.
    ExplicitPlatforms,
    Unknown,
}

pub fn rule_for_version(version: &str) -> ModuleBuildRule {
    // Only claim the version whose shipped source was inspected. No guessed
    // version boundary for older engines or future releases.
    if version.starts_with("5.8.") {
        ModuleBuildRule::ListPresence
    } else {
        ModuleBuildRule::Unknown
    }
}

pub fn rule_for_engine(root: &Path) -> ModuleBuildRule {
    for relative in [
        "Engine/Source/Programs/UnrealBuildTool/Configuration/Descriptors/ModuleDescriptor.cs",
        "Engine/Source/Programs/UnrealBuildTool/System/ModuleDescriptor.cs",
    ] {
        let Ok(source) = std::fs::read_to_string(root.join(relative)) else {
            continue;
        };
        let compact: String = source.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.contains("if(PlatformAllowList!=null&&!PlatformAllowList.Contains(Platform))") {
            return ModuleBuildRule::ListPresence;
        }
        if compact.contains(
            "if((bHasExplicitPlatforms||(PlatformAllowList!=null&&PlatformAllowList.Length>0))",
        ) || compact.contains(
            "if((bHasExplicitPlatforms||(PlatformAllowList!=null&&PlatformAllowList.Count>0))",
        ) {
            return ModuleBuildRule::ExplicitPlatforms;
        }
    }
    ModuleBuildRule::Unknown
}

const STANDARD: &[&str] = &[
    "Win64",
    "Mac",
    "Linux",
    "LinuxArm64",
    "Android",
    "IOS",
    "TVOS",
    "VisionOS",
    "HoloLens",
];

fn platform_name(name: &str, scope: &str, field: &str, out: &mut Analysis) {
    if name.is_empty()
        || name.trim() != name
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        out.add(
            Level::Error,
            "平台字段格式",
            scope,
            format!("{field} 包含无效平台名 {name:?}。"),
            "平台名应为无前后空格的英文标识符。",
        );
    } else if let Some(canonical) = STANDARD.iter().find(|p| p.eq_ignore_ascii_case(name)) {
        if *canonical != name {
            out.add(
                Level::Error,
                "平台名称大小写",
                scope,
                format!("{field} 使用 {name:?}，标准拼写为 {canonical}。"),
                "统一使用 UE 平台名称的标准大小写。",
            );
        }
    } else {
        out.add(
            Level::Manual,
            "扩展平台名称",
            scope,
            format!("{field} 中的 {name} 不在静态标准平台表中，可能是主机平台或自定义扩展。"),
            "核对所选引擎实际注册的平台与 SDK；不据静态名称表否定扩展平台。",
        );
    }
}

fn array(object: &Value, key: &str, scope: &str, out: &mut Analysis) -> Option<BTreeSet<String>> {
    let value = object.get(key)?;
    let Some(items) = value.as_array() else {
        out.add(
            Level::Error,
            "平台字段类型",
            scope,
            format!("{key} 必须是字符串数组，不能为 null、字符串或其他类型。"),
            "使用 JSON 数组，例如 [\"Win64\"]；需要不限平台时按字段语义删除或设为空数组。",
        );
        return None;
    };
    let mut result = BTreeSet::new();
    let mut case_names = BTreeSet::new();
    for item in items {
        if let Some(name) = item.as_str() {
            platform_name(name, scope, key, out);
            if !case_names.insert(name.to_ascii_lowercase()) {
                out.add(
                    Level::Warning,
                    "平台列表重复项",
                    scope,
                    format!("{key} 重复声明平台 {name}（包含大小写变体）。"),
                    "每个平台仅保留一次，使用标准拼写。",
                );
            }
            result.insert(name.to_string());
        } else {
            out.add(
                Level::Error,
                "平台字段类型",
                scope,
                format!("{key} 数组含非字符串值。"),
                "数组成员应全部为合法平台名。",
            );
        }
    }
    Some(result)
}

fn boolean(object: &Value, key: &str, scope: &str, out: &mut Analysis) -> bool {
    match object.get(key) {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => {
            out.add(
                Level::Error,
                "平台字段类型",
                scope,
                format!("{key} 必须为布尔值 true 或 false。"),
                "修正 JSON 字段类型。",
            );
            false
        }
    }
}

fn aliases(
    object: &Value,
    new: &str,
    old: &str,
    scope: &str,
    out: &mut Analysis,
) -> Option<BTreeSet<String>> {
    let current = array(object, new, scope, out);
    let legacy = array(object, old, scope, out);
    if object.get(old).is_some() {
        let conflicting = current.is_some() && legacy.is_some() && current != legacy;
        out.add(
            if conflicting {
                Level::Error
            } else {
                Level::Warning
            },
            "平台新旧字段",
            scope,
            if conflicting {
                format!("{new} 与旧字段 {old} 的平台范围不一致；UE 优先读取新字段。")
            } else {
                format!("使用了旧字段 {old}，建议统一为 {new}。")
            },
            "保留正确的新字段并移除旧字段；不要在冲突未解决时自动丢弃其中一份配置。",
        );
    }
    if object.get(new).is_some() {
        current
    } else {
        legacy
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Plugin,
    Module,
    Reference,
}

struct Scope {
    allow: Option<BTreeSet<String>>,
    deny: Option<BTreeSet<String>>,
    supported: Option<BTreeSet<String>>,
    explicit: bool,
}

impl Scope {
    fn read(object: &Value, kind: Kind, name: &str, out: &mut Analysis) -> Self {
        let explicit = boolean(object, "HasExplicitPlatforms", name, out);
        let supported = array(object, "SupportedTargetPlatforms", name, out);
        let allow = aliases(object, "PlatformAllowList", "WhitelistPlatforms", name, out);
        let deny = aliases(object, "PlatformDenyList", "BlacklistPlatforms", name, out);
        if matches!(kind, Kind::Plugin) {
            for key in [
                "PlatformAllowList",
                "PlatformDenyList",
                "WhitelistPlatforms",
                "BlacklistPlatforms",
            ] {
                if object.get(key).is_some() {
                    out.add(Level::Error, "平台字段位置", name, format!("根对象的 {key} 不作为插件整体的平台限制生效。"),
                        "插件整体使用 SupportedTargetPlatforms；模块限制放在 Modules 对象中，依赖引用限制放在 Plugins 对象中。");
                }
            }
        } else if matches!(kind, Kind::Module) && object.get("SupportedTargetPlatforms").is_some() {
            out.add(Level::Error, "平台字段位置", name, "模块中的 SupportedTargetPlatforms 不作为模块平台限制生效。", "模块使用 PlatformAllowList / PlatformDenyList；插件整体的 SupportedTargetPlatforms 放在根对象。");
        }
        if !matches!(kind, Kind::Plugin) {
            if let (Some(allow), Some(deny)) = (&allow, &deny) {
                let overlap: Vec<_> = allow.intersection(deny).cloned().collect();
                if !overlap.is_empty() {
                    out.add(
                        Level::Error,
                        "平台允许排除重叠",
                        name,
                        format!(
                            "以下平台同时位于 Allow 和 Deny，实际会被排除：{}。",
                            overlap.join(", ")
                        ),
                        "明确平台意图，移除矛盾项；Deny 不会被 Allow 抵消。",
                    );
                }
            }
        }
        Self {
            allow,
            deny,
            supported,
            explicit,
        }
    }
    fn plugin_supports(&self, platform: &str) -> bool {
        self.supported.as_ref().map_or(!self.explicit, |s| {
            (s.is_empty() && !self.explicit) || s.contains(platform)
        })
    }
    fn runtime_supports(&self, platform: &str) -> bool {
        let allowed = self.allow.as_ref().map_or(!self.explicit, |s| {
            (s.is_empty() && !self.explicit) || s.contains(platform)
        });
        allowed && !self.deny.as_ref().is_some_and(|s| s.contains(platform))
    }
    fn build_supports(&self, platform: &str, rule: ModuleBuildRule) -> Option<bool> {
        let deny = self.deny.as_ref().is_some_and(|s| s.contains(platform));
        match rule {
            ModuleBuildRule::ListPresence => {
                Some(self.allow.as_ref().map_or(true, |s| s.contains(platform)) && !deny)
            }
            ModuleBuildRule::ExplicitPlatforms => Some(self.runtime_supports(platform)),
            ModuleBuildRule::Unknown => {
                let compiled = self.allow.as_ref().map_or(true, |s| s.contains(platform)) && !deny;
                (compiled == self.runtime_supports(platform)).then_some(compiled)
            }
        }
    }
}

fn finite_description(values: &Option<BTreeSet<String>>, explicit: bool) -> String {
    match values {
        Some(s) if !s.is_empty() => s.iter().cloned().collect::<Vec<_>>().join(", "),
        _ if explicit => "无平台（等待平台扩展补充）".into(),
        _ => "未限制".into(),
    }
}

pub fn analyze(value: &Value, expected: &[String], rule: ModuleBuildRule) -> Analysis {
    let mut out = Analysis::default();
    if !value.is_object() {
        return out;
    }
    let root = Scope::read(value, Kind::Plugin, "根对象", &mut out);
    let mut expected_set = BTreeSet::new();
    for platform in expected {
        platform_name(platform, "发布配置", "目标平台", &mut out);
        if !expected_set.insert(platform.clone()) {
            out.add(
                Level::Warning,
                "平台列表重复项",
                "发布配置",
                format!("目标平台 {platform} 重复。"),
                "移除重复的发布平台。",
            );
        }
        if !root.plugin_supports(platform) {
            out.add(Level::Error, "发布平台超出插件声明", "根对象", format!("所选平台 {platform} 不被 SupportedTargetPlatforms / HasExplicitPlatforms 允许。"),
                "修正所选发布平台或插件声明；不要为了通过检查自动扩大支持范围。");
        }
    }
    out.summary.push(format!(
        "插件平台：{}",
        finite_description(&root.supported, root.explicit)
    ));
    if root.explicit && root.supported.as_ref().is_none_or(BTreeSet::is_empty) {
        out.add(
            Level::Manual,
            "显式平台扩展",
            "根对象",
            "HasExplicitPlatforms=true 且支持列表为空或缺失；基础描述符不支持任何平台。",
            "核对平台扩展描述符；工具不会自动把空列表解释为所有平台。",
        );
    }
    let declared: BTreeSet<String> = root.supported.clone().unwrap_or_default();
    let candidates: BTreeSet<_> = expected_set.union(&declared).cloned().collect();
    let mut runtime_scopes = Vec::new();
    if let Some(modules) = value["Modules"].as_array() {
        for (index, module) in modules.iter().enumerate() {
            if !module.is_object() {
                continue;
            }
            let name = module["Name"].as_str().unwrap_or("?");
            let scope_name = format!("Modules[{index}] ({name})");
            let scope = Scope::read(module, Kind::Module, &scope_name, &mut out);
            let has_limit = [
                "PlatformAllowList",
                "PlatformDenyList",
                "WhitelistPlatforms",
                "BlacklistPlatforms",
            ]
            .iter()
            .any(|key| module.get(key).is_some());
            if !has_limit {
                out.add(
                    Level::Warning,
                    "模块平台声明",
                    &scope_name,
                    "没有声明平台 Allow/Deny；UE 通常不限制平台，但审核提交应明确模块的目标范围。",
                    "按模块真实用途填写限制；不要把 Editor 模块的平台强制复制为游戏目标平台。",
                );
            }
            let empty_allow = scope.allow.as_ref().is_some_and(BTreeSet::is_empty);
            if empty_allow || (scope.explicit && scope.allow.is_none()) {
                out.add(Level::Manual, "模块空平台语义", &scope_name,
                    match rule {
                        ModuleBuildRule::ListPresence => "UE5.8 式 UBT 中，存在的空 AllowList 不编译任何平台；缺失 AllowList 不限制编译。运行时另按 HasExplicitPlatforms 与非空列表判断，可能不一致。",
                        _ => "AllowList 为空或显式平台列表缺失，且不同 UE 版本的编译端与运行时解释可能不同。",
                    }, "如需不限平台，删除 AllowList 并明确 HasExplicitPlatforms=false；如为扩展占位，核对完整平台扩展。");
            }
            let runtime = matches!(
                module["Type"].as_str(),
                Some(
                    "Runtime"
                        | "RuntimeNoCommandlet"
                        | "RuntimeAndProgram"
                        | "CookedOnly"
                        | "ClientOnly"
                        | "ClientOnlyNoCommandlet"
                        | "ServerOnly"
                )
            );
            let mut enabled = Vec::new();
            for platform in &candidates {
                if !root.plugin_supports(platform) {
                    continue;
                }
                let built = scope.build_supports(platform, rule);
                if built == Some(true) {
                    enabled.push(platform.clone());
                }
                if built.is_none()
                    || built.is_some_and(|built| built != scope.runtime_supports(platform))
                {
                    out.add(Level::Manual, "编译与运行时平台语义", &scope_name,
                        format!("平台 {platform} 在空/缺失列表及 HasExplicitPlatforms 下，编译与运行时可能使用不同结果。"),
                        "按目标引擎核对有效描述符，不依赖歧义空列表；平台扩展、Build.cs 和实际构建仍需验证。");
                }
            }
            if runtime {
                if let Some(allow) = &scope.allow {
                    let outside: Vec<_> = allow
                        .iter()
                        .filter(|p| !root.plugin_supports(p))
                        .cloned()
                        .collect();
                    if !outside.is_empty() {
                        out.add(Level::Warning, "模块与插件平台范围", &scope_name,
                            format!("运行时模块允许 {}，但插件整体声明不包含这些平台；最终仍受插件整体限制。", outside.join(", ")),
                            "核对是否为可选/跨产品共用模块；只在声明确实错误时修改，不要求所有模块列表完全相同。");
                    }
                }
            }
            let allow_description = match &scope.allow {
                None => "缺失".to_string(),
                Some(values) => format!(
                    "[{}]",
                    values.iter().cloned().collect::<Vec<_>>().join(", ")
                ),
            };
            let deny_description = scope
                .deny
                .as_ref()
                .map(|values| values.iter().cloned().collect::<Vec<_>>().join(", "))
                .unwrap_or_default();
            out.summary.push(format!(
                "{scope_name}：Allow={allow_description}；Deny=[{deny_description}]；HasExplicitPlatforms={}；候选平台中编译允许 [{}]。模块类型、目标与架构另行限制。",
                scope.explicit, enabled.join(", ")
            ));
            if runtime {
                runtime_scopes.push(scope);
            }
        }
    }
    if !runtime_scopes.is_empty() {
        for platform in &candidates {
            if !root.plugin_supports(platform) {
                continue;
            }
            let statuses: Vec<_> = runtime_scopes
                .iter()
                .map(|s| s.build_supports(platform, rule))
                .collect();
            if statuses.iter().all(|v| *v == Some(false)) {
                out.add(Level::Warning, "运行时平台覆盖", "Modules", format!("插件声明/发布选择包含 {platform}，但没有运行时模块在平台字段层面允许该平台。"),
                    "核对是否为有意的可选模块设计；若宣称该平台有运行时功能，应修正声明并验证实际构建。");
            }
        }
    }
    if let Some(references) = value["Plugins"].as_array() {
        for (index, reference) in references.iter().enumerate() {
            if !reference.is_object() {
                out.add(
                    Level::Error,
                    "依赖引用类型",
                    &format!("Plugins[{index}]"),
                    "依赖引用必须是 JSON 对象。",
                    "修正 Plugins 数组中的依赖引用。",
                );
                continue;
            }
            let name = reference["Name"].as_str().unwrap_or("?");
            let scope_name = format!("Plugins[{index}] ({name})");
            let scope = Scope::read(reference, Kind::Reference, &scope_name, &mut out);
            if reference.get("Enabled").is_some_and(|v| !v.is_boolean()) {
                out.add(
                    Level::Error,
                    "依赖启用字段",
                    &scope_name,
                    "Enabled 必须是布尔值。",
                    "修正依赖引用的 Enabled 字段。",
                );
            }
            if reference["Enabled"].as_bool() != Some(true) {
                continue;
            }
            let mut ref_candidates = candidates.clone();
            ref_candidates.extend(scope.allow.iter().flatten().cloned());
            for platform in ref_candidates {
                if root.plugin_supports(&platform)
                    && scope.runtime_supports(&platform)
                    && !scope.plugin_supports(&platform)
                {
                    out.add(Level::Warning, "依赖平台范围", &scope_name,
                        format!("引用在 {platform} 被启用，但引用自身的 SupportedTargetPlatforms 不支持该平台。"),
                        "核对依赖平台限制；依赖插件自身的真实支持范围仍需检查其独立描述符。");
                }
            }
        }
    } else if value.get("Plugins").is_some() {
        out.add(
            Level::Error,
            "依赖引用类型",
            "Plugins",
            "Plugins 必须是依赖引用对象数组。",
            "使用 JSON 数组，或在没有依赖时删除该字段。",
        );
    }
    if value.get("SupportedPlatforms").is_some()
        || value.get("WhitelistTargetPlatforms").is_some()
        || value.get("BlacklistTargetPlatforms").is_some()
    {
        out.add(Level::Error, "平台字段位置", "根对象", "发现 SupportedPlatforms / WhitelistTargetPlatforms / BlacklistTargetPlatforms 等非插件整体支持字段。", "插件整体使用 SupportedTargetPlatforms；不要使用不会生效的相似字段名。");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn document() -> Value {
        json!({"SupportedTargetPlatforms":["Win64","Linux"], "Modules":[
            {"Name":"Core", "Type":"Runtime", "PlatformAllowList":["Win64","Linux"]},
            {"Name":"Editor", "Type":"Editor", "PlatformAllowList":["Win64"]}
        ]})
    }
    fn targets() -> Vec<String> {
        vec!["Win64".into(), "Linux".into()]
    }
    fn has(analysis: &Analysis, rule: &str, level: Level) -> bool {
        analysis
            .issues
            .iter()
            .any(|i| i.rule == rule && i.level == level)
    }

    #[test]
    fn narrower_editor_and_split_optional_runtime_modules_are_valid() {
        let mut doc = document();
        doc["Modules"][0]["PlatformAllowList"] = json!(["Win64"]);
        doc["Modules"].as_array_mut().unwrap().push(json!({
            "Name":"LinuxBackend", "Type":"RuntimeNoCommandlet", "PlatformAllowList":["Linux"]}));
        let result = analyze(&doc, &targets(), ModuleBuildRule::ListPresence);
        assert_eq!(result.errors().count(), 0);
        assert!(!has(&result, "运行时平台覆盖", Level::Warning));
    }

    #[test]
    fn empty_plugin_supported_list_is_unrestricted_unless_explicit() {
        let mut doc = document();
        doc["SupportedTargetPlatforms"] = json!([]);
        assert_eq!(
            analyze(&doc, &targets(), ModuleBuildRule::ListPresence)
                .errors()
                .count(),
            0
        );
        doc["HasExplicitPlatforms"] = json!(true);
        let result = analyze(&doc, &targets(), ModuleBuildRule::ListPresence);
        assert!(has(&result, "发布平台超出插件声明", Level::Error));
        assert!(has(&result, "显式平台扩展", Level::Manual));
    }

    #[test]
    fn empty_module_allow_does_not_mean_unrestricted_in_ue58_ubt() {
        let mut doc = document();
        doc["Modules"][0]["PlatformAllowList"] = json!([]);
        let result = analyze(&doc, &targets(), ModuleBuildRule::ListPresence);
        assert!(has(&result, "模块空平台语义", Level::Manual));
        assert!(has(&result, "编译与运行时平台语义", Level::Manual));
        assert!(has(&result, "运行时平台覆盖", Level::Warning));
        let mut out = Analysis::default();
        let module = Scope::read(&doc["Modules"][0], Kind::Module, "Core", &mut out);
        assert_eq!(
            module.build_supports("Win64", ModuleBuildRule::ListPresence),
            Some(false)
        );
        assert!(module.runtime_supports("Win64"));
    }

    #[test]
    fn absent_module_list_is_not_synthesized_and_explicit_ambiguity_is_reported() {
        let mut doc = document();
        doc["Modules"][0]
            .as_object_mut()
            .unwrap()
            .remove("PlatformAllowList");
        let original = doc.clone();
        let result = analyze(&doc, &targets(), ModuleBuildRule::ListPresence);
        assert!(!has(&result, "运行时平台覆盖", Level::Warning));
        assert_eq!(doc, original);
        doc["Modules"][0]["HasExplicitPlatforms"] = json!(true);
        assert!(has(
            &analyze(&doc, &targets(), ModuleBuildRule::ListPresence),
            "编译与运行时平台语义",
            Level::Manual
        ));
    }

    #[test]
    fn legacy_conflict_is_an_error_even_if_new_field_would_take_precedence() {
        let mut doc = document();
        doc["Modules"][0]["WhitelistPlatforms"] = json!(["Win64"]);
        assert!(has(
            &analyze(&doc, &targets(), ModuleBuildRule::ListPresence),
            "平台新旧字段",
            Level::Error
        ));
        doc["Modules"][0]["WhitelistPlatforms"] = json!(["Linux", "Win64"]);
        let result = analyze(&doc, &targets(), ModuleBuildRule::ListPresence);
        assert!(!has(&result, "平台新旧字段", Level::Error));
        assert!(has(&result, "平台新旧字段", Level::Warning));
    }

    #[test]
    fn overlapping_allow_and_deny_and_misplaced_fields_are_errors() {
        let mut doc = document();
        doc["Modules"][0]["PlatformDenyList"] = json!(["Win64"]);
        doc["PlatformAllowList"] = json!(["Win64"]);
        doc["Modules"][1]["SupportedTargetPlatforms"] = json!(["Win64"]);
        let result = analyze(&doc, &targets(), ModuleBuildRule::ListPresence);
        assert!(has(&result, "平台允许排除重叠", Level::Error));
        assert_eq!(
            result
                .issues
                .iter()
                .filter(|i| i.rule == "平台字段位置")
                .count(),
            2
        );
    }

    #[test]
    fn duplicate_names_invalid_types_and_invalid_flag_are_diagnosed() {
        let mut doc = document();
        doc["Modules"][0]["PlatformAllowList"] = json!(["Win64", "win64"]);
        doc["SupportedTargetPlatforms"] = json!("Win64");
        doc["HasExplicitPlatforms"] = json!("false");
        let result = analyze(&doc, &targets(), ModuleBuildRule::ListPresence);
        assert!(has(&result, "平台列表重复项", Level::Warning));
        assert!(has(&result, "平台名称大小写", Level::Error));
        assert!(has(&result, "平台字段类型", Level::Error));
    }

    #[test]
    fn dependency_reference_can_be_conditional_without_matching_every_module() {
        let mut doc = document();
        doc["Plugins"] = json!([{"Name":"OptionalTool", "Enabled":true,
            "PlatformAllowList":["Win64"], "SupportedTargetPlatforms":["Win64"]}]);
        let result = analyze(&doc, &targets(), ModuleBuildRule::ListPresence);
        assert!(!has(&result, "依赖平台范围", Level::Warning));
        doc["Plugins"][0]["SupportedTargetPlatforms"] = json!(["Linux"]);
        assert!(has(
            &analyze(&doc, &targets(), ModuleBuildRule::ListPresence),
            "依赖平台范围",
            Level::Warning
        ));
    }

    #[test]
    fn unknown_engine_keeps_empty_list_semantics_pending_verification() {
        let mut doc = document();
        doc["Modules"][0]["PlatformAllowList"] = json!([]);
        let result = analyze(&doc, &targets(), ModuleBuildRule::Unknown);
        assert!(has(&result, "编译与运行时平台语义", Level::Manual));
        assert!(!has(&result, "运行时平台覆盖", Level::Warning));
        assert_eq!(rule_for_version("5.9.0"), ModuleBuildRule::Unknown);
    }

    #[test]
    fn custom_platform_names_are_not_rejected_as_unknown() {
        let mut doc = document();
        doc["SupportedTargetPlatforms"] = json!(["CustomConsole"]);
        doc["Modules"][0]["PlatformAllowList"] = json!(["CustomConsole"]);
        let result = analyze(
            &doc,
            &["CustomConsole".into()],
            ModuleBuildRule::ListPresence,
        );
        assert_eq!(result.errors().count(), 0);
        assert!(has(&result, "扩展平台名称", Level::Manual));
    }
}
