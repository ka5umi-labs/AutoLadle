//! Windows CJK and monospace font selection for crisp HiDPI rendering.
use std::path::{Path, PathBuf};

fn windows_fonts_dir() -> PathBuf {
    std::env::var_os("WINDIR")
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join("Fonts")
}

fn select_font(
    dir: &Path,
    candidates: &[(&str, &'static str)],
    fallback: &'static str,
) -> &'static str {
    for &(file, family) in candidates {
        if dir.join(file).is_file() {
            return family;
        }
    }
    fallback
}

/// Prefer Microsoft YaHei UI for crisp Windows Chinese rendering without embedding multi-MB fonts.
pub(super) fn detect_ui_font() -> &'static str {
    let dir = windows_fonts_dir();
    select_font(
        &dir,
        &[
            ("msyh.ttc", "Microsoft YaHei UI"),
            ("msyh.ttf", "Microsoft YaHei"),
            ("Deng.ttf", "DengXian"),
            ("simhei.ttf", "SimHei"),
        ],
        "Microsoft YaHei UI",
    )
}

const DISPLAY_FONT_CANDIDATES: &[(&str, &str)] = &[
    ("SegUIVar.ttf", "Segoe UI Variable"),
    ("CascadiaMono.ttf", "Cascadia Mono"),
    ("consola.ttf", "Consolas"),
];

pub(super) fn detect_mono_font() -> &'static str {
    let dir = windows_fonts_dir();
    select_font(
        &dir,
        &[
            ("CascadiaMono.ttf", "Cascadia Mono"),
            ("consola.ttf", "Consolas"),
        ],
        "Consolas",
    )
}

/// Prefer Segoe UI Variable for crisp Argus-style KPI numerals and metric readouts.
pub(super) fn detect_display_font() -> &'static str {
    let dir = windows_fonts_dir();
    select_font(&dir, DISPLAY_FONT_CANDIDATES, "Microsoft YaHei UI")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_first_present_font_or_fallback() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let candidates = &[
            ("msyh.ttc", "Microsoft YaHei UI"),
            ("Deng.ttf", "DengXian"),
            ("simhei.ttf", "SimHei"),
        ];
        assert_eq!(
            select_font(dir.path(), candidates, "FallbackFont"),
            "FallbackFont"
        );
        std::fs::write(dir.path().join("Deng.ttf"), b"stub")?;
        assert_eq!(
            select_font(dir.path(), candidates, "FallbackFont"),
            "DengXian"
        );
        std::fs::write(dir.path().join("msyh.ttc"), b"stub")?;
        assert_eq!(
            select_font(dir.path(), candidates, "FallbackFont"),
            "Microsoft YaHei UI"
        );
        Ok(())
    }

    #[test]
    fn selects_display_font_with_segoe_variable_priority() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        assert_eq!(
            select_font(dir.path(), DISPLAY_FONT_CANDIDATES, "Microsoft YaHei UI"),
            "Microsoft YaHei UI"
        );
        std::fs::write(dir.path().join("CascadiaMono.ttf"), b"stub")?;
        assert_eq!(
            select_font(dir.path(), DISPLAY_FONT_CANDIDATES, "Microsoft YaHei UI"),
            "Cascadia Mono"
        );
        std::fs::write(dir.path().join("SegUIVar.ttf"), b"stub")?;
        assert_eq!(
            select_font(dir.path(), DISPLAY_FONT_CANDIDATES, "Microsoft YaHei UI"),
            "Segoe UI Variable"
        );
        Ok(())
    }
}
