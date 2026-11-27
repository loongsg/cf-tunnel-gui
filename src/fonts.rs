//! 中文字体：优先使用 Windows 系统字体，失败时退回内置子集。

use eframe::egui;

const SUBSET: &[u8] = include_bytes!("../assets/ui-subset.otf");

pub fn install(ctx: &egui::Context, lang: &str) {
    let mut fonts = egui::FontDefinitions::default();

    let (bytes, index, name) = match load_system_font() {
        Some((b, i)) => (b, i, "cjk-sys"),
        None => (SUBSET.to_vec(), 0, "cjk-subset"),
    };

    let mut data = egui::FontData::from_owned(bytes);
    data.index = index;
    fonts.font_data.insert(name.to_owned(), data.into());

    // 中文把 CJK 放最前；英文保留 egui 默认拉丁字体优先，CJK 只作为缺字兜底。
    if lang == "zh-CN" {
        if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            f.insert(0, name.to_owned());
        }
    } else if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        f.push(name.to_owned());
    }
    if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        f.push(name.to_owned());
    }
    ctx.set_fonts(fonts);
}

/// 返回 (字体字节, TTC 索引)。
fn load_system_font() -> Option<(Vec<u8>, u32)> {
    #[cfg(windows)]
    {
        let fonts_dir = std::env::var("WINDIR")
            .map(|w| std::path::PathBuf::from(w).join("Fonts"))
            .unwrap_or_else(|_| std::path::PathBuf::from("C:\\Windows\\Fonts"));
        // 微软雅黑优先（界面字形最合适），其次黑体、宋体、等线。
        let candidates = [
            ("msyh.ttc", 0u32),
            ("msyhbd.ttc", 0),
            ("msyhl.ttc", 0),
            ("simhei.ttf", 0),
            ("simsun.ttc", 0),
            ("Deng.ttf", 0),
            ("simkai.ttf", 0),
        ];
        for (file, index) in candidates {
            let path = fonts_dir.join(file);
            if let Ok(bytes) = std::fs::read(&path) {
                if bytes.len() > 64 * 1024 {
                    return Some((bytes, index));
                }
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}
