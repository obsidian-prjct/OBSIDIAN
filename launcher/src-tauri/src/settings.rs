use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::Path,
};

use anyhow::{Context, Result, ensure};
use serde::Serialize;

#[allow(dead_code)]
#[path = "../../../crates/larp-game/src/settings.rs"]
mod title;
pub use title::{Page, SETTINGS};

pub type Values = BTreeMap<String, String>;
pub const DEFAULT: &str = "default";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Definition {
    key: &'static str,
    label: &'static str,
    description: &'static str,
    choices: Vec<&'static str>,
    default_detail: Option<&'static str>,
    advanced: bool,
    launch_only: bool,
}

pub fn definitions() -> Vec<Definition> {
    SETTINGS
        .iter()
        .filter(|def| !def.ini_only())
        .map(|def| Definition {
            key: def.key,
            label: def.label,
            description: def.about,
            choices: def.choices.iter().map(|choice| choice.text).collect(),
            default_detail: def.target.layer_default(),
            advanced: def.page == Page::Untested,
            launch_only: def.at_launch(),
        })
        .collect()
}

fn entry(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.starts_with([';', '#', '[']) {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    Some((key.trim(), value.split([';', '#']).next()?.trim()))
}

fn parse_value(def: &title::Setting, value: &str) -> Option<&'static str> {
    if value.eq_ignore_ascii_case(DEFAULT) {
        return Some(DEFAULT);
    }
    def.choices
        .iter()
        .find(|choice| choice.text.eq_ignore_ascii_case(value))
        .or_else(|| {
            let number = value.parse::<f64>().ok()?;
            def.choices
                .iter()
                .find(|choice| (choice.value - number).abs() < 1e-4)
        })
        .map(|choice| choice.text)
}

fn parse(text: &str) -> Values {
    let mut values = Values::new();
    for (key, value) in text
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(entry)
    {
        if let Some(def) = SETTINGS
            .iter()
            .find(|def| !def.at_launch() && !def.ini_only() && def.key == key)
            && let Some(value) = parse_value(def, value)
        {
            if value == DEFAULT {
                values.remove(key);
            } else {
                values.insert(key.into(), value.into());
            }
        }
    }
    values
}

pub fn read_optional(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error).with_context(|| format!("Reading {}", path.display())),
    }
}

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .context("Destination has no parent directory")?;
    fs::create_dir_all(parent).with_context(|| format!("Creating {}", parent.display()))?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    file.persist(path)
        .with_context(|| format!("Replacing {}", path.display()))?;
    Ok(())
}

pub fn path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("7952987A").join("settings").join("settings.ini")
}

fn legacy_path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("7952987A").join("settings.ini")
}

fn read_settings(data_dir: &Path) -> Result<String> {
    let current = path(data_dir);
    if current.is_file() {
        read_optional(&current)
    } else {
        // Read the previous flat location without moving or deleting it.
        read_optional(&legacy_path(data_dir))
    }
}

pub fn load(data_dir: &Path) -> Result<Values> {
    Ok(parse(&read_settings(data_dir)?))
}

fn comment_only(line: &str) -> Option<String> {
    let (_, value) = line.split_once('=')?;
    let i = value.find([';', '#'])?;
    let leading = &line[..line.len() - line.trim_start().len()];
    Some(format!("{leading}{}", &value[i..]))
}

