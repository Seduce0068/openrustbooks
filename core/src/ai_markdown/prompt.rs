//! Prompt template registry and rendering.

use crate::{CoreError, CoreResult};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Prompt types for different tasks
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptType {
    Generate,
    Refine,
    Table,
    FrontMatter,
    Summarize,
    Translate,
    ExplainCode,
}

/// Variables for prompt templates
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PromptVariables {
    pub user_prompt: String,
    pub context: Option<String>,
    pub current_content: String,
    pub attempt: usize,
    pub template: Option<String>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Prompt template
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptTemplate {
    pub id: String,
    pub prompt_type: PromptType,
    pub version: String,
    pub system_prompt: String,
    pub user_prompt_template: String,
    pub description: String,
    pub tags: Vec<String>,
}

/// Prompt registry for managing templates
pub struct PromptRegistry {
    templates: BTreeMap<PromptType, PromptTemplate>,
    custom_templates: BTreeMap<String, PromptTemplate>,
}

impl PromptRegistry {
    /// Create a registry with the built-in templates registered.
    ///
    /// Portable across native and Wasm targets: the built-in templates are
    /// embedded via `include_str!` and need no filesystem access.
    pub fn with_builtins() -> CoreResult<Self> {
        let mut registry = Self {
            templates: BTreeMap::new(),
            custom_templates: BTreeMap::new(),
        };

        // Register built-in templates
        registry.register_builtin(
            PromptType::Generate,
            include_str!("../../prompts/generate.hbs"),
        )?;
        registry.register_builtin(PromptType::Refine, include_str!("../../prompts/refine.hbs"))?;
        registry.register_builtin(PromptType::Table, include_str!("../../prompts/table.hbs"))?;
        registry.register_builtin(
            PromptType::FrontMatter,
            include_str!("../../prompts/frontmatter.hbs"),
        )?;
        registry.register_builtin(
            PromptType::Summarize,
            include_str!("../../prompts/summarize.hbs"),
        )?;
        registry.register_builtin(
            PromptType::Translate,
            include_str!("../../prompts/translate.hbs"),
        )?;
        registry.register_builtin(
            PromptType::ExplainCode,
            include_str!("../../prompts/explain_code.hbs"),
        )?;

        Ok(registry)
    }

    /// Load built-in and custom templates from the user's config directory.
    ///
    /// Native only: scanning the `prompts/` directory requires filesystem
    /// access. Wasm callers should use [`PromptRegistry::with_builtins`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load() -> CoreResult<Self> {
        let mut registry = Self::with_builtins()?;

        // Try to load custom templates from prompts directory
        if let Ok(custom_dir) = Self::custom_prompts_dir() {
            registry.load_custom_from_dir(&custom_dir)?;
        }

        Ok(registry)
    }

    /// Get the custom prompts directory
    #[cfg(not(target_arch = "wasm32"))]
    fn custom_prompts_dir() -> CoreResult<PathBuf> {
        use directories::ProjectDirs;
        if let Some(proj_dirs) = ProjectDirs::from("com", "openrustbooks", "openrustbooks") {
            Ok(proj_dirs.config_dir().join("prompts"))
        } else {
            Err(CoreError::internal("Could not determine config directory"))
        }
    }

    /// Load custom templates from a directory
    #[cfg(not(target_arch = "wasm32"))]
    fn load_custom_from_dir(&mut self, dir: &PathBuf) -> CoreResult<()> {
        if !dir.exists() {
            return Ok(());
        }

        let mut paths = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("hbs") {
                paths.push(path);
            }
        }
        paths.sort();

        for path in paths {
            let content = read_template_file_bounded(&path, MAX_PROMPT_TEMPLATE_BYTES)?;
            let Some(prompt_type) = custom_template_prompt_type(&content, &path) else {
                continue;
            };
            if let Ok(template) = self.parse_template(prompt_type, &content) {
                self.custom_templates.insert(template.id.clone(), template);
            }
        }
        Ok(())
    }

    /// Register a built-in template
    fn register_builtin(&mut self, prompt_type: PromptType, content: &str) -> CoreResult<()> {
        let template = self.parse_template(prompt_type, content)?;
        self.templates.insert(prompt_type, template);
        Ok(())
    }

    /// Parse template from string (supports TOML front matter + Handlebars body)
    fn parse_template(&self, prompt_type: PromptType, content: &str) -> CoreResult<PromptTemplate> {
        // Try to parse as TOML with front matter
        if content.starts_with("---") {
            let lines: Vec<&str> = content.lines().collect();
            for (i, line) in lines.iter().enumerate().skip(1) {
                if *line == "---" {
                    let front_matter = lines[1..i].join("\n");
                    let body = lines[i + 1..].join("\n");
                    let mut template: PromptTemplate = toml::from_str(&front_matter)?;
                    template.user_prompt_template = body;
                    template.prompt_type = prompt_type;
                    return Ok(template);
                }
            }
        }

        // Fallback: simple template with defaults
        Ok(PromptTemplate {
            id: format!("builtin-{:?}", prompt_type).to_lowercase(),
            prompt_type,
            version: "1.0.0".to_string(),
            system_prompt: Self::default_system_prompt(prompt_type).to_string(),
            user_prompt_template: content.to_string(),
            description: format!("Built-in {:?} template", prompt_type),
            tags: vec!["builtin".to_string()],
        })
    }

    /// Default system prompts for each type
    fn default_system_prompt(prompt_type: PromptType) -> &'static str {
        match prompt_type {
            PromptType::Generate => {
                "You are a Markdown expert. Generate clean, well-structured Markdown that passes markdownlint validation. Use proper heading hierarchy, consistent list markers, fenced code blocks with languages, and valid links."
            }
            PromptType::Refine => {
                "You are a Markdown editor. Improve the given Markdown according to the user's instructions while maintaining valid markdownlint compliance. Preserve the original structure unless explicitly asked to change it."
            }
            PromptType::Table => {
                "You are a data-to-Markdown converter. Convert the provided data into a well-formatted GitHub Flavored Markdown table with proper alignment and escaping."
            }
            PromptType::FrontMatter => {
                "You are a document metadata expert. Generate appropriate YAML front matter for the given document content. Include title, description, tags, date, and any other relevant metadata."
            }
            PromptType::Summarize => {
                "You are a technical writer. Create a concise Markdown summary of the provided content with key points as a bullet list."
            }
            PromptType::Translate => {
                "You are a translator. Translate the Markdown content to the target language while preserving all Markdown formatting, code blocks, and structure."
            }
            PromptType::ExplainCode => {
                "You are a code educator. Explain the provided code in clear Markdown with headings, code blocks, and step-by-step breakdowns."
            }
        }
    }

    /// Render a prompt for the given type and variables
    pub fn render(
        &self,
        prompt_type: PromptType,
        variables: PromptVariables,
    ) -> CoreResult<String> {
        let template = self
            .custom_templates
            .values()
            .find(|t| t.prompt_type == prompt_type)
            .or_else(|| self.templates.get(&prompt_type))
            .ok_or_else(|| CoreError::ai_pipeline(format!("No template for {:?}", prompt_type)))?;

        let result = render_template(&template.user_prompt_template, &variables)?;

        // Prepend system prompt
        let full_prompt = format!("{}\n\n---\n\n{}", template.system_prompt, result);

        Ok(full_prompt)
    }

    /// Get a template by type
    pub fn get_template(&self, prompt_type: PromptType) -> Option<&PromptTemplate> {
        self.custom_templates
            .values()
            .find(|t| t.prompt_type == prompt_type)
            .or_else(|| self.templates.get(&prompt_type))
    }

    /// List all available templates
    pub fn list_templates(&self) -> Vec<&PromptTemplate> {
        self.templates
            .values()
            .chain(self.custom_templates.values())
            .collect()
    }

    /// Add a custom template
    pub fn add_custom(&mut self, template: PromptTemplate) {
        self.custom_templates.insert(template.id.clone(), template);
    }
}

