//! 纯 Rust DOCX 水印与隐藏内容清理（ZIP + XML）
use crate::common::{output_path, write_output, LogFn, TaskOptions};
use crate::settings::Settings;
use regex::Regex;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub fn clean_docx(src: &Path, opts: &TaskOptions, settings: &Settings, log: &LogFn) -> Result<PathBuf, String> {
    let f = std::fs::File::open(src).map_err(|e| format!("无法打开 DOCX：{}", e))?;
    let mut za = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..za.len() {
        let mut e = za.by_index(i).map_err(|e| e.to_string())?;
        let name = e.name().to_string();
        let mut data = Vec::new();
        e.read_to_end(&mut data).map_err(|e| e.to_string())?;
        entries.push((name, data));
    }

    let keywords = opts.keyword_list(settings);
    let mut hits = Vec::new();
    let mut out_entries = Vec::new();
    for (name, data) in entries {
        if name == "docProps/app.xml" {
            // 同步上游修复：保留 <AppVersion>，避免 Microsoft Word 提示 "unreadable content"
            if let Some(minimal) = preserve_app_version(&data) {
                out_entries.push((name, minimal));
                hits.push("docProps/app.xml 仅保留 AppVersion".into());
            } else {
                hits.push(format!("{} 来源属性", name));
            }
            continue;
        }
        if name.starts_with("customXml/") || name.starts_with("docProps/") {
            hits.push(format!("{} 来源属性", name));
            continue;
        }
        if !name.ends_with(".xml") && !name.ends_with(".rels") {
            out_entries.push((name, data));
            continue;
        }
        let mut text = String::from_utf8_lossy(&data).into_owned();
        let orig = text.clone();
        let is_header = name.starts_with("word/header");
        let is_footer = name.starts_with("word/footer");
        let is_document = name == "word/document.xml";

        // 1) 页眉/页脚水印图形（含 VML / DrawingML 水印）
        if (is_header || is_footer || is_document) && (settings.word_deep || settings.word_remove_header || settings.word_remove_footer) {
            let before = text.len();
            text = strip_watermark_shapes(&text, &keywords);
            if text.len() < before { hits.push(format!("{} 水印图形", name)); }
        }
        // 2) 显式清空页眉/页脚正文
        if (is_header && settings.word_remove_header) || (is_footer && settings.word_remove_footer) {
            let re = Regex::new(r"(?s)<w:t(?:\s[^>]*)?>.*?</w:t>").unwrap();
            text = re.replace_all(&text, "<w:t></w:t>").into_owned();
            hits.push(format!("{} 清空文字", name));
        }
        // 3) 关键词文字水印
        if !keywords.is_empty() {
            let mut count = 0;
            for kw in &keywords {
                let escaped = regex::escape(kw);
                if let Ok(re) = Regex::new(&format!(r"(?is)(<w:t(?:\s[^>]*)?>)([^<]*{})(</w:t>)", escaped)) {
                    let n = re.find_iter(&text).count();
                    if n > 0 {
                        text = re.replace_all(&text, "${1}${3}").into_owned();
                        count += n;
                    }
                }
            }
            if count > 0 { hits.push(format!("{} 关键词文字×{}", name, count)); }
        }
        // 4) 页面背景
        if settings.word_remove_background {
            let re = Regex::new(r#"(?s)<w:background\b[^>]*(?:/>|>.*?</w:background>)"#).unwrap();
            if re.is_match(&text) {
                text = re.replace_all(&text, "").into_owned();
                hits.push(format!("{} 页面背景", name));
            }
            let re2 = Regex::new(r#"(?s)<w:shd\b[^>]*w:fill="[0-9A-Fa-f]{6}"[^>]*/>"#).unwrap();
            if is_document && re2.is_match(&text) {
                text = re2.replace_all(&text, "").into_owned();
                hits.push(format!("{} 背景底纹", name));
            }
        }
        // 5) 隐藏文字（w:vanish）
        if settings.word_deep && text.contains("<w:vanish") {
            let before = text.len();
            text = strip_hidden_runs(&text);
            if text.len() < before { hits.push(format!("{} 隐藏文字", name)); }
        }
        // 6) 修订痕迹 ins/del（深度）
        if settings.word_deep && (text.contains("<w:ins ") || text.contains("<w:del ")) {
            let re = Regex::new(r"(?s)<w:del\b[^>]*>.*?</w:del>").unwrap();
            text = re.replace_all(&text, "").into_owned();
            let re2 = Regex::new(r"(?s)</?w:ins\b[^>]*>").unwrap();
            text = re2.replace_all(&text, "").into_owned();
        }
        if text != orig {
            out_entries.push((name, text.into_bytes()));
        } else {
            out_entries.push((name, data));
        }
    }

    // 重打包 DOCX
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cursor);
        let opts_zip = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in out_entries {
            zw.start_file(&name, opts_zip).map_err(|e| e.to_string())?;
            zw.write_all(&data).map_err(|e| e.to_string())?;
        }
        zw.finish().map_err(|e| e.to_string())?;
    }
    let dst = output_path(src, settings, None);
    write_output(src, &dst, &cursor.into_inner(), settings).map_err(|e| e.to_string())?;
    log(format!("Word-7类+扩展：命中 {} 处（{}）", hits.len(),
        if hits.is_empty() { "未发现明显水印".to_string() } else { hits.iter().take(3).cloned().collect::<Vec<_>>().join("；") }));
    Ok(dst)
}