fn rewrite(text: &str, changes: &Values) -> Result<String> {
    let defs: HashMap<_, _> = SETTINGS
        .iter()
        .filter(|def| !def.ini_only())
        .map(|def| (def.key, def))
        .collect();
    for (key, value) in changes {
        let def = defs
            .get(key.as_str())
            .with_context(|| format!("Unknown setting {key}"))?;
        ensure!(!def.at_launch(), "{key} is a launch setting");
        ensure!(
            value == DEFAULT || def.choices.iter().any(|choice| choice.text == value),
            "Invalid value for {}",
            def.label
        );
    }

    let (bom, source) = text
        .strip_prefix('\u{feff}')
        .map_or(("", text), |source| ("\u{feff}", source));
    let newline = if source.contains("\r\n") || source.is_empty() {
        "\r\n"
    } else {
        "\n"
    };
    let lines: Vec<_> = source.lines().collect();
    let last: HashMap<_, _> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, line)| entry(line).map(|(key, _)| (key, i)))
        .collect();
    let mut explicit_defaults = HashSet::new();
    for (key, value) in lines.iter().filter_map(|line| entry(line)) {
        if let Some(def) = defs.get(key)
            && let Some(value) = parse_value(def, value)
        {
            if value == DEFAULT {
                explicit_defaults.insert(key);
            } else {
                explicit_defaults.remove(key);
            }
        }
    }
    let mut written = HashSet::new();
    let mut out = Vec::with_capacity(lines.len() + changes.len());
    for (i, line) in lines.into_iter().enumerate() {
        let Some((key, value)) = entry(line) else {
            out.push(line.to_owned());
            continue;
        };
        let Some(def) = defs.get(key) else {
            out.push(line.to_owned());
            continue;
        };

        if let Some(new) = changes.get(key) {
            if new != DEFAULT && last.get(key) == Some(&i) {
                let (prefix, value) = line.split_once('=').unwrap();
                let after_indent = value.trim_start();
                let whitespace = &value[..value.len() - after_indent.len()];
                let suffix = after_indent.find([';', '#']).map_or("", |pos| {
                    let start = after_indent[..pos].trim_end().len();
                    &after_indent[start..]
                });
                let suffix = if suffix.starts_with([';', '#']) {
                    format!(" {suffix}")
                } else {
                    suffix.to_owned()
                };
                out.push(format!("{prefix}={whitespace}{new}{suffix}"));
                written.insert(key);
            } else if let Some(comment) = comment_only(line) {
                out.push(comment);
            }
        } else if def.at_launch()
            || explicit_defaults.contains(key)
            || value.eq_ignore_ascii_case(DEFAULT)
        {
            if let Some(comment) = comment_only(line) {
                out.push(comment);
            }
        } else {
            out.push(line.to_owned());
        }
    }

    for (page, section) in [(Page::Picture, "picture"), (Page::Untested, "untested")] {
        let additions: Vec<_> = SETTINGS
            .iter()
            .filter_map(|def| {
                let value = changes.get(def.key)?;
                (def.page == page && value != DEFAULT && !written.contains(def.key))
                    .then(|| format!("{} = {value}", def.key))
            })
            .collect();
        if additions.is_empty() {
            continue;
        }
        let header = format!("[{section}]");
        if let Some(start) = out
            .iter()
            .rposition(|line| line.trim().eq_ignore_ascii_case(&header))
        {
            let end = out[start + 1..]
                .iter()
                .position(|line| line.trim_start().starts_with('['))
                .map_or(out.len(), |next| start + 1 + next);
            let after = (start + 1..end)
                .rev()
                .find(|i| entry(&out[*i]).is_some())
                .unwrap_or(start);
            out.splice(after + 1..after + 1, additions);
        } else {
            if out.last().is_some_and(|line| !line.is_empty()) {
                out.push(String::new());
            }
            out.push(header);
            out.extend(additions);
        }
    }

    if out.is_empty() {
        return Ok(bom.to_owned());
    }
    Ok(format!("{bom}{}{newline}", out.join(newline)))
}

pub fn save(data_dir: &Path, changes: &Values) -> Result<Values> {
    let path = path(data_dir);
    // If this is an older install, carry its existing settings forward into
    // the new settings/ folder. The legacy file remains untouched as a backup.
    let before = read_settings(data_dir)?;
    let after = rewrite(&before, changes)?;
    if before != after || !path.exists() {
        atomic_write(&path, after.as_bytes())?;
    }
    Ok(parse(&after))
}

/// Whether a regular VODKA/legacy data root contains a settings file we can read.
pub fn has_importable_settings(data_dir: &Path) -> bool {
    [path(data_dir), legacy_path(data_dir)].iter().any(|candidate| {
        fs::symlink_metadata(candidate).is_ok_and(|metadata| {
            metadata.is_file() && !metadata.file_type().is_symlink()
        })
    })
}

