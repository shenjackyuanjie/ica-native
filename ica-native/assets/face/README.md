# QQ 经典表情资源

本目录包含 492 个 QQ 表情图像，文件名为三位数字编号（000–544，含间隔）。

## 来源

来自 [Icalingua++](https://github.com/Icalingua-plus-plus/Icalingua-plus-plus) 项目：

- 路径：`icalingua/static/face/`
- 新增编号来源：`ef47b653c87cabebd6314732ecbe65a2a812ac5e`；保留原有编号的图像字节。
- 许可证：AGPL-3.0

原生端按图像内容解码。资源沿用 `.apng` 文件名；新增资源包含动画 PNG 和静态 PNG。
普通表情用同编号图像生成缩略图，超级表情用同一资源播放或回退到首帧，不加载 Electron 专用的 Lottie JSON。

构建时从本目录生成编号表并嵌入图像；不读取其他项目。可执行文件旁的资源优先使用，开发态其次读取源码目录。单独分发可执行文件也能使用全部内置表情。
