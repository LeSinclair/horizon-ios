//! **Mod settings on touch** (the launcher's mod page › Settings): a built-in mod's settings,
//! edited with toggles, − / + and text fields instead of a file editor.
//!
//! Where they come from, in the instance's folder:
//! - `horizon-mods/.horizon-mod-data/<id>/<key>`: the native settings API's files (one value
//!   each, `Game::native_set_setting`);
//! - `config/<id>*.json`: the top level's true/false, numbers and text;
//! - `config/<id>*.toml|properties|cfg|txt`: `key = value` (or `key=value`, `key: value`) lines.
//!
//! Each change is written at once, keeping the rest of the file as it was.
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    /// The number and whether it is whole (steps of 1, else 0.1).
    Number(f64, bool),
    Text(String),
}

impl Value {
    fn parse(raw: &str) -> Self {
        let t = raw.trim();
        match t {
            "true" => return Value::Bool(true),
            "false" => return Value::Bool(false),
            _ => {}
        }
        if let Ok(n) = t.parse::<f64>()
            && n.is_finite()
        {
            return Value::Number(n, !t.contains(['.', 'e', 'E']));
        }
        Value::Text(unquote(t).to_owned())
    }
    /// As written into a key file or a line (`quoted`: text in double quotes, as TOML wants).
    fn text(&self, quoted: bool) -> String {
        match self {
            Value::Bool(b) => b.to_string(),
            Value::Number(n, true) => format!("{}", n.round() as i64),
            Value::Number(n, false) => {
                let s = format!("{n:.3}");
                let s = s.trim_end_matches('0');
                if s.ends_with('.') { format!("{s}0") } else { s.to_owned() }
            }
            Value::Text(t) if quoted => format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\"")),
            Value::Text(t) => t.clone(),
        }
    }
    /// What the row shows.
    pub fn shown(&self) -> String {
        match self {
            Value::Bool(true) => "On".into(),
            Value::Bool(false) => "Off".into(),
            other => other.text(false),
        }
    }
    /// One step up or down for a number.
    pub fn stepped(&self, up: bool) -> Self {
        match self {
            Value::Number(n, whole) => {
                let step = if *whole { 1.0 } else { 0.1 };
                let v = if up { n + step } else { n - step };
                Value::Number(if *whole { v.round() } else { (v * 1000.0).round() / 1000.0 }, *whole)
            }
            other => other.clone(),
        }
    }
}

