//! Markdown / HTML 富文本渲染：转换到 HTML / DOCX / PDF / JSON 时保留内嵌图片
use flate2::write::ZlibEncoder;
use flate2::Compression;
use regex::Regex;
use std::io::Write;
use std::path::{Path, PathBuf};

pub struct ImageAsset {
    pub alt: String,
    pub src: String,
    pub ext: String,
    pub mime: String,
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub ok: bool,
}

pub enum Block {
    Heading(u8, String),
    Paragraph(String),
    Code(String),
    List { ordered: bool, items: Vec<String> },
    Table { header: Vec<String>, rows: Vec<Vec<String>> },
    Image(usize),
    Rule,
}

pub struct MdDoc {
    pub blocks: Vec<Block>,
    pub images: Vec<ImageAsset>,
    pub plain: String,
}

fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let clean: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=').collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for b in clean {
        let v = T.iter().position(|&x| x == b)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

fn decode_data_uri(uri: &str) -> Option<(Vec<u8>, String)> {
    let rest = uri.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    let mime = meta.split(';').next().unwrap_or("application/octet-stream").to_string();
    let bytes = if meta.contains(";base64") { base64_decode(payload)? } else { payload.as_bytes().to_vec() };
    Some((bytes, mime))
}

fn mime_to_ext(mime: &str) -> &'static str {
    match mime.to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        _ => "png",
    }
}

fn ext_to_mime(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        _ => "image/png",
    }
}

fn load_asset(alt: &str, src: &str, base_dir: &Path) -> ImageAsset {
    let src = src.trim().trim_matches('"').trim_matches('\'').to_string();
    let remote = src.starts_with("http://") || src.starts_with("https://") || src.starts_with("//");
    let data_uri = src.starts_with("data:");
    let loaded = if data_uri {
        decode_data_uri(&src)
    } else if remote {
        None
    } else {
        let p = Path::new(&src);
        let full = if p.is_absolute() { p.to_path_buf() } else { base_dir.join(p) };
        std::fs::read(&full).ok().map(|b| (b, String::new()))
    };
    let (bytes, mime, ext, width, height, ok) = match loaded {
        Some((bytes, data_mime)) => {
            let guess = image::guess_format(&bytes).ok();
            let (w, h) = image::load_from_memory(&bytes)
                .map(|im| (im.width(), im.height())).unwrap_or((0, 0));
            let ext = guess.map(|f| match f {
                image::ImageFormat::Png => "png",
                image::ImageFormat::Jpeg => "jpg",
                image::ImageFormat::Gif => "gif",
                image::ImageFormat::WebP => "webp",
                image::ImageFormat::Bmp => "bmp",
                _ => "png",
            }).unwrap_or_else(|| if data_mime.is_empty() { "png" } else { mime_to_ext(&data_mime) }).to_string();
            let mime = if data_mime.is_empty() { ext_to_mime(&ext).to_string() } else { data_mime };
            (bytes, mime, ext, w, h, w > 0 && h > 0)
        }
        None => (Vec::new(), String::new(), String::new(), 0, 0, false),
    };
    ImageAsset { alt: alt.to_string(), src, ext, mime, bytes, width, height, ok }
}

enum Inline {
    Text(String),
    Image(usize),
}

