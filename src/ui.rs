//! Rust 原生菜单式界面（egui）：全局设置与插件管理集成于设置界面
use crate::catalog::CATALOG;
use crate::common::{collect_files, human_size, kind_of, make_logger, no_console, LogFn, TaskOptions};
use crate::pdf_tools::PDF_TOOL_CHOICES;
use crate::plugins::{self, LocalCandidate, PluginRecord};
use crate::settings::{self, FieldKind, Settings, GROUPS};
use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};

const CONVERT_FORMATS: &[&str] = &["txt", "md", "html", "pdf", "docx", "json", "csv", "tsv", "yaml", "png", "jpg", "webp"];

fn default_pdf_param(tool: &str) -> &'static str {
    match tool {
        "scan-clean" => "background,showthrough,crop",
        "colored-handwriting" => "red,tol=45,protect-text",
        "page-ops" => "extract:1-3",
        "compress" => "dpi=150,quality=75",
        "add-watermark" => "opacity=0.22,size=48,angle=30,tile",
        "add-page-number" => "pos=bottom-center,size=12,start=1,format={n}/{total}",
        "add-header-footer" => "header=纸序;footer=内部资料",
        _ => "",
    }
}

fn pdf_param_hint(tool: &str) -> &'static str {
    match tool {
        "scan-clean" => "选项：background / showthrough / crop / deskew；或 only=crop,deskew；或 nocrop",
        "colored-handwriting" => "颜色：red / blue / green / cyan / magenta / yellow / #RRGGBB，可加 ,tol=45,no-protect",
        "page-ops" => "操作:参数：extract:1-3 / delete:2 / rotate:90:1-3 / crop:100,100,900,900 / resize:A4 / reorder:3,1,2 / split:every=2 / split:1-2;3-4 / insert-blank:2",
        "compress" => "dpi=150,quality=75（DPI 上限与 JPEG 质量）",
        "add-watermark" => "opacity=0.22,size=48,angle=30,tile,color=#999999,image=图片路径；文字在「水印关键词」填写",
        "add-page-number" => "pos=bottom-center|bottom-right|top-center…,size=12,start=1,format={n}/{total}",
        "add-header-footer" => "header=标题;footer=页脚（文字也可填在「水印关键词」）",
        "pdf-to-xlsx" => "无需参数；按文本坐标提取表格为 .xlsx",
        "merge" | "interleave" => "无需参数；队列至少需要 2 个 PDF",
        _ => "",
    }
}

/// 用系统默认浏览器打开链接（无控制台窗口）
fn open_url(url: &str) {
    #[cfg(windows)]
    let _ = no_console(std::process::Command::new("explorer")).arg(url).spawn();
    #[cfg(not(windows))]
    let _ = no_console(std::process::Command::new("xdg-open")).arg(url).spawn();
}

/// 渲染日志行：把其中的 http(s) 网址变成可直接点击的链接
fn render_log_line(ui: &mut egui::Ui, line: &str, color: egui::Color32) {
    let link_color = ui.visuals().hyperlink_color;
    ui.horizontal_wrapped(|ui| {
        let mut rest = line;
        while let Some(pos) = rest.find("https://").or_else(|| rest.find("http://")) {
            if !rest[..pos].is_empty() {
                ui.label(egui::RichText::new(&rest[..pos]).small().color(color));
            }
            let after = &rest[pos..];
            let end = after.find(|c: char| !c.is_ascii_graphic() || c == ')' || c == '>' || c == ']')
                .unwrap_or(after.len());
            let url = &after[..end];
            if ui.link(egui::RichText::new(url).small().color(link_color))
                .on_hover_text("点击直接打开下载链接")
                .clicked() {
                open_url(url);
            }
            rest = &after[end..];
        }
        if !rest.is_empty() {
            ui.label(egui::RichText::new(rest).small().color(color));
        }
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Global,
    Plugins,
    Env,
    About,
}

/// 当前任务的功能说明与相关设置入口
struct TaskInfo {
    summary: &'static str,
    formats: &'static str,
    steps: &'static [&'static str],
    notes: &'static [&'static str],
    setting_group: usize,
    extra_settings: bool,
}

/// 队列文件类型统计
#[derive(Clone, Default)]
struct FileStats {
    total: usize,
    pdf: usize,
    word: usize,
    image: usize,
    video: usize,
    text: usize,
    other: usize,
}

impl FileStats {
    fn summary(&self) -> String {
        if self.total == 0 { return "0 个文件".into(); }
        let mut parts = vec![format!("共 {} 个", self.total)];
        for (n, label) in [(self.pdf, "PDF"), (self.word, "Word"), (self.image, "图片"),
                           (self.video, "视频"), (self.text, "文本"), (self.other, "其他")] {
            if n > 0 { parts.push(format!("{} {}", label, n)); }
        }
        parts.join(" · ")
    }
}

/// 当前任务的配置面板类型：按任务动态显示相关参数
#[derive(Clone, Copy, PartialEq, Eq)]
enum TaskKind {
    Plain,       // 无需额外参数（元数据 / 隐形字符 / 来源标记检查）
    PdfAnalyze,  // PDF 水印分析：仅关键词
    Pdf,         // PDF 去水印：策略 + 关键词 + 区域
    Word,        // Word 清理：仅关键词
    Image,       // 图片去水印：策略 + 区域
    Video,       // 视频去水印：设备 + 算法 + 区域 + 插件 ID
    LayerB,      // 统计型文本水印重写：关键词
    Convert,     // 格式转换：目标格式
    PdfTool,     // PDF 工具箱：工具 + 参数 + 页范围 + 区域
}