/// カスタム `.hbs` テンプレート 1 ファイルあたりの読み取り上限（1 MiB）。
#[cfg(not(target_arch = "wasm32"))]
const MAX_PROMPT_TEMPLATE_BYTES: u64 = 1024 * 1024;

/// カスタム `.hbs` テンプレートを単一の開いたファイルハンドル上で上限付き読み取りする。
///
/// `file.metadata().len()` による事前拒否と `Read::take(max_bytes + 1)` による
/// 有界読み取りを組み合わせ、巨大ファイルや読み取り中の増大によるメモリ枯渇を防ぐ。
#[cfg(not(target_arch = "wasm32"))]
fn read_template_file_bounded(path: &Path, max_bytes: u64) -> CoreResult<String> {
    use std::io::Read;

    let link_meta = std::fs::symlink_metadata(path)?;
    if link_meta.file_type().is_symlink() {
        return Err(CoreError::validation(
            "Prompt template symlinks are not allowed",
        ));
    }
    if !link_meta.file_type().is_file() {
        return Err(CoreError::validation(
            "Prompt template must be a regular file",
        ));
    }

    let file = std::fs::File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(CoreError::validation(
            "Prompt template must be a regular file",
        ));
    }
    if metadata.len() > max_bytes {
        return Err(CoreError::validation(format!(
            "Prompt template exceeds maximum allowed size of {max_bytes} bytes"
        )));
    }

    let mut bytes = Vec::new();
    let mut limited = file.take(max_bytes.saturating_add(1));
    limited.read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(CoreError::validation(format!(
            "Prompt template exceeds maximum allowed size of {max_bytes} bytes"
        )));
    }

    String::from_utf8(bytes)
        .map_err(|error| CoreError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, error)))
}

