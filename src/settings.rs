//! 全局设置与开关（持久化到 config/settings.toml）
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const APP_NAME: &str = "WatermarkSuite";
pub const APP_VERSION: &str = "1.3.0";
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
    /// 最佳效果默认预设版本：用于把旧版 settings.toml 平滑升级到质量优先默认值
    #[serde(default)]
    pub best_quality_v2: bool,
}

/// 质量优先的「最佳效果」默认设置。
/// 原则：在不破坏原件、不上传隐私的前提下，把检测精度、画质、清理覆盖度调到最佳。
impl Default for Settings {
    fn default() -> Self {
        Self {
            output_mode: "suffix".into(),
            output_dir: output_dir().to_string_lossy().into_owned(),
            output_suffix: "_已去水印".into(),
            recursive: true,
            backup_before_overwrite: true,
            skip_processed: true,
            verify_output: true,
            keep_folder_structure: true,
            confirm_authorization: true,
            workers: 4,
            timeout: 900,
            log_level: "INFO".into(),

            auto_clean_metadata: true,
            auto_clean_invisible: true,
            auto_detect: true,
            auto_save_report: true,
            preview_before_clean: false,
            keywords: "水印,watermark,样稿,draft,保密,confidential,内部资料,sample,请勿外传,机密,副本,试用版,仅供参考,仅供内部使用,禁止外传,PROOF,预览版,禁止复制".into(),

            pdf_default_method: "auto".into(),
            pdf_dpi: 300,
            pdf_gray_threshold: 170,
            pdf_color_tolerance: 50,
            pdf_page_range: "all".into(),
            pdf_keep_text_layer: true,
            pdf_deep_clean_chain: true,

            word_deep: true,
            word_remove_header: false,
            word_remove_footer: false,
            word_remove_background: true,
            word_ai_media: true,

            image_method: "auto".into(),
            image_mask_mode: "box".into(),
            image_double_pass: true,
            image_max_dim: 0,
            image_threshold: 165,
            image_prompt: "watermark".into(),

            video_device: "auto".into(),
            video_method: "auto".into(),
            video_detection_skip: 1,
            video_fade_seconds: 1.0,
            video_keep_audio: true,
            video_codec: "libx264".into(),
            video_crf: 18,
            video_max_dim: 0,
            video_protect_subtitle: false,
            video_max_frames: 0,

            models_dir: models_dir().to_string_lossy().into_owned(),
            ocr_engine: "auto".into(),
            detection_backend: "auto".into(),
            allow_remote: false,
            rewrite_backend: "ollama".into(),
            rewrite_model: "qwen2.5:7b".into(),
            rewrite_endpoint: "http://127.0.0.1:11434".into(),

            convert_on_exists: "rename".into(),
            convert_delete_source: false,
            convert_use_output_dir: false,

            plugin_enabled: true,
            preferred_plugin: String::new(),
            best_quality_v2: true,
        }
    }
}

