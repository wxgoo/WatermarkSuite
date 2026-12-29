//! 纯 Rust PDF 水印分析与清理（lopdf + FlateDecode）
use crate::common::{norm_to_abs, output_path, write_output, LogFn, TaskOptions};
use crate::settings::Settings;
use lopdf::{Dictionary, Document, ObjectId};
use std::path::{Path, PathBuf};

pub fn analyze_pdf(path: &Path, keywords: &[String]) -> Result<Vec<String>, String> {
    let mut doc = Document::load(path).map_err(|e| format!("无法打开 PDF：{}", e))?;
    let pages = doc.get_pages();
    let mut found = Vec::new();
    for (pnum, pid) in pages.iter() {
        for cid in doc.get_page_contents(*pid) {
            let Ok(obj) = doc.get_object(cid) else { continue };
            let Ok(stream) = obj.as_stream() else { continue };
            let Ok(content) = stream.get_plain_content() else { continue };
            for text in extract_texts(&content) {
                let hit_kw = keywords.iter().any(|k| !k.is_empty() && text.to_lowercase().contains(&k.to_lowercase()));
                if hit_kw || looks_like_watermark(&text) {
                    let line = format!("第{}页 候选水印：{} {}", pnum, text.trim(),
                        if hit_kw { "[关键词]" } else { "[启发式]" });
                    if !found.contains(&line) { found.push(line); }
                }
            }
        }
    }
    if let Ok(info) = doc.trailer.get(b"Info") {
        let s = format!("{:?}", info);
        for k in keywords {
            if !k.is_empty() && s.to_lowercase().contains(&k.to_lowercase()) {
                found.push(format!("元数据命中关键词：{}", k));
            }
        }
    }
    Ok(found)
}

fn looks_like_watermark(text: &str) -> bool {
    let t = text.trim();
    if t.len() < 2 || t.len() > 60 { return false; }
    let alpha = t.chars().filter(|c| c.is_alphabetic()).count() as f32;
    let cjk = t.chars().filter(|c| '\u{4e00}' <= *c && *c <= '\u{9fff}').count() as f32;
    let ratio = (alpha + cjk) / t.chars().count().max(1) as f32;
    ratio > 0.55 && (t.to_lowercase().contains("draft") || t.to_lowercase().contains("sample")
        || t.contains("样稿") || t.contains("内部") || t.contains("水印") || t.contains("保密"))
}