impl TaskKind {
    fn title(self) -> &'static str {
        match self {
            TaskKind::Plain => "当前任务配置 · 无需额外参数",
            TaskKind::PdfAnalyze => "当前任务配置 · PDF 水印分析",
            TaskKind::Pdf => "当前任务配置 · PDF 去水印",
            TaskKind::Word => "当前任务配置 · Word 水印清理",
            TaskKind::Image => "当前任务配置 · 图片去水印",
            TaskKind::Video => "当前任务配置 · 视频去水印",
            TaskKind::LayerB => "当前任务配置 · Layer B 文本水印重写",
            TaskKind::Convert => "当前任务配置 · 格式转换",
            TaskKind::PdfTool => "当前任务配置 · PDF 工具箱",
        }
    }

    fn desc(self) -> &'static str {
        match self {
            TaskKind::Plain => "该任务按全局设置执行，无需单独配置。全局开关在「设置 → 全局设置」中调整。",
            TaskKind::PdfAnalyze => "仅检测 PDF 内容流与元数据中的水印候选，结果输出到运行日志，不修改原文件。",
            TaskKind::Pdf => "自动链或指定策略清理 PDF 水印；区域使用归一化坐标（0~1000）。",
            TaskKind::Word => "清理 docx 中 7 类水印、隐藏字符与来源属性；关键词可留空走全局词表。",
            TaskKind::Image => "支持颜色阈值、浅灰水印与归一化区域修复；多区域用 ; 分隔。",
            TaskKind::Video => "支持 ffmpeg delogo、逐帧时序中值与 AI 插件修复；AI 算法需先安装对应插件/模型。",
            TaskKind::LayerB => "通过文本改写后端消除统计型水印特征；后端与模型在「设置 → 全局设置」中配置。",
            TaskKind::Convert => "按所选目标格式批量转换；支持的格式矩阵见「设置 → 环境与格式」。",
            TaskKind::PdfTool => "借鉴纸序 PDF 思路的纯 Rust 工具箱：扫描件清理、彩色笔迹、页面整理、压缩、水印/页码、PDF 转 Excel。",
        }
    }

    fn uses_regions(self) -> bool {
        matches!(self, TaskKind::Pdf | TaskKind::Image | TaskKind::Video | TaskKind::PdfTool)
    }

    /// 预期处理的文件类型（用于风险提示）
    fn expected_kind(self, op: &str) -> &'static str {
        match self {
            TaskKind::PdfAnalyze | TaskKind::Pdf | TaskKind::PdfTool => "pdf",
            TaskKind::Word => "word",
            TaskKind::Image => "image",
            TaskKind::Video => "video",
            TaskKind::Convert => "any",
            TaskKind::LayerB | _ => {
                if op == "invisible" || op == "layer-b" { "text" } else { "any" }
            }
        }
    }

    fn info(self, op: &str, tool: &str) -> TaskInfo {
        match self {
            TaskKind::PdfAnalyze => TaskInfo {
                summary: "检测 PDF 内容流、颜色、透明度与元数据中的水印候选，只读不改文件。",
                formats: ".pdf",
                steps: &["解析 PDF 内容流", "提取文字 / 颜色 / 透明度特征", "候选结果输出到日志"],
                notes: &["仅分析，不修改原文件；关键词留空使用全局词表"],
                setting_group: 2, extra_settings: false,
            },
            TaskKind::Pdf => TaskInfo {
                summary: "按自动链或指定策略清理 PDF 水印、图层与来源元数据。",
                formats: ".pdf",
                steps: &["内容流 / 文字 / 颜色清理", "可选图层 OCG 与透明度处理", "归一化区域遮盖", "元数据与来源标记清理"],
                notes: &["区域坐标为归一化 0~1000；建议先做「PDF 水印分析」确认候选"],
                setting_group: 2, extra_settings: false,
            },
            TaskKind::Word => TaskInfo {
                summary: "清理 docx 中 7 类水印、页眉页脚、背景与隐藏来源属性。",
                formats: ".docx",
                steps: &["解压 OOXML 包", "清理 watermark / 注释 / 核心属性", "移除页眉页脚与隐藏文字", "重打包写回"],
                notes: &["仅支持 .docx；旧版 .doc 请先另存为 .docx"],
                setting_group: 2, extra_settings: false,
            },
            TaskKind::Image => TaskInfo {
                summary: "颜色阈值、浅灰水印与归一化区域多尺度谐波修复。",
                formats: "png / jpg / bmp / webp / tif / gif",
                steps: &["读取像素与区域掩码", "颜色阈值 / 浅灰检测", "多尺度谐波修复", "写回并清理元数据"],
                notes: &["AI 算法（lama）需在插件管理中安装模型"],
                setting_group: 3, extra_settings: true,
            },
            TaskKind::Video => TaskInfo {
                summary: "ffmpeg delogo、逐帧时序中值 + 谐波、AI 插件修复，保留原音轨。",
                formats: "mp4 / avi / mkv / mov / flv / webm / ts 等",
                steps: &["探测视频与计算设备", "按算法执行区域或逐帧修复", "音视频合流输出"],
                notes: &["LaMA / STTN 需安装插件与模型；无 NVIDIA GPU 自动回退 CPU"],
                setting_group: 4, extra_settings: true,
            },
            TaskKind::LayerB => TaskInfo {
                summary: "通过文本改写后端消除统计型水印特征，保持原意与结构。",
                formats: "txt / md / html / srt 等文本",
                steps: &["读取文本", "构造改写提示词", "调用配置的改写后端"],
                notes: &["默认 print-prompt 仅输出提示词；实际改写需在设置中配置 ollama"],
                setting_group: 5, extra_settings: false,
            },
            TaskKind::Convert => TaskInfo {
                summary: "按目标格式批量转换文本、表格、图片、PDF 与 DOCX。",
                formats: "txt / md / html / pdf / docx / json / csv / tsv / yaml / png / jpg / webp",
                steps: &["识别源文件格式", "按目标格式转换", "按同名或输出目录策略写回"],
                notes: &["目标已存在策略与「转换后删除原文件」开关见格式转换设置"],
                setting_group: 6, extra_settings: false,
            },
            TaskKind::PdfTool => {
                let (summary, steps, notes) = match tool {
                    "scan-clean" => (
                        "去底色、减淡背面透印、裁纸与纠偏，作用于内嵌扫描图像与浅灰矢量层。",
                        &["解码 PDF 内嵌图像 XObject", "提亮浅灰/泛黄背景、减弱透印", "可选裁白边与小角度纠偏"][..],
                        &["默认开启去底色+透印+裁纸；deskew 需在参数中显式加入", "扫描图像页效果最佳，不破坏原文字层"][..],
                    ),
                    "colored-handwriting" => (
                        "按颜色取样去除红/蓝/绿等彩色笔迹或彩色水印，保护黑色正文。",
                        &["解析内嵌图像像素与矢量绘制指令", "按目标色系与容差命中", "命中像素置白并保留正文文字"][..],
                        &["参数示例：red,tol=45,protect-text 或 #FF0000,tol=50", "可配合归一化区域限定处理范围"][..],
                    ),
                    "page-ops" => (
                        "纯 Rust 页面整理：拆分、提取、删除、旋转、裁剪、重排、缩放、插入空白页。",
                        &["按页范围解析目标页", "重组页面树与资源引用", "按输出策略另存副本"][..],
                        &["参数示例：extract:1-3,5 / rotate:90:1-3 / crop:100,100,900,900", "裁剪保留文字层，不能用于安全脱敏"][..],
                    ),
                    "compress" => (
                        "压缩未压缩内容流、重编码图像并降采样，减小 PDF 体积。",
                        &["压缩 PDF 内容流", "按 DPI 上限重采样图像", "JPEG 质量重编码并写回"][..],
                        &["参数示例：dpi=150,quality=75", "输出文件名追加 _优化，避免覆盖原件"][..],
                    ),
                    "add-watermark" => (
                        "为每页添加可平铺、可调角度与透明度的文字或图片水印（中文由系统字体渲染）。",
                        &["渲染水印文字/图片", "建立透明通道与透明度状态", "逐页叠加并另存"][..],
                        &["水印文字在「水印关键词」栏填写；参数：opacity=0.22,size=48,angle=30,tile", "图片水印：image=完整图片路径"][..],
                    ),
                    "add-page-number" | "add-header-footer" => (
                        "添加页码或页眉页脚，支持位置与格式模板。",
                        &["解析位置与格式参数", "渲染文字位图", "逐页叠加输出"][..],
                        &["页码参数：pos=bottom-center,size=12,start=1,format={n}/{total}", "页眉页脚：header=纸序;footer=内部资料"][..],
                    ),
                    "pdf-to-xlsx" => (
                        "按文本坐标聚类成行与列，提取 PDF 表格到 .xlsx。",
                        &["解析内容流文字与坐标", "按 Y 聚类成行、按 X 排序成列", "写出标准 OOXML 工作簿"][..],
                        &["扫描件需先做 OCR 才有可提取文本；输出为 .xlsx"][..],
                    ),
                    "merge" | "interleave" => (
                        "将队列中的多个 PDF 合并为一个，或按 A1,B1,A2,B2 交叉合并。",
                        &["读取队列中的全部 PDF", "复制页与依赖资源", "按合并/交叉顺序输出"][..],
                        &["至少选择 2 个 PDF；输出文件名追加 _合并 或 _交叉合并"][..],
                    ),
                    _ => (
                        "PDF 工具箱：选择具体工具后按参数批量处理。",
                        &["选择工具与参数", "执行纯 Rust 处理", "按输出策略另存"][..],
                        &["从「文档处理 → PDF 工具箱」分组可直接选择具体工具"][..],
                    ),
                };
                TaskInfo {
                    summary, formats: ".pdf", steps, notes,
                    setting_group: 2, extra_settings: false,
                }
            }
            TaskKind::Plain => match op {
                "invisible" => TaskInfo {
                    summary: "清理文本中的隐形 Unicode 载体（零宽字符、变体选择符等）。",
                    formats: "txt / md / html / json / srt / csv 等文本",
                    steps: &["读取文本", "过滤隐形 Unicode 载体", "写回并替换统计"],
                    notes: &["不改动可见文字内容"],
                    setting_group: 1, extra_settings: false,
                },
                "provenance" => TaskInfo {
                    summary: "只扫描 AI 来源标记与元数据并输出到日志，不修改文件。",
                    formats: "图片 / 文档 / 音视频等",
                    steps: &["扫描 EXIF / XMP / C2PA / 元数据", "逐项输出到日志"],
                    notes: &["只读检查，可用于清理前确认"],
                    setting_group: 1, extra_settings: false,
                },
                "metadata" | "tool-box" => TaskInfo {
                    summary: "清理 EXIF / XMP / C2PA / PNG tEXt / JPEG APP 等元数据与 AI 来源标记。",
                    formats: "图片 / 文档 / 音视频等",
                    steps: &["识别容器格式", "剥离元数据段与来源标记", "写回输出文件"],
                    notes: &["输出方式与备份策略在「常规与输出」设置中调整"],
                    setting_group: 0, extra_settings: false,
                },
                _ => TaskInfo {
                    summary: "按文件扩展名自动路由到对应引擎（PDF / Word / 图片 / 视频 / 文本 / 元数据）。",
                    formats: "支持的所有文档、图片、视频与文本",
                    steps: &["识别扩展名", "路由到对应清理引擎", "按全局开关联动清理"],
                    notes: &["适合混合文件批量处理；需要指定算法请从对应分类菜单选择"],
                    setting_group: 1, extra_settings: false,
                },
            },
        }
    }
}

#[derive(Clone)]
enum MenuAction {
    Op(String, String),
    CheckEnv,
    Formats,
    Settings(SettingsTab),
    QuickToggle(&'static str),
    AddFiles,
    AddFolder,
    ClearFiles,
    OpenOutput,
    PdfTool(&'static str, &'static str),
    WorkflowWindow,
    SaveWorkflow,
    CheckUpdate,
    Help,
    About,
}

enum UpdateMsg {
    Checked(Result<crate::update::ReleaseInfo, String>),
    Progress(f32),
    Done(Result<(), String>),
}

pub struct App {
    pub settings: Settings,
    pub files: Vec<PathBuf>,
    pub opts: TaskOptions,
    logs: Arc<Mutex<Vec<String>>>,
    log_tx: mpsc::Sender<String>,
    log_rx: mpsc::Receiver<String>,
    plugin_rx: Option<mpsc::Receiver<String>>,
    running: bool,
    progress: f32,
    progress_total: usize,
    progress_done: usize,
    current_file: String,
    file_stats: FileStats,
    files_dirty: bool,
    has_gpu: bool,
    settings_open: bool,
    settings_tab: SettingsTab,
    settings_group: usize,
    // 插件管理状态
    pub candidates: Vec<LocalCandidate>,
    custom_url: String,
    custom_sha: String,
    selected_catalog: usize,
    selected_candidate: Option<usize>,
    plugin_msg: String,
    plugin_busy: bool,
    // 本地 AI 模型状态
    ai_status: Option<crate::ai_local::LocalAiStatus>,
    ai_pull_rx: Option<mpsc::Receiver<String>>,
    ai_pull_busy: bool,
    ai_msg: String,
    region_text: String,
    show_regions: bool,
    dest_fmt: String,
    // PDF 工具箱与工作流
    pdf_tool: String,
    pdf_param: String,
    workflow_open: bool,
    workflow_name: String,
    workflow_selected: Option<usize>,
    workflow_msg: String,
    // 自动更新状态
    update_open: bool,
    update_busy: bool,
    update_progress: f32,
    update_status: String,
    update_info: Option<crate::update::ReleaseInfo>,
    update_rx: Option<mpsc::Receiver<UpdateMsg>>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::new_with_settings(cc, false)
    }

    pub fn new_with_settings(cc: &eframe::CreationContext<'_>, open_settings: bool) -> Self {
        setup_fonts(&cc.egui_ctx);
        let settings = Settings::load();
        settings.ensure_dirs();
        plugins::ensure_layout();
        let (tx, log_rx) = mpsc::channel();
        let logs = Arc::new(Mutex::new(Vec::new()));
        let log = make_logger(Some(tx.clone()));
        log(format!("{} v{} 已启动（纯 Rust 原生版）", settings::APP_TITLE, settings::APP_VERSION));
        let env = crate::video_engine::probe_env();
        let has_gpu = env.iter().any(|r| r.0 == "cuda / NVENC" && r.1);
        for (k, ok, detail) in env {
            log(format!("  {:<16} {} {}", k, if ok { "OK" } else { "--" }, detail));
        }
        let app = Self {
            settings,
            files: vec![],
            opts: TaskOptions { op: "auto".into(), ..Default::default() },
            logs: logs.clone(),
            log_tx: tx,
            log_rx,
            plugin_rx: None,
            running: false,
            progress: 0.0,
            progress_total: 0,
            progress_done: 0,
            current_file: String::new(),
            file_stats: FileStats::default(),
            files_dirty: true,
            has_gpu,
            settings_open: open_settings,
            settings_tab: SettingsTab::Plugins,
            settings_group: 0,
            candidates: vec![],
            custom_url: String::new(),
            custom_sha: String::new(),
            selected_catalog: 0,
            selected_candidate: None,
            plugin_msg: "可从内置目录下载插件，或浏览本机已下载文件并复制到插件目录。".into(),
            plugin_busy: false,
            ai_status: None,
            ai_pull_rx: None,
            ai_pull_busy: false,
            ai_msg: String::new(),
            region_text: String::new(),
            show_regions: false,
            dest_fmt: "md".into(),
            pdf_tool: "scan-clean".into(),
            pdf_param: "background,showthrough,crop".into(),
            workflow_open: false,
            workflow_name: String::new(),
            workflow_selected: None,
            workflow_msg: String::new(),
            update_open: false,
            update_busy: false,
            update_progress: 0.0,
            update_status: String::new(),
            update_info: None,
            update_rx: None,
        };
        let _ = log;
        app
    }

