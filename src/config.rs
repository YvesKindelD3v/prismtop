//! Optional settings from `$XDG_CONFIG_HOME/prismtop/config.toml`.

use std::path::PathBuf;

use serde::Deserialize;

#[derive(Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub theme: String,
    pub fps: u16,
    pub interval_ms: u64,
    pub animations: bool,
    pub gpu: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: "prism".into(),
            fps: 60,
            interval_ms: 1000,
            animations: true,
            gpu: true,
        }
    }
}

fn path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    Some(base.join("prismtop/config.toml"))
}

pub fn load() -> Result<Config, String> {
    let Some(path) = path() else {
        return Ok(Config::default());
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_files_keep_defaults_and_typos_fail() {
        let c: Config = toml::from_str("theme = \"ember\"").unwrap();
        assert_eq!((c.theme.as_str(), c.fps, c.gpu), ("ember", 60, true));
        assert!(toml::from_str::<Config>("fsp = 30").is_err());
    }
}
