//! Line grouping for system OCR.
//!
//! Words on one row become a paragraph line. A larger vertical gap starts a
//! new paragraph. CJK characters are not joined with an ASCII space.

#[derive(Debug, Clone, PartialEq)]
pub struct OcrLine {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

pub fn merge_lines(lines: &[OcrLine]) -> String {
    let mut items: Vec<&OcrLine> = lines
        .iter()
        .filter(|line| !line.text.trim().is_empty())
        .collect();
    items.sort_by(|a, b| {
        a.y.total_cmp(&b.y)
            .then(a.x.total_cmp(&b.x))
            .then(a.text.cmp(&b.text))
    });

    let mut rows: Vec<Vec<&OcrLine>> = Vec::new();
    for item in items {
        let cy = item.y + item.height * 0.5;
        let attach = rows.last().is_some_and(|row| {
            let (mean_cy, mean_h) = row_stats(row);
            let limit = mean_h.max(item.height).max(1.0) * 0.5;
            (cy - mean_cy).abs() <= limit
        });
        if attach {
            rows.last_mut().unwrap().push(item);
        } else {
            rows.push(vec![item]);
        }
    }

    let mut blocks: Vec<(String, f32, f32, f32)> = Vec::new();
    for mut row in rows {
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
        let text = join_pieces(row.iter().map(|line| line.text.as_str()));
        if text.is_empty() {
            continue;
        }
        let top = row.iter().map(|line| line.y).fold(f32::MAX, f32::min);
        let bottom = row
            .iter()
            .map(|line| line.y + line.height)
            .fold(0.0_f32, f32::max);
        let height = row.iter().map(|line| line.height.max(1.0)).sum::<f32>() / row.len() as f32;
        blocks.push((text, top, bottom, height));
    }

    let mut out = String::new();
    for (index, (text, top, _, height)) in blocks.iter().enumerate() {
        if index > 0 {
            let prev = &blocks[index - 1];
            let gap = top - prev.2;
            let limit = prev.3.max(*height).max(1.0) * 0.65;
            if gap > limit {
                out.push_str("\n\n");
            } else {
                let joined = join_pieces([out.as_str(), text.as_str()]);
                out = joined;
                continue;
            }
        }
        out.push_str(text);
    }
    out
}

fn row_stats(row: &[&OcrLine]) -> (f32, f32) {
    let mut cy = 0.0;
    let mut h = 0.0;
    for line in row {
        cy += line.y + line.height * 0.5;
        h += line.height.max(1.0);
    }
    let n = row.len() as f32;
    (cy / n, h / n)
}

pub fn join_pieces<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for part in parts {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let (Some(prev), Some(next)) = (out.chars().last(), part.chars().next()) {
            if !(is_cjk(prev) && is_cjk(next)) {
                out.push(' ');
            }
        }
        out.push_str(part);
    }
    normalize_cjk_spaces(&out)
}

pub fn normalize_cjk_spaces(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == ' ' || ch == '\u{3000}' {
            let prev = out.chars().last();
            let next = chars.get(i + 1).copied();
            if prev.is_some_and(is_cjk) && next.is_some_and(is_cjk) {
                i += 1;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch,
        '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{3040}'..='\u{30FF}'
            | '\u{3000}'..='\u{303F}'
            | '\u{AC00}'..='\u{D7AF}'
            | '\u{FF00}'..='\u{FFEF}'
    )
}

/// BCP-47 tag to the OCR language Tip knows how to ask for.
pub fn canonical_ocr_lang(tag: &str) -> Option<&'static str> {
    let lower = tag.trim().replace('_', "-").to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    if matches!(lower.as_str(), "zh" | "zh-cn" | "zh-sg" | "zh-hans")
        || lower.starts_with("zh-hans-")
        || lower.starts_with("zh-cn-")
    {
        return Some("zh-Hans");
    }
    if matches!(lower.as_str(), "zh-tw" | "zh-hk" | "zh-mo" | "zh-hant")
        || lower.starts_with("zh-hant-")
        || lower.starts_with("zh-tw-")
        || lower.starts_with("zh-hk-")
    {
        return Some("zh-Hant");
    }
    if lower == "en" || lower.starts_with("en-") {
        return Some("en");
    }
    None
}

pub fn ocr_language_label(canonical: &str) -> &'static str {
    match canonical {
        "zh-Hans" => "简体中文",
        "zh-Hant" => "繁体中文",
        "en" => "英语",
        _ => "该语言",
    }
}

pub fn ocr_pack_missing_message(canonical: Option<&str>) -> String {
    let how = "请打开「设置 → 时间和语言 → 语言」，点该语言的「选项」，下载「光学字符识别」。Windows 11 在「设置 → 时间和语言 → 语言和区域」。装好后重新截图。";
    match canonical {
        Some(lang) => format!(
            "没有安装「{}」的光学字符识别。{how}",
            ocr_language_label(lang)
        ),
        None => format!(
            "没有可用的光学字符识别语言。请打开「设置 → 时间和语言 → 语言」，添加语言后进入「选项」，下载「光学字符识别」。Windows 11 在「设置 → 时间和语言 → 语言和区域」。装好后重新截图。"
        ),
    }
}

