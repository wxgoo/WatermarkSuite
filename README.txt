WatermarkSuite · Rust 水印清理集成工作台 v1.3.1
================================================

直接双击 WatermarkSuite.exe 运行（已内嵌"文档去水印"主题 icon）。
纯 Rust 原生单文件 exe：无 .bat / .ps1 脚本、无黑色 cmd 控制台窗口、无中文乱码；
启动、环境自检与 ffmpeg 子进程均使用 CREATE_NO_WINDOW，不会闪出黑窗口。

一、界面结构（菜单式，未采用多页签布局）
  文件(F) / 文档处理(D) / 图像处理(I) / 视频处理(V) / AI来源清理(A)
  / 格式转换(C) / 工作流(W) / 工具(T) / 设置(S) / 帮助(H)
  「文档处理(D)」内按分隔线分三组：PDF 去水印与清理 / PDF 工具箱 / Word 文档，
  PDF 相关操作集中在一处，一层直达无需二级展开。
  主界面从左到右三栏：
    - 左栏：任务队列（含文件类型统计）+ 当前任务功能（适用格式、处理步骤、注意事项、
      相关设置/插件快捷入口）；
    - 中栏：当前任务配置（按菜单所选任务动态切换，策略/算法下拉、目标格式与菜单联动）
      + ▶ 开始处理 + 本次执行细节（队列统计、输出与联动开关、生效策略、预计步骤、风险提示）；
    - 右栏：真实进度（已完成文件数 / 总数、当前文件名）、设置入口与运行日志。
  设置等弹出窗口统一通过标题栏右上角 × 关闭。

二、设置界面（"设置"菜单）
  1. 全局设置：所有全局开关集中于此（备份、输出方式、自动检测、元数据/隐形字符联动、
     并发、超时、关键词、PDF/Word/图像/视频算法、计算设备、模型目录、转换策略等）。
     默认已按「最佳效果」预设（质量优先：300 DPI PDF、CRF 18、逐帧视频检测、二次图像修复、
     自动清理元数据与隐形字符、递归批量、保留原件不覆盖；云端后端关闭，全部本地处理）。
     旧版 settings.toml 会自动平滑升级到最佳效果默认值，并保留用户自定义的路径/关键词/授权确认；
     也可随时点击「最佳效果默认」一键重置。
     每个开关/选项下方均有灰色小字说明其功能；下拉框的每个候选值后附能力提示，
     并在下方高亮显示当前所选值的具体含义，避免"不知道选哪个有什么用"。
  2. 插件管理（下载 / 导入）：
     - 网络下载插件与本地模型：内置 3 个 RapidOCR PP-OCRv4 本地 ONNX 模型权重（带 SHA-256 校验，
       下载后自动同步到 models/）与 5 个参考项目源码包目录，一键下载安装；支持自定义直链与 SHA-256 校验。
     - 重复检测：已安装且文件完整时按钮显示「√ 已下载」，再次点击会跳过重复下载；本地已有缓存
       压缩包时直接解压复用，不重复联网；重新安装会覆盖原目录，不再生成 xxx_2 重复副本。
     - 解压修复：安装时会完整展开压缩包内容（此前 Windows 路径前缀问题会导致只留下 plugin.toml），
       若检测到旧安装仅剩清单文件会提示「▲ 上次解压不完整」并提供「重新下载修复」。
     - 浏览本机已下载插件：浏览文件/文件夹或扫描下载目录，选中后点击"复制到插件目录"。
     - 已安装插件：启用/停用、打开目录、卸载；「清理重复/失效项」可清除历史遗留的 _2 副本与失效登记。
  3. 环境与格式：ffmpeg / NVENC / GPU 自检、本地 AI 引擎与模型自检、纯 Rust 格式转换矩阵。
  Markdown / HTML 转换到 HTML / DOCX / PDF / JSON 时保留内嵌图片（HTML 内嵌 base64、
  DOCX 写入 word/media、PDF 写入图像 XObject、JSON 含 base64 数据），TXT / MD 保留图片引用；
  「格式转换(C)」菜单选择目标格式或执行转换后立即关闭菜单并切换配置面板。

  4. PDF 工具箱（位于「文档处理(D)」菜单中部，借鉴纸序 PDF 功能思路，纯 Rust 原生实现，不引入 Python 运行时）
     - 扫描件清理：去底色、减淡背面透印、裁纸、纠偏（作用于内嵌扫描图像 XObject 与浅灰矢量层，保留文字层）。
     - 去除彩色笔迹/彩色水印：red/blue/green/cyan/magenta/yellow/#RRGGBB + 容差 + 保护正文 + 归一化区域。
     - 页面整理：split 拆分、extract 提取、delete 删除、rotate 旋转、crop 裁剪（保留文字层）、
       resize 纸张缩放、reorder 重排、duplicate 复制、insert-blank 插入空白页；另有合并/交叉合并两个 PDF。
     - PDF 压缩优化：压缩未压缩流、按 DPI 上限重采样并重编码图像（输出追加 _优化）。
     - 添加文字/图片水印（中文由系统字体渲染，支持透明度/角度/平铺）、添加页码、添加页眉页脚。
     - PDF 转 Excel (.xlsx)：按文本坐标聚类成行列，输出标准 OOXML 工作簿。
     - 参数在动态配置面板填写，左下「当前任务功能」会随所选工具显示具体语法与注意事项。
  5. 我的工作流：内置 3 条预设，可把当前任务保存/追加为步骤，串行执行多步任务链
     （前一步输出作为下一步输入），预设与自定义保存在 config/workflows.json；
     也可命令行执行：WatermarkSuite --workflow "工作流名" 文件...

  同步上游 guillaumemeyer/watermarks-remover v0.7.0 修复：
  - Layer A 保留文本开头 UTF-8 BOM，扩展 Default_Ignorable 与 66 个 noncharacters，保留合法 ZWNJ/ZWJ；
  - Windows 写入原子替换并对瞬时文件占用（WinError 32）重试；
  - DOCX 元数据清理保留 app.xml 的 <AppVersion>，避免 Office 提示 "unreadable content"；
  - PDF 深度链真正接入 qpdf --linearize 结构重写与 Ghostscript pdfwrite 嵌入图像深清（工具缺失时自动跳过）；
  - MP4/MOV/M4V/M4A/AVIF/HEIC 识别并剥离 C2PA/JUMBF uuid box，保留其余 box 与 truncated tails。

