use std::fs;
use std::path::PathBuf;

use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
pub struct FileConfig {
    pub default: Option<String>,
    pub color: Option<bool>,
    pub color_mode: Option<String>,
    pub charset: Option<String>,
    pub chars: Option<String>,
    pub theme: Option<String>,
    pub gradient: Option<Vec<String>>,
    pub fps: Option<u32>,
    pub invert: Option<bool>,
    pub fill: Option<bool>,
    pub font: Option<String>,
}

pub fn config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("tty-fx").join("config.toml"))
}

pub fn load_config() -> Result<FileConfig, String> {
    let Some(path) = config_path() else {
        return Ok(FileConfig::default());
    };
    if !path.exists() {
        return Ok(FileConfig::default());
    }
    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("не удалось прочитать {}: {e}", path.display()))?;
    toml::from_str(&raw).map_err(|e| format!("ошибка в {}: {e}", path.display()))
}

pub fn write_default_config() -> Result<PathBuf, String> {
    let path = config_path().ok_or_else(|| "не удалось определить каталог конфигов".to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("не удалось создать {}: {e}", parent.display()))?;
    }
    let sample = r##"# Конфиг tty-fx
default = "fire"
color = true
color_mode = "auto" # auto, truecolor, 256, 16, mono
charset = "ascii"   # ascii, dense, blocks, braille
fps = 30
invert = false
fill = false

# Своя строка символов от тёмного к светлому:
# chars = " .:-=+*#%@"

# Готовая тема (gruvbox, catppuccin, nord, amber, phosphor, fire, ocean):
# theme = "amber"

# Или свой градиент из hex-цветов (от 1 цвета и больше):
# gradient = ["#282828", "#d79921", "#fbf1c7"]

# Свой TTF/OTF шрифт для echotype (по умолчанию берётся системный):
# font = "/usr/share/fonts/TTF/OpenSans-Bold.ttf"
"##;
    fs::write(&path, sample).map_err(|e| format!("не удалось записать {}: {e}", path.display()))?;
    Ok(path)
}
