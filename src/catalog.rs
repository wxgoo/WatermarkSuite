//! 内置插件与本地模型下载目录（可在设置界面直接下载安装）
#[derive(Debug, Clone)]
pub struct CatalogItem {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub kind: &'static str,
    pub desc: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
}

pub const CATALOG: &[CatalogItem] = &[
    // ---- 本地 AI 模型权重（下载后自动同步到 models/，全程离线推理）----
    CatalogItem {
        id: "rapidocr-v4-det",
        name: "RapidOCR PP-OCRv4 文字检测模型（ONNX · 2.4MB）",
        category: "ai",
        kind: "model",
        desc: "Apache-2.0 · 本地中文文字/水印检测权重，下载后自动放入 models/ 供本地推理插件使用",
        url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv4/det/ch_PP-OCRv4_det_mobile.onnx",
        sha256: "d2a7720d45a54257208b1e13e36a8479894cb74155a5efe29462512d42f49da9",
    },
    CatalogItem {
        id: "rapidocr-v4-rec",
        name: "RapidOCR PP-OCRv4 文字识别模型（ONNX · 10MB）",
        category: "ai",
        kind: "model",
        desc: "Apache-2.0 · 本地中文文字识别权重，与检测模型配套，下载后自动放入 models/",
        url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv4/rec/ch_PP-OCRv4_rec_mobile.onnx",
        sha256: "48fc40f24f6d2a207a2b1091d3437eb3cc3eb6b676dc3ef9c37384005483683b",
    },
    CatalogItem {
        id: "rapidocr-v4-cls",
        name: "RapidOCR 文字方向分类模型（ONNX · 0.6MB）",
        category: "ai",
        kind: "model",
        desc: "Apache-2.0 · 本地文字方向分类权重，可选配套模型，下载后自动放入 models/",
        url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv4/cls/ch_ppocr_mobile_v2.0_cls_mobile.onnx",
        sha256: "e47acedf663230f8863ff1ab0e64dd2d82b838fceb5957146dab185a89d6215c",
    },
    // ---- 参考实现源码包 ----
    CatalogItem {
        id: "watermarks-remover",
        name: "watermarks-remover（PDF/文档内容流参考实现）",
        category: "pdf",
        kind: "source",
        desc: "guillaumemeyer/watermarks-remover · PDF 内容流与图层水印清理参考源码包",
        url: "https://github.com/guillaumemeyer/watermarks-remover/archive/refs/heads/main.zip",
        sha256: "",
    },
    CatalogItem {
        id: "watermark-removal-tool",
        name: "WaterMarkRemovalTool（批量文档/图片工具）",
        category: "general",
        kind: "source",
        desc: "ZingZing001/WaterMarkRemovalTool · 批处理水印清理参考实现",
        url: "https://github.com/ZingZing001/WaterMarkRemovalTool/archive/refs/heads/main.zip",
        sha256: "",
    },
    CatalogItem {
        id: "video-subtitle-remover",
        name: "video-subtitle-remover（视频硬字幕/文字水印）",
        category: "video",
        kind: "source",
        desc: "YaoFANGUK/video-subtitle-remover · 自动检测与修复视频硬字幕（含 GPU 推理脚本）",
        url: "https://github.com/YaoFANGUK/video-subtitle-remover/archive/refs/heads/main.zip",
        sha256: "",
    },
    CatalogItem {
        id: "watermark-remover-ai",
        name: "WatermarkRemover-AI（AI 检测 + LaMA 修复）",
        category: "ai",
        kind: "source",
        desc: "D-Ogi/WatermarkRemover-AI · AI 水印定位与修复参考实现",
        url: "https://github.com/D-Ogi/WatermarkRemover-AI/archive/refs/heads/main.zip",
        sha256: "",
    },
    CatalogItem {
        id: "video-watermark-remover",
        name: "video-watermark-remover（视频角标/区域模板）",
        category: "video",
        kind: "source",
        desc: "xuliang2024/video-watermark-remover · 归一化区域与视频去角标参考实现",
        url: "https://github.com/xuliang2024/video-watermark-remover/archive/refs/heads/main.zip",
        sha256: "",
    },
];
