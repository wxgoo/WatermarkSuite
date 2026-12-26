//! 内置插件下载目录（可在设置界面直接下载安装）
#[derive(Debug, Clone)]
pub struct CatalogItem {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub kind: &'static str,
    pub desc: &'static str,
    pub url: &'static str,
}

pub const CATALOG: &[CatalogItem] = &[
    CatalogItem {
        id: "watermarks-remover",
        name: "watermarks-remover（PDF/文档内容流参考实现）",
        category: "pdf",
        kind: "source",
        desc: "guillaumemeyer/watermarks-remover · PDF 内容流与图层水印清理参考源码包",
        url: "https://github.com/guillaumemeyer/watermarks-remover/archive/refs/heads/main.zip",
    },
    CatalogItem {
        id: "watermark-removal-tool",
        name: "WaterMarkRemovalTool（批量文档/图片工具）",
        category: "general",
        kind: "source",
        desc: "ZingZing001/WaterMarkRemovalTool · 批处理水印清理参考实现",
        url: "https://github.com/ZingZing001/WaterMarkRemovalTool/archive/refs/heads/main.zip",
    },
    CatalogItem {
        id: "video-subtitle-remover",
        name: "video-subtitle-remover（视频硬字幕/文字水印）",
        category: "video",
        kind: "source",
        desc: "YaoFANGUK/video-subtitle-remover · 自动检测与修复视频硬字幕（含 GPU 推理脚本）",
        url: "https://github.com/YaoFANGUK/video-subtitle-remover/archive/refs/heads/main.zip",
    },
    CatalogItem {
        id: "watermark-remover-ai",
        name: "WatermarkRemover-AI（AI 检测 + LaMA 修复）",
        category: "ai",
        kind: "source",
        desc: "D-Ogi/WatermarkRemover-AI · AI 水印定位与修复参考实现",
        url: "https://github.com/D-Ogi/WatermarkRemover-AI/archive/refs/heads/main.zip",
    },
    CatalogItem {
        id: "video-watermark-remover",
        name: "video-watermark-remover（视频角标/区域模板）",
        category: "video",
        kind: "source",
        desc: "xuliang2024/video-watermark-remover · 归一化区域与视频去角标参考实现",
        url: "https://github.com/xuliang2024/video-watermark-remover/archive/refs/heads/main.zip",
    },
];