/// カスタム `.hbs` ファイルの種別を決める。TOML front matter の
/// `prompt_type` を優先し、無い場合はファイル名ステムから推定する。
/// どちらからも決まらなければ `None` とし、呼び出し側はファイルを無視する。
#[cfg(not(target_arch = "wasm32"))]
fn custom_template_prompt_type(content: &str, path: &Path) -> Option<PromptType> {
    #[derive(Deserialize)]
    struct FrontMatterPromptType {
        prompt_type: PromptType,
    }

    if content.starts_with("---") {
        let lines: Vec<&str> = content.lines().collect();
        for (index, line) in lines.iter().enumerate().skip(1) {
            if *line == "---" {
                let front_matter = lines[1..index].join("\n");
                if let Ok(parsed) = toml::from_str::<FrontMatterPromptType>(&front_matter) {
                    return Some(parsed.prompt_type);
                }
                break;
            }
        }
    }

    match path.file_stem().and_then(|stem| stem.to_str()) {
        Some("generate") => Some(PromptType::Generate),
        Some("refine") => Some(PromptType::Refine),
        Some("table") => Some(PromptType::Table),
        Some("frontmatter" | "front_matter") => Some(PromptType::FrontMatter),
        Some("summarize") => Some(PromptType::Summarize),
        Some("translate") => Some(PromptType::Translate),
        Some("explain_code" | "explain-code") => Some(PromptType::ExplainCode),
        _ => None,
    }
}

/// `{{#if ...}}` ブロック 1 件分の状態。
///
/// `condition` は親の有効状態まで含めた判定結果であり、`{{else}}` のときに
/// 反転するのはこの値だけであるため、親が無効な範囲は常に無効になる。
struct IfFrame {
    parent_active: bool,
    condition: bool,
    in_else: bool,
}

impl IfFrame {
    fn is_active(&self) -> bool {
        self.parent_active && (self.condition ^ self.in_else)
    }
}

fn frames_active(frames: &[IfFrame]) -> bool {
    frames.last().is_none_or(IfFrame::is_active)
}

/// 変数名から表示用文字列を得る。未知の名前と `null` は `None`（空文字扱い）。
///
/// 文字列の `extra` 値はそのまま出力し、配列・オブジェクトは JSON 文字列で
/// 出力する（従来の順次置換と同じ表示）。
fn lookup_variable(name: &str, variables: &PromptVariables) -> Option<String> {
    match name {
        "user_prompt" => Some(variables.user_prompt.clone()),
        "current_content" => Some(variables.current_content.clone()),
        "attempt" => Some(variables.attempt.to_string()),
        "context" => variables.context.clone(),
        "template" => variables.template.clone(),
        _ => match variables.extra.get(name)? {
            serde_json::Value::String(value) => Some(value.clone()),
            serde_json::Value::Null => None,
            other => Some(serde_json::to_string(other).unwrap_or_default()),
        },
    }
}

