use std::collections::HashMap;
use std::path::{Path, PathBuf};

use kdl::{KdlDocument, KdlError, KdlNode};

use crate::app::PasteShortcut;

pub struct Config {
    pub source: Option<String>,
    pub language: Option<String>,
    pub default_paste: PasteShortcut,
    app_paste: HashMap<String, PasteShortcut>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            source: None,
            language: None,
            default_paste: PasteShortcut::default(),
            app_paste: HashMap::new(),
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let content = match std::fs::read_to_string(path) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(_) => {
                return Err(ConfigError {
                    path: path.to_path_buf(),
                    line: 1,
                    message: "Couldn't read configuration file.".to_string(),
                });
            }
        };
        Self::parse(&content, path)
    }

    pub fn parse(content: &str, path: &Path) -> Result<Self, ConfigError> {
        let document = KdlDocument::parse(content).map_err(|error| parse_error(&error, path))?;
        let mut config = Self::default();
        for node in document.nodes() {
            parse_node(node, content, path, &mut config)?;
        }
        Ok(config)
    }

    pub fn paste_for(&self, app_id: &str) -> PasteShortcut {
        self.app_paste
            .get(app_id)
            .copied()
            .unwrap_or(self.default_paste)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    pub path: PathBuf,
    pub line: usize,
    pub message: String,
}

impl ConfigError {
    pub fn message(&self) -> String {
        format!("{}:{}: {}", self.path.display(), self.line, self.message)
    }
}

fn parse_node(
    node: &KdlNode,
    content: &str,
    path: &Path,
    config: &mut Config,
) -> Result<(), ConfigError> {
    let name = node.name().value();
    match name {
        "source" => {
            config.source = Some(parse_single_string(node, content, path, "source")?);
        }
        "language" => {
            let value = parse_single_string(node, content, path, "language")?;
            if value.trim().is_empty() {
                return Err(node_error(
                    node,
                    content,
                    path,
                    "Language hint cannot be empty.",
                ));
            }
            config.language = Some(value);
        }
        "paste" => {
            let value = parse_single_string(node, content, path, "paste")?;
            config.default_paste = PasteShortcut::parse(&value)
                .map_err(|message| node_error(node, content, path, message))?;
        }
        "app" => parse_app(node, content, path, config)?,
        _ => {
            return Err(node_error(
                node,
                content,
                path,
                format!("Unknown setting '{name}'."),
            ));
        }
    }
    Ok(())
}

fn parse_app(
    node: &KdlNode,
    content: &str,
    path: &Path,
    config: &mut Config,
) -> Result<(), ConfigError> {
    if node.entries().len() != 1 {
        return Err(node_error(
            node,
            content,
            path,
            "Setting 'app' expects one app_id string.",
        ));
    }
    let Some(app_id) = node.get(0).and_then(|value| value.as_string()) else {
        return Err(node_error(
            node,
            content,
            path,
            "Setting 'app' expects one app_id string.",
        ));
    };
    if app_id.is_empty() {
        return Err(node_error(node, content, path, "App id cannot be empty."));
    }
    let Some(children) = node.children() else {
        return Err(node_error(
            node,
            content,
            path,
            "App rule needs a paste shortcut.",
        ));
    };
    let mut shortcut = None;
    for child in children.nodes() {
        if child.name().value() != "paste" {
            return Err(node_error(
                child,
                content,
                path,
                format!("Unknown app setting '{}'.", child.name().value()),
            ));
        }
        let value = parse_single_string(child, content, path, "paste")?;
        shortcut = Some(
            PasteShortcut::parse(&value)
                .map_err(|message| node_error(child, content, path, message))?,
        );
    }
    let Some(shortcut) = shortcut else {
        return Err(node_error(
            node,
            content,
            path,
            "App rule needs a paste shortcut.",
        ));
    };
    if config.app_paste.contains_key(app_id) {
        return Err(node_error(
            node,
            content,
            path,
            format!("Duplicate app rule for '{app_id}'."),
        ));
    }
    config.app_paste.insert(app_id.to_string(), shortcut);
    Ok(())
}

fn parse_single_string(
    node: &KdlNode,
    content: &str,
    path: &Path,
    setting: &str,
) -> Result<String, ConfigError> {
    if node.children().is_some() {
        return Err(node_error(
            node,
            content,
            path,
            format!("Setting '{setting}' does not accept a block."),
        ));
    }
    if node.entries().len() != 1 {
        return Err(node_error(
            node,
            content,
            path,
            format!("Setting '{setting}' expects one string value."),
        ));
    }
    let Some(value) = node.get(0).and_then(|value| value.as_string()) else {
        return Err(node_error(
            node,
            content,
            path,
            format!("Setting '{setting}' expects one string value."),
        ));
    };
    Ok(value.to_string())
}

fn parse_error(error: &KdlError, path: &Path) -> ConfigError {
    let diagnostic = error.diagnostics.first();
    let line = diagnostic
        .map(|diagnostic| line_of(&error.input, diagnostic.span.offset()))
        .unwrap_or(1);
    let message = diagnostic
        .and_then(|diagnostic| diagnostic.message.clone())
        .unwrap_or_else(|| "Invalid KDL syntax.".to_string());
    ConfigError {
        path: path.to_path_buf(),
        line,
        message,
    }
}

fn node_error(
    node: &KdlNode,
    content: &str,
    path: &Path,
    message: impl Into<String>,
) -> ConfigError {
    ConfigError {
        path: path.to_path_buf(),
        line: line_of(content, node.span().offset()),
        message: message.into(),
    }
}

fn line_of(content: &str, offset: usize) -> usize {
    content
        .chars()
        .take(offset)
        .filter(|character| *character == '\n')
        .count()
        + 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Key;

    fn parse(content: &str) -> Result<Config, ConfigError> {
        Config::parse(content, Path::new("config.kdl"))
    }

    #[test]
    fn empty_config_uses_defaults() {
        let config = parse("").unwrap();

        assert!(config.source.is_none());
        assert!(config.language.is_none());
        assert_eq!(config.paste_for("Alacritty"), PasteShortcut::default());
    }

    #[test]
    fn terminal_override_applies_only_to_matching_app_id() {
        let config =
            parse("paste \"Ctrl+V\"\napp \"Alacritty\" {\n    paste \"Ctrl+Shift+V\"\n}\n")
                .unwrap();

        assert_eq!(config.paste_for("Alacritty").key, Key::Letter('V'));
        assert!(config.paste_for("Alacritty").modifiers.shift);
        assert!(!config.paste_for("foot").modifiers.shift);
    }

    #[test]
    fn malformed_config_reports_line() {
        let error = parse("source \"mic\"\npaste \"Ctrl+V\n").err().unwrap();

        assert_eq!(error.line, 2);
        assert_eq!(error.path, PathBuf::from("config.kdl"));
    }

    #[test]
    fn invalid_shortcut_reports_line() {
        let error = parse("source \"mic\"\npaste \"V\"\n").err().unwrap();

        assert_eq!(error.line, 2);
        assert!(error.message.contains("modifier"));
    }

    #[test]
    fn unknown_setting_reports_line() {
        let error = parse("source \"mic\"\nunknown \"value\"\n").err().unwrap();

        assert_eq!(error.line, 2);
        assert!(error.message.contains("Unknown setting"));
    }
}
