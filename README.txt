WatermarkSuite · Rust 水印清理集成工作台 v1.2.6
================================================

直接双击 WatermarkSuite.exe 运行（已内嵌"文档去水印"主题 icon）。
纯 Rust 原生单文件 exe：无 .bat / .ps1 脚本、无黑色 cmd 控制台窗口、无中文乱码；
启动、环境自检与 ffmpeg 子进程均使用 CREATE_NO_WINDOW，不会闪出黑窗口。

一、界面结构（菜单式，未采用多页签布局）
  文件(F) / 文档处理(D) / 图像处理(I) / 视频处理(V) / AI来源清理(A)
  / 格式转换(C) / 工具(T) / 设置(S) / 帮助(H)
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
     每个开关/选项下方均有灰色小字说明其功能；下拉框的每个候选值后附能力提示，
     并在下方高亮显示当前所选值的具体含义，避免"不知道选哪个有什么用"。
  2. 插件管理（下载 / 导入）：
     - 网络下载插件：内置 5 个参考项目源码包目录，一键下载安装；支持自定义直链与 SHA-256 校验。
     - 重复检测：已安装且文件完整时按钮显示「✓ 已下载」，再次点击会跳过重复下载；本地已有缓存
       压缩包时直接解压复用，不重复联网；重新安装会覆盖原目录，不再生成 xxx_2 重复副本。
     - 解压修复：安装时会完整展开压缩包内容（此前 Windows 路径前缀问题会导致只留下 plugin.toml），
       若检测到旧安装仅剩清单文件会提示「⚠ 上次解压不完整」并提供「重新下载修复」。
     - 浏览本机已下载插件：浏览文件/文件夹或扫描下载目录，选中后点击"复制到插件目录"。
     - 已安装插件：启用/停用、打开目录、卸载；「清理重复/失效项」可清除历史遗留的 _2 副本与失效登记。
  3. 环境与格式：ffmpeg / NVENC / GPU 自检与纯 Rust 格式转换矩阵。
  Markdown / HTML 转换到 HTML / DOCX / PDF / JSON 时保留内嵌图片（HTML 内嵌 base64、
  DOCX 写入 word/media、PDF 写入图像 XObject、JSON 含 base64 数据），TXT / MD 保留图片引用；
  「格式转换(C)」菜单选择目标格式或执行转换后立即关闭菜单并切换配置面板。

三、视频 CPU / GPU
  设置 → 全局设置 → 视频与计算设备 → 视频计算设备：auto / cpu / cuda / directml / onnx-gpu
  CPU：ffmpeg delogo 快速路径，或逐帧时序中值 + 谐波修复（保留原音轨）。
  GPU：检测到 NVIDIA GPU + NVENC 时可用 h264_nvenc；LaMA / STTN 等 AI 推理需在插件管理中
       安装相应插件并将权重放入 models/ 目录。

四、插件规范（plugins/installed/<id>/plugin.toml）
  id = "my-inpaint"
  name = "我的插件"
  version = "1.0.0"
  kind = "python"        # python / binary / model / pack / source
  category = "video"     # video / image / pdf / word / ai / convert / general
  entry = "main.py"
  description = "说明"
  capabilities = ["video.inpaint"]

  Python 插件入口会收到 --job '<JSON>'，包含 input/output/regions/device/models_dir 等字段。

五、命令行模式（可选，附着到已有终端）
  WatermarkSuite.exe --check
  WatermarkSuite.exe --formats
  WatermarkSuite.exe --plugins
  WatermarkSuite.exe --scan-plugins [目录]
  WatermarkSuite.exe --install <本机插件路径>
  WatermarkSuite.exe --download <URL> [--sha256 <HEX>]
  WatermarkSuite.exe --cli <文件...> --op auto|pdf|word|image|video|metadata|invisible|layer-b|convert
  WatermarkSuite.exe --check-update          # 查询最新版本与下载地址
  WatermarkSuite.exe --do-update             # 静默下载并更新（--force-update 可强制）

六、自动更新
  帮助(H) → 检查更新…：自动查询 Gitee / GitHub 主仓库最新 Release（国内优先 Gitee，
  失败自动回退 GitHub），显示版本号、来源与更新说明；点击「下载并自动更新」后
  下载 zip、校验 PE 头、把新 exe 暂存为 WatermarkSuite.exe.new，再启动更新进程
  等待旧进程退出并覆盖正式 exe 自动重启，全程无 bat / ps 脚本。

七、说明
  仅适用于自有或已获授权文件；统计型文本水印无法完全无损移除。
  README.txt / LICENSES.txt 与 exe 同目录；程序会在同目录自动生成 config/、plugins/、models/、output/。