fn unquote(t: &str) -> &str {
    t.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or(t)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// A file holding just the value.
    KeyFile,
    Json,
    /// `key = value` lines; `quoted` when the value was in quotes.
    Line { quoted: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    file: PathBuf,
    kind: Kind,
    pub key: String,
    pub value: Value,
}

impl Entry {
    /// "key" or "file › key" for a config file's.
    pub fn label(&self) -> String {
        let name = self.key.replace(['_', '-'], " ");
        match self.kind {
            Kind::KeyFile => name,
            _ => {
                let file = self.file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                format!("{name}  ({file})")
            }
        }
    }
}

/// Mod `id`'s settings in the instance folder `dir`.
pub fn load(dir: &Path, id: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    let data = dir.join("horizon-mods").join(".horizon-mod-data").join(id);
    let mut keys: Vec<PathBuf> = fs::read_dir(&data).into_iter().flatten().flatten().map(|e| e.path()).collect();
    keys.sort();
    for path in keys {
        let small = fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= 256);
        let Some(key) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if !small || key.starts_with('.') {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if text.trim().lines().count() > 1 {
            continue;
        }
        out.push(Entry { value: Value::parse(&text), file: path, kind: Kind::KeyFile, key });
    }
    let mut files: Vec<PathBuf> = fs::read_dir(dir.join("config"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_stem().is_some_and(|s| {
                    let s = s.to_string_lossy();
                    s == id || s.starts_with(&format!("{id}-")) || s.starts_with(&format!("{id}_"))
                })
        })
        .collect();
    files.sort();
    for file in files {
        let ext = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        match ext.as_str() {
            "json" => {
                let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(&text) else {
                    continue;
                };
                for (key, v) in map {
                    let value = match v {
                        serde_json::Value::Bool(b) => Value::Bool(b),
                        serde_json::Value::Number(n) => Value::Number(n.as_f64().unwrap_or(0.0), n.is_i64() || n.is_u64()),
                        serde_json::Value::String(s) => Value::Text(s),
                        _ => continue,
                    };
                    out.push(Entry { file: file.clone(), kind: Kind::Json, key, value });
                }
            }
            "toml" | "properties" | "cfg" | "txt" => {
                for line in text.lines() {
                    if let Some((key, raw)) = split_line(line) {
                        let quoted = raw.trim().starts_with('"');
                        out.push(Entry {
                            file: file.clone(),
                            kind: Kind::Line { quoted },
                            key: key.to_owned(),
                            value: Value::parse(raw),
                        });
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// A `key = value` line's key and value (comments, sections and arrays are none).
fn split_line(line: &str) -> Option<(&str, &str)> {
    let t = line.trim();
    if t.is_empty() || t.starts_with(['#', ';', '[', '!']) {
        return None;
    }
    let at = t.find(['=', ':'])?;
    let (key, value) = (t[..at].trim(), t[at + 1..].trim());
    let simple = !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || "_-.".contains(c));
    (simple && !value.starts_with(['[', '{'])).then_some((key, value))
}

/// Write `value` for `entry` (its file keeps everything else).
pub fn set(entry: &mut Entry, value: Value) -> Result<(), String> {
    match entry.kind {
        Kind::KeyFile => fs::write(&entry.file, value.text(false)).map_err(|e| e.to_string())?,
        Kind::Json => {
            let text = fs::read_to_string(&entry.file).map_err(|e| e.to_string())?;
            let mut json: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let new = match &value {
                Value::Bool(b) => serde_json::Value::Bool(*b),
                Value::Number(n, true) => serde_json::Value::from(n.round() as i64),
                Value::Number(n, false) => serde_json::Value::from(*n),
                Value::Text(t) => serde_json::Value::String(t.clone()),
            };
            json[&entry.key] = new;
            let out = serde_json::to_string_pretty(&json).map_err(|e| e.to_string())?;
            fs::write(&entry.file, out + "\n").map_err(|e| e.to_string())?;
        }
        Kind::Line { quoted } => {
            let text = fs::read_to_string(&entry.file).map_err(|e| e.to_string())?;
            let mut done = false;
            let lines: Vec<String> = text
                .lines()
                .map(|line| {
                    if done || split_line(line).is_none_or(|(k, _)| k != entry.key) {
                        return line.to_owned();
                    }
                    done = true;
                    let at = line.find(['=', ':']).unwrap_or(line.len());
                    let (head, rest) = line.split_at(at);
                    let sep = &rest[..1];
                    let pad = if rest[1..].starts_with(' ') { " " } else { "" };
                    format!("{head}{sep}{pad}{}", value.text(quoted && matches!(value, Value::Text(_))))
                })
                .collect();
            let mut out = lines.join("\n");
            if text.ends_with('\n') {
                out.push('\n');
            }
            fs::write(&entry.file, out).map_err(|e| e.to_string())?;
        }
    }
    entry.value = value;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_every_kind() {
        let dir = std::env::temp_dir().join(format!("horizon-mod-config-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let data = dir.join("horizon-mods/.horizon-mod-data/hud");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(dir.join("config")).unwrap();
        fs::write(data.join("scale"), "2").unwrap();
        fs::write(dir.join("config/hud.json"), r#"{"shown": true, "alpha": 0.5, "name": "x", "list": [1]}"#).unwrap();
        fs::write(dir.join("config/hud-client.toml"), "# c\n[s]\nspeed = 1.5\ntitle = \"Hi\"\n").unwrap();
        fs::write(dir.join("config/other.json"), "{\"a\": 1}").unwrap();
        let mut all = load(&dir, "hud");
        let keys: Vec<&str> = all.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(keys, ["scale", "speed", "title", "alpha", "name", "shown"]);
        assert_eq!(all[0].value, Value::Number(2.0, true));
        let up = all[0].value.stepped(true);
        set(&mut all[0], up).unwrap();
        assert_eq!(fs::read_to_string(data.join("scale")).unwrap(), "3");
        set(&mut all[5], Value::Bool(false)).unwrap();
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("config/hud.json")).unwrap()).unwrap();
        assert_eq!(json["shown"], false);
        assert_eq!(json["list"][0], 1);
        let faster = all[1].value.stepped(true);
        set(&mut all[1], faster).unwrap();
        set(&mut all[2], Value::Text("Yo".into())).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("config/hud-client.toml")).unwrap(),
            "# c\n[s]\nspeed = 1.6\ntitle = \"Yo\"\n"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