    fn task_kind(&self) -> TaskKind {
        match self.opts.op.as_str() {
            "analyze" | "pdf-analyze" => TaskKind::PdfAnalyze,
            "pdf" => TaskKind::Pdf,
            "word" => TaskKind::Word,
            "image" => TaskKind::Image,
            "video" => TaskKind::Video,
            "layer-b" => TaskKind::LayerB,
            "convert" => TaskKind::Convert,
            "pdf-tool" | "pdf_tool" => TaskKind::PdfTool,
            _ => TaskKind::Plain,
        }
    }

    fn log(&self, msg: String) {
        if let Ok(mut l) = self.logs.lock() {
            l.push(msg);
            let n = l.len(); if n > 500 { l.drain(0..n - 500); }
        }
    }

    fn recompute_stats(&mut self) {
        let list = collect_files(&self.files, self.settings.recursive,
            &self.settings.output_suffix, self.settings.skip_processed);
        let mut s = FileStats { total: list.len(), ..Default::default() };
        for p in &list {
            match kind_of(p) {
                "pdf" => s.pdf += 1,
                "word" => s.word += 1,
                "image" => s.image += 1,
                "video" => s.video += 1,
                "text" => s.text += 1,
                _ => s.other += 1,
            }
        }
        self.file_stats = s;
        self.files_dirty = false;
    }

    /// 根据 pipeline 日志推进真实进度（已完成文件数 / 总文件数）
    fn track_progress(&mut self, m: &str) {
        if m == "__DONE__" || m.contains("批处理完成") || m.contains("格式转换完成") {
            self.progress_done = self.progress_total;
            self.progress = 1.0;
            self.current_file.clear();
            return;
        }
        let t = m.trim_start();
        if let Some(rest) = t.strip_prefix('[') {
            if let Some((idx, tail)) = rest.split_once(']') {
                if let Some((i, n)) = idx.split_once('/') {
                    if let (Ok(i), Ok(n)) = (i.parse::<usize>(), n.parse::<usize>()) {
                        self.progress_total = n;
                        self.progress_done = i.saturating_sub(1);
                        self.current_file = tail.trim().to_string();
                        self.progress = self.progress_done as f32 / n.max(1) as f32;
                        return;
                    }
                }
                if t.contains(" → ") {
                    self.progress_done += 1;
                    self.current_file = idx.to_string();
                    self.progress = (self.progress_done as f32 / self.progress_total.max(1) as f32).min(0.99);
                    return;
                }
            }
        }
        if t.starts_with("✓ ") || t.starts_with("✗ ") {
            self.progress_done += 1;
            self.current_file.clear();
            self.progress = (self.progress_done as f32 / self.progress_total.max(1) as f32).min(0.99);
        }
    }

    fn drain_logs(&mut self) {
        while let Ok(m) = self.log_rx.try_recv() {
            self.track_progress(&m);
            if m == "__DONE__" {
                self.running = false;
            } else {
                self.log(m);
            }
        }
        if let Some(rx) = &self.plugin_rx {
            while let Ok(m) = rx.try_recv() {
                if m == "__DONE__" {
                    self.plugin_busy = false;
                } else {
                    self.plugin_msg = m;
                }
            }
        }
        if let Some(rx) = &self.ai_pull_rx {
            while let Ok(m) = rx.try_recv() {
                if m == "__DONE__" {
                    self.ai_pull_busy = false;
                    self.ai_status = None; // 重新探测本地已安装模型
                } else {
                    self.ai_msg = m.clone();
                    self.log(m);
                }
            }
        }
    }

    fn apply_action(&mut self, action: MenuAction) {
        match action {
            MenuAction::Op(op, method) => {
                self.settings_open = false; // 避免设置窗口遮挡任务配置变化
                self.opts.op = op.clone();
                self.opts.method = method;
                if op == "convert" {
                    self.opts.dest_fmt = self.dest_fmt.clone();
                } else {
                    self.opts.dest_fmt.clear();
                }
                self.show_regions = self.task_kind().uses_regions() && !self.region_text.trim().is_empty();
            }
            MenuAction::CheckEnv => {
                self.settings_tab = SettingsTab::Env;
                self.settings_open = true;
            }
            MenuAction::Formats => {
                self.settings_tab = SettingsTab::Env;
                self.settings_open = true;
            }
            MenuAction::Settings(tab) => {
                self.settings_tab = tab;
                self.settings_open = true;
            }
            MenuAction::QuickToggle(key) => {
                let cur = self.settings.get_str(key) == "true";
                self.settings.set_str(key, if cur { "false" } else { "true" });
                let _ = self.settings.save();
                self.log(format!("全局开关 {} = {}", key, !cur));
            }
            MenuAction::AddFiles => {
                if let Some(f) = rfd::FileDialog::new().pick_files() {
                    self.files.extend(f);
                    self.files.sort();
                    self.files.dedup();
                    self.files_dirty = true;
                }
            }
            MenuAction::AddFolder => {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.files.push(d);
                    self.files_dirty = true;
                }
            }
            MenuAction::ClearFiles => { self.files.clear(); self.files_dirty = true; },
            MenuAction::OpenOutput => {
                let p = PathBuf::from(&self.settings.output_dir);
                let _ = std::fs::create_dir_all(&p);
                let _ = no_console(std::process::Command::new("explorer")).arg(p).spawn();
            }
            MenuAction::PdfTool(tool, param) => {
                self.settings_open = false;
                self.opts.op = "pdf-tool".into();
                self.opts.method.clear();
                self.opts.pdf_tool = tool.into();
                self.opts.pdf_param = param.into();
                self.pdf_tool = tool.into();
                self.pdf_param = param.into();
                self.opts.dest_fmt.clear();
                self.show_regions = matches!(tool, "colored-handwriting" | "page-ops")
                    && !self.region_text.trim().is_empty();
                self.log(format!("已选择 PDF 工具：{}", crate::pdf_tools::tool_label(tool)));
            }
            MenuAction::WorkflowWindow => {
                self.workflow_open = true;
                self.workflow_msg = "选择一个工作流后点「运行」，或把当前任务配置保存为新工作流。".into();
            }
            MenuAction::SaveWorkflow => {
                self.workflow_open = true;
                self.workflow_name = format!("自定义流程 {}", chrono::Local::now().format("%H:%M"));
                self.workflow_msg = format!("将当前任务（{}）作为工作流的第 1 步；可在窗口中继续保存。",
                    crate::workflows::step_summary(&self.opts));
            }
            MenuAction::CheckUpdate => {
                self.update_open = true;
                self.update_busy = true;
                self.update_progress = 0.0;
                self.update_info = None;
                self.update_status = "正在连接 Gitee / GitHub 检查最新版本…".into();
                let (tx, rx) = mpsc::channel();
                self.update_rx = Some(rx);
                std::thread::spawn(move || {
                    let r = crate::update::check_latest();
                    let _ = tx.send(UpdateMsg::Checked(r));
                });
            }
            MenuAction::Help | MenuAction::About => {
                self.settings_tab = SettingsTab::About;
                self.settings_open = true;
            }
        }
    }

    fn start_run(&mut self, ctx: &egui::Context) {
        if self.running || self.files.is_empty() { return; }
        self.running = true;
        self.progress = 0.0;
        self.progress_done = 0;
        self.progress_total = 0;
        self.current_file.clear();
        let kind = self.task_kind();
        self.opts.rects = if kind.uses_regions() { self.region_text.clone() } else { String::new() };
        self.opts.dest_fmt = if kind == TaskKind::Convert { self.dest_fmt.clone() } else { String::new() };
        if kind == TaskKind::PdfTool {
            self.opts.pdf_tool = self.pdf_tool.clone();
            self.opts.pdf_param = self.pdf_param.clone();
        }
        let files = collect_files(&self.files, self.settings.recursive,
            &self.settings.output_suffix, self.settings.skip_processed);
        if files.is_empty() {
            self.log("队列中没有可处理的文件".into());
            self.running = false;
            return;
        }
        self.progress_total = files.len();
        let opts = self.opts.clone();
        let settings = self.settings.clone();
        let sender = self.log_tx.clone();
        let ui_log: LogFn = Arc::new(move |msg| { let _ = sender.send(msg); });
        let ctx2 = ctx.clone();
        let sender2 = self.log_tx.clone();
        std::thread::spawn(move || {
            crate::pipeline::run_batch(&files, &opts, &settings, &ui_log);
            let _ = sender2.send("__DONE__".into());
            ctx2.request_repaint();
        });
    }

    fn start_workflow(&mut self, w: &crate::workflows::Workflow, ctx: &egui::Context) {
        if self.running { return; }
        let files = crate::workflows::resolve_files(&self.files, &self.settings);
        if files.is_empty() {
            self.log("工作流：队列中没有可处理的文件".into());
            return;
        }
        self.running = true;
        self.progress = 0.0;
        self.progress_done = 0;
        self.progress_total = files.len();
        self.current_file.clear();
        let w = w.clone();
        let settings = self.settings.clone();
        let sender = self.log_tx.clone();
        let ui_log: LogFn = Arc::new(move |msg| { let _ = sender.send(msg); });
        let ctx2 = ctx.clone();
        let sender2 = self.log_tx.clone();
        std::thread::spawn(move || {
            crate::workflows::run(&files, &w, &settings, &ui_log, &|_| {});
            let _ = sender2.send("__DONE__".into());
            ctx2.request_repaint();
        });
    }
}