三、视频 CPU / GPU
  设置 → 全局设置 → 视频与计算设备 → 视频计算设备：auto / cpu / cuda / directml / onnx-gpu
  CPU：ffmpeg delogo 快速路径，或逐帧时序中值 + 谐波修复（保留原音轨）。
  GPU：检测到 NVIDIA GPU + NVENC 时可用 h264_nvenc；LaMA / STTN 等 AI 推理需在插件管理中
       安装相应插件并将权重放入 models/ 目录。

四、本地 AI 引擎与模型（离线本地化）
  设置 → 全局设置 → AI 引擎与模型：顶部实时显示本地模型与引擎状态（模型目录权重数量、
  Ollama 服务与已拉取模型、OCR 实际生效后端、检测实际生效后端、云端后端已禁用）。
  - 模型目录 models/：放置 .onnx / .pt / .pth / .safetensors / .gguf 权重，插件运行时会收到
    models_dir 参数；也可在「插件管理」直接下载附带 SHA-256 校验的本地 ONNX 权重，或用自定义
    直链下载后自动同步到 models/。
  - 文本重写（Layer B）：默认使用本机 Ollama（http://127.0.0.1:11434，模型 qwen2.5:7b），
    可在设置页点击「下载 qwen2.5:7b」从官方源拉取到本地；若 Ollama 未安装，设置页与日志中的
    安装包直链可直接点击下载（Windows 安装包 OllamaSetup.exe）；未启动或未安装时会自动回退为
    导出改写提示词，不会报错中断。
  - 运行日志与本地模型状态里的 http(s) 网址均渲染为可点击链接，点击即用默认浏览器打开。
  - 云端后端 allow_remote 默认关闭，文件不会上传。
  - OCR / 视觉检测：auto 模式按本机已装引擎与 models/ 权重自动选择，未安装本地推理引擎时
    使用启发式检测（无 ONNX 推理器内置，AI 权重需由 Python/二进制插件调用）。

五、插件规范（plugins/installed/<id>/plugin.toml）
  id = "my-inpaint"
  name = "我的插件"
  version = "1.0.0"
  kind = "python"        # python / binary / model / pack / source
  category = "video"     # video / image / pdf / word / ai / convert / general
  entry = "main.py"
  description = "说明"
  capabilities = ["video.inpaint"]

  Python 插件入口会收到 --job '<JSON>'，包含 input/output/regions/device/models_dir 等字段。

六、命令行模式（可选，附着到已有终端）
  WatermarkSuite.exe --check
  WatermarkSuite.exe --formats
  WatermarkSuite.exe --plugins
  WatermarkSuite.exe --scan-plugins [目录]
  WatermarkSuite.exe --install <本机插件路径>
  WatermarkSuite.exe --download <URL> [--sha256 <HEX>]
  WatermarkSuite.exe --cli <文件...> --op auto|pdf|word|image|video|metadata|invisible|layer-b|convert
  WatermarkSuite.exe --check-update          # 查询最新版本与下载地址
  WatermarkSuite.exe --do-update             # 静默下载并更新（--force-update 可强制）

七、自动更新
  帮助(H) → 检查更新…：自动查询 Gitee / GitHub 主仓库最新 Release（国内优先 Gitee，
  失败自动回退 GitHub），显示版本号、来源与更新说明；点击「下载并自动更新」后
  下载 zip、校验 PE 头、把新 exe 暂存为 WatermarkSuite.exe.new，再启动更新进程
  等待旧进程退出并覆盖正式 exe 自动重启，全程无 bat / ps 脚本。

八、说明
  仅适用于自有或已获授权文件；统计型文本水印无法完全无损移除。
  README.txt / LICENSES.txt 与 exe 同目录；程序会在同目录自动生成 config/、plugins/、models/、output/。