/// `{{#if name}}` の真理値。空文字列・`0`・空配列・空オブジェクト・
/// `false`・`null`・未知の名前は偽、それ以外は真とする。
fn variable_is_truthy(name: &str, variables: &PromptVariables) -> bool {
    match name {
        "attempt" => variables.attempt != 0,
        "user_prompt" => !variables.user_prompt.is_empty(),
        "current_content" => !variables.current_content.is_empty(),
        "context" => variables
            .context
            .as_deref()
            .is_some_and(|value| !value.is_empty()),
        "template" => variables
            .template
            .as_deref()
            .is_some_and(|value| !value.is_empty()),
        _ => match variables.extra.get(name) {
            None | Some(serde_json::Value::Null) => false,
            Some(serde_json::Value::Bool(value)) => *value,
            Some(serde_json::Value::String(value)) => !value.is_empty(),
            Some(serde_json::Value::Number(value)) => {
                if let Some(int) = value.as_i64() {
                    int != 0
                } else if let Some(uint) = value.as_u64() {
                    uint != 0
                } else {
                    value.as_f64().is_some_and(|float| float != 0.0)
                }
            }
            Some(serde_json::Value::Array(value)) => !value.is_empty(),
            Some(serde_json::Value::Object(value)) => !value.is_empty(),
        },
    }
}

/// テンプレート本文を 1 パスで描画する。
///
/// 対応する構文は `{{name}}` / `{{{name}}}` の変数出力と、任意に入れ子に
/// できる `{{#if name}}...{{else}}...{{/if}}` ブロックだけである。置換した
/// 値は出力へそのまま積まれ、二度と走査されないため、変数値に含まれる
/// `{{...}}` 文字列が後続の置換で展開されることはない。プロンプトは HTML
/// ではなく平文であるため、HTML エスケープも行わない。閉じタグの無い
/// ブロック・タグ、対応する開始タグの無い `{{else}}` / `{{/if}}`、未知の
/// ブロックヘルパーはエラーとして拒否する（fail-closed）。
fn render_template(template: &str, variables: &PromptVariables) -> CoreResult<String> {
    let mut output = String::with_capacity(template.len());
    let mut frames: Vec<IfFrame> = Vec::new();
    let mut rest = template;

    while let Some(start) = rest.find("{{") {
        if frames_active(&frames) {
            output.push_str(&rest[..start]);
        }
        let after_open = &rest[start + 2..];
        let (inner, after_tag) = if let Some(stripped) = after_open.strip_prefix('{') {
            let end = stripped
                .find("}}}")
                .ok_or_else(|| CoreError::ai_pipeline("Unclosed template tag"))?;
            (stripped[..end].trim(), &stripped[end + 3..])
        } else {
            let end = after_open
                .find("}}")
                .ok_or_else(|| CoreError::ai_pipeline("Unclosed template tag"))?;
            (after_open[..end].trim(), &after_open[end + 2..])
        };

        let if_argument = inner
            .strip_prefix("#if")
            .filter(|_| inner.len() == 3 || inner[3..].starts_with(|ch: char| ch.is_whitespace()));
        if let Some(argument) = if_argument {
            let name = argument.trim();
            if name.is_empty() || name.chars().any(|ch| ch.is_whitespace()) {
                return Err(CoreError::ai_pipeline(format!(
                    "Invalid #if argument: {name:?}"
                )));
            }
            let parent_active = frames_active(&frames);
            frames.push(IfFrame {
                parent_active,
                condition: parent_active && variable_is_truthy(name, variables),
                in_else: false,
            });
        } else if inner == "else" {
            let frame = frames
                .last_mut()
                .ok_or_else(|| CoreError::ai_pipeline("{{else}} without {{#if}}"))?;
            if frame.in_else {
                return Err(CoreError::ai_pipeline(
                    "Duplicate {{else}} in {{#if}} block",
                ));
            }
            frame.in_else = true;
        } else if inner == "/if" {
            if frames.pop().is_none() {
                return Err(CoreError::ai_pipeline("{{/if}} without {{#if}}"));
            }
        } else if inner.starts_with('#') {
            return Err(CoreError::ai_pipeline(format!(
                "Unsupported template block: {inner:?}"
            )));
        } else if inner.starts_with('/') {
            return Err(CoreError::ai_pipeline(format!(
                "Unexpected closing template tag: {inner:?}"
            )));
        } else {
            if inner.is_empty() || inner.chars().any(|ch| ch.is_whitespace()) {
                return Err(CoreError::ai_pipeline(format!(
                    "Invalid template expression: {inner:?}"
                )));
            }
            if frames_active(&frames)
                && let Some(value) = lookup_variable(inner, variables)
            {
                output.push_str(&value);
            }
        }
        rest = after_tag;
    }

    if frames_active(&frames) {
        output.push_str(rest);
    }
    if !frames.is_empty() {
        return Err(CoreError::ai_pipeline("Unclosed {{#if}} block in template"));
    }
    Ok(output)
}

