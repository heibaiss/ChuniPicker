# ChuniPicker

轻量级局域网选歌台 DLL（编译目标：`i686-pc-windows-gnu`），内置零外部前端依赖的 Web 界面与二维码入口，供同一局域网下的手机或平板浏览本地曲库并触发游戏选曲跳转。接入弹幕点歌需要额外使用[ChuniPicker-Live](https://github.com/heibaiss/ChuniPicker-Live)

## 主要功能

- **多维检索**：支持曲名、曲师、歌曲 ID、日文假名罗马音转换、简繁汉字归一及别名库（`aliases.json`）模糊搜索
- **筛选与排序**：支持按游戏版本（自动兼容新版本及自制曲）、曲目分类、`WORLD'S END` 筛选，以及按定数、曲名、版本排序
- **双套界面风格**：支持 **扁平化（flat）** 与 **街机风格（arcade）** 切换，并可持久化到配置文件
- **扫码即用**：内置 `/qr` 二维码页面与控制台二维码打印，自动探测局域网 IPv4 地址
- **本地资产即时渲染**：直接从用户本地游戏目录读取 `Music.xml`、曲封 DDS、UI 贴图与 Surfride（`.srd`）背景动画并按需转发到网页端

## 安装方式

- **AppleChu（推荐）**：将 `ChuniPicker.dll` 放入 `bin\mods\` 目录即可自动加载，无需修改 `start.bat`。
- **传统注入**：继续支持通过 `inject_x86.exe -k ChuniPicker.dll chusanApp.exe` 加载。

## 配置说明

将 `ChuniPicker.ini.example` 复制为 `ChuniPicker.ini` 并放置于 `ChuniPicker.dll` 同目录：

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

## 更新日志

<details>
<summary>查看更新日志（最新：v0.5.0）</summary>

### v0.5.0
- **支持更多游戏版本**：启动时自动识别并适配主程序。
- **自动匹配当前版本的背景与 Logo**：根据本地游戏版本自动加载对应的动态背景与版本图标。
- **修复与优化**：
  - 修复游戏重启后网页偶尔加载不出动态背景的问题。
  - 优化扩展曲包与自制曲的版本识别和加载顺序。

</details>

## 安全与使用须知

- **仅限受信任的私有局域网环境使用**：内置 HTTP 服务无登录鉴权，**切勿暴露到公网或不可信网络**。
- **不包含任何版权资源**：本仓库**不包含**任何 SEGA 原版贴图、音频、谱面或游戏数据文件，所有游戏资源均在运行时从用户本地已有的游戏目录读取。
- **版本兼容性**：自动适配多个 32 位版本的中二节奏主程序；如遇到暂不支持的版本，会自动跳过跳转功能（不影响网页看歌单，也不会导致游戏崩溃）。

## AI 生成说明

本项目代码、文档与调试主要由 AI 编程工具辅助生成。使用前建议自行查看源码并评估风险。

## 免责与第三方声明

- 本项目为非官方技术研究与个人工具，与 SEGA Corporation 或 CHUNITHM 无任何关联。
- 内置曲目别名库（`aliases.json`）整理自社区公开数据，并已针对部分不当及干扰检索的词条做了删减过滤；如有需要，可在 `ChuniPicker.dll` 同目录放置自定义 `aliases.json` 进行覆盖，若原作者或社区维护者认为存在版权或归属问题，请联系处理。
- 使用的第三方开源库（`miniz_oxide`、`adler2`）及完整免责声明详见 [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt)。
