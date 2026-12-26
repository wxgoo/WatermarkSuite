//! 全局设置与开关（持久化到 config/settings.toml）
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const APP_NAME: &str = "WatermarkSuite";
pub const APP_VERSION: &str = "1.2.4";
pub const APP_TITLE: &str = "WatermarkSuite · Rust 水印清理集成工作台";

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .map(|p| p.parent().unwrap_or(Path::new(".")).to_path_buf())
        .unwrap_or_else(|_| PathBuf::from("."))
}

pub fn config_dir() -> PathBuf {
    exe_dir().join("config")
}
pub fn settings_path() -> PathBuf {
    config_dir().join("settings.toml")
}
pub fn plugins_dir() -> PathBuf {
    exe_dir().join("plugins")
}
pub fn models_dir() -> PathBuf {
    exe_dir().join("models")
}
pub fn output_dir() -> PathBuf {
    exe_dir().join("output")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // 常规与输出
    pub output_mode: String,
    pub output_dir: String,
    pub output_suffix: String,
    pub recursive: bool,
    pub backup_before_overwrite: bool,
    pub skip_processed: bool,
    pub verify_output: bool,
    pub keep_folder_structure: bool,
    pub confirm_authorization: bool,
    pub workers: i32,
    pub timeout: i32,
    pub log_level: String,

    // 全局联动开关
    pub auto_clean_metadata: bool,
    pub auto_clean_invisible: bool,
    pub auto_detect: bool,
    pub auto_save_report: bool,
    pub preview_before_clean: bool,
    pub keywords: String,

    // PDF
    pub pdf_default_method: String,
    pub pdf_dpi: i32,
    pub pdf_gray_threshold: i32,
    pub pdf_color_tolerance: i32,
    pub pdf_page_range: String,
    pub pdf_keep_text_layer: bool,
    pub pdf_deep_clean_chain: bool,

    // Word
    pub word_deep: bool,
    pub word_remove_header: bool,
    pub word_remove_footer: bool,
    pub word_remove_background: bool,
    pub word_ai_media: bool,

    // 图像
    pub image_method: String,
    pub image_mask_mode: String,
    pub image_double_pass: bool,
    pub image_max_dim: i32,
    pub image_threshold: i32,
    pub image_prompt: String,

    // 视频
    pub video_device: String,
    pub video_method: String,
    pub video_detection_skip: i32,
    pub video_fade_seconds: f32,
    pub video_keep_audio: bool,
    pub video_codec: String,
    pub video_crf: i32,
    pub video_max_dim: i32,
    pub video_protect_subtitle: bool,
    pub video_max_frames: i32,

    // AI 模型
    pub models_dir: String,
    pub ocr_engine: String,
    pub detection_backend: String,
    pub allow_remote: bool,
    pub rewrite_backend: String,
    pub rewrite_model: String,
    pub rewrite_endpoint: String,

    // 格式转换
    pub convert_on_exists: String,
    pub convert_delete_source: bool,
    pub convert_use_output_dir: bool,

    // 插件
    pub plugin_enabled: bool,
    pub preferred_plugin: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            output_mode: "suffix".into(),
            output_dir: output_dir().to_string_lossy().into_owned(),
            output_suffix: "_已去水印".into(),
            recursive: false,
            backup_before_overwrite: true,
            skip_processed: true,
            verify_output: true,
            keep_folder_structure: true,
            confirm_authorization: true,
            workers: 2,
            timeout: 600,
            log_level: "INFO".into(),

            auto_clean_metadata: false,
            auto_clean_invisible: false,
            auto_detect: true,
            auto_save_report: false,
            preview_before_clean: false,
            keywords: "水印,watermark,样稿,draft,保密,confidential,内部资料,sample,请勿外传,机密,副本,试用版,仅供参考".into(),

            pdf_default_method: "auto".into(),
            pdf_dpi: 200,
            pdf_gray_threshold: 160,
            pdf_color_tolerance: 40,
            pdf_page_range: "all".into(),
            pdf_keep_text_layer: true,
            pdf_deep_clean_chain: false,

            word_deep: true,
            word_remove_header: false,
            word_remove_footer: false,
            word_remove_background: true,
            word_ai_media: false,

            image_method: "auto".into(),
            image_mask_mode: "box".into(),
            image_double_pass: false,
            image_max_dim: 2048,
            image_threshold: 160,
            image_prompt: "watermark".into(),

            video_device: "auto".into(),
            video_method: "auto".into(),
            video_detection_skip: 3,
            video_fade_seconds: 0.5,
            video_keep_audio: true,
            video_codec: "libx264".into(),
            video_crf: 20,
            video_max_dim: 0,
            video_protect_subtitle: false,
            video_max_frames: 0,

            models_dir: models_dir().to_string_lossy().into_owned(),
            ocr_engine: "auto".into(),
            detection_backend: "auto".into(),
            allow_remote: false,
            rewrite_backend: "print-prompt".into(),
            rewrite_model: String::new(),
            rewrite_endpoint: "http://127.0.0.1:11434".into(),

            convert_on_exists: "skip".into(),
            convert_delete_source: false,
            convert_use_output_dir: false,

            plugin_enabled: true,
            preferred_plugin: String::new(),
        }
    }
}