pub fn clean_pdf(src: &Path, dst: &Path, method: &str, opts: &TaskOptions,
                 settings: &Settings, log: &LogFn) -> Result<PathBuf, String> {
    let mut doc = Document::load(src).map_err(|e| format!("无法打开 PDF：{}", e))?;
    let keywords = opts.keyword_list(settings);
    let gray_limit = (settings.pdf_gray_threshold as f32 / 255.0).max(0.1);
    let method = if method.is_empty() { settings.pdf_default_method.clone() } else { method.to_string() };
    let mut chain: Vec<&str> = match method.as_str() {
        "auto" => vec!["stream", "ocg", "opacity", "redact", "metadata"],
        "stream" => vec!["stream"],
        "text" => vec!["text"],
        "color" => vec!["color"],
        "opacity" => vec!["opacity"],
        "ocg" => vec!["ocg"],
        "redact" => vec!["redact"],
        "cover" => vec!["cover"],
        "metadata" => vec!["metadata"],
        "deep" => vec!["stream", "ocg", "opacity", "redact", "metadata", "deep"],
        _ => vec!["stream", "metadata"],
    };
    if method == "auto" && settings.pdf_deep_clean_chain { chain.push("deep"); }
    let mut removed_ops = 0usize;
    let mut covered = 0usize;
    let regions = opts.regions();
    let pages: Vec<(u32, ObjectId)> = doc.get_pages().into_iter().collect();

    for step in &chain {
        match *step {
            "stream" | "text" | "color" | "redact" => {
                for (_, pid) in &pages {
                    let cids = doc.get_page_contents(*pid);
                    for cid in cids {
                        let Ok(obj) = doc.get_object(cid).cloned() else { continue };
                        let Ok(stream) = obj.as_stream() else { continue };
                        let Ok(content) = stream.get_plain_content() else { continue };
                        let filtered = filter_content_stream(&content, &keywords, gray_limit, step);
                        let n = content.len().saturating_sub(filtered.len());
                        if n > 0 {
                            removed_ops += 1;
                            if let Ok(obj_mut) = doc.get_object_mut(cid) {
                                if let Ok(st) = obj_mut.as_stream_mut() {
                                    st.set_plain_content(filtered);
                                    let _ = st.compress();
                                }
                            }
                        }
                    }
                }
            }
            "cover" => {
                if regions.is_empty() { continue; }
                for (_, pid) in &pages {
                    let Ok(page) = doc.get_dictionary(*pid) else { continue };
                    let (pw, ph) = page_media_box(page);
                    let mut overlay = String::from("q 1 1 1 rg\n");
                    for r in &regions {
                        let (x0, y0, x1, y1) = norm_to_abs(r, pw, ph);
                        let x = x0 as f32; let y = ph as f32 - y1 as f32;
                        let w = (x1 - x0).max(1) as f32; let h = (y1 - y0).max(1) as f32;
                        overlay.push_str(&format!("{:.2} {:.2} {:.2} {:.2} re f\n", x, y, w, h));
                        covered += 1;
                    }
                    overlay.push_str("Q\n");
                    let _ = doc.add_page_contents(*pid, overlay.into_bytes());
                }
            }
            "ocg" => {
                if let Ok(cat) = doc.catalog_mut() {
                    cat.remove(b"OCProperties");
                }
            }
            "opacity" => {
                doc.traverse_objects(|obj| {
                    if let Ok(d) = obj.as_dict_mut() {
                        if let Ok(ext) = d.get_mut(b"ExtGState").and_then(|o| o.as_dict_mut()) {
                            let low: Vec<Vec<u8>> = ext.iter().filter(|(_, v)| {
                                v.as_dict().and_then(|g| g.get(b"ca").and_then(|o| o.as_float()))
                                    .map(|a| a < 0.5).unwrap_or(false)
                            }).map(|(k, _)| k.clone()).collect();
                            for k in low { ext.remove(&k); }
                        }
                    }
                });
            }
            "metadata" => {
                doc.traverse_objects(|obj| {
                    if let Ok(d) = obj.as_dict_mut() {
                        for k in [b"/Producer".as_slice(), b"Creator", b"Author", b"Title",
                                  b"Subject", b"Keywords", b"CreationDate", b"ModDate",
                                  b"Metadata", b"PieceInfo", b"OCProperties"] {
                            d.remove(k);
                        }
                    }
                });
                if let Ok(info_id) = doc.trailer.get(b"Info").and_then(|o| o.as_reference()) {
                    if let Ok(info) = doc.get_object_mut(info_id) {
                        if let Ok(d) = info.as_dict_mut() {
                            let keys: Vec<Vec<u8>> = d.iter().map(|(k, _)| k.clone()).collect();
                            for k in keys { d.remove(&k); }
                        }
                    }
                    doc.trailer.remove(b"Info");
                }
            }
            _ => {}
        }
    }

    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).map_err(|e| format!("保存 PDF 失败：{}", e))?;
    let dst = if dst == src { output_path(src, settings, None) } else { dst.to_path_buf() };
    write_output(src, &dst, &bytes, settings).map_err(|e| e.to_string())?;
    log(format!("PDF {} | 命中内容流×{} | 覆盖区域×{} | 关键词×{}",
        chain.join("→"), removed_ops, covered, keywords.len()));
    // 同步上游 v0.7.0：结构重写 + 嵌入图像深清（可选，工具不存在时自动跳过）
    if chain.contains(&"deep") {
        let _ = deep_clean_chain(&dst, log);
    }
    Ok(dst)
}

fn deep_clean_chain(pdf: &Path, log: &LogFn) -> Result<(), String> {
    let tmp_dir = std::env::temp_dir().join(format!("ws_deep_{}", std::process::id()));
    std::fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;
    let mut cur = pdf.to_path_buf();
    let qpdf = crate::video_engine::which("qpdf");
    let gs = crate::video_engine::which("gswin64c")
        .or_else(|| crate::video_engine::which("gswin32c"))
        .or_else(|| crate::video_engine::which("gs"));
    if let Some(ref qpdf) = qpdf {
        let out = tmp_dir.join("linearized.pdf");
        let status = crate::common::no_console(std::process::Command::new(qpdf))
            .args(["--linearize", &cur.to_string_lossy(), &out.to_string_lossy()])
            .status().map_err(|e| e.to_string())?;
        if status.success() && out.exists() && out.metadata().map(|m| m.len()).unwrap_or(0) > 100 {
            std::fs::copy(&out, pdf).map_err(|e| e.to_string())?;
            cur = pdf.to_path_buf();
            log("PDF 深度链：qpdf --linearize 结构重写完成（清除残留元数据 bytes）".into());
        }
    }
    if let Some(ref gs) = gs {
        let out = tmp_dir.join("deep.pdf");
        let status = crate::common::no_console(std::process::Command::new(gs))
            .args(["-sDEVICE=pdfwrite", "-dPDFSETTINGS=/prepress", "-dDetectDuplicateImages=true",
                   "-dCompressFonts=true", "-dNOPAUSE", "-dBATCH", "-q",
                   &format!("-sOutputFile={}", out.to_string_lossy()), &cur.to_string_lossy()])
            .status().map_err(|e| e.to_string())?;
        if status.success() && out.exists() && out.metadata().map(|m| m.len()).unwrap_or(0) > 100 {
            std::fs::copy(&out, pdf).map_err(|e| e.to_string())?;
            log("PDF 深度链：Ghostscript pdfwrite 嵌入图像重编码完成".into());
        }
    }
    if qpdf.is_none() && gs.is_none() {
        log("PDF 深度链：本机未安装 qpdf / Ghostscript，已使用纯 Rust 原生清理结果".into());
    }
    let _ = std::fs::remove_dir_all(&tmp_dir);
    Ok(())
}