fn parse_inlines(line: &str, base_dir: &Path, images: &mut Vec<ImageAsset>) -> Vec<Inline> {
    let md_img = Regex::new(r#"!\[([^\]]*)\]\(([^)\s]+)(?:\s+"[^"]*")?\)"#).unwrap();
    let html_img = Regex::new(r"(?i)<img\b[^>]*>").unwrap();
    let src_attr = Regex::new(r#"(?i)\bsrc\s*=\s*["']([^"']+)["']"#).unwrap();
    let alt_attr = Regex::new(r#"(?i)\balt\s*=\s*["']([^"']*)["']"#).unwrap();

    // 先找出所有图片区间（Markdown 与 HTML），按位置排序
    let mut spans: Vec<(usize, usize, String, String)> = Vec::new();
    for m in md_img.captures_iter(line) {
        if let (Some(full), Some(alt), Some(src)) = (m.get(0), m.get(1), m.get(2)) {
            spans.push((full.start(), full.end(), alt.as_str().to_string(), src.as_str().to_string()));
        }
    }
    for m in html_img.find_iter(line) {
        let tag = m.as_str();
        let src = src_attr.captures(tag).and_then(|c| c.get(1)).map(|x| x.as_str().to_string());
        if let Some(src) = src {
            let alt = alt_attr.captures(tag).and_then(|c| c.get(1)).map(|x| x.as_str().to_string()).unwrap_or_default();
            spans.push((m.start(), m.end(), alt, src));
        }
    }
    spans.sort_by_key(|x| x.0);

    let mut out = Vec::new();
    let mut pos = 0;
    for (start, end, alt, src) in spans {
        if start < pos { continue; }
        if start > pos { out.push(Inline::Text(line[pos..start].to_string())); }
        let idx = images.len();
        images.push(load_asset(&alt, &src, base_dir));
        out.push(Inline::Image(idx));
        pos = end;
    }
    if pos < line.len() { out.push(Inline::Text(line[pos..].to_string())); }
    if out.is_empty() { out.push(Inline::Text(line.to_string())); }
    out
}

fn is_table_sep(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|') && t.ends_with('|') && t.contains('-') && t.replace(['|', '-', ':', ' '], "").is_empty()
}

fn split_table_row(line: &str) -> Vec<String> {
    let t = line.trim().trim_start_matches('|').trim_end_matches('|');
    t.split('|').map(|c| c.trim().to_string()).collect()
}

fn is_list_line(line: &str) -> Option<(bool, String)> {
    let t = line.trim_start();
    let bullet = Regex::new(r"^([-*+]|\d+[.)])\s+(.*)$").unwrap();
    let c = bullet.captures(t)?;
    let ordered = c.get(1)?.as_str().chars().next().unwrap_or(' ').is_ascii_digit();
    Some((ordered, c.get(2)?.as_str().to_string()))
}

/// 将 HTML 输入转为类 Markdown 行，保留 <img> 引用
pub fn html_to_md_like(html: &str) -> String {
    let img_re = Regex::new(r"(?i)<img\b[^>]*>").unwrap();
    let src_re = Regex::new(r#"(?i)\bsrc\s*=\s*["']([^"']+)["']"#).unwrap();
    let alt_re = Regex::new(r#"(?i)\balt\s*=\s*["']([^"']*)["']"#).unwrap();
    let mut s = img_re.replace_all(html, |m: &regex::Captures| {
        let tag = m.get(0).unwrap().as_str();
        let src = src_re.captures(tag).and_then(|c| c.get(1)).map(|x| x.as_str()).unwrap_or("");
        let alt = alt_re.captures(tag).and_then(|c| c.get(1)).map(|x| x.as_str()).unwrap_or("");
        format!("\n![{}]({})\n", alt, src)
    }).into_owned();
    let block_re = Regex::new(r"(?i)</?(p|div|br|h[1-6]|li|tr|table|blockquote|pre)\b[^>]*>").unwrap();
    s = block_re.replace_all(&s, "\n").into_owned();
    let tag_re = Regex::new(r"(?s)<[^>]+>").unwrap();
    s = tag_re.replace_all(&s, "").into_owned();
    s.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">")
        .replace("&quot;", "\"").replace("&#39;", "'").replace("&nbsp;", " ")
}

/// 解析 Markdown 文本并加载其中引用的图片
pub fn parse(text: &str, base_dir: &Path) -> MdDoc {
    let lines: Vec<&str> = text.lines().collect();
    let mut blocks: Vec<Block> = Vec::new();
    let mut images: Vec<ImageAsset> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let t = line.trim();
        if t.is_empty() { i += 1; continue; }
        // 代码块
        if t.starts_with("```") || t.starts_with("~~~") {
            let fence = &t[..3];
            let mut code = String::new();
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with(fence) {
                code.push_str(lines[i]);
                code.push('\n');
                i += 1;
            }
            i += 1;
            blocks.push(Block::Code(code));
            continue;
        }
        // 标题
        let head_re = Regex::new(r"^(#{1,6})\s+(.*)$").unwrap();
        if let Some(c) = head_re.captures(t) {
            let level = c.get(1).unwrap().as_str().len() as u8;
            blocks.push(Block::Heading(level, c.get(2).unwrap().as_str().to_string()));
            i += 1;
            continue;
        }
        // 分隔线
        if t.len() >= 3 && (t.chars().all(|c| c == '-') || t.chars().all(|c| c == '*') || t.chars().all(|c| c == '_')) {
            blocks.push(Block::Rule);
            i += 1;
            continue;
        }
        // 表格
        if t.starts_with('|') && i + 1 < lines.len() && is_table_sep(lines[i + 1]) {
            let header = split_table_row(t);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() && lines[i].trim().starts_with('|') {
                rows.push(split_table_row(lines[i]));
                i += 1;
            }
            blocks.push(Block::Table { header, rows });
            continue;
        }
        // 列表
        if let Some((ordered, _)) = is_list_line(line) {
            let mut items = Vec::new();
            while i < lines.len() {
                match is_list_line(lines[i]) {
                    Some((o, item)) if o == ordered => { items.push(item); i += 1; }
                    _ => break,
                }
            }
            blocks.push(Block::List { ordered, items });
            continue;
        }
        // 段落（其中的图片拆成独立块，保持顺序）
        let mut para = String::new();
        while i < lines.len() {
            let cur = lines[i];
            if cur.trim().is_empty() { break; }
            let inlines = parse_inlines(cur, base_dir, &mut images);
            let has_img = inlines.iter().any(|x| matches!(x, Inline::Image(_)));
            if has_img {
                for inl in inlines {
                    match inl {
                        Inline::Text(s) if !s.trim().is_empty() => {
                            if !para.is_empty() { para.push(' '); }
                            para.push_str(s.trim());
                        }
                        Inline::Text(_) => {}
                        Inline::Image(idx) => {
                            if !para.is_empty() { blocks.push(Block::Paragraph(std::mem::take(&mut para))); }
                            blocks.push(Block::Image(idx));
                        }
                    }
                }
                i += 1;
            } else {
                if !para.is_empty() { para.push('\n'); }
                para.push_str(cur.trim_end());
                i += 1;
            }
        }
        if !para.is_empty() { blocks.push(Block::Paragraph(para)); }
    }
    MdDoc { blocks, images, plain: text.to_string() }
}

fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn inline_html(s: &str) -> String {
    let mut out = esc_html(s);
    let code = Regex::new(r"`([^`]+)`").unwrap();
    out = code.replace_all(&out, "<code>$1</code>").into_owned();
    let bold = Regex::new(r"\*\*([^*]+)\*\*").unwrap();
    out = bold.replace_all(&out, "<strong>$1</strong>").into_owned();
    let em = Regex::new(r"\*([^*]+)\*").unwrap();
    out = em.replace_all(&out, "<em>$1</em>").into_owned();
    let link = Regex::new(r"\[([^\]]+)\]\(([^)]+)\)").unwrap();
    out = link.replace_all(&out, "<a href=\"$2\">$1</a>").into_owned();
    out
}

fn img_html(a: &ImageAsset) -> String {
    let alt = esc_html(&a.alt);
    if a.ok {
        format!("<img src=\"data:{};base64,{}\" alt=\"{}\">", a.mime, base64_encode(&a.bytes), alt)
    } else {
        format!("<img src=\"{}\" alt=\"{}\">", esc_html(&a.src), alt)
    }
}

impl MdDoc {
    pub fn to_html(&self) -> String {
        let mut s = concat!("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Converted</title>",
            "<style>body{font-family:system-ui,sans-serif;max-width:880px;margin:32px auto;line-height:1.65;color:#222}",
            "img{max-width:100%;height:auto;display:block;margin:14px 0}pre{background:#f4f4f4;padding:12px;overflow:auto}",
            "code{background:#f4f4f4;padding:1px 4px}table{border-collapse:collapse}td,th{border:1px solid #ccc;padding:6px 10px}</style></head><body>\n").to_string();
        for b in &self.blocks {
            match b {
                Block::Heading(n, t) => s.push_str(&format!("<h{0}>{1}</h{0}>\n", n.min(&6), inline_html(t))),
                Block::Paragraph(t) => s.push_str(&format!("<p>{}</p>\n", inline_html(&t.replace('\n', "<br>")))),
                Block::Code(t) => s.push_str(&format!("<pre><code>{}</code></pre>\n", esc_html(t))),
                Block::List { ordered, items } => {
                    let tag = if *ordered { "ol" } else { "ul" };
                    s.push_str(&format!("<{}>\n", tag));
                    for it in items { s.push_str(&format!("<li>{}</li>\n", inline_html(it))); }
                    s.push_str(&format!("</{}>\n", tag));
                }
                Block::Table { header, rows } => {
                    s.push_str("<table><thead><tr>");
                    for c in header { s.push_str(&format!("<th>{}</th>", inline_html(c))); }
                    s.push_str("</tr></thead><tbody>\n");
                    for r in rows {
                        s.push_str("<tr>");
                        for c in r { s.push_str(&format!("<td>{}</td>", inline_html(c))); }
                        s.push_str("</tr>\n");
                    }
                    s.push_str("</tbody></table>\n");
                }
                Block::Image(idx) => if let Some(a) = self.images.get(*idx) { s.push_str(&format!("{}\n", img_html(a))); },
                Block::Rule => s.push_str("<hr>\n"),
            }
        }
        s.push_str("</body></html>");
        s
    }

    pub fn to_json(&self, source: &str) -> String {
        let imgs: Vec<serde_json::Value> = self.images.iter().map(|a| serde_json::json!({
            "alt": a.alt,
            "src": a.src,
            "mime": if a.mime.is_empty() { "image/png" } else { &a.mime },
            "width": a.width,
            "height": a.height,
            "embedded": a.ok,
            "base64": if a.ok { base64_encode(&a.bytes) } else { String::new() }
        })).collect();
        serde_json::to_string_pretty(&serde_json::json!({
            "source": source,
            "text": self.plain,
            "images": imgs
        })).unwrap_or_else(|_| "{}".into())
    }

    pub fn to_plain(&self) -> String {
        self.plain.clone()
    }

    pub fn to_docx(&self, dst: &Path) -> Result<(), String> {
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let mut body = String::new();
        let mut rels = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
        let mut extra_ct = String::new();
        let mut media: Vec<(String, Vec<u8>)> = Vec::new();
        let mut rid = 1usize;
        let mut docpr = 1usize;

        let push_text = |body: &mut String, text: &str, bold: bool, size: u32, mono: bool| {
            let rpr = if bold || size != 22 || mono {
                format!("<w:rPr>{}{}{}</w:rPr>",
                    if bold { "<w:b/>" } else { "" },
                    format!("<w:sz w:val=\"{}\"/>", size),
                    if mono { "<w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\"/>" } else { "" })
            } else { String::new() };
            body.push_str(&format!("<w:p><w:r>{}<w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", rpr, esc(text)));
        };

        for b in &self.blocks {
            match b {
                Block::Heading(n, t) => push_text(&mut body, t, true, (36 - (*n as u32).min(6) * 2).max(24), false),
                Block::Paragraph(t) => push_text(&mut body, t, false, 22, false),
                Block::Code(t) => push_text(&mut body, t, false, 20, true),
                Block::List { ordered, items } => {
                    for (i, it) in items.iter().enumerate() {
                        let prefix = if *ordered { format!("{}. ", i + 1) } else { "• ".into() };
                        push_text(&mut body, &format!("{}{}", prefix, it), false, 22, false);
                    }
                }
                Block::Table { header, rows } => {
                    body.push_str("<w:tbl>");
                    for row in std::iter::once(header).chain(rows.iter()) {
                        body.push_str("<w:tr>");
                        for c in row {
                            body.push_str(&format!("<w:tc><w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p></w:tc>", esc(c)));
                        }
                        body.push_str("</w:tr>");
                    }
                    body.push_str("</w:tbl>");
                }
                Block::Rule => body.push_str("<w:p><w:r><w:t>────────────────────</w:t></w:r></w:p>"),
                Block::Image(idx) => {
                    let Some(a) = self.images.get(*idx) else { continue };
                    if a.ok {
                        rid += 1;
                        let rel_id = format!("rId{}", rid);
                        let name = format!("image{}.{}", media.len() + 1, a.ext);
                        rels.push_str(&format!("<Relationship Id=\"{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/{}\"/>", rel_id, name));
                        if !extra_ct.contains(&format!("Extension=\"{}\"", a.ext)) {
                            extra_ct.push_str(&format!("<Default Extension=\"{}\" ContentType=\"{}\"/>", a.ext, a.mime));
                        }
                        // 96dpi 换算 EMU，最大宽度 6.3 英寸（5715000 EMU）
                        let mut cx = a.width as u64 * 9525;
                        let mut cy = a.height as u64 * 9525;
                        if cx > 5715000 {
                            let ratio = 5715000.0 / cx as f64;
                            cx = 5715000;
                            cy = (cy as f64 * ratio).round() as u64;
                        }
                        let id = docpr;
                        docpr += 1;
                        body.push_str(&format!(concat!(
                            "<w:p><w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">",
                            "<wp:extent cx=\"{cx}\" cy=\"{cy}\"/><wp:docPr id=\"{id}\" name=\"Picture {id}\"/>",
                            "<a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">",
                            "<a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">",
                            "<pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">",
                            "<pic:nvPicPr><pic:cNvPr id=\"{id}\" name=\"{name}\"/><pic:cNvPicPr/></pic:nvPicPr>",
                            "<pic:blipFill><a:blip r:embed=\"{rel_id}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>",
                            "<pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>",
                            "<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr>",
                            "</pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"),
                            cx = cx, cy = cy, id = id, name = name, rel_id = rel_id));
                        media.push((name, a.bytes.clone()));
                    } else {
                        push_text(&mut body, &format!("[图片: {}]({})", a.alt, a.src), false, 22, false);
                    }
                }
            }
        }
        rels.push_str("</Relationships>");
        let document = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:document \
             xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
             xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
             xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
             xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><w:body>{}<w:sectPr/></w:body></w:document>",
            body);
        let content_types = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>{}<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>", extra_ct);
        let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>";
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            for (n, d) in [("[Content_Types].xml", content_types.as_str()), ("_rels/.rels", root_rels),
                           ("word/document.xml", document.as_str()), ("word/_rels/document.xml.rels", rels.as_str())] {
                zw.start_file(n, o).map_err(|e| e.to_string())?;
                zw.write_all(d.as_bytes()).map_err(|e| e.to_string())?;
            }
            for (n, bytes) in &media {
                zw.start_file(format!("word/media/{}", n), o).map_err(|e| e.to_string())?;
                zw.write_all(bytes).map_err(|e| e.to_string())?;
            }
            zw.finish().map_err(|e| e.to_string())?;
        }
        if let Some(p) = dst.parent() { let _ = std::fs::create_dir_all(p); }
        std::fs::write(dst, buf.into_inner()).map_err(|e| e.to_string())
    }

    pub fn to_pdf(&self, dst: &Path) -> Result<(), String> {
        const W: f64 = 595.0;
        const H: f64 = 842.0;
        const MARGIN: f64 = 50.0;
        struct Builder {
            pages: Vec<String>,
            cur: String,
            page_imgs: Vec<Vec<usize>>,
            cur_imgs: Vec<usize>,
            image_streams: Vec<Vec<u8>>,
            y: f64,
        }
        impl Builder {
            fn new(n_imgs: usize) -> Self {
                Self { pages: vec![], cur: String::new(), page_imgs: vec![], cur_imgs: vec![],
                       image_streams: vec![Vec::new(); n_imgs], y: H - MARGIN }
            }
            fn new_page(&mut self) {
                self.pages.push(std::mem::take(&mut self.cur));
                self.page_imgs.push(std::mem::take(&mut self.cur_imgs));
                self.y = H - MARGIN;
            }
            fn ensure(&mut self, need: f64) {
                if self.y - need < MARGIN { self.new_page(); }
            }
            fn pdf_text(s: &str) -> String {
                let safe = s.replace('\\', "\\\\").replace('(', "\\(").replace(')', "\\)");
                let mut hex = String::from("<FEFF");
                for u in safe.encode_utf16() { hex.push_str(&format!("{:04X}", u)); }
                hex.push('>');
                hex
            }
            fn text(&mut self, s: &str, size: f64, bold: bool) {
                let leading = size * 1.4;
                let chars: Vec<char> = s.chars().collect();
                for chunk in chars.chunks(70) {
                    self.ensure(leading);
                    self.y -= leading;
                    let line: String = chunk.iter().collect();
                    self.cur.push_str(&format!("BT /{} {} Tf {} {} Td {} Tj ET\n",
                        if bold { "F2" } else { "F1" }, size, MARGIN, self.y, Self::pdf_text(&line)));
                }
            }
            fn image_layout(&mut self, a: &ImageAsset, idx: usize) {
                let max_w = W - 2.0 * MARGIN;
                let mut dw = (a.width as f64).min(max_w);
                let mut dh = dw * a.height as f64 / a.width as f64;
                if dh > 420.0 { dh = 420.0; dw = dh * a.width as f64 / a.height as f64; }
                self.ensure(dh + 16.0);
                self.y -= 8.0;
                self.cur.push_str(&format!("q {} 0 0 {} {} {} cm /Im{} Do Q\n", dw, dh, MARGIN, self.y - dh, idx + 1));
                self.y -= dh + 8.0;
                if !self.cur_imgs.contains(&idx) { self.cur_imgs.push(idx); }
            }
        }
        let mut b = Builder::new(self.images.len());
        for block in &self.blocks {
            match block {
                Block::Heading(n, t) => b.text(t, (20.0 - (*n as f64).min(6.0) * 1.5).max(12.0), true),
                Block::Paragraph(t) => b.text(t, 11.0, false),
                Block::Code(t) => b.text(t, 9.5, false),
                Block::List { ordered, items } => {
                    for (i, it) in items.iter().enumerate() {
                        let prefix = if *ordered { format!("{}. ", i + 1) } else { "• ".into() };
                        b.text(&format!("{}{}", prefix, it), 11.0, false);
                    }
                }
                Block::Table { header, rows } => {
                    for row in std::iter::once(header).chain(rows.iter()) {
                        b.text(&row.join("  |  "), 10.0, false);
                    }
                }
                Block::Rule => b.text("────────────────────────", 10.0, false),
                Block::Image(idx) => {
                    let Some(a) = self.images.get(*idx) else { continue };
                    let fallback = format!("[图片: {}]({})", a.alt, a.src);
                    if !a.ok || a.width == 0 || a.height == 0 {
                        b.text(&fallback, 10.0, false);
                        continue;
                    }
                    let Ok(im) = image::load_from_memory(&a.bytes) else {
                        b.text(&fallback, 10.0, false); continue;
                    };
                    let rgb = im.to_rgb8();
                    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
                    let z = match enc.write_all(&rgb).and_then(|_| enc.finish()) {
                        Ok(v) => v,
                        Err(_) => { b.text(&fallback, 10.0, false); continue; }
                    };
                    b.image_streams[*idx] = z;
                    b.image_layout(a, *idx);
                }
            }
        }
        b.new_page();

        let empty_img = b"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length 8 >>\nstream\n\x78\x9c\x03\x00\x00\x00\x00\x01\nendstream".to_vec();
        let mut objects: Vec<Vec<u8>> = vec![b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(), Vec::new()];
        let font_id = 3 + b.pages.len() * 2;
        let bold_id = font_id + 1;
        let image_start = font_id + 2;
        let mut kids = String::new();
        for (i, content_str) in b.pages.iter().enumerate() {
            let page_id = 3 + i * 2;
            let cont_id = page_id + 1;
            let mut xobjs = String::new();
            for &idx in &b.page_imgs.get(i).cloned().unwrap_or_default() {
                if b.image_streams.get(idx).map(|v| !v.is_empty()).unwrap_or(false) {
                    xobjs.push_str(&format!(" /Im{} {} 0 R", idx + 1, image_start + idx));
                }
            }
            kids.push_str(&format!("{} 0 R ", page_id));
            objects.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /Font << /F1 {} 0 R /F2 {} 0 R >> /XObject <<{}>> >> /Contents {} 0 R >>",
                W, H, font_id, bold_id, xobjs, cont_id).into_bytes());
            objects.push(format!("<< /Length {} >>\nstream\n{}endstream", content_str.len(), content_str).into_bytes());
        }
        objects[1] = format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids, b.pages.len()).into_bytes();
        objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec());
        objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>".to_vec());
        for (idx, z) in b.image_streams.iter().enumerate() {
            let Some(a) = self.images.get(idx) else { continue };
            if z.is_empty() || !a.ok { objects.push(empty_img.clone()); continue; }
            let mut obj = format!("<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
                a.width.max(1), a.height.max(1), z.len()).into_bytes();
            obj.extend_from_slice(z);
            obj.extend_from_slice(b"\nendstream");
            objects.push(obj);
        }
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
}
