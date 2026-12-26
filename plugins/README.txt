WatermarkSuite 插件目录
========================
installed\  每个插件一个子目录，内含 plugin.toml 清单
cache\      网络下载的原始压缩包缓存
registry.json 已安装插件登记表
models\ (位于上级目录) 放置 .onnx / .pth / .pt 等 AI 权重

plugin.toml 示例：
id = "my-inpaint"
name = "我的修复插件"
version = "1.0.0"
kind = "python"    # python / binary / model / pack / source
category = "video" # video / image / pdf / word / ai / convert
entry = "main.py"
description = "..."
capabilities = ["video.inpaint"]