fn page_media_box(page: &Dictionary) -> (u32, u32) {
    page.get(b"MediaBox").ok()
        .and_then(|o| o.as_array().ok())
        .and_then(|a| if a.len() >= 4 { Some((a[2].as_float().unwrap_or(595.0), a[3].as_float().unwrap_or(842.0))) } else { None })
        .map(|(w, h)| (w.max(1.0) as u32, h.max(1.0) as u32))
        .unwrap_or((595, 842))
}

/// 过滤内容流中的水印绘制指令
fn filter_content_stream(content: &[u8], keywords: &[String], gray_limit: f32, mode: &str) -> Vec<u8> {
    let text = String::from_utf8_lossy(content);
    let mut out = Vec::with_capacity(content.len());
    let mut cur_gray: f32 = 0.0;
    let mut in_bt = false;
    let mut drop_depth = 0i32;
    for line in text.lines() {
        let t = line.trim();
        if t.ends_with("BDC") && t.contains("/OC") && drop_depth == 0 { drop_depth = 1; continue; }
        if drop_depth > 0 {
            if t.contains("BDC") { drop_depth += 1; }
            if t == "EMC" { drop_depth -= 1; }
            continue;
        }
        if let Some(v) = parse_set_gray(t) { cur_gray = v; }
        let decoded = extract_display_text(t);
        let matched_text = !decoded.is_empty() && keywords.iter()
            .any(|k| !k.is_empty() && decoded.to_lowercase().contains(&k.to_lowercase()));
        let is_light_color = (mode != "text") && cur_gray >= gray_limit;
        let is_text_op = has_text_op(t);
        let remove = match mode {
            "redact" => matched_text || (is_light_color && is_text_op),
            "color" | "stream" => matched_text || (is_light_color && is_text_op),
            "text" => matched_text,
            _ => false,
        };
        if remove { continue; }
        if t == "BT" { in_bt = true; }
        if t == "ET" { in_bt = false; }
        out.extend_from_slice(line.as_bytes());
        out.push(b'\n');
    }
    let _ = in_bt;
    out
}

fn parse_set_gray(t: &str) -> Option<f32> {
    let parts: Vec<&str> = t.split_whitespace().collect();
    let mut last = None;
    for i in 1..parts.len() {
        match parts[i] {
            "g" | "G" => {
                if let Ok(v) = parts[i - 1].parse::<f32>() { last = Some(v); }
            }
            "rg" | "RG" => {
                if i >= 3 {
                    if let (Ok(r), Ok(g), Ok(b)) = (
                        parts[i - 3].parse::<f32>(),
                        parts[i - 2].parse::<f32>(),
                        parts[i - 1].parse::<f32>(),
                    ) {
                        last = Some((r + g + b) / 3.0);
                    }
                }
            }
            _ => {}
        }
    }
    last
}

fn has_text_op(line: &str) -> bool {
    let t = line.trim();
    t.ends_with("Tj") || t.ends_with("TJ") || t.ends_with("'") || t.ends_with("\"")
        || t.contains("Tj") || t.contains("TJ")
}