/// 仅保留 Office 最小 app.xml 中的 <AppVersion>
pub fn preserve_app_version(data: &[u8]) -> Option<Vec<u8>> {
    let text = String::from_utf8_lossy(data);
    let re = Regex::new(r"(?is)<AppVersion[^>]*>([^<]*)</AppVersion>").ok()?;
    let version = re.captures(&text)?.get(1)?.as_str().trim();
    if version.is_empty() { return None; }
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\">\
         <AppVersion>{}</AppVersion></Properties>",
        version.replace('&', "&amp;").replace('<', "&lt;")
    );
    Some(xml.into_bytes())
}

fn strip_watermark_shapes(xml: &str, keywords: &[String]) -> String {
    let mut out = xml.to_string();
    for tag in ["w:pict", "w:drawing", "w:object"] {
        let mut guard = 0;
        loop {
            guard += 1;
            if guard > 200 { break; }
            let open = format!("<{}", tag);
            let Some(start) = out.find(&open) else { break };
            let Some(gt) = out[start..].find('>') else { break };
            let head_end = start + gt + 1;
            let head = &out[start..head_end];
            let self_closing = head.trim_end().ends_with("/>");
            let close = format!("</{}>", tag);
            let end = if self_closing { head_end }
                else if let Some(rel) = out[head_end..].find(&close) { head_end + rel + close.len() }
                else { break };
            let block = &out[start..end];
            let is_wm = block.contains("WaterMark") || block.contains("watermark")
                || block.contains("Watermark") || keywords.iter().any(|k| !k.is_empty() && block.contains(k.as_str()))
                || block.contains("w:position=\"absoluteVertical\"");
            if is_wm {
                out.replace_range(start..end, "");
            } else {
                // 跳过该块，继续搜索后续
                let mut next = out[head_end..].find(&open).map(|i| head_end + i);
                if next.is_none() { break; }
                // 用游标方式避免重复扫描
                let mut cursor = head_end;
                loop {
                    let Some(s) = out[cursor..].find(&open) else { cursor = out.len(); break; };
                    let s = cursor + s;
                    let Some(g) = out[s..].find('>') else { cursor = out.len(); break; };
                    let he = s + g + 1;
                    let cl = if out[s..he].trim_end().ends_with("/>") { he }
                        else if let Some(r) = out[he..].find(&close) { he + r + close.len() }
                        else { out.len() };
                    let b = &out[s..cl];
                    if b.contains("WaterMark") || b.contains("watermark") || b.contains("Watermark")
                        || keywords.iter().any(|k| !k.is_empty() && b.contains(k.as_str()))
                        || b.contains("w:position=\"absoluteVertical\"") {
                        out.replace_range(s..cl, "");
                        next = None;
                        break;
                    }
                    cursor = cl;
                }
                if next.is_none() && cursor >= out.len() { break; }
            }
        }
    }
    let re_vml = Regex::new(r"(?s)<v:shape\b[^>]*WaterMark[^>]*>.*?</v:shape>").unwrap();
    out = re_vml.replace_all(&out, "").into_owned();
    out
}

fn strip_hidden_runs(xml: &str) -> String {
    let mut out = xml.to_string();
    let mut guard = 0;
    while guard < 200 {
        guard += 1;
        let Some(start) = out.find("<w:r ") else { break };
        let Some(gt) = out[start..].find('>') else { break };
        let he = start + gt + 1;
        let Some(rel) = out[he..].find("</w:r>") else { break };
        let end = he + rel + 6;
        if out[start..end].contains("<w:vanish") {
            out.replace_range(start..end, "");
        } else {
            let mut cur = end;
            let mut found = false;
            while let Some(s) = out[cur..].find("<w:r ") {
                let s = cur + s;
                let Some(g) = out[s..].find('>') else { break };
                let h = s + g + 1;
                let Some(r) = out[h..].find("</w:r>") else { break };
                let e = h + r + 6;
                if out[s..e].contains("<w:vanish") {
                    out.replace_range(s..e, "");
                    found = true;
                    break;
                }
                cur = e;
            }
            if !found { break; }
        }
    }
    out
}

pub fn docx_to_plain(src: &Path, format: &str) -> Result<String, String> {
    let f = std::fs::File::open(src).map_err(|e| e.to_string())?;
    let mut za = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    let Ok(mut doc) = za.by_name("word/document.xml") else { return Err("缺少 word/document.xml".into()) };
    let mut xml = String::new();
    doc.read_to_string(&mut xml).map_err(|e| e.to_string())?;
    let paras = Regex::new(r"(?s)<w:p\b[^>]*>(.*?)</w:p>").unwrap();
    let texts = Regex::new(r"(?s)<w:t(?:\s[^>]*)?>(.*?)</w:t>").unwrap();
    let mut lines = Vec::new();
    for p in paras.captures_iter(&xml) {
        let mut line = String::new();
        for t in texts.captures_iter(&p[1]) {
            line.push_str(&unescape_xml(&t[1]));
        }
        if !line.trim().is_empty() { lines.push(line); }
    }
    Ok(match format {
        "html" => {
            let mut s = String::from("<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"></head><body>\n");
            for l in &lines { s.push_str(&format!("<p>{}</p>\n", escape_html(l))); }
            s.push_str("</body></html>\n");
            s
        }
        "md" => lines.join("\n\n") + "\n",
        _ => lines.join("\n") + "\n",
    })
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
fn unescape_xml(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
        .replace("&quot;", "\"").replace("&apos;", "'")
}