pub struct FieldSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: FieldKind,
}

#[derive(Clone, Copy)]
pub enum FieldKind {
    Bool,
    Int,
    Float,
    Text,
    Choice(&'static [&'static str]),
    Dir,
}

pub const DEVICE_CHOICES: &[&str] = &["auto", "cpu", "cuda", "directml", "onnx-gpu"];
pub const VIDEO_METHOD_CHOICES: &[&str] = &["auto", "delogo", "temporal", "lama", "sttn", "opencv"];
pub const PDF_METHOD_CHOICES: &[&str] = &["auto", "stream", "text", "color", "opacity", "ocg", "redact", "cover", "metadata"];
pub const IMAGE_METHOD_CHOICES: &[&str] = &["auto", "color", "gray", "region", "opencv", "lama"];

pub const GROUPS: &[(&str, &[FieldSpec])] = &[
    ("常规与输出", &[
        FieldSpec { key: "output_mode", label: "输出方式", kind: FieldKind::Choice(&["suffix", "folder", "overwrite"]) },
        FieldSpec { key: "output_dir", label: "默认输出目录", kind: FieldKind::Dir },
        FieldSpec { key: "output_suffix", label: "另存后缀", kind: FieldKind::Text },
        FieldSpec { key: "recursive", label: "递归子文件夹", kind: FieldKind::Bool },
        FieldSpec { key: "backup_before_overwrite", label: "覆盖前自动备份(.bak)", kind: FieldKind::Bool },
        FieldSpec { key: "skip_processed", label: "跳过已处理文件", kind: FieldKind::Bool },
        FieldSpec { key: "verify_output", label: "写后重开校验", kind: FieldKind::Bool },
        FieldSpec { key: "keep_folder_structure", label: "另存时保留目录结构", kind: FieldKind::Bool },
        FieldSpec { key: "confirm_authorization", label: "处理前授权确认", kind: FieldKind::Bool },
        FieldSpec { key: "workers", label: "批量并发数", kind: FieldKind::Int },
        FieldSpec { key: "timeout", label: "单文件超时(秒)", kind: FieldKind::Int },
        FieldSpec { key: "log_level", label: "日志级别", kind: FieldKind::Choice(&["INFO", "DEBUG", "WARNING"]) },
    ]),
    ("全局联动开关", &[
        FieldSpec { key: "auto_clean_metadata", label: "处理后自动清理元数据/AI来源标记", kind: FieldKind::Bool },
        FieldSpec { key: "auto_clean_invisible", label: "处理后自动清理隐形Unicode字符", kind: FieldKind::Bool },
        FieldSpec { key: "auto_detect", label: "自动检测水印区域/关键词", kind: FieldKind::Bool },
        FieldSpec { key: "auto_save_report", label: "自动保存CSV报告", kind: FieldKind::Bool },
        FieldSpec { key: "preview_before_clean", label: "清理前生成预览", kind: FieldKind::Bool },
        FieldSpec { key: "keywords", label: "全局水印关键词(逗号分隔)", kind: FieldKind::Text },
    ]),
    ("PDF / Word", &[
        FieldSpec { key: "pdf_default_method", label: "PDF 默认清理策略", kind: FieldKind::Choice(PDF_METHOD_CHOICES) },
        FieldSpec { key: "pdf_dpi", label: "PDF 渲染 DPI", kind: FieldKind::Int },
        FieldSpec { key: "pdf_gray_threshold", label: "浅灰水印阈值", kind: FieldKind::Int },
        FieldSpec { key: "pdf_color_tolerance", label: "彩色容差", kind: FieldKind::Int },
        FieldSpec { key: "pdf_page_range", label: "默认页码范围", kind: FieldKind::Text },
        FieldSpec { key: "pdf_keep_text_layer", label: "优先保留文字层", kind: FieldKind::Bool },
        FieldSpec { key: "pdf_deep_clean_chain", label: "启用 qpdf/Ghostscript 深度链", kind: FieldKind::Bool },
        FieldSpec { key: "word_deep", label: "Word 深度清除", kind: FieldKind::Bool },
        FieldSpec { key: "word_remove_header", label: "清空页眉", kind: FieldKind::Bool },
        FieldSpec { key: "word_remove_footer", label: "清空页脚", kind: FieldKind::Bool },
        FieldSpec { key: "word_remove_background", label: "清除页面背景", kind: FieldKind::Bool },
        FieldSpec { key: "word_ai_media", label: "Word 内嵌图片AI去水印", kind: FieldKind::Bool },
    ]),
    ("图像", &[
        FieldSpec { key: "image_method", label: "图像修复算法", kind: FieldKind::Choice(IMAGE_METHOD_CHOICES) },
        FieldSpec { key: "image_mask_mode", label: "掩码模式", kind: FieldKind::Choice(&["box", "stroke"]) },
        FieldSpec { key: "image_double_pass", label: "二次修复", kind: FieldKind::Bool },
        FieldSpec { key: "image_max_dim", label: "长边上限(0=不限制)", kind: FieldKind::Int },
        FieldSpec { key: "image_threshold", label: "图像阈值", kind: FieldKind::Int },
        FieldSpec { key: "image_prompt", label: "AI检测提示词", kind: FieldKind::Text },
    ]),
    ("视频与计算设备", &[
        FieldSpec { key: "video_device", label: "视频计算设备", kind: FieldKind::Choice(DEVICE_CHOICES) },
        FieldSpec { key: "video_method", label: "视频修复算法", kind: FieldKind::Choice(VIDEO_METHOD_CHOICES) },
        FieldSpec { key: "video_detection_skip", label: "检测帧间隔", kind: FieldKind::Int },
        FieldSpec { key: "video_fade_seconds", label: "淡入淡出扩展(秒)", kind: FieldKind::Float },
        FieldSpec { key: "video_keep_audio", label: "保留原音轨", kind: FieldKind::Bool },
        FieldSpec { key: "video_codec", label: "输出编码器", kind: FieldKind::Choice(&["libx264", "libx265", "h264_nvenc", "hevc_nvenc"]) },
        FieldSpec { key: "video_crf", label: "输出画质CRF(越小越好)", kind: FieldKind::Int },
        FieldSpec { key: "video_max_dim", label: "视频长边上限(0=原分辨率)", kind: FieldKind::Int },
        FieldSpec { key: "video_protect_subtitle", label: "仅擦角标/保护字幕区", kind: FieldKind::Bool },
        FieldSpec { key: "video_max_frames", label: "最大处理帧数(0=全部)", kind: FieldKind::Int },
    ]),
    ("AI 引擎与模型", &[
        FieldSpec { key: "models_dir", label: "模型目录", kind: FieldKind::Dir },
        FieldSpec { key: "ocr_engine", label: "OCR 引擎", kind: FieldKind::Choice(&["auto", "paddleocr", "rapidocr", "tesseract", "none"]) },
        FieldSpec { key: "detection_backend", label: "水印检测后端", kind: FieldKind::Choice(&["auto", "florence2", "heuristic"]) },
        FieldSpec { key: "allow_remote", label: "允许云端后端(隐私提示)", kind: FieldKind::Bool },
        FieldSpec { key: "rewrite_backend", label: "文本重写后端", kind: FieldKind::Choice(&["print-prompt", "ollama", "none"]) },
        FieldSpec { key: "rewrite_model", label: "重写模型名", kind: FieldKind::Text },
        FieldSpec { key: "rewrite_endpoint", label: "本地模型服务地址", kind: FieldKind::Text },
    ]),
    ("格式转换", &[
        FieldSpec { key: "convert_on_exists", label: "目标已存在时", kind: FieldKind::Choice(&["skip", "rename", "overwrite"]) },
        FieldSpec { key: "convert_delete_source", label: "转换成功后删除原文件(谨慎)", kind: FieldKind::Bool },
        FieldSpec { key: "convert_use_output_dir", label: "转换统一输出到默认目录", kind: FieldKind::Bool },
    ]),
    ("插件", &[
        FieldSpec { key: "plugin_enabled", label: "启用插件参与处理", kind: FieldKind::Bool },
        FieldSpec { key: "preferred_plugin", label: "优先使用的插件ID(留空=自动)", kind: FieldKind::Text },
    ]),
];