/// 提取一行中所有 PDF 字符串操作数并解码（支持 [<hex>]TJ / (literal) Tj）
pub fn extract_display_text(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::new();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'<' if i + 1 < bytes.len() && bytes[i + 1] != b'<' => {
                if let Some(end) = bytes[i + 1..].iter().position(|&b| b == b'>') {
                    let token = &line[i..i + 1 + end + 1];
                    out.push_str(&decode_pdf_text(token));
                    i += end + 2;
                } else { break; }
            }
            b'(' => {
                let mut depth = 1usize;
                let mut j = i + 1;
                let mut esc = false;
                while j < bytes.len() && depth > 0 {
                    if esc { esc = false; }
                    else if bytes[j] == b'\\' { esc = true; }
                    else if bytes[j] == b'(' { depth += 1; }
                    else if bytes[j] == b')' { depth -= 1; }
                    j += 1;
                }
                out.push_str(&decode_pdf_text(&line[i..j]));
                i = j;
            }
            _ => i += 1,
        }
    }
    out
}

fn extract_texts(content: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(content);
    let mut out = Vec::new();
    for line in text.lines() {
        if has_text_op(line) {
            let s = extract_display_text(line);
            let s = s.trim().to_string();
            if !s.is_empty() && !out.contains(&s) { out.push(s); }
        }
    }
    out
}

/// 解码 PDF 字面字符串 / 十六进制字符串 / UTF-16BE
pub fn decode_pdf_text(raw: &str) -> String {
    let s = raw.trim();
    let bytes: Vec<u8> = if s.starts_with('(') && s.ends_with(')') {
        let inner = &s[1..s.len() - 1];
        let mut b = Vec::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => b.push(b'\n'),
                    Some('r') => b.push(b'\r'),
                    Some('t') => b.push(b'\t'),
                    Some('b') => b.push(8),
                    Some('f') => b.push(12),
                    Some('(') => b.push(b'('),
                    Some(')') => b.push(b')'),
                    Some('\\') => b.push(b'\\'),
                    Some(d @ '0'..='7') => {
                        let mut oct = String::from(d);
                        for _ in 0..2 {
                            if let Some(o @ '0'..='7') = chars.clone().next() { oct.push(o); chars.next(); }
                        }
                        b.push(u8::from_str_radix(&oct, 8).unwrap_or(0));
                    }
                    Some(x) => b.push(x as u8),
                    None => {}
                }
            } else { b.push(c as u8); }
        }
        b
    } else if s.starts_with('<') && s.ends_with('>') {
        let hex: String = s[1..s.len() - 1].chars().filter(|c| c.is_ascii_hexdigit()).collect();
        (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()).collect()
    } else {
        return String::new();
    };
    decode_pdf_bytes(&bytes)
}

fn decode_pdf_bytes(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u16s: Vec<u16> = bytes[2..].chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u16s);
    }
    if bytes.len() >= 2 && bytes.iter().take(8).any(|&b| b == 0) {
        let u16s: Vec<u16> = bytes.chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u16s);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn pdf_to_text(src: &Path) -> Result<String, String> {
    let doc = Document::load(src).map_err(|e| e.to_string())?;
    let mut out = String::new();
    for (n, pid) in doc.get_pages() {
        out.push_str(&format!("--- Page {} ---\n", n));
        for cid in doc.get_page_contents(pid) {
            if let Ok(obj) = doc.get_object(cid) {
                if let Ok(st) = obj.as_stream() {
                    if let Ok(c) = st.get_plain_content() {
                        for t in extract_texts(&c) { out.push_str(&t); out.push('\n'); }
                    }
                }
            }
        }
    }
    Ok(out)
}

pub fn write_simple_pdf(lines: &[String], dst: &Path) -> Result<(), String> {
    let mut content = String::from("BT /F1 12 Tf 50 780 Td 16 TL\n");
    for line in lines {
        let safe = line.replace('\\', "\\\\").replace('(', "\\(").replace(')', "\\)");
        let enc: Vec<u16> = safe.encode_utf16().collect();
        let mut hex = String::from("<FEFF");
        for u in enc { hex.push_str(&format!("{:04X}", u)); }
        hex.push('>');
        content.push_str(&format!("{} Tj T*\n", hex));
    }
    content.push_str("ET\n");
    let mut objects: Vec<Vec<u8>> = Vec::new();
    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objects.push(b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec());
    objects.push(b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_vec());
    objects.push(format!("<< /Length {} >>\nstream\n{}endstream", content.len(), content).into_bytes());
    objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec());
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut offsets = Vec::new();
    for (i, obj) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        pdf.extend_from_slice(obj);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let xref = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for off in offsets { pdf.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes()); }
    pdf.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
        objects.len() + 1, xref).as_bytes());
    if let Some(p) = dst.parent() { let _ = std::fs::create_dir_all(p); }
    std::fs::write(dst, pdf).map_err(|e| e.to_string())
}
