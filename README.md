# ChuniPicker

轻量级局域网选歌台 DLL（编译目标：`i686-pc-windows-gnu`），内置零外部前端依赖的 Web 界面与二维码入口，供同一局域网下的手机或平板浏览本地曲库并触发游戏选曲跳转。

## 主要功能

- **多维检索**：支持曲名、曲师、歌曲 ID、日文假名罗马音转换、简繁汉字归一及别名库（`aliases.json`）模糊搜索
- **筛选与排序**：支持 22 个发布版本、分类标签、`WORLD'S END` 筛选，以及按定数、曲名、版本排序
- **双套界面风格**：支持 **扁平化（flat）** 与 **街机风格（arcade）** 切换，并可持久化到配置文件
- **扫码即用**：内置 `/qr` 二维码页面与控制台二维码打印，自动探测局域网 IPv4 地址
- **本地资产即时渲染**：直接从用户本地游戏目录读取 `Music.xml`、曲封 DDS、UI 贴图与 Surfride（`.srd`）背景动画并按需转发到网页端

## AppleChu 兼容说明（`mods/` 自动加载）

本 DLL 原生实现 **ChuMod ABI v4** 与 **Dual-Mode 双模式加载**，同时兼容：

- **AppleChu Mod Loader（推荐）**：直接将 `ChuniPicker.dll` 放入游戏 `bin\mods\ChuniPicker.dll` 即可由 AppleChu 自动加载，无需修改 `start.bat` 注入命令，并支持 `mods\config\ChuniPicker.toml`（`[ChuniPicker]` 段，与 `ChuniPicker.ini` 字段一致）、`mods\log\ChuniPicker.log` 日志输出以及 `mods\reload.flag` 热重载。
- **传统 segatools 注入**：继续兼容 `inject_x86.exe -k ChuniPicker.dll chusanApp.exe`。

## 配置说明

将 `ChuniPicker.ini.example` 复制为 `ChuniPicker.ini` 并放置于 `ChuniPicker.dll` 同目录（均保留默认即可）：

```ini
[ChuniPicker]
; HTTP 服务端口（1-65535，默认 18080）
port=18080

; 可选：手动指定二维码与信息接口优先展示的局域网 IP（留空则自动探测）
ip=

; 启动延迟（毫秒，默认 2500）
boot_delay_ms=2500

; 默认网页风格：flat | arcade（默认 flat）
ui_style=flat
```

- **外置自定义别名**：如需覆盖内置别名库，可在 `ChuniPicker.dll` 同目录放置自定义 `aliases.json`（小于 2 MiB 时优先加载）。
- **跳过启动延迟**：可设置环境变量 `CHUNIPICKER_NO_DELAY=1`。

## 编译构建

### 环境依赖

- Rust 工具链（`rustup target add i686-pc-windows-gnu`）
- [Zig](https://ziglang.org/)（由 `zig-i686-cc.cmd` / `zig-i686-cc.py` 作为 `x86-windows-gnu` 链接器）
- Python 3（运行 `zig-i686-cc.py`）

### 编译命令

```bat
build.bat
```

编译产物默认输出到 `dist\ChuniPicker.dll`。如需同时复制到指定目录，可传入目标路径参数：

```bat
build.bat "..\..\bin\ChuniPicker.dll"
```

## 安全与使用须知

- **仅限受信任的私有局域网环境使用**：内置 HTTP 服务无登录鉴权，**切勿暴露到公网或不可信网络**。
- **不包含任何版权资源**：本仓库**不包含**任何 SEGA 原版贴图、音频、谱面或游戏数据文件，所有游戏资源均在运行时从用户本地已有的游戏目录读取。
- **版本兼容性**：内存 Hook 偏移针对特定 32 位版本静态适配，非对应版本或经过大幅修改的可执行文件将不会安装 Hook。

## 免责与第三方声明

- 本项目为非官方技术研究与个人工具，与 SEGA Corporation 或 CHUNITHM 无任何关联。
- 内置曲目别名库（`aliases.json`）整理自社区公开数据，并已针对部分不当及干扰检索的词条做了删减过滤；如有需要，可在 `ChuniPicker.dll` 同目录放置自定义 `aliases.json` 进行覆盖，若原作者或社区维护者认为存在版权或归属问题，请联系处理。
- 使用的第三方开源库（`miniz_oxide`、`adler2`）及完整免责声明详见 [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt)。