/// Pick an installed recognizer tag.
///
/// `preference` is `auto`, `zh-Hans`, `zh-Hant`, or `en`. `profile` is the
/// user's language list. `available` is what the OCR engine can actually run.
/// `auto` prefers 简体中文, then 英语, then the profile order.
pub fn pick_ocr_language(
    preference: &str,
    profile: &[String],
    available: &[String],
) -> Result<String, String> {
    let preference = preference.trim();
    if preference != "auto" {
        let canonical = canonical_ocr_lang(preference).ok_or_else(|| "识别语言无效".to_string())?;
        return best_tag(canonical, available)
            .map(str::to_string)
            .ok_or_else(|| ocr_pack_missing_message(Some(canonical)));
    }

    let profile_canonical: Vec<&str> = profile
        .iter()
        .filter_map(|tag| canonical_ocr_lang(tag))
        .collect();
    for preferred in ["zh-Hans", "en"] {
        if profile_canonical.contains(&preferred) {
            if let Some(tag) = best_tag(preferred, available) {
                return Ok(tag.to_string());
            }
        }
    }
    for canonical in &profile_canonical {
        if let Some(tag) = best_tag(canonical, available) {
            return Ok(tag.to_string());
        }
    }
    if profile_canonical.is_empty() {
        for preferred in ["zh-Hans", "en"] {
            if let Some(tag) = best_tag(preferred, available) {
                return Ok(tag.to_string());
            }
        }
    }
    Err(ocr_pack_missing_message(None))
}

fn best_tag<'a>(canonical: &str, available: &'a [String]) -> Option<&'a str> {
    let mut matches: Vec<&String> = available
        .iter()
        .filter(|tag| canonical_ocr_lang(tag) == Some(canonical))
        .collect();
    matches.sort_by_key(|tag| {
        let rank = match tag.as_str() {
            "zh-Hans" | "en-US" | "zh-Hant" => 0,
            "zh-CN" | "en" | "zh-TW" => 1,
            _ => 2,
        };
        (rank, tag.len(), tag.as_str())
    });
    matches.first().map(|tag| tag.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: f32, y: f32, w: f32, h: f32) -> OcrLine {
        OcrLine {
            text: text.into(),
            x,
            y,
            width: w,
            height: h,
        }
    }

    #[test]
    fn cjk_words_on_one_row_have_no_space_and_english_keeps_one() {
        let text = merge_lines(&[
            line("你", 0.0, 0.0, 20.0, 20.0),
            line("好", 22.0, 1.0, 20.0, 20.0),
        ]);
        assert_eq!(text, "你好");
        let text = merge_lines(&[
            line("Hello", 0.0, 0.0, 40.0, 20.0),
            line("world", 48.0, 0.0, 50.0, 20.0),
        ]);
        assert_eq!(text, "Hello world");
        assert_eq!(normalize_cjk_spaces("你 好"), "你好");
        assert_eq!(normalize_cjk_spaces("Hello 世界"), "Hello 世界");
        assert_eq!(join_pieces(["Hello", "世界"]), "Hello 世界");
    }

    #[test]
    fn close_wrapped_lines_merge_and_a_gap_keeps_a_paragraph() {
        let text = merge_lines(&[
            line("今天天气不错", 0.0, 0.0, 80.0, 20.0),
            line("适合出门", 0.0, 24.0, 60.0, 20.0),
        ]);
        assert_eq!(text, "今天天气不错适合出门");
        let text = merge_lines(&[
            line("第一段", 0.0, 0.0, 40.0, 20.0),
            line("第二段", 0.0, 50.0, 40.0, 20.0),
        ]);
        assert_eq!(text, "第一段\n\n第二段");
        let text = merge_lines(&[line("你 好", 0.0, 0.0, 40.0, 20.0)]);
        assert_eq!(text, "你好");
    }

    #[test]
    fn auto_prefers_simplified_chinese_then_english() {
        let profile = vec!["en-US".into(), "zh-Hans".into()];
        let available = vec!["en-US".into(), "zh-Hans".into()];
        assert_eq!(
            pick_ocr_language("auto", &profile, &available).unwrap(),
            "zh-Hans"
        );

        let english_only = vec!["en-US".into()];
        assert_eq!(
            pick_ocr_language("auto", &english_only, &available).unwrap(),
            "en-US"
        );

        assert_eq!(
            pick_ocr_language("auto", &["fr-FR".into()], &["en-US".into()]).unwrap(),
            "en-US"
        );
        let err = pick_ocr_language("auto", &["fr-FR".into()], &["ja".into()]).unwrap_err();
        assert!(err.contains("光学字符识别"));
        assert!(err.contains("语言"));

        let missing = pick_ocr_language("zh-Hans", &[], &["en-US".into()]).unwrap_err();
        assert!(missing.contains("简体中文"));
        assert!(missing.contains("光学字符识别"));

        assert_eq!(
            pick_ocr_language("en", &[], &["en-GB".into(), "en-US".into()]).unwrap(),
            "en-US"
        );
        assert_eq!(canonical_ocr_lang("zh-CN"), Some("zh-Hans"));
        assert_eq!(canonical_ocr_lang("zh-TW"), Some("zh-Hant"));
    }
}