impl App {
    fn render_menu(&mut self, ctx: &egui::Context) {
        let mut action: Option<MenuAction> = None;
        egui::TopBottomPanel::top("menu_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("WatermarkSuite").strong().color(egui::Color32::from_rgb(30, 90, 180)));
                ui.separator();
                ui.menu_button("文件(F)", |ui| {
                    if ui.button("添加文件…").clicked() { action = Some(MenuAction::AddFiles); ui.close_menu(); }
                    if ui.button("添加文件夹…").clicked() { action = Some(MenuAction::AddFolder); ui.close_menu(); }
                    if ui.button("清空队列").clicked() { action = Some(MenuAction::ClearFiles); ui.close_menu(); }
                    ui.separator();
                    if ui.button("打开输出目录").clicked() { action = Some(MenuAction::OpenOutput); ui.close_menu(); }
                });
                ui.menu_button("文档处理(D)", |ui| {
                    ui.label(egui::RichText::new("── PDF 去水印与清理 ──").strong().small());
                    if ui.button("PDF 智能去水印（自动链）").clicked() { action = Some(MenuAction::Op("pdf".into(), "auto".into())); ui.close_menu(); }
                    if ui.button("PDF 水印分析 / 候选检测").clicked() { action = Some(MenuAction::Op("analyze".into(), "".into())); ui.close_menu(); }
                    if ui.button("PDF 元数据与来源标记清理").clicked() { action = Some(MenuAction::Op("pdf".into(), "metadata".into())); ui.close_menu(); }
                    ui.separator();
                    ui.label(egui::RichText::new("── PDF 工具箱 ──").strong().small());
                    let items: &[(&str, &'static str, &'static str)] = &[
                        ("scan-clean", "扫描件清理（去底色/透印/裁纸/纠偏）", "background,showthrough,crop"),
                        ("colored-handwriting", "去除彩色笔迹 / 彩色水印", "red,tol=45,protect-text"),
                        ("page-ops", "页面整理（拆分/提取/旋转/裁剪/重排）", "extract:1-3"),
                        ("compress", "PDF 压缩优化", "dpi=150,quality=75"),
                        ("add-watermark", "添加文字 / 图片水印", "opacity=0.22,size=48,angle=30,tile"),
                        ("add-page-number", "添加页码", "pos=bottom-center,size=12,start=1,format={n}/{total}"),
                        ("add-header-footer", "添加页眉页脚", "header=纸序;footer=内部资料"),
                        ("pdf-to-xlsx", "PDF 转 Excel (.xlsx)", ""),
                    ];
                    for (id, label, param) in items {
                        if ui.button(*label).clicked() {
                            action = Some(MenuAction::PdfTool(id, param));
                            ui.close_menu();
                        }
                    }
                    if ui.button("合并队列中的多个 PDF").clicked() {
                        action = Some(MenuAction::PdfTool("merge", ""));
                        ui.close_menu();
                    }
                    if ui.button("交叉合并两个 PDF (A1,B1,A2,B2)").clicked() {
                        action = Some(MenuAction::PdfTool("interleave", ""));
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.label(egui::RichText::new("── Word 文档 ──").strong().small());
                    if ui.button("Word 7 类水印 + 隐藏字符清理").clicked() { action = Some(MenuAction::Op("word".into(), "".into())); ui.close_menu(); }
                });
                ui.menu_button("图像处理(I)", |ui| {
                    if ui.button("图像去水印（区域 / 颜色 / 浅灰）").clicked() { action = Some(MenuAction::Op("image".into(), "auto".into())); ui.close_menu(); }
                    if ui.button("仅颜色阈值漂白").clicked() { action = Some(MenuAction::Op("image".into(), "color".into())); ui.close_menu(); }
                    if ui.button("仅浅灰水印清理").clicked() { action = Some(MenuAction::Op("image".into(), "gray".into())); ui.close_menu(); }
                });
                ui.menu_button("视频处理(V)", |ui| {
                    ui.menu_button("计算设备", |ui| {
                        for d in settings::DEVICE_CHOICES {
                            if ui.radio(self.settings.video_device == *d, *d).clicked() {
                                self.settings.video_device = (*d).into();
                                let _ = self.settings.save();
                                ui.close_menu();
                            }
                        }
                    });
                    ui.separator();
                    if ui.button("视频去水印（按当前设备/算法）").clicked() { action = Some(MenuAction::Op("video".into(), "".into())); ui.close_menu(); }
                    if ui.button("ffmpeg delogo（快速）").clicked() { action = Some(MenuAction::Op("video".into(), "delogo".into())); ui.close_menu(); }
                    if ui.button("逐帧时序中值 + 谐波（CPU）").clicked() { action = Some(MenuAction::Op("video".into(), "temporal".into())); ui.close_menu(); }
                    if ui.button("AI 插件修复（LaMA / STTN）").clicked() { action = Some(MenuAction::Op("video".into(), "lama".into())); ui.close_menu(); }
                });
                ui.menu_button("AI来源清理(A)", |ui| {
                    if ui.button("元数据 / C2PA / EXIF / XMP 清理").clicked() { action = Some(MenuAction::Op("metadata".into(), "".into())); ui.close_menu(); }
                    if ui.button("来源标记检查（不修改）").clicked() { action = Some(MenuAction::Op("provenance".into(), "".into())); ui.close_menu(); }
                    ui.separator();
                    if ui.button("Layer A：隐形 Unicode 载体清理").clicked() { action = Some(MenuAction::Op("invisible".into(), "".into())); ui.close_menu(); }
                    if ui.button("Layer B：统计型文本水印重写").clicked() { action = Some(MenuAction::Op("layer-b".into(), "".into())); ui.close_menu(); }
                });
                ui.menu_button("格式转换(C)", |ui| {
                    if ui.button("执行格式转换").clicked() { action = Some(MenuAction::Op("convert".into(), "".into())); ui.close_menu(); }
                    if ui.button("查看支持格式矩阵").clicked() { action = Some(MenuAction::Formats); ui.close_menu(); }
                    ui.separator();
                    ui.label("目标格式（点击即切换）：");
                    for row in CONVERT_FORMATS.chunks(2) {
                        ui.horizontal(|ui| {
                            for &f in row {
                                if ui.selectable_label(self.dest_fmt == f, format!(".{}", f)).clicked() {
                                    self.dest_fmt = f.into();
                                    action = Some(MenuAction::Op("convert".into(), "".into()));
                                    ui.close_menu();
                                }
                            }
                        });
                    }
                });
                ui.menu_button("工作流(W)", |ui| {
                    if ui.button("运行 / 管理工作流…").clicked() {
                        action = Some(MenuAction::WorkflowWindow);
                        ui.close_menu();
                    }
                    if ui.button("将当前任务保存为工作流…").clicked() {
                        action = Some(MenuAction::SaveWorkflow);
                        ui.close_menu();
                    }
                    ui.separator();
                    for w in crate::workflows::list() {
                        if ui.button(format!("▶ {}", w.name)).clicked() {
                            self.start_workflow(&w, ctx);
                            ui.close_menu();
                        }
                    }
                });
                ui.menu_button("工具(T)", |ui| {
                    if ui.button("归一化区域模板（1000×1000）…").clicked() {
                        self.show_regions = !self.show_regions;
                        if self.show_regions && !self.task_kind().uses_regions() {
                            self.log("提示：当前任务不使用归一化区域，请从「文档处理 / 图像处理 / 视频处理」选择对应任务后使用".into());
                        }
                        ui.close_menu();
                    }
                    if ui.button("环境与计算设备自检…").clicked() { action = Some(MenuAction::CheckEnv); ui.close_menu(); }
                });
                ui.menu_button("设置(S)", |ui| {
                    if ui.button("全局设置…（所有全局开关）").clicked() { action = Some(MenuAction::Settings(SettingsTab::Global)); ui.close_menu(); }
                    if ui.button("插件管理…（网络下载 / 本机浏览复制）").clicked() { action = Some(MenuAction::Settings(SettingsTab::Plugins)); ui.close_menu(); }
                    ui.separator();
                    ui.menu_button("快捷全局开关", |ui| {
                        for (key, label) in [
                            ("auto_detect", "自动检测水印"),
                            ("auto_clean_metadata", "处理后自动清理元数据"),
                            ("auto_clean_invisible", "处理后自动清理隐形字符"),
                            ("auto_save_report", "自动保存 CSV 报告"),
                            ("video_keep_audio", "视频保留原音轨"),
                        ] {
                            let on = self.settings.get_str(key) == "true";
                            if ui.checkbox(&mut { on }, label).clicked() {
                                action = Some(MenuAction::QuickToggle(key));
                                ui.close_menu();
                            }
                        }
                    });
                });
                ui.menu_button("帮助(H)", |ui| {
                    if ui.button("检查更新…").clicked() { action = Some(MenuAction::CheckUpdate); ui.close_menu(); }
                    if ui.button("使用说明与插件规范").clicked() { action = Some(MenuAction::Help); ui.close_menu(); }
                    if ui.button("关于 WatermarkSuite").clicked() { action = Some(MenuAction::About); ui.close_menu(); }
                });
            });
        });
        if let Some(a) = action { self.apply_action(a); }
    }

    fn render_queue(&mut self, ctx: &egui::Context) {
        if self.files_dirty { self.recompute_stats(); }
        egui::SidePanel::left("queue").resizable(true).default_width(340.0).show(ctx, |ui| {
            ui.heading("任务队列");
            ui.horizontal(|ui| {
                if ui.button("添加文件").clicked() { self.apply_action(MenuAction::AddFiles); }
                if ui.button("添加文件夹").clicked() { self.apply_action(MenuAction::AddFolder); }
                if ui.button("清空").clicked() { self.files.clear(); self.files_dirty = true; }
            });
            ui.label(egui::RichText::new(self.file_stats.summary()).small().weak());
            ui.separator();
            let list_h = (ui.available_height() * 0.48).max(120.0);
            egui::ScrollArea::vertical().max_height(list_h).auto_shrink([false, true]).show(ui, |ui| {
                let mut remove = None;
                for (i, p) in self.files.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.small_button("×").clicked() { remove = Some(i); }
                        ui.label(p.file_name().map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| p.to_string_lossy().into_owned()));
                    });
                    ui.label(egui::RichText::new(p.to_string_lossy()).small());
                }
                if let Some(i) = remove { self.files.remove(i); self.files_dirty = true; }
                if self.files.is_empty() {
                    ui.label(egui::RichText::new("从「文件」菜单添加，或拖拽文件到窗口").weak());
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                ui.heading("当前任务功能");
                let kind = self.task_kind();
                let info = kind.info(&self.opts.op, &self.pdf_tool);
                ui.label(egui::RichText::new(info.summary).small());
                ui.separator();
                ui.label(egui::RichText::new("适用文件").strong().small());
                ui.label(egui::RichText::new(info.formats).small().weak());
                ui.label(egui::RichText::new("处理步骤").strong().small());
                for (i, s) in info.steps.iter().enumerate() {
                    ui.label(egui::RichText::new(format!("{}. {}", i + 1, s)).small());
                }
                ui.label(egui::RichText::new("注意事项").strong().small());
                for n in info.notes {
                    ui.label(egui::RichText::new(format!("· {}", n)).small().weak());
                }
                ui.separator();
                let group = info.setting_group.min(settings::GROUPS.len() - 1);
                if ui.small_button(format!("相关设置：{} →", settings::GROUPS[group].0)).clicked() {
                    self.settings_tab = SettingsTab::Global;
                    self.settings_group = group;
                    self.settings_open = true;
                }
                if info.extra_settings && ui.small_button("插件管理（下载 / 导入） →").clicked() {
                    self.settings_tab = SettingsTab::Plugins;
                    self.settings_open = true;
                }
            });
        });
    }

    fn keywords_field(ui: &mut egui::Ui, keywords: &mut String) {
        ui.label("水印关键词（留空=全局词表）");
        ui.text_edit_singleline(keywords);
    }

    fn method_combo(ui: &mut egui::Ui, id: &str, current: &mut String, choices: &[&str], global_label: &str) {
        let selected = if current.is_empty() { global_label.to_string() } else { current.clone() };
        egui::ComboBox::from_id_salt(id).selected_text(selected).show_ui(ui, |ui| {
            if ui.selectable_label(current.is_empty(), global_label).clicked() {
                current.clear();
            }
            for c in choices {
                if ui.selectable_label(current == *c, *c).clicked() {
                    *current = (*c).to_string();
                }
            }
        });
    }

    fn regions_field(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.show_regions, "指定归一化区域 x0,y0,x1,y1; …");
        if self.show_regions {
            ui.text_edit_multiline(&mut self.region_text);
            ui.label(egui::RichText::new("示例：720,780,980,960（0~1000；多区域用 ; 分隔，视频可追加 ,起始秒,结束秒）").small());
        }
    }

    fn render_config(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let kind = self.task_kind();
            ui.heading(kind.title());
            ui.label(egui::RichText::new(format!("操作：{} ｜ {}", self.opts.op, kind.desc())).small().weak());
            ui.separator();
            let cfg_h = (ui.available_height() * 0.45).max(140.0);
            egui::ScrollArea::vertical().max_height(cfg_h).auto_shrink([false, true]).show(ui, |ui| {
                match kind {
                    TaskKind::PdfAnalyze => {
                        Self::keywords_field(ui, &mut self.opts.keywords);
                    }
                    TaskKind::Pdf => {
                        ui.label("清理策略");
                        Self::method_combo(ui, "pdf_method", &mut self.opts.method,
                            settings::PDF_METHOD_CHOICES, "跟随全局设置");
                        Self::keywords_field(ui, &mut self.opts.keywords);
                        self.regions_field(ui);
                    }
                    TaskKind::Word | TaskKind::LayerB => {
                        Self::keywords_field(ui, &mut self.opts.keywords);
                    }
                    TaskKind::Image => {
                        ui.label("修复算法");
                        Self::method_combo(ui, "image_method", &mut self.opts.method,
                            settings::IMAGE_METHOD_CHOICES, "跟随全局设置");
                        self.regions_field(ui);
                    }
                    TaskKind::Video => {
                        ui.label("视频计算设备（同时更新全局设置）");
                        egui::ComboBox::from_id_salt("device")
                            .selected_text(&self.settings.video_device)
                            .show_ui(ui, |ui| {
                                for d in settings::DEVICE_CHOICES {
                                    if ui.selectable_value(&mut self.settings.video_device, (*d).into(), *d).changed() {
                                        let _ = self.settings.save();
                                    }
                                }
                            });
                        ui.label("视频修复算法");
                        Self::method_combo(ui, "video_method", &mut self.opts.method,
                            settings::VIDEO_METHOD_CHOICES, "跟随全局设置");
                        self.regions_field(ui);
                        ui.label("指定插件 ID（AI 算法可选）");
                        ui.text_edit_singleline(&mut self.opts.plugin_id);
                    }
                    TaskKind::Convert => {
                        ui.label("目标格式");
                        egui::ComboBox::from_id_salt("dest_fmt")
                            .selected_text(format!(".{}", self.dest_fmt))
                            .show_ui(ui, |ui| {
                                for &f in CONVERT_FORMATS {
                                    if ui.selectable_label(self.dest_fmt == f, format!(".{}", f)).clicked() {
                                        self.dest_fmt = f.into();
                                        self.opts.dest_fmt = self.dest_fmt.clone();
                                    }
                                }
                            });
                    }
                    TaskKind::PdfTool => {
                        let all_tools: Vec<String> = PDF_TOOL_CHOICES.iter().map(|s| s.to_string())
                            .chain(["merge".to_string(), "interleave".to_string()]).collect();
                        let cur = if self.pdf_tool.is_empty() { "scan-clean".to_string() } else { self.pdf_tool.clone() };
                        egui::ComboBox::from_id_salt("pdf_tool")
                            .selected_text(crate::pdf_tools::tool_label(&cur))
                            .show_ui(ui, |ui| {
                                for t in &all_tools {
                                    if ui.selectable_label(cur == *t, crate::pdf_tools::tool_label(t)).clicked() {
                                        self.pdf_tool = t.clone();
                                        self.opts.pdf_tool = t.clone();
                                        self.pdf_param = default_pdf_param(t).into();
                                        self.opts.pdf_param = self.pdf_param.clone();
                                    }
                                }
                            });
                        ui.label("工具参数（页范围 / 选项，见左下说明）");
                        if ui.text_edit_singleline(&mut self.pdf_param).changed() {
                            self.opts.pdf_param = self.pdf_param.clone();
                        }
                        ui.label(egui::RichText::new(pdf_param_hint(&self.pdf_tool)).small().weak());
                        if matches!(self.pdf_tool.as_str(), "add-watermark" | "add-header-footer") {
                            Self::keywords_field(ui, &mut self.opts.keywords);
                        }
                        if matches!(self.pdf_tool.as_str(), "colored-handwriting" | "page-ops") {
                            self.regions_field(ui);
                        }
                    }
                    TaskKind::Plain => {
                        ui.label(egui::RichText::new("当前任务无需单独参数，点击「开始处理」即可。").weak());
                    }
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(egui::RichText::new("▶ 开始处理").strong()).clicked() {
                    self.start_run(ctx);
                }
                if self.running { ui.label("处理中…"); }
            });
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                ui.heading("本次执行细节");
                self.render_execution_details(ui, kind);
            });
        });
    }

    fn render_execution_details(&mut self, ui: &mut egui::Ui, kind: TaskKind) {
        if self.files_dirty { self.recompute_stats(); }
        let s = &self.settings;
        let on = |b: bool| if b { "开" } else { "关" };
        ui.label(egui::RichText::new(format!("队列：{}", self.file_stats.summary())).small());
        let mode = match s.output_mode.as_str() {
            "folder" => format!("输出到目录 {}（后缀 {}）", s.output_dir, s.output_suffix),
            "overwrite" => "覆盖原文件".into(),
            _ => format!("同名另存（后缀 {}）", s.output_suffix),
        };
        ui.label(egui::RichText::new(format!("输出：{}", mode)).small());
        ui.label(egui::RichText::new(format!("备份：{} · 跳过已处理：{} · CSV 报告：{}",
            on(s.backup_before_overwrite), on(s.skip_processed), on(s.auto_save_report))).small().weak());
        ui.label(egui::RichText::new(format!("联动：清理元数据 {} · 清理隐形字符 {} · 自动检测 {}",
            on(s.auto_clean_metadata), on(s.auto_clean_invisible), on(s.auto_detect))).small().weak());
        let policy = if self.opts.method.is_empty() {
            match kind {
                TaskKind::Pdf => s.pdf_default_method.clone(),
                TaskKind::Image => s.image_method.clone(),
                TaskKind::Video => s.video_method.clone(),
                _ => String::new(),
            }
        } else { self.opts.method.clone() };
        let dev = if kind == TaskKind::Video { format!(" · 设备 {}", s.video_device) } else { String::new() };
        ui.label(egui::RichText::new(format!("生效策略：{}{}", if policy.is_empty() { "-".into() } else { policy }, dev)).small());
        if kind == TaskKind::Convert {
            ui.label(egui::RichText::new(format!("目标格式：.{} · 已存在时：{}", self.dest_fmt, s.convert_on_exists)).small());
        }
        if kind == TaskKind::PdfTool {
            ui.label(egui::RichText::new(format!("PDF 工具：{} · 参数：{}",
                crate::pdf_tools::tool_label(&self.pdf_tool),
                if self.pdf_param.trim().is_empty() { "-" } else { &self.pdf_param })).small());
        }
        ui.label(egui::RichText::new("预计步骤：").strong().small());
        for (i, st) in kind.info(&self.opts.op, &self.pdf_tool).steps.iter().enumerate() {
            ui.label(egui::RichText::new(format!("  {}. {}", i + 1, st)).small().weak());
        }
        ui.separator();
        let mut warnings: Vec<String> = Vec::new();
        if s.output_mode == "overwrite" {
            warnings.push("输出方式为「覆盖原文件」，请确认已开启覆盖前备份".into());
        }
        if s.convert_delete_source && kind == TaskKind::Convert {
            warnings.push("已开启「转换成功后删除原文件」，操作不可逆".into());
        }
        let expected = kind.expected_kind(&self.opts.op);
        if expected != "any" {
            let matched = match expected {
                "pdf" => self.file_stats.pdf,
                "word" => self.file_stats.word,
                "image" => self.file_stats.image,
                "video" => self.file_stats.video,
                "text" => self.file_stats.text,
                _ => 0,
            };
            let mismatch = self.file_stats.total.saturating_sub(matched);
            if mismatch > 0 {
                warnings.push(format!("队列中有 {} 个文件与当前任务类型不匹配，将被跳过或报错", mismatch));
            }
        }
        if kind == TaskKind::Video {
            let method = if self.opts.method.is_empty() { s.video_method.as_str() } else { self.opts.method.as_str() };
            if matches!(method, "lama" | "sttn" | "opencv") {
                let pid = if self.opts.plugin_id.is_empty() { s.preferred_plugin.as_str() } else { self.opts.plugin_id.as_str() };
                let installed = plugins::list_plugins().iter().any(|p| p.enabled && (pid.is_empty() || p.id == pid));
                if !installed {
                    warnings.push(format!("算法 {} 需要已启用的 AI 插件/模型，请在「设置 → 插件管理」安装", method));
                }
            }
            if !self.has_gpu && (s.video_device == "cuda" || s.video_device == "onnx-gpu") {
                warnings.push("本机未检测到 NVIDIA GPU，所选设备将回退 CPU".into());
            } else if !self.has_gpu && s.video_device == "auto" {
                warnings.push("本机未检测到 NVIDIA GPU，视频将使用 CPU 路径".into());
            }
        }
        if warnings.is_empty() {
            ui.label(egui::RichText::new("✓ 未发现明显风险").small().color(egui::Color32::from_rgb(30, 130, 60)));
        } else {
            for w in warnings {
                ui.label(egui::RichText::new(format!("⚠ {}", w)).small().color(ui.visuals().error_fg_color));
            }
        }
    }

    fn render_center(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("intro").resizable(true).default_width(360.0).show(ctx, |ui| {
            ui.heading("进度与运行日志");
            if ui.button("设置与插件管理…").clicked() {
                self.settings_tab = SettingsTab::Plugins;
                self.settings_open = true;
            }
            let status = if self.running {
                if self.progress_total > 0 {
                    format!("处理中：第 {}/{} 个", self.progress_done.saturating_add(1).min(self.progress_total), self.progress_total)
                } else { "处理中…".into() }
            } else if self.progress >= 1.0 && self.progress_total > 0 {
                format!("已完成：{} 个文件", self.progress_total)
            } else {
                format!("就绪 · 队列 {} 个文件", self.file_stats.total)
            };
            ui.label(egui::RichText::new(status).small().weak());
            let cur = self.current_file.clone();
            if self.running && !cur.is_empty() {
                ui.label(egui::RichText::new(cur).small().weak());
            }
            ui.add(egui::ProgressBar::new(self.progress).show_percentage());
            ui.separator();
            ui.label("运行日志");
            egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, true])
                .show(ui, |ui| {
                    if let Ok(logs) = self.logs.lock() {
                        for l in logs.iter().rev().take(200).rev() {
                            let color = if l.contains('✓') || l.contains("OK") { egui::Color32::from_rgb(30, 130, 60) }
                                else if l.contains('✗') || l.contains("失败") { egui::Color32::from_rgb(190, 50, 50) }
                                else { egui::Color32::GRAY };
                            render_log_line(ui, l, color);
                        }
                    }
                });
        });
    }

    fn drain_update(&mut self) {
        let msgs: Vec<UpdateMsg> = if let Some(rx) = &self.update_rx {
            rx.try_iter().collect()
        } else { vec![] };
        for msg in msgs {
            match msg {
                UpdateMsg::Checked(Ok(info)) => {
                    self.update_busy = false;
                    let newer = crate::update::is_newer(&info.version, settings::APP_VERSION);
                    self.update_status = if newer {
                        format!("发现新版本 v{}，可一键下载并自动更新", info.version)
                    } else {
                        format!("当前已是最新版本（v{}）", settings::APP_VERSION)
                    };
                    self.log(format!("检查更新：{} v{}｜当前 v{}｜{}",
                        info.source, info.version, settings::APP_VERSION, self.update_status));
                    self.update_info = Some(info);
                }
                UpdateMsg::Checked(Err(e)) => {
                    self.update_busy = false;
                    self.update_status = format!("检查失败：{}", e);
                    self.log(format!("检查更新失败：{}", e));
                }
                UpdateMsg::Progress(p) => self.update_progress = p,
                UpdateMsg::Done(Ok(())) => {
                    self.update_status = "更新完成，正在启动新版本…".into();
                }
                UpdateMsg::Done(Err(e)) => {
                    self.update_busy = false;
                    self.update_status = format!("更新失败：{}", e);
                    self.log(format!("自动更新失败：{}", e));
                }
            }
        }
    }

    fn render_workflow_window(&mut self, ctx: &egui::Context) {
        if !self.workflow_open { return; }
        let mut open = self.workflow_open;
        let mut run_w: Option<crate::workflows::Workflow> = None;
        let mut del_name: Option<String> = None;
        let mut save_current: Option<String> = None;
        let mut append_to: Option<usize> = None;
        let wfs = crate::workflows::list();
        egui::Window::new("我的工作流 · WatermarkSuite")
            .open(&mut open)
            .default_size((620.0, 440.0))
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label(egui::RichText::new(
                    "工作流按步骤串行处理队列文件，前一步输出作为下一步输入；预设与自定义流程保存在 config/workflows.json。"
                ).small().weak());
                ui.separator();
                ui.heading("已保存的工作流");
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    for (i, w) in wfs.iter().enumerate() {
                        let sel = self.workflow_selected == Some(i);
                        if ui.selectable_label(sel, &w.name).clicked() {
                            self.workflow_selected = Some(i);
                            self.workflow_name = w.name.clone();
                        }
                        let steps: Vec<String> = w.steps.iter().map(crate::workflows::step_summary).collect();
                        ui.label(egui::RichText::new(steps.join("  →  ")).small().weak());
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if let Some(i) = self.workflow_selected {
                        if ui.button("▶ 运行选中工作流").clicked() { run_w = Some(wfs[i].clone()); }
                        if ui.button("删除选中").clicked() { del_name = Some(wfs[i].name.clone()); }
                        if ui.button("＋ 追加当前任务到选中").clicked() { append_to = Some(i); }
                    }
                });
                ui.separator();
                ui.label("名称（把当前任务配置保存为新工作流）：");
                ui.horizontal(|ui| {
                    ui.text_edit_singleline(&mut self.workflow_name);
                    if ui.button("保存当前任务").clicked() {
                        save_current = Some(self.workflow_name.clone());
                    }
                });
                ui.label(egui::RichText::new(&self.workflow_msg).small().weak());
                ui.label(egui::RichText::new(format!("当前任务：{}",
                    crate::workflows::step_summary(&self.opts))).small());
            });
        self.workflow_open = open;
        if let Some(w) = run_w {
            self.workflow_open = false;
            ctx.request_repaint();
            self.start_workflow(&w, ctx);
        }
        if let Some(name) = del_name {
            match crate::workflows::delete(&name) {
                Ok(()) => { self.workflow_selected = None; self.workflow_msg = format!("已删除工作流「{}」", name); }
                Err(e) => self.workflow_msg = format!("删除失败：{}", e),
            }
        }
        if let Some(i) = append_to {
            let mut w = wfs[i].clone();
            let mut step = self.opts.clone();
            if step.op == "auto" { step.op = "pdf".into(); }
            w.steps.push(step);
            match crate::workflows::save(w) {
                Ok(()) => self.workflow_msg = "已将当前任务追加到该工作流".into(),
                Err(e) => self.workflow_msg = format!("保存失败：{}", e),
            }
        }
        if let Some(name) = save_current {
            let mut step = self.opts.clone();
            if step.op == "auto" { step.op = "pdf".into(); }
            let w = crate::workflows::Workflow { name, steps: vec![step] };
            match crate::workflows::save(w) {
                Ok(()) => self.workflow_msg = "已保存新工作流".into(),
                Err(e) => self.workflow_msg = format!("保存失败：{}", e),
            }
        }
    }

    fn render_update_window(&mut self, ctx: &egui::Context) {
        if !self.update_open { return; }
        let mut open = self.update_open;
        let mut close_clicked = false;
        let mut start_download: Option<crate::update::ReleaseInfo> = None;
        egui::Window::new("检查更新 · WatermarkSuite")
            .open(&mut open)
            .default_size((560.0, 400.0))
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label(format!("当前版本：v{}", settings::APP_VERSION));
                ui.separator();
                if let Some(info) = &self.update_info {
                    let newer = crate::update::is_newer(&info.version, settings::APP_VERSION);
                    ui.label(format!("最新版本：v{}   来源：{}", info.version, info.source));
                    if !info.published_at.is_empty() {
                        ui.label(egui::RichText::new(format!("发布时间：{}", info.published_at)).small().weak());
                    }
                    let color = if newer { egui::Color32::from_rgb(30, 130, 60) } else { egui::Color32::GRAY };
                    ui.label(egui::RichText::new(if newer {
                        "发现新版本，点击「下载并自动更新」即可替换并重启（无需 bat/ps）"
                    } else {
                        "当前已是最新版本"
                    }).color(color));
                    if !info.notes.trim().is_empty() {
                        ui.separator();
                        ui.label("更新说明：");
                        egui::ScrollArea::vertical().max_height(130.0).show(ui, |ui| {
                            ui.label(egui::RichText::new(info.notes.as_str()).small());
                        });
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if newer && !self.update_busy && !info.asset_url.is_empty()
                            && ui.button(egui::RichText::new("⬇ 下载并自动更新").strong()).clicked() {
                            start_download = Some(info.clone());
                        }
                        if ui.button("打开发布页").clicked() {
                            let _ = no_console(std::process::Command::new("explorer")).arg(&info.page_url).spawn();
                        }
                        if ui.button("关闭").clicked() { close_clicked = true; }
                    });
                } else {
                    ui.label(&self.update_status);
                }
                if self.update_busy {
                    ui.separator();
                    ui.add(egui::ProgressBar::new(self.update_progress).show_percentage());
                    ui.label(egui::RichText::new(&self.update_status).small());
                }
            });
        if close_clicked { open = false; }
        self.update_open = open;
        if let Some(info) = start_download {
            self.update_busy = true;
            self.update_progress = 0.0;
            self.update_status = "正在下载更新包…".into();
            let (tx, rx) = mpsc::channel();
            self.update_rx = Some(rx);
            std::thread::spawn(move || {
                let sender = tx.clone();
                let r = crate::update::download_and_apply(&info, &|p| {
                    let _ = sender.send(UpdateMsg::Progress(p));
                });
                let _ = tx.send(UpdateMsg::Done(r));
            });
        }
    }

    fn render_settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open { return; }
        let mut open = self.settings_open;
        egui::Window::new("设置 · 全局开关与插件管理")
            .open(&mut open)
            .default_size((920.0, 680.0))
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.settings_tab, SettingsTab::Global, "全局设置");
                    ui.selectable_value(&mut self.settings_tab, SettingsTab::Plugins, "插件管理（下载 / 导入）");
                    ui.selectable_value(&mut self.settings_tab, SettingsTab::Env, "环境与格式");
                    ui.selectable_value(&mut self.settings_tab, SettingsTab::About, "关于与说明");
                });
                ui.separator();
                match self.settings_tab {
                    SettingsTab::Global => self.render_global_settings(ui),
                    SettingsTab::Plugins => self.render_plugin_manager(ui, ctx),
                    SettingsTab::Env => self.render_env(ui),
                    SettingsTab::About => self.render_about(ui),
                }
            });
        self.settings_open = open;
    }

    fn render_global_settings(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (i, (name, _)) in GROUPS.iter().enumerate() {
                ui.selectable_value(&mut self.settings_group, i, *name);
            }
            if ui.button("最佳效果默认").on_hover_text("一键恢复质量优先的默认配置（保留原件、不上传云端）").clicked() {
                self.settings = Settings::default();
                let _ = self.settings.save();
                self.ai_status = None;
                self.log("已恢复「最佳效果」默认设置".into());
            }
            if ui.button("保存设置").clicked() {
                let _ = self.settings.save();
                self.log("设置已保存".into());
            }
        });
        ui.separator();
        let group = GROUPS.get(self.settings_group).unwrap_or(&GROUPS[0]);
        ui.label(egui::RichText::new("默认已按最佳效果配置（质量优先、本地离线、不覆盖原件）；每项下方灰色小字说明功能，下拉选项后附能力提示，修改后即时生效并自动保存。").small().weak());
        if group.0 == "AI 引擎与模型" && self.ai_status.is_none() {
            self.ai_status = Some(crate::ai_local::probe(&self.settings));
        }
        let ai_lines = if group.0 == "AI 引擎与模型" {
            self.ai_status.as_ref().map(crate::ai_local::status_lines).unwrap_or_default()
        } else { vec![] };
        let ai_pull_busy = self.ai_pull_busy;
        let ai_msg = self.ai_msg.clone();
        let rewrite_model = self.settings.get_str("rewrite_model");
        let ollama_missing = self.ai_status.as_ref().map(|s| s.ollama_exe.is_none()).unwrap_or(false);
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading(group.0);
            if group.0 == "AI 引擎与模型" {
                ui.group(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("本地模型与引擎状态（全离线）").strong());
                        if ui.small_button("重新检测").clicked() {
                            self.ai_status = Some(crate::ai_local::probe(&self.settings));
                        }
                        if ui.small_button("打开模型目录").clicked() {
                            let dir = crate::settings::models_dir();
                            let _ = std::fs::create_dir_all(&dir);
                            let _ = no_console(std::process::Command::new("explorer")).arg(dir).spawn();
                        }
                        if ui.small_button("插件管理下载").clicked() {
                            self.settings_tab = SettingsTab::Plugins;
                        }
                    });
                    for line in &ai_lines {
                        render_log_line(ui, line, egui::Color32::GRAY);
                    }
                    if ollama_missing {
                        ui.horizontal(|ui| {
                            if ui.small_button("下载 Ollama 安装包")
                                .on_hover_text(crate::ai_local::OLLAMA_SETUP_URL).clicked() {
                                open_url(crate::ai_local::OLLAMA_SETUP_URL);
                            }
                            ui.label(egui::RichText::new("安装后再点「重新检测」与「下载模型」，全部在本机运行").small().weak());
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("拉取 Ollama 本地模型：").small());
                        if ai_pull_busy {
                            ui.spinner();
                            ui.label(egui::RichText::new("正在下载到本地，请稍候…").small());
                        } else if ui.small_button(format!("下载 {}", rewrite_model)).clicked() {
                            let model = rewrite_model.clone();
                            let (tx, rx) = mpsc::channel();
                            self.ai_pull_rx = Some(rx);
                            self.ai_pull_busy = true;
                            self.ai_msg = format!("准备拉取本地模型：{}", model);
                            let logger = make_logger(Some(tx.clone()));
                            let ctx2 = ui.ctx().clone();
                            std::thread::spawn(move || {
                                let res = crate::ai_local::pull_ollama_model(&model, &logger);
                                if let Err(e) = res { logger(format!("✗ {}", e)); }
                                let _ = tx.send("__DONE__".into());
                                ctx2.request_repaint();
                            });
                        }
                    });
                    if !ai_msg.is_empty() {
                        ui.label(egui::RichText::new(&ai_msg).small().color(ui.visuals().hyperlink_color));
                    }
                    ui.label(egui::RichText::new("模型权重全部保存在本机 models/ 或 Ollama 目录；也可在「插件管理」用自定义直链下载 .onnx/.pt/.pth/.safetensors 权重，云端后端保持关闭。").small().weak());
                });
                ui.add_space(4.0);
            }
            for field in group.1 {
                let cur = self.settings.get_str(field.key);
                let mut val = cur.clone();
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(field.label).strong())
                        .on_hover_text(field.desc);
                    let changed = match field.kind {
                        FieldKind::Bool => {
                            let mut b = cur == "true";
                            let text = if b { "开" } else { "关" };
                            let c = ui.checkbox(&mut b, text).changed();
                            if c { val = b.to_string(); }
                            c
                        }
                        FieldKind::Int => {
                            let mut i = val.parse::<i64>().unwrap_or(0);
                            let c = ui.add(egui::DragValue::new(&mut i).speed(1.0)).changed();
                            if c { val = i.to_string(); }
                            c
                        }
                        FieldKind::Float => {
                            let mut f = val.parse::<f64>().unwrap_or(0.0);
                            let c = ui.add(egui::DragValue::new(&mut f).speed(0.1)).changed();
                            if c { val = f.to_string(); }
                            c
                        }
                        FieldKind::Choice(choices) => {
                            let mut picked = cur.clone();
                            let mut c = false;
                            let h0 = settings::choice_hint(field.key, &picked);
                            let selected = if h0.is_empty() { picked.clone() } else { format!("{} · {}", picked, h0) };
                            egui::ComboBox::from_id_salt(field.key)
                                .selected_text(selected)
                                .width(420.0)
                                .show_ui(ui, |ui| {
                                    for ch in choices {
                                        let hint = settings::choice_hint(field.key, ch);
                                        let label = if hint.is_empty() { (*ch).to_string() }
                                            else { format!("{} · {}", ch, hint) };
                                        if ui.selectable_value(&mut picked, (*ch).to_string(), label).clicked() { c = true; }
                                    }
                                });
                            if c { val = picked; }
                            c
                        }
                        FieldKind::Dir | FieldKind::Text => {
                            let c = ui.text_edit_singleline(&mut val).changed();
                            if matches!(field.kind, FieldKind::Dir) && ui.small_button("浏览").clicked() {
                                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                    val = d.to_string_lossy().into_owned();
                                    self.settings.set_str(field.key, &val);
                                    let _ = self.settings.save();
                                }
                            }
                            c
                        }
                    };
                    if changed {
                        self.settings.set_str(field.key, &val);
                        let _ = self.settings.save();
                        if matches!(field.key, "models_dir" | "ocr_engine" | "detection_backend"
                            | "rewrite_endpoint" | "rewrite_model" | "allow_remote") {
                            self.ai_status = None;
                        }
                    }
                });
                ui.label(egui::RichText::new(format!("　{}", field.desc)).small().weak());
                if let FieldKind::Choice(_) = field.kind {
                    let h = settings::choice_hint(field.key, &val);
                    if !h.is_empty() {
                        ui.label(egui::RichText::new(format!("　· 当前「{}」：{}", val, h)).small()
                            .color(ui.visuals().hyperlink_color));
                    }
                }
                ui.add_space(2.0);
            }
        });
    }

    fn render_plugin_manager(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.drain_logs();
        ui.horizontal(|ui| {
            ui.label(format!("插件目录：{}", settings::plugins_dir().display()));
            if ui.button("打开插件目录").clicked() {
                let _ = no_console(std::process::Command::new("explorer")).arg(settings::plugins_dir()).spawn();
            }
            if ui.button("刷新").clicked() {
                self.candidates = plugins::scan_local_candidates(&[]);
                self.plugin_msg = format!("已扫描本机下载候选：{} 项", self.candidates.len());
            }
            if self.plugin_busy { ui.spinner(); ui.label("后台下载中…"); }
        });
        ui.separator();

        // 1) 网络下载插件
        ui.collapsing("① 网络下载插件与本地模型（内置目录 + 自定义直链）", |ui| {
            ui.label(egui::RichText::new("内置目录含本地 AI 模型权重（.onnx，下载后自动同步到 models/）与参考实现源码；全部可离线使用，重复点击会提示「已下载」。").small().weak());
            egui::ScrollArea::vertical().max_height(230.0).show(ui, |ui| {
                for (i, item) in CATALOG.iter().enumerate() {
                    let installed = plugins::find_installed(item.id, item.url);
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut self.selected_catalog, i, item.name);
                            match &installed {
                                Some((rec, true)) => {
                                    ui.label(egui::RichText::new("√ 已下载").small()
                                        .color(egui::Color32::from_rgb(30, 130, 60)));
                                    if ui.small_button("重新安装").clicked() {
                                        self.spawn_plugin_install(ctx, item.url.to_string(), item.id.to_string(), item.sha256.to_string(), true);
                                    }
                                    if ui.small_button("卸载").clicked() {
                                        if let Err(e) = plugins::uninstall(&rec.id) { self.plugin_msg = e; }
                                        else { self.plugin_msg = format!("已卸载插件：{}", rec.name); }
                                    }
                                }
                                Some((rec, false)) => {
                                    ui.label(egui::RichText::new("▲ 上次解压不完整（仅清单）").small()
                                        .color(ui.visuals().warn_fg_color));
                                    if ui.button("重新下载修复").clicked() {
                                        self.spawn_plugin_install(ctx, item.url.to_string(), item.id.to_string(), item.sha256.to_string(), true);
                                    }
                                    let _ = rec;
                                }
                                None => {
                                    if ui.button("下载并安装").clicked() {
                                        self.spawn_plugin_install(ctx, item.url.to_string(), item.id.to_string(), item.sha256.to_string(), false);
                                    }
                                }
                            }
                        });
                        ui.label(egui::RichText::new(format!("[{}] {}", item.category, item.desc)).small());
                        ui.label(egui::RichText::new(item.url).small());
                        if let Some((rec, true)) = &installed {
                            ui.label(egui::RichText::new(format!("已安装位置：{}", rec.dir)).small().weak());
                        }
                    });
                }
            });
            ui.horizontal(|ui| {
                ui.label("自定义直链：");
                ui.add(egui::TextEdit::singleline(&mut self.custom_url).hint_text("https://.../plugin.zip 或 .onnx"));
            });
            ui.horizontal(|ui| {
                ui.label("SHA-256（可选）：");
                ui.text_edit_singleline(&mut self.custom_sha);
                if ui.button("下载并安装").clicked() {
                    if self.custom_url.trim().is_empty() {
                        self.plugin_msg = "请先输入下载地址".into();
                    } else {
                        let url = self.custom_url.trim().to_string();
                        self.spawn_plugin_install(ctx, url.clone(), url, self.custom_sha.trim().to_string(), false);
                    }
                }
            });
        });

        // 2) 浏览本机已下载插件并复制到插件目录
        ui.collapsing("② 浏览本机已下载插件 → 复制到插件目录", |ui| {
            ui.horizontal(|ui| {
                if ui.button("浏览文件…").clicked() {
                    if let Some(f) = rfd::FileDialog::new()
                        .add_filter("插件/模型/压缩包", &["zip", "onnx", "pt", "pth", "safetensors", "exe", "py", "toml", "json"])
                        .pick_file() {
                        self.candidates.insert(0, LocalCandidate {
                            path: f.clone(), size: std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0),
                            modified: String::new(), hint: "手动选择".into(),
                        });
                        self.selected_candidate = Some(0);
                    }
                }
                if ui.button("浏览文件夹…").clicked() {
                    if let Some(d) = rfd::FileDialog::new().pick_folder() {
                        self.candidates.insert(0, LocalCandidate {
                            path: d.clone(), size: 0, modified: String::new(), hint: "插件目录".into(),
                        });
                        self.selected_candidate = Some(0);
                    }
                }
                if ui.button("扫描下载目录").clicked() {
                    self.candidates = plugins::scan_local_candidates(&[]);
                    self.selected_candidate = None;
                }
            });
            egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                let mut copy_idx = None;
                for (i, c) in self.candidates.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.selected_candidate, Some(i),
                            c.path.file_name().map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_else(|| c.path.to_string_lossy().into_owned()));
                        if ui.small_button("复制到插件目录").clicked() { copy_idx = Some(i); }
                    });
                    ui.label(egui::RichText::new(format!("{} · {} · {} · {}",
                        c.path.display(), c.hint, human_size(c.size), c.modified)).small());
                }
                if let Some(i) = copy_idx {
                    let p = self.candidates[i].path.clone();
                    let logger = self.plugin_logger(ctx);
                    match plugins::install_from_path(&p, "local", "", "", &logger) {
                        Ok(r) => self.plugin_msg = format!("✓ 已复制并安装插件：{} → {}", r.name, r.dir),
                        Err(e) => self.plugin_msg = format!("✗ 复制失败：{}", e),
                    }
                }
            });
        });

        // 3) 已安装插件
        let installed_list = plugins::list_plugins();
        ui.collapsing(format!("③ 已安装插件（{}）", installed_list.len()), |ui| {
            ui.horizontal(|ui| {
                if ui.small_button("清理重复/失效项").clicked() {
                    let (dirs, regs) = plugins::cleanup_duplicates();
                    self.plugin_msg = format!("已清理重复目录 {} 个、失效登记 {} 条", dirs, regs);
                }
                if ui.small_button("刷新列表").clicked() {
                    self.plugin_msg = format!("已刷新，共 {} 个插件", plugins::list_plugins().len());
                }
            });
            egui::ScrollArea::vertical().max_height(190.0).show(ui, |ui| {
                for p in &installed_list {
                    let complete = plugins::dir_has_content(std::path::Path::new(&p.dir));
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            let mut on = p.enabled;
                            if ui.checkbox(&mut on, "").changed() { plugins::set_enabled(&p.id, on); }
                            ui.label(egui::RichText::new(&p.name).strong());
                            ui.label(egui::RichText::new(format!("[{} / {}]", p.kind, p.category)).weak());
                            if !complete {
                                ui.label(egui::RichText::new("▲ 仅清单，缺少文件").small()
                                    .color(ui.visuals().warn_fg_color));
                                if !p.url.is_empty() && ui.small_button("从缓存重新解压").clicked() {
                                    self.spawn_plugin_install(ctx, p.url.clone(), p.id.clone(), String::new(), true);
                                }
                            }
                            if ui.small_button("打开目录").clicked() {
                                let _ = no_console(std::process::Command::new("explorer")).arg(&p.dir).spawn();
                            }
                            if ui.small_button("卸载").clicked() {
                                if let Err(e) = plugins::uninstall(&p.id) { self.plugin_msg = e; }
                                else { self.plugin_msg = format!("已卸载插件：{}", p.name); }
                            }
                        });
                        ui.label(egui::RichText::new(&p.description).small());
                        ui.label(egui::RichText::new(p.dir.as_str()).small());
                    });
                }
                if installed_list.is_empty() { ui.label("尚未安装插件，可从上方网络下载或浏览本机导入"); }
            });
        });
        ui.separator();
        ui.label(egui::RichText::new(&self.plugin_msg).small());
    }

    /// 在后台线程中下载/重新安装插件；已安装或已有缓存时自动跳过下载
    fn spawn_plugin_install(&mut self, ctx: &egui::Context, url: String, label: String, sha: String, force: bool) {
        if self.plugin_busy {
            self.plugin_msg = "已有插件下载任务正在进行，请稍候".into();
            return;
        }
        self.plugin_busy = true;
        self.plugin_msg = if force { format!("重新安装：{}", label) } else { format!("检查/下载：{}", label) };
        let (tx, rx) = mpsc::channel();
        self.plugin_rx = Some(rx);
        let done_tx = tx.clone();
        let logger = make_logger(Some(tx.clone()));
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let res = if force {
                plugins::reinstall_from_url(&url, &label, &sha, &logger)
            } else {
                plugins::install_from_url(&url, &label, &sha, &logger)
            };
            match res {
                Ok(r) => logger(format!("√ 插件就绪：{}（{}）", r.name, r.dir)),
                Err(e) => logger(format!("✗ 插件下载/安装失败：{}", e)),
            }
            let _ = done_tx.send("__DONE__".into());
            ctx2.request_repaint();
        });
    }

    fn plugin_logger(&self, ctx: &egui::Context) -> LogFn {
        let tx = self.log_tx.clone();
        let ctx2 = ctx.clone();
        Arc::new(move |m| { let _ = tx.send(m); ctx2.request_repaint(); })
    }

    fn render_env(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading("环境与计算设备自检");
            for (k, ok, detail) in crate::video_engine::probe_env() {
                ui.horizontal(|ui| {
                    ui.label(if ok { "✓" } else { "--" });
                    ui.label(egui::RichText::new(&k).strong());
                    ui.label(egui::RichText::new(detail).weak());
                });
            }
            ui.separator();
            ui.heading("本地 AI 引擎与模型自检");
            if self.ai_status.is_none() {
                self.ai_status = Some(crate::ai_local::probe(&self.settings));
            }
            if let Some(ai) = &self.ai_status {
                for line in crate::ai_local::status_lines(ai) {
                    render_log_line(ui, &line, egui::Color32::GRAY);
                }
            }
            ui.separator();
            ui.heading("支持格式转换矩阵（纯 Rust 原生）");
            for (src, dests) in crate::convert_engine::conversion_matrix() {
                ui.label(format!(".{} → {}", src, dests.iter().map(|d| format!(".{}", d)).collect::<Vec<_>>().join(", ")));
            }
        });
    }

    fn render_about(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading("关于 WatermarkSuite · Rust 版");
            ui.label("纯 Rust 原生单文件 exe，无 bat / PowerShell 启动脚本，无中文乱码问题。");
            ui.label("所有全局开关集中在「设置 → 全局设置」，默认已按最佳效果预设；AI 引擎与模型全本地化，云端后端默认关闭。");
            ui.label("插件与本地模型下载、本机已下载浏览与复制集中在「设置 → 插件管理」。");
            ui.separator();
            ui.heading("本地模型与下载说明");
            ui.label("· AI 引擎与模型页显示本地权重、Ollama 服务、OCR/检测实际生效后端，支持一键拉取 Ollama 本地模型。");
            ui.label("· 插件管理内置 RapidOCR PP-OCRv4 ONNX 权重（带 SHA-256 校验）与 5 个参考源码包，支持自定义直链。");
            ui.label("· 下载的 .onnx/.pt/.pth/.safetensors 权重自动同步到 models/，由本地 Python/二进制插件调用，不上传云端。");
            ui.separator();
            ui.heading("使用说明");
            ui.label("1. 「文件」→ 添加文件/文件夹；2. 从顶部菜单选择处理功能；3. 右侧配置策略、设备与区域；4. 点击「开始处理」。");
            ui.label("视频设备可在「视频处理 → 计算设备」或「全局设置 → 视频与计算设备」选择 auto / cpu / cuda / directml / onnx-gpu。");
            ui.label("仅适用于自有或已获授权文件；统计型文本水印无法完全无损移除。");
            ui.separator();
            ui.heading("插件规范（plugins/installed/<id>/plugin.toml）");
            ui.label("id / name / version / kind(python|binary|model|pack|source) / category / entry / description / capabilities");
            ui.label("下载来源参考：guillaumemeyer/watermarks-remover、ZingZing001/WaterMarkRemovalTool、");
            ui.label("YaoFANGUK/video-subtitle-remover、D-Ogi/WatermarkRemover-AI、xuliang2024/video-watermark-remover。");
            ui.label("启动器仅调用同一目录下的 config/、plugins/、models/、output/，不需 Python 运行时。");
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_logs();
        self.drain_update();
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter()
            .filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() {
            self.files.extend(dropped);
            self.files.sort();
            self.files.dedup();
        }
        self.render_menu(ctx);
        self.render_queue(ctx);
        self.render_config(ctx);
        self.render_center(ctx);
        self.render_settings_window(ctx);
        self.render_workflow_window(ctx);
        self.render_update_window(ctx);
        if self.running || self.plugin_busy || self.update_busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }
}

fn setup_fonts(ctx: &egui::Context) {
    ctx.set_pixels_per_point(1.2);
    let mut fonts = FontDefinitions::default();
    let candidates = [
        r"C:\Windows\Fonts\Deng.ttf",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\NotoSansSC-VF.ttf",
        r"C:\Windows\Fonts\SimsunExtG.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert("CJK".to_string(), FontData::from_owned(bytes));
            fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "CJK".to_string());
            fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "CJK".to_string());
            break;
        }
    }
    ctx.set_fonts(fonts);
}