pub struct FieldSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: FieldKind,
    /// 该开关/选项的功能说明（显示在设置项下方）
    pub desc: &'static str,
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
        FieldSpec { key: "output_mode", label: "输出方式", kind: FieldKind::Choice(&["suffix", "folder", "overwrite"]),
            desc: "处理结果的保存方式：另存（加后缀）/ 输出到指定目录 / 直接覆盖原文件" },
        FieldSpec { key: "output_dir", label: "默认输出目录", kind: FieldKind::Dir,
            desc: "输出方式选择「输出到目录」时，结果文件存放的文件夹路径" },
        FieldSpec { key: "output_suffix", label: "另存后缀", kind: FieldKind::Text,
            desc: "另存新文件时加在原文件名后的后缀，例如 _cleaned" },
        FieldSpec { key: "recursive", label: "递归子文件夹", kind: FieldKind::Bool,
            desc: "添加文件夹时是否递归处理其所有子文件夹中的文件" },
        FieldSpec { key: "backup_before_overwrite", label: "覆盖前自动备份(.bak)", kind: FieldKind::Bool,
            desc: "覆盖原文件前先把原件备份为 .bak，防止误操作丢文件" },
        FieldSpec { key: "skip_processed", label: "跳过已处理文件", kind: FieldKind::Bool,
            desc: "队列中已经生成过输出文件的会自动跳过，避免重复处理" },
        FieldSpec { key: "verify_output", label: "写后重开校验", kind: FieldKind::Bool,
            desc: "写出结果后重新打开校验是否可读，发现损坏立即报错" },
        FieldSpec { key: "keep_folder_structure", label: "另存时保留目录结构", kind: FieldKind::Bool,
            desc: "添加文件夹批量另存时，在输出目录中保留原来的子目录层级" },
        FieldSpec { key: "confirm_authorization", label: "处理前授权确认", kind: FieldKind::Bool,
            desc: "开始处理前弹出确认，提醒仅处理自有或已获授权文件" },
        FieldSpec { key: "workers", label: "批量并发数", kind: FieldKind::Int,
            desc: "批量任务同时处理的文件数；越大越快，但更吃 CPU 与内存" },
        FieldSpec { key: "timeout", label: "单文件超时(秒)", kind: FieldKind::Int,
            desc: "单个文件处理的最长等待时间，超时后跳过并记失败" },
        FieldSpec { key: "log_level", label: "日志级别", kind: FieldKind::Choice(&["INFO", "DEBUG", "WARNING"]),
            desc: "日志输出详细程度；排错时可临时切到 DEBUG" },
    ]),
    ("全局联动开关", &[
        FieldSpec { key: "auto_clean_metadata", label: "处理后自动清理元数据/AI来源标记", kind: FieldKind::Bool,
            desc: "去水印完成后顺带清理作者、软件、EXIF/XMP、C2PA 等元数据与 AI 来源标记" },
        FieldSpec { key: "auto_clean_invisible", label: "处理后自动清理隐形Unicode字符", kind: FieldKind::Bool,
            desc: "去水印完成后同时清除文本里隐藏的零宽/隐形 Unicode 字符" },
        FieldSpec { key: "auto_detect", label: "自动检测水印区域/关键词", kind: FieldKind::Bool,
            desc: "自动分析文件，识别可能的水印关键词、颜色和区域，减少手工填写" },
        FieldSpec { key: "auto_save_report", label: "自动保存CSV报告", kind: FieldKind::Bool,
            desc: "批量处理结束后自动生成 CSV 报告，记录每个文件的处理结果" },
        FieldSpec { key: "preview_before_clean", label: "清理前生成预览", kind: FieldKind::Bool,
            desc: "清理前先生成预览或检测结果，确认后再执行清理" },
        FieldSpec { key: "keywords", label: "全局水印关键词(逗号分隔)", kind: FieldKind::Text,
            desc: "全局水印关键词列表；任务里关键词留空时使用此词表" },
    ]),
    ("PDF / Word", &[
        FieldSpec { key: "pdf_default_method", label: "PDF 默认清理策略", kind: FieldKind::Choice(PDF_METHOD_CHOICES),
            desc: "PDF 默认去水印策略；任务里未单独指定时使用" },
        FieldSpec { key: "pdf_dpi", label: "PDF 渲染 DPI", kind: FieldKind::Int,
            desc: "把 PDF 页面渲染成图片时的 DPI，越高越清晰但更慢" },
        FieldSpec { key: "pdf_gray_threshold", label: "浅灰水印阈值", kind: FieldKind::Int,
            desc: "浅灰水印的灰度阈值(0~255)，越大清理范围越激进" },
        FieldSpec { key: "pdf_color_tolerance", label: "彩色容差", kind: FieldKind::Int,
            desc: "彩色水印颜色匹配容差，越大识别的颜色范围越宽" },
        FieldSpec { key: "pdf_page_range", label: "默认页码范围", kind: FieldKind::Text,
            desc: "默认处理的页码范围，例如 1-5,8；留空表示全部页面" },
        FieldSpec { key: "pdf_keep_text_layer", label: "优先保留文字层", kind: FieldKind::Bool,
            desc: "清理时尽量保留可选中文字层，避免把 PDF 变成纯图片" },
        FieldSpec { key: "pdf_deep_clean_chain", label: "启用 qpdf/Ghostscript 深度链", kind: FieldKind::Bool,
            desc: "调用本机 qpdf/Ghostscript 做深度重写；未安装时自动跳过" },
        FieldSpec { key: "word_deep", label: "Word 深度清除", kind: FieldKind::Bool,
            desc: "更彻底地清理 docx：除正文外还处理页眉页脚、背景、文本框等位置" },
        FieldSpec { key: "word_remove_header", label: "清空页眉", kind: FieldKind::Bool,
            desc: "清空 Word 文档页眉内容（页眉是水印常见位置）" },
        FieldSpec { key: "word_remove_footer", label: "清空页脚", kind: FieldKind::Bool,
            desc: "清空 Word 文档页脚内容" },
        FieldSpec { key: "word_remove_background", label: "清除页面背景", kind: FieldKind::Bool,
            desc: "移除 Word 页面背景色/背景图片（常有背景水印）" },
        FieldSpec { key: "word_ai_media", label: "Word 内嵌图片AI去水印", kind: FieldKind::Bool,
            desc: "对 Word 内嵌图片也走图像去水印流程" },
    ]),
    ("图像", &[
        FieldSpec { key: "image_method", label: "图像修复算法", kind: FieldKind::Choice(IMAGE_METHOD_CHOICES),
            desc: "图片去水印默认算法；任务里未单独指定时使用" },
        FieldSpec { key: "image_mask_mode", label: "掩码模式", kind: FieldKind::Choice(&["box", "stroke"]),
            desc: "水印区域掩码的形状：整块矩形或只覆盖文字笔画" },
        FieldSpec { key: "image_double_pass", label: "二次修复", kind: FieldKind::Bool,
            desc: "对清理结果再修复一遍，减少残留但可能损失细节" },
        FieldSpec { key: "image_max_dim", label: "长边上限(0=不限制)", kind: FieldKind::Int,
            desc: "处理前把长边缩到该像素以内，0 表示不缩放；可加快大图处理" },
        FieldSpec { key: "image_threshold", label: "图像阈值", kind: FieldKind::Int,
            desc: "颜色/灰度识别阈值，越大被判定为水印的像素越多" },
        FieldSpec { key: "image_prompt", label: "AI检测提示词", kind: FieldKind::Text,
            desc: "AI 检测水印时给模型的提示词，用来描述水印文字或样式" },
    ]),
    ("视频与计算设备", &[
        FieldSpec { key: "video_device", label: "视频计算设备", kind: FieldKind::Choice(DEVICE_CHOICES),
            desc: "视频修复使用的计算设备；无 NVIDIA GPU 时会自动回退 CPU" },
        FieldSpec { key: "video_method", label: "视频修复算法", kind: FieldKind::Choice(VIDEO_METHOD_CHOICES),
            desc: "视频去水印默认算法；任务里未单独指定时使用" },
        FieldSpec { key: "video_detection_skip", label: "检测帧间隔", kind: FieldKind::Int,
            desc: "每隔多少帧做一次水印检测；间隔越大越快，但可能漏掉移动水印" },
        FieldSpec { key: "video_fade_seconds", label: "淡入淡出扩展(秒)", kind: FieldKind::Float,
            desc: "在水印出现/消失处额外向两侧扩展的秒数，避免边缘残留" },
        FieldSpec { key: "video_keep_audio", label: "保留原音轨", kind: FieldKind::Bool,
            desc: "输出视频保留原视频音轨；关闭则只输出画面" },
        FieldSpec { key: "video_codec", label: "输出编码器", kind: FieldKind::Choice(&["libx264", "libx265", "h264_nvenc", "hevc_nvenc"]),
            desc: "视频输出使用的编码器：软件编码通用，NVENC 编码需 NVIDIA 显卡" },
        FieldSpec { key: "video_crf", label: "输出画质CRF(越小越好)", kind: FieldKind::Int,
            desc: "输出画质参数，越小画质越好、文件越大（常用 18~28）" },
        FieldSpec { key: "video_max_dim", label: "视频长边上限(0=原分辨率)", kind: FieldKind::Int,
            desc: "输出视频长边上限像素数，0 表示保持原分辨率" },
        FieldSpec { key: "video_protect_subtitle", label: "仅擦角标/保护字幕区", kind: FieldKind::Bool,
            desc: "只处理边角区域的水印，避免误擦画面中间的字幕" },
        FieldSpec { key: "video_max_frames", label: "最大处理帧数(0=全部)", kind: FieldKind::Int,
            desc: "最多处理多少帧，0 表示整段视频；可设小值快速预览效果" },
    ]),
    ("AI 引擎与模型", &[
        FieldSpec { key: "models_dir", label: "模型目录", kind: FieldKind::Dir,
            desc: "AI 模型权重(.onnx/.pth/.pt)所在目录；安装模型插件时会同步到此处" },
        FieldSpec { key: "ocr_engine", label: "OCR 引擎", kind: FieldKind::Choice(&["auto", "paddleocr", "rapidocr", "tesseract", "none"]),
            desc: "识别文字水印使用的本地 OCR 引擎；auto 会按本机已装引擎/权重自动选择，全程离线" },
        FieldSpec { key: "detection_backend", label: "水印检测后端", kind: FieldKind::Choice(&["auto", "florence2", "heuristic"]),
            desc: "检测水印位置的后端：本地 Florence-2 权重就绪时启用视觉模型，否则用启发式检测" },
        FieldSpec { key: "allow_remote", label: "允许云端后端(隐私提示)", kind: FieldKind::Bool,
            desc: "允许把文件内容发送到云端后端处理；涉及隐私，本地化模式下请保持关闭" },
        FieldSpec { key: "rewrite_backend", label: "文本重写后端", kind: FieldKind::Choice(&["print-prompt", "ollama", "none"]),
            desc: "Layer B 文本重写（改写统计特征）所用后端；默认走本机 Ollama，未就绪时自动导出提示词" },
        FieldSpec { key: "rewrite_model", label: "重写模型名", kind: FieldKind::Text,
            desc: "Ollama 本地模型名，默认 qwen2.5:7b；可用下方「拉取本地模型」按钮离线下载" },
        FieldSpec { key: "rewrite_endpoint", label: "本地模型服务地址", kind: FieldKind::Text,
            desc: "本机 Ollama 服务地址，默认 http://127.0.0.1:11434，数据不出本机" },
    ]),
    ("格式转换", &[
        FieldSpec { key: "convert_on_exists", label: "目标已存在时", kind: FieldKind::Choice(&["skip", "rename", "overwrite"]),
            desc: "格式转换时目标文件已经存在该怎么办" },
        FieldSpec { key: "convert_delete_source", label: "转换成功后删除原文件(谨慎)", kind: FieldKind::Bool,
            desc: "格式转换成功后删除原文件，不可逆，请谨慎开启" },
        FieldSpec { key: "convert_use_output_dir", label: "转换统一输出到默认目录", kind: FieldKind::Bool,
            desc: "转换结果统一放到「默认输出目录」，而不是源文件旁边" },
    ]),
    ("插件", &[
        FieldSpec { key: "plugin_enabled", label: "启用插件参与处理", kind: FieldKind::Bool,
            desc: "允许插件参与水印检测、修复等处理流程" },
        FieldSpec { key: "preferred_plugin", label: "优先使用的插件ID(留空=自动)", kind: FieldKind::Text,
            desc: "优先使用的插件 ID；留空则自动选择已启用的插件" },
    ]),
];