/// Global registry instance
static REGISTRY: OnceLock<PromptRegistry> = OnceLock::new();

/// Get the global prompt registry
pub fn global_registry() -> &'static PromptRegistry {
    REGISTRY.get_or_init(|| {
        #[cfg(not(target_arch = "wasm32"))]
        let loaded = PromptRegistry::load().or_else(|err| {
            tracing::warn!(
                error = %err,
                "Failed to load custom prompt templates; falling back to built-in templates"
            );
            PromptRegistry::with_builtins()
        });
        #[cfg(target_arch = "wasm32")]
        let loaded = PromptRegistry::with_builtins();
        loaded.expect("Failed to load built-in prompt registry")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_TYPES: [PromptType; 7] = [
        PromptType::Generate,
        PromptType::Refine,
        PromptType::Table,
        PromptType::FrontMatter,
        PromptType::Summarize,
        PromptType::Translate,
        PromptType::ExplainCode,
    ];

    #[test]
    fn builtins_register_all_prompt_types() {
        let registry = PromptRegistry::with_builtins().expect("組み込みテンプレートは読み込める");
        for prompt_type in ALL_TYPES {
            assert!(
                registry.get_template(prompt_type).is_some(),
                "{prompt_type:?} が登録されていない"
            );
        }
        assert_eq!(registry.list_templates().len(), ALL_TYPES.len());
    }

    #[test]
    fn builtin_system_prompts_are_not_empty() {
        let registry = PromptRegistry::with_builtins().expect("組み込みテンプレートは読み込める");
        for prompt_type in ALL_TYPES {
            let template = registry
                .get_template(prompt_type)
                .expect("テンプレートは登録済み");
            assert!(
                !template.system_prompt.trim().is_empty(),
                "{prompt_type:?} の system_prompt が空"
            );
        }
    }

    #[test]
    fn render_starts_with_system_prompt() {
        let registry = PromptRegistry::with_builtins().expect("組み込みテンプレートは読み込める");
        for prompt_type in ALL_TYPES {
            let rendered = registry
                .render(prompt_type, PromptVariables::default())
                .expect("描画できる");
            let system_prompt = &registry
                .get_template(prompt_type)
                .expect("テンプレートは登録済み")
                .system_prompt;
            assert!(
                rendered.starts_with(system_prompt),
                "{prompt_type:?} の出力先頭に system_prompt がない"
            );
            assert_eq!(
                rendered.matches(system_prompt).count(),
                1,
                "{prompt_type:?} の system_prompt が重複している"
            );
        }
    }

    fn custom_template(prompt_type: PromptType, system_prompt: &str, body: &str) -> PromptTemplate {
        PromptTemplate {
            id: format!("custom-{:?}", prompt_type).to_lowercase(),
            prompt_type,
            version: "1.0.0".to_string(),
            system_prompt: system_prompt.to_string(),
            user_prompt_template: body.to_string(),
            description: "test template".to_string(),
            tags: vec![],
        }
    }

    #[test]
    fn render_generate_evaluates_context_and_template_if_blocks() {
        let registry = PromptRegistry::with_builtins().expect("組み込みテンプレートは読み込める");

        let without = registry
            .render(
                PromptType::Generate,
                PromptVariables {
                    user_prompt: "hello".to_string(),
                    ..Default::default()
                },
            )
            .expect("描画できる");
        assert!(without.contains("hello"), "{without}");
        assert!(!without.contains("Context:"), "{without}");
        assert!(!without.contains("Template to follow:"), "{without}");
        assert!(!without.contains("{{"), "{without}");
        assert!(!without.contains("}}"), "{without}");

        let with = registry
            .render(
                PromptType::Generate,
                PromptVariables {
                    user_prompt: "hello".to_string(),
                    context: Some("some context".to_string()),
                    template: Some("some template".to_string()),
                    ..Default::default()
                },
            )
            .expect("描画できる");
        assert!(with.contains("Context:\nsome context"), "{with}");
        assert!(
            with.contains("Template to follow:\nsome template"),
            "{with}"
        );
        assert!(!with.contains("{{"), "{with}");
    }

    #[test]
    fn render_refine_attempt_zero_omits_lint_notice() {
        let registry = PromptRegistry::with_builtins().expect("組み込みテンプレートは読み込める");
        let rendered = registry
            .render(
                PromptType::Refine,
                PromptVariables {
                    user_prompt: "fix it".to_string(),
                    current_content: "# Title".to_string(),
                    attempt: 0,
                    ..Default::default()
                },
            )
            .expect("描画できる");
        assert!(
            !rendered.contains("Previous attempt had lint issues"),
            "{rendered}"
        );
        assert!(!rendered.contains("{{"), "{rendered}");
        assert!(!rendered.contains("}}"), "{rendered}");
    }

    #[test]
    fn render_refine_attempt_positive_includes_lint_notice() {
        let registry = PromptRegistry::with_builtins().expect("組み込みテンプレートは読み込める");
        let rendered = registry
            .render(
                PromptType::Refine,
                PromptVariables {
                    user_prompt: "fix it".to_string(),
                    current_content: "# Title".to_string(),
                    attempt: 2,
                    ..Default::default()
                },
            )
            .expect("描画できる");
        assert!(
            rendered.contains("Previous attempt had lint issues"),
            "{rendered}"
        );
        assert!(!rendered.contains("{{"), "{rendered}");
    }

    #[test]
    fn render_does_not_expand_placeholders_inside_user_values() {
        let registry = PromptRegistry::with_builtins().expect("組み込みテンプレートは読み込める");
        let rendered = registry
            .render(
                PromptType::Refine,
                PromptVariables {
                    user_prompt: "{{current_content}} {{#if attempt}}INJECTED{{/if}}".to_string(),
                    current_content: "REAL_CONTENT".to_string(),
                    attempt: 1,
                    ..Default::default()
                },
            )
            .expect("描画できる");
        assert_eq!(
            rendered.matches("{{current_content}}").count(),
            1,
            "{rendered}"
        );
        assert_eq!(rendered.matches("REAL_CONTENT").count(), 1, "{rendered}");
        assert!(
            rendered.contains("{{#if attempt}}INJECTED{{/if}}"),
            "{rendered}"
        );
        assert_eq!(rendered.matches("INJECTED").count(), 1, "{rendered}");
    }

    #[test]
    fn render_builtin_templates_leave_no_unevaluated_tags() {
        let registry = PromptRegistry::with_builtins().expect("組み込みテンプレートは読み込める");
        for prompt_type in ALL_TYPES {
            let rendered = registry
                .render(prompt_type, PromptVariables::default())
                .expect("描画できる");
            assert!(!rendered.contains("{{"), "{prompt_type:?}: {rendered}");
            assert!(!rendered.contains("}}"), "{prompt_type:?}: {rendered}");
        }
    }

    #[test]
    fn render_table_if_blocks_follow_extra_array_emptiness() {
        let registry = PromptRegistry::with_builtins().expect("組み込みテンプレートは読み込める");
        let mut empty_extra = HashMap::new();
        empty_extra.insert("headers".to_string(), serde_json::json!([]));
        let without = registry
            .render(
                PromptType::Table,
                PromptVariables {
                    user_prompt: "a,b".to_string(),
                    extra: empty_extra,
                    ..Default::default()
                },
            )
            .expect("描画できる");
        assert!(!without.contains("Use these column headers:"), "{without}");

        let mut filled_extra = HashMap::new();
        filled_extra.insert("headers".to_string(), serde_json::json!(["a", "b"]));
        let with = registry
            .render(
                PromptType::Table,
                PromptVariables {
                    user_prompt: "a,b".to_string(),
                    extra: filled_extra,
                    ..Default::default()
                },
            )
            .expect("描画できる");
        assert!(with.contains("Use these column headers:"), "{with}");
        assert!(!with.contains("{{"), "{with}");
    }

    #[test]
    fn render_custom_template_takes_priority_over_builtin() {
        let mut registry =
            PromptRegistry::with_builtins().expect("組み込みテンプレートは読み込める");
        registry.add_custom(custom_template(
            PromptType::Generate,
            "CUSTOM SYSTEM",
            "Custom body: {{user_prompt}}",
        ));
        assert_eq!(
            registry
                .get_template(PromptType::Generate)
                .map(|t| t.id.as_str()),
            Some("custom-generate")
        );
        let rendered = registry
            .render(
                PromptType::Generate,
                PromptVariables {
                    user_prompt: "hi".to_string(),
                    ..Default::default()
                },
            )
            .expect("描画できる");
        assert!(rendered.starts_with("CUSTOM SYSTEM"), "{rendered}");
        assert!(rendered.contains("Custom body: hi"), "{rendered}");
        assert!(
            !rendered.contains("Generate only the Markdown content"),
            "{rendered}"
        );
    }

    #[test]
    fn render_nested_if_and_else_blocks() {
        let mut registry =
            PromptRegistry::with_builtins().expect("組み込みテンプレートは読み込める");
        registry.add_custom(custom_template(
            PromptType::Generate,
            "SYS",
            "{{#if context}}A{{#if user_prompt}}B{{else}}C{{/if}}{{else}}D{{/if}}",
        ));
        let both = registry
            .render(
                PromptType::Generate,
                PromptVariables {
                    user_prompt: "x".to_string(),
                    context: Some("ctx".to_string()),
                    ..Default::default()
                },
            )
            .expect("描画できる");
        assert!(both.ends_with("AB"), "{both}");

        let inner_else = registry
            .render(
                PromptType::Generate,
                PromptVariables {
                    context: Some("ctx".to_string()),
                    ..Default::default()
                },
            )
            .expect("描画できる");
        assert!(inner_else.ends_with("AC"), "{inner_else}");

        let outer_else = registry
            .render(PromptType::Generate, PromptVariables::default())
            .expect("描画できる");
        assert!(outer_else.ends_with("D"), "{outer_else}");
    }

    #[test]
    fn render_rejects_unclosed_and_stray_if_tags() {
        let mut registry =
            PromptRegistry::with_builtins().expect("組み込みテンプレートは読み込める");
        registry.add_custom(custom_template(
            PromptType::Generate,
            "SYS",
            "{{#if context}}never closed",
        ));
        assert!(
            registry
                .render(PromptType::Generate, PromptVariables::default())
                .is_err()
        );

        registry.add_custom(custom_template(PromptType::Refine, "SYS", "stray {{/if}}"));
        assert!(
            registry
                .render(PromptType::Refine, PromptVariables::default())
                .is_err()
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn load_custom_from_dir_parses_hbs_front_matter_template() {
        let dir = std::env::temp_dir().join(format!(
            "openrustbooks-prompt-test-{}-custom-hbs",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("テスト用ディレクトリを作成できる");
        std::fs::write(
            dir.join("generate.hbs"),
            "---\nid = \"custom-from-file\"\nprompt_type = \"generate\"\nversion = \"1.0.0\"\nsystem_prompt = \"FILE SYSTEM\"\nuser_prompt_template = \"\"\ndescription = \"custom\"\ntags = []\n---\nFile body: {{user_prompt}}\n",
        )
        .expect("カスタムテンプレートを書き込める");

        let mut registry =
            PromptRegistry::with_builtins().expect("組み込みテンプレートは読み込める");
        registry
            .load_custom_from_dir(&dir)
            .expect("カスタムを読み込める");
        let rendered = registry
            .render(
                PromptType::Generate,
                PromptVariables {
                    user_prompt: "hi".to_string(),
                    ..Default::default()
                },
            )
            .expect("描画できる");
        assert!(rendered.starts_with("FILE SYSTEM"), "{rendered}");
        assert!(rendered.contains("File body: hi"), "{rendered}");
        assert!(
            !rendered.contains("Generate only the Markdown content"),
            "{rendered}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn read_template_file_bounded_enforces_size_limit() {
        let dir = std::env::temp_dir().join(format!(
            "openrustbooks-prompt-test-{}-bounded",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("テスト用ディレクトリを作成できる");
        let path = dir.join("generate.hbs");
        std::fs::write(&path, "0123456789").expect("テンプレートを書き込める");

        let exact = read_template_file_bounded(&path, 10).expect("上限ちょうどは読み込める");
        assert_eq!(exact, "0123456789");

        let err = read_template_file_bounded(&path, 9).expect_err("1 バイト超過は拒否される");
        assert!(matches!(err, CoreError::Validation(_)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn load_custom_from_dir_rejects_oversized_hbs_template() {
        let dir = std::env::temp_dir().join(format!(
            "openrustbooks-prompt-test-{}-oversized",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("テスト用ディレクトリを作成できる");
        let oversized = vec![b'a'; (MAX_PROMPT_TEMPLATE_BYTES as usize) + 1];
        std::fs::write(dir.join("generate.hbs"), oversized).expect("巨大テンプレートを書き込める");

        let mut registry =
            PromptRegistry::with_builtins().expect("組み込みテンプレートは読み込める");
        let err = registry
            .load_custom_from_dir(&dir)
            .expect_err("上限超過のテンプレートは拒否される");
        assert!(matches!(err, CoreError::Validation(_)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    async fn service_new_succeeds_with_ai_enabled() {
        use crate::ai_markdown::AiMarkdownService;
        use crate::config::AppConfig;

        let mut config = AppConfig::default();
        config.ai.enabled = true;
        // Ollama は初期化時に HTTP 要求を行わず、ローカル設定だけで生成できる。
        config.ai.default_provider = "ollama".to_string();
        AiMarkdownService::new(&config)
            .await
            .expect("AI 有効設定でサービスを初期化できる");
    }

    #[test]
    fn custom_template_selection_and_listing_are_deterministic() {
        let mut registry =
            PromptRegistry::with_builtins().expect("組み込みテンプレートは読み込める");
        let mut t_z = custom_template(PromptType::Generate, "SYS-Z", "body-z");
        t_z.id = "custom-z".to_string();
        let mut t_a = custom_template(PromptType::Generate, "SYS-A", "body-a");
        t_a.id = "custom-a".to_string();
        let mut t_m = custom_template(PromptType::Generate, "SYS-M", "body-m");
        t_m.id = "custom-m".to_string();

        registry.add_custom(t_z);
        registry.add_custom(t_a);
        registry.add_custom(t_m);

        // BTreeMap により id の昇順先頭 ("custom-a") が常に選ばれる。
        assert_eq!(
            registry
                .get_template(PromptType::Generate)
                .map(|t| t.id.as_str()),
            Some("custom-a")
        );

        let custom_ids: Vec<&str> = registry
            .list_templates()
            .into_iter()
            .skip(ALL_TYPES.len())
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(custom_ids, vec!["custom-a", "custom-m", "custom-z"]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn read_template_file_bounded_rejects_non_regular_file() {
        let dir = std::env::temp_dir().join(format!(
            "openrustbooks-prompt-test-{}-non-regular",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let subdir_hbs = dir.join("generate.hbs");
        std::fs::create_dir_all(&subdir_hbs).expect("テスト用ディレクトリを作成できる");

        let err = read_template_file_bounded(&subdir_hbs, MAX_PROMPT_TEMPLATE_BYTES)
            .expect_err("通常ファイルでないパスは拒否される");
        assert!(matches!(err, CoreError::Validation(_)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[test]
    fn read_template_file_bounded_rejects_symlink() {
        use std::os::unix::fs::symlink;

        let dir = std::env::temp_dir().join(format!(
            "openrustbooks-prompt-test-{}-symlink",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("テスト用ディレクトリを作成できる");
        let target = dir.join("real.txt");
        std::fs::write(&target, "hello").expect("ターゲットを作成できる");
        let link = dir.join("generate.hbs");
        symlink(&target, &link).expect("シンボリックリンクを作成できる");

        let err = read_template_file_bounded(&link, MAX_PROMPT_TEMPLATE_BYTES)
            .expect_err("シンボリックリンクは拒否される");
        assert!(matches!(err, CoreError::Validation(_)));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