/// Import only settings understood by this OBSIDIAN build. The source remains read-only;
/// existing OBSIDIAN settings are backed up before compatible values are merged.
pub fn import_from(source_data_dir: &Path, target_data_dir: &Path) -> Result<usize> {
    let source = [path(source_data_dir), legacy_path(source_data_dir)]
        .into_iter()
        .find(|candidate| {
            fs::symlink_metadata(candidate).is_ok_and(|metadata| {
                metadata.is_file() && !metadata.file_type().is_symlink()
            })
        })
        .context("No regular VODKA settings.ini file was found")?;
    let source_text = fs::read_to_string(&source)
        .with_context(|| format!("Reading VODKA settings from {}", source.display()))?;
    let imported = parse(&source_text);
    ensure!(
        !imported.is_empty(),
        "The VODKA settings file contains no settings compatible with this OBSIDIAN version"
    );

    let destination = path(target_data_dir);
    let previous = if destination.exists() {
        Some(destination.clone())
    } else if legacy_path(target_data_dir).exists() {
        Some(legacy_path(target_data_dir))
    } else {
        None
    };
    if let Some(previous) = previous {
        let metadata = fs::symlink_metadata(&previous)?;
        ensure!(
            metadata.is_file() && !metadata.file_type().is_symlink(),
            "Refusing to replace a non-regular OBSIDIAN settings file"
        );
        let parent = destination.parent().context("Settings destination has no parent")?;
        fs::create_dir_all(parent)?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let backup = parent.join(format!("settings.ini.backup-{stamp}"));
        fs::copy(&previous, &backup)
            .with_context(|| format!("Backing up OBSIDIAN settings to {}", backup.display()))?;
    }

    let count = imported.len();
    save(target_data_dir, &imported)?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_person_fov_has_a_distinct_default_and_preserves_camera_mode() {
        let key = "first_person_fov";
        let def = definitions().into_iter().find(|d| d.key == key).unwrap();
        assert_eq!(
            def.choices,
            (70..=120).map(|v| v.to_string()).collect::<Vec<_>>()
        );
        let change = |value: &str| Values::from([(key.into(), value.into())]);
        let text = "[picture]\nfirst_person = off\n";
        for value in ["70", "91", "120"] {
            let saved = rewrite(text, &change(value)).unwrap();
            assert_eq!(parse(&saved)[key], value);
            assert_eq!(parse(&saved)["first_person"], "off");
            assert!(!parse(&rewrite(&saved, &change("default")).unwrap()).contains_key(key));
        }
        for invalid in ["69", "121", "90.5", "NaN"] {
            assert!(rewrite(text, &change(invalid)).is_err());
        }
    }

    #[test]
    fn ini_only_warp_is_preserved_but_unavailable_to_the_launcher() {
        let text = "[picture]\nframe_warp = on ; local experiment\n";
        assert!(definitions().iter().all(|d| d.key != "frame_warp"));
        assert!(!parse(text).contains_key("frame_warp"));
        let changes = Values::from([("reflex".into(), "on".into())]);
        assert!(
            rewrite(text, &changes)
                .unwrap()
                .contains("frame_warp = on ; local experiment")
        );
        assert!(rewrite(text, &Values::from([("frame_warp".into(), "on".into())])).is_err());
    }

    #[test]
    fn upscaler_mode_native_loads_by_text_and_number() {
        for line in ["upscaler_mode = native\r\n", "upscaler_mode = 1.0\r\n"] {
            let temp = tempfile::tempdir().unwrap();
            let text = format!("[picture]\r\n{line}");
            atomic_write(&path(temp.path()), text.as_bytes()).unwrap();
            assert_eq!(
                load(temp.path()).unwrap()["upscaler_mode"],
                "native",
                "{line}"
            );
        }
    }

    #[test]
    fn round_trip_preserves_comments_sections_and_f10_edits() {
        let temp = tempfile::tempdir().unwrap();
        let original = concat!(
            "\u{feff}; header\r\n[picture]\r\n",
            "frame_rate = 40 ; cap\r\n",
            "frame_rate = 60 # active\r\n",
            "resolution = 1280x720 ; launch only\r\n",
            "taa = default ; existing note\r\n",
            "upscaler_mode = 0.5\r\n",
            "newer_key = setting\r\n",
            "[untested]\r\n",
            "water_quality = high\r\n",
        );
        atomic_write(&path(temp.path()), original.as_bytes()).unwrap();
        assert_eq!(load(temp.path()).unwrap()["upscaler_mode"], "performance");
        let edits = Values::from([
            ("frame_rate".into(), "30".into()),
            ("motion_blur".into(), "off".into()),
            ("vehicle_hd_count".into(), "4".into()),
        ]);
        let loaded = save(temp.path(), &edits).unwrap();
        let updated = fs::read_to_string(path(temp.path())).unwrap();
        assert!(updated.starts_with("\u{feff}; header\r\n[picture]"));
        for comment in ["; cap", "# active", "; launch only", "; existing note"] {
            assert!(updated.contains(comment));
        }
        assert!(updated.contains("newer_key = setting"));
        assert_eq!(loaded["water_quality"], "high");
        assert_eq!(loaded["frame_rate"], "30");
        assert_eq!(loaded, load(temp.path()).unwrap());
        assert!(!updated.contains("resolution ="));
        assert!(!updated.contains(" = default"));
        assert_eq!(rewrite(&updated, &edits).unwrap(), updated);
    }

    #[test]
    fn vodka_settings_import_is_read_only_and_backs_up_obsidian_settings() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("vodka");
        let target = temp.path().join("obsidian");
        let original_source = "[picture]\\nframe_rate = 45\\nmotion_blur = off\\n";
        let original_target = "[picture]\\nframe_rate = 60\\ntaa = high\\n";
        atomic_write(&path(&source), original_source.as_bytes()).unwrap();
        atomic_write(&path(&target), original_target.as_bytes()).unwrap();

        assert_eq!(import_from(&source, &target).unwrap(), 2);
        assert_eq!(fs::read_to_string(path(&source)).unwrap(), original_source);
        let imported = fs::read_to_string(path(&target)).unwrap();
        assert!(imported.contains("frame_rate = 45"));
        assert!(imported.contains("motion_blur = off"));
        assert!(imported.contains("taa = high"));
        let backups: Vec<_> = fs::read_dir(path(&target).parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("settings.ini.backup-"))
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read_to_string(backups[0].path()).unwrap(), original_target);
    }

    #[test]
    fn legacy_settings_are_read_and_copied_to_the_separate_settings_folder() {
        let temp = tempfile::tempdir().unwrap();
        let legacy = legacy_path(temp.path());
        let current = path(temp.path());
        let original = "[picture]\nframe_rate = 45\n";
        atomic_write(&legacy, original.as_bytes()).unwrap();

        assert_eq!(load(temp.path()).unwrap()["frame_rate"], "45");
        let edits = Values::from([("motion_blur".into(), "off".into())]);
        assert_eq!(save(temp.path(), &edits).unwrap()["motion_blur"], "off");

        assert_eq!(fs::read_to_string(&legacy).unwrap(), original);
        let migrated = fs::read_to_string(&current).unwrap();
        assert!(migrated.contains("frame_rate = 45"));
        assert!(migrated.contains("motion_blur = off"));
        assert_eq!(load(temp.path()).unwrap()["frame_rate"], "45");
    }

    #[test]
    fn removing_a_default_override_does_not_reactivate_a_duplicate() {
        let text = "taa = 1\ntaa = default\n";
        let cleaned = rewrite(text, &Values::new()).unwrap();
        assert!(parse(&cleaned).is_empty());
    }

    #[test]
    fn screen_effect_toggles_round_trip_through_settings_ini() {
        let temp = tempfile::tempdir().unwrap();
        let edits = Values::from([
            ("depth_of_field".into(), "off".into()),
            ("vignette".into(), "off".into()),
            ("aim_vignette".into(), "off".into()),
            ("dark_edges".into(), "off".into()),
            ("heat_haze".into(), "off".into()),
        ]);
        let loaded = save(temp.path(), &edits).unwrap();
        for key in [
            "depth_of_field",
            "vignette",
            "aim_vignette",
            "dark_edges",
            "heat_haze",
        ] {
            assert_eq!(loaded.get(key).map(String::as_str), Some("off"), "{key}");
        }
        assert!(
            rewrite(
                "",
                &Values::from([("resolution".into(), "1920x1080".into())])
            )
            .is_err()
        );
    }
}