/// 下拉选项的功能说明：返回「选项值 → 说明」
pub fn choice_hint(key: &str, value: &str) -> &'static str {
    match (key, value) {
        ("output_mode", "suffix") => "另存为新文件并加后缀，不覆盖原件（推荐）",
        ("output_mode", "folder") => "统一输出到「默认输出目录」，源文件目录不变",
        ("output_mode", "overwrite") => "直接覆盖原文件（有风险，建议开启覆盖前备份）",
        ("log_level", "INFO") => "只输出常规处理信息（推荐）",
        ("log_level", "DEBUG") => "输出详细调试信息，便于排查问题",
        ("log_level", "WARNING") => "只输出警告与错误，界面更清爽",
        ("pdf_default_method", "auto") => "自动组合多种策略依次清理（推荐）",
        ("pdf_default_method", "stream") => "清理内容流中绘制水印的指令（最常用）",
        ("pdf_default_method", "text") => "按水印关键词查找并移除对应文字对象",
        ("pdf_default_method", "color") => "按颜色与透明度清理浅色/半透明水印",
        ("pdf_default_method", "opacity") => "移除或还原被设为半透明的图形与文字水印",
        ("pdf_default_method", "ocg") => "清理 OCG 可选内容图层中的水印图层",
        ("pdf_default_method", "redact") => "按归一化区域擦除指定位置的内容",
        ("pdf_default_method", "cover") => "用背景色/白块遮盖指定区域的水印",
        ("pdf_default_method", "metadata") => "只清理元数据与来源标记，不改正文",
        ("image_method", "auto") => "自动判断：彩色与浅灰水印都会清理（推荐）",
        ("image_method", "color") => "只做颜色阈值漂白，适合彩色/半透明水印",
        ("image_method", "gray") => "只清理浅灰文字/线条水印",
        ("image_method", "region") => "只在指定的归一化区域内修复",
        ("image_method", "opencv") => "OpenCV 风格修复，适合规则区域",
        ("image_method", "lama") => "调用 AI 插件/LaMA 模型修复（需安装插件）",
        ("image_mask_mode", "box") => "整块矩形区域都作为水印处理",
        ("image_mask_mode", "stroke") => "只处理检测到的文字笔画，保留周围细节",
        ("video_device", "auto") => "自动选择：有 NVIDIA GPU 用 GPU，否则 CPU（推荐）",
        ("video_device", "cpu") => "只用 CPU 处理，兼容性最好但较慢",
        ("video_device", "cuda") => "使用 NVIDIA CUDA GPU 加速（需显卡与驱动）",
        ("video_device", "directml") => "Windows DirectML 加速（需插件支持）",
        ("video_device", "onnx-gpu") => "使用 ONNX Runtime GPU 推理（需插件支持）",
        ("video_method", "auto") => "自动选择可用算法（优先 AI 插件，否则 delogo）",
        ("video_method", "delogo") => "ffmpeg delogo 滤镜快速擦除，速度最快",
        ("video_method", "temporal") => "逐帧时序中值 + 谐波修复，CPU 下效果更自然",
        ("video_method", "lama") => "调用 LaMA AI 插件修复（需安装对应插件）",
        ("video_method", "sttn") => "调用 STTN 视频修复插件（需安装对应插件）",
        ("video_method", "opencv") => "OpenCV 风格修复；无插件时回退时序修复",
        ("video_codec", "libx264") => "H.264 软件编码，兼容性最好（推荐）",
        ("video_codec", "libx265") => "H.265 软件编码，体积更小但更慢",
        ("video_codec", "h264_nvenc") => "NVIDIA GPU 硬件编码 H.264（需支持 NVENC）",
        ("video_codec", "hevc_nvenc") => "NVIDIA GPU 硬件编码 H.265（需支持 NVENC）",
        ("ocr_engine", "auto") => "自动选择本机可用的本地 OCR 引擎（推荐，全程离线）",
        ("ocr_engine", "paddleocr") => "使用 PaddleOCR（中文识别效果好，需本地引擎/权重）",
        ("ocr_engine", "rapidocr") => "使用 RapidOCR（轻量本地 OCR，需安装）",
        ("ocr_engine", "tesseract") => "使用本机 Tesseract（需本机安装）",
        ("ocr_engine", "none") => "不使用 OCR，跳过文字检测",
        ("detection_backend", "auto") => "本地模型就绪时自动用视觉检测，否则启发式（推荐）",
        ("detection_backend", "florence2") => "Florence-2 本地视觉模型检测（需 models/ 放权重）",
        ("detection_backend", "heuristic") => "基于规则与像素特征的启发式检测（无需模型）",
        ("rewrite_backend", "print-prompt") => "只输出用于人工改写的提示文本，不自动改",
        ("rewrite_backend", "ollama") => "调用本机 Ollama 模型自动改写（本地化，未就绪时回退提示词）",
        ("rewrite_backend", "none") => "不改写，仅做检测/清理其他层",
        ("convert_on_exists", "skip") => "目标已存在就跳过，不覆盖（推荐）",
        ("convert_on_exists", "rename") => "自动改名另存，例如加 _1 后缀",
        ("convert_on_exists", "overwrite") => "直接覆盖已有的目标文件",
        _ => "",
    }
}