impl Settings {
    pub fn load() -> Self {
        let path = settings_path();
        let mut s = Self::default();
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(map) = toml::from_str::<BTreeMap<String, toml::Value>>(&text) {
                s.apply_map(&map);
            }
        }
        s
    }

    pub fn apply_map(&mut self, map: &BTreeMap<String, toml::Value>) {
        use toml::Value;
        for (k, v) in map {
            match (k.as_str(), v) {
                ("output_mode", Value::String(x)) => self.output_mode = x.clone(),
                ("output_dir", Value::String(x)) => self.output_dir = x.clone(),
                ("output_suffix", Value::String(x)) => self.output_suffix = x.clone(),
                ("recursive", Value::Boolean(x)) => self.recursive = *x,
                ("backup_before_overwrite", Value::Boolean(x)) => self.backup_before_overwrite = *x,
                ("skip_processed", Value::Boolean(x)) => self.skip_processed = *x,
                ("verify_output", Value::Boolean(x)) => self.verify_output = *x,
                ("keep_folder_structure", Value::Boolean(x)) => self.keep_folder_structure = *x,
                ("confirm_authorization", Value::Boolean(x)) => self.confirm_authorization = *x,
                ("workers", Value::Integer(x)) => self.workers = *x as i32,
                ("timeout", Value::Integer(x)) => self.timeout = *x as i32,
                ("log_level", Value::String(x)) => self.log_level = x.clone(),
                ("auto_clean_metadata", Value::Boolean(x)) => self.auto_clean_metadata = *x,
                ("auto_clean_invisible", Value::Boolean(x)) => self.auto_clean_invisible = *x,
                ("auto_detect", Value::Boolean(x)) => self.auto_detect = *x,
                ("auto_save_report", Value::Boolean(x)) => self.auto_save_report = *x,
                ("preview_before_clean", Value::Boolean(x)) => self.preview_before_clean = *x,
                ("keywords", Value::String(x)) => self.keywords = x.clone(),
                ("pdf_default_method", Value::String(x)) => self.pdf_default_method = x.clone(),
                ("pdf_dpi", Value::Integer(x)) => self.pdf_dpi = *x as i32,
                ("pdf_gray_threshold", Value::Integer(x)) => self.pdf_gray_threshold = *x as i32,
                ("pdf_color_tolerance", Value::Integer(x)) => self.pdf_color_tolerance = *x as i32,
                ("pdf_page_range", Value::String(x)) => self.pdf_page_range = x.clone(),
                ("pdf_keep_text_layer", Value::Boolean(x)) => self.pdf_keep_text_layer = *x,
                ("pdf_deep_clean_chain", Value::Boolean(x)) => self.pdf_deep_clean_chain = *x,
                ("word_deep", Value::Boolean(x)) => self.word_deep = *x,
                ("word_remove_header", Value::Boolean(x)) => self.word_remove_header = *x,
                ("word_remove_footer", Value::Boolean(x)) => self.word_remove_footer = *x,
                ("word_remove_background", Value::Boolean(x)) => self.word_remove_background = *x,
                ("word_ai_media", Value::Boolean(x)) => self.word_ai_media = *x,
                ("image_method", Value::String(x)) => self.image_method = x.clone(),
                ("image_mask_mode", Value::String(x)) => self.image_mask_mode = x.clone(),
                ("image_double_pass", Value::Boolean(x)) => self.image_double_pass = *x,
                ("image_max_dim", Value::Integer(x)) => self.image_max_dim = *x as i32,
                ("image_threshold", Value::Integer(x)) => self.image_threshold = *x as i32,
                ("image_prompt", Value::String(x)) => self.image_prompt = x.clone(),
                ("video_device", Value::String(x)) => self.video_device = x.clone(),
                ("video_method", Value::String(x)) => self.video_method = x.clone(),
                ("video_detection_skip", Value::Integer(x)) => self.video_detection_skip = *x as i32,
                ("video_fade_seconds", Value::Float(x)) => self.video_fade_seconds = *x as f32,
                ("video_keep_audio", Value::Boolean(x)) => self.video_keep_audio = *x,
                ("video_codec", Value::String(x)) => self.video_codec = x.clone(),
                ("video_crf", Value::Integer(x)) => self.video_crf = *x as i32,
                ("video_max_dim", Value::Integer(x)) => self.video_max_dim = *x as i32,
                ("video_protect_subtitle", Value::Boolean(x)) => self.video_protect_subtitle = *x,
                ("video_max_frames", Value::Integer(x)) => self.video_max_frames = *x as i32,
                ("models_dir", Value::String(x)) => self.models_dir = x.clone(),
                ("ocr_engine", Value::String(x)) => self.ocr_engine = x.clone(),
                ("detection_backend", Value::String(x)) => self.detection_backend = x.clone(),
                ("allow_remote", Value::Boolean(x)) => self.allow_remote = *x,
                ("rewrite_backend", Value::String(x)) => self.rewrite_backend = x.clone(),
                ("rewrite_model", Value::String(x)) => self.rewrite_model = x.clone(),
                ("rewrite_endpoint", Value::String(x)) => self.rewrite_endpoint = x.clone(),
                ("convert_on_exists", Value::String(x)) => self.convert_on_exists = x.clone(),
                ("convert_delete_source", Value::Boolean(x)) => self.convert_delete_source = *x,
                ("convert_use_output_dir", Value::Boolean(x)) => self.convert_use_output_dir = *x,
                ("plugin_enabled", Value::Boolean(x)) => self.plugin_enabled = *x,
                ("preferred_plugin", Value::String(x)) => self.preferred_plugin = x.clone(),
                _ => {}
            }
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(config_dir())?;
        let text = toml::to_string_pretty(self).map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        let tmp = settings_path().with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, settings_path())
    }

    pub fn get_str(&self, key: &str) -> String {
        let map = self.to_map();
        match map.get(key) {
            Some(toml::Value::String(s)) => s.clone(),
            Some(toml::Value::Integer(i)) => i.to_string(),
            Some(toml::Value::Float(f)) => f.to_string(),
            Some(toml::Value::Boolean(b)) => b.to_string(),
            _ => String::new(),
        }
    }

    pub fn set_str(&mut self, key: &str, value: &str) {
        let mut map = self.to_map();
        if let Some(existing) = map.get_mut(key) {
            match existing {
                toml::Value::Boolean(b) => *b = value.eq_ignore_ascii_case("true") || value == "1",
                toml::Value::Integer(i) => { if let Ok(v) = value.parse::<i64>() { *i = v; } }
                toml::Value::Float(f) => { if let Ok(v) = value.parse::<f64>() { *f = v; } }
                toml::Value::String(s) => *s = value.to_string(),
                _ => {}
            }
        } else {
            map.insert(key.to_string(), toml::Value::String(value.to_string()));
        }
        self.apply_map(&map);
    }

    fn to_map(&self) -> BTreeMap<String, toml::Value> {
        let text = toml::to_string_pretty(self).unwrap_or_default();
        toml::from_str(&text).unwrap_or_default()
    }

    pub fn keyword_list(&self) -> Vec<String> {
        self.keywords
            .replace('，', ",")
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    }

    pub fn ensure_dirs(&self) {
        for p in [config_dir(), plugins_dir(), plugins_dir().join("installed"),
                  plugins_dir().join("cache"), models_dir(), output_dir()] {
            let _ = std::fs::create_dir_all(p);
        }
        if !self.output_dir.is_empty() {
            let _ = std::fs::create_dir_all(&self.output_dir);
        }
    }
}