impl Settings {
    pub fn load() -> Self {
        let path = settings_path();
        let mut s = Self::default();
        let mut legacy = false;
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(map) = toml::from_str::<BTreeMap<String, toml::Value>>(&text) {
                legacy = !map.contains_key("best_quality_v2");
                s.apply_map(&map);
            }
        }
        if legacy {
            // 旧配置自动升级到最佳效果默认，保留用户自定义的路径、关键词、后缀与授权确认
            let best = Self::default();
            s.apply_best_quality_defaults(&best);
            s.best_quality_v2 = true;
            let _ = s.save();
        }
        s
    }

    /// 只刷新「效果/画质/精度」相关默认值，保留用户的个性化路径与合规选项
    pub fn apply_best_quality_defaults(&mut self, best: &Settings) {
        self.recursive = best.recursive;
        self.workers = best.workers;
        self.timeout = best.timeout;
        self.auto_clean_metadata = best.auto_clean_metadata;
        self.auto_clean_invisible = best.auto_clean_invisible;
        self.auto_detect = best.auto_detect;
        self.auto_save_report = best.auto_save_report;
        self.pdf_default_method = best.pdf_default_method.clone();
        self.pdf_dpi = best.pdf_dpi;
        self.pdf_gray_threshold = best.pdf_gray_threshold;
        self.pdf_color_tolerance = best.pdf_color_tolerance;
        self.pdf_keep_text_layer = best.pdf_keep_text_layer;
        self.pdf_deep_clean_chain = best.pdf_deep_clean_chain;
        self.word_deep = best.word_deep;
        self.word_remove_background = best.word_remove_background;
        self.word_ai_media = best.word_ai_media;
        self.image_method = best.image_method.clone();
        self.image_double_pass = best.image_double_pass;
        self.image_max_dim = best.image_max_dim;
        self.image_threshold = best.image_threshold;
        self.video_device = best.video_device.clone();
        self.video_method = best.video_method.clone();
        self.video_detection_skip = best.video_detection_skip;
        self.video_fade_seconds = best.video_fade_seconds;
        self.video_keep_audio = best.video_keep_audio;
        self.video_codec = best.video_codec.clone();
        self.video_crf = best.video_crf;
        self.video_max_dim = best.video_max_dim;
        self.ocr_engine = best.ocr_engine.clone();
        self.detection_backend = best.detection_backend.clone();
        self.allow_remote = best.allow_remote;
        self.rewrite_backend = best.rewrite_backend.clone();
        if self.rewrite_model.trim().is_empty() {
            self.rewrite_model = best.rewrite_model.clone();
        }
        self.convert_on_exists = best.convert_on_exists.clone();
        self.plugin_enabled = best.plugin_enabled;
        self.best_quality_v2 = true;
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
                ("best_quality_v2", Value::Boolean(x)) => self.best_quality_v2 = *x,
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
