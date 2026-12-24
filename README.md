# NeoKey

ATK V75X 与多设备键盘本地桌面控制器（macOS 与 Windows 跨平台支持 **ATK V75X** USB/2.4G/蓝牙、**Filco MINILA-R** 蓝牙/USB、**Logitech K380** 蓝牙与 HID++ 2.0、**Microsoft Designer Compact** BLE 及其他蓝牙键盘）。调节灯效与键盘参数，记录电量、充电和无线续航。无需登录。

[下载最新版](https://github.com/NeoNexusX/NeoKey/releases/latest) · [自动构建](https://github.com/NeoNexusX/NeoKey/actions/workflows/release.yml)

| 平台 | 文件 | 启动方式 |
| --- | --- | --- |
| Windows x64 | [NeoKey.exe](https://github.com/NeoNexusX/NeoKey/releases/latest/download/NeoKey.exe) | 双击运行，查看系统托盘 |
| macOS 13 及以上，Apple 芯片和 Intel | [NeoKey.dmg](https://github.com/NeoNexusX/NeoKey/releases/latest/download/NeoKey.dmg) | 将 NeoKey 拖入应用程序，打开后查看菜单栏 |

Windows 版未签名。Mac 版使用临时签名，未经 Apple 公证，系统可能提示无法验证开发者。每次发布随附 `SHA256SUMS.txt`。

## 使用

首次启动直接在后台运行。Windows 托盘图标可能在任务栏的隐藏图标中。

- 单击托盘或菜单栏的 **N** 图标，或再次打开应用，显示同一个面板。悬停图标可查看连接方式和电量。
- 关闭窗口即可隐藏面板，后台继续采样。要完全退出，右击托盘或菜单栏图标，选择「退出 NeoKey」。
- 托盘无法创建时会直接显示窗口，此时关闭窗口会退出程序。

macOS 与 Windows 均原生支持 USB 有线、2.4G 接收器及蓝牙连接；同一把键盘多种连接并存时自动择优（ATK V75X 按 `USB > 2.4G > 蓝牙`，Filco MINILA-R 按 `USB > 蓝牙`）。顶栏设备下拉框可在多把已连接键盘（如 **ATK V75X** 与 **Filco MINILA-R**）间即时切换。键盘休眠时先按键唤醒，再点右上角刷新按钮。

顶部显示设备切换下拉、连接状态胶囊、中英文切换按钮（`中 / EN`）、玻璃效果切换按钮（macOS）与刷新按钮。卡片内容会按当前键盘与连接方式动态切换，下方是电量曲线、充电记录和续航估算。

- **灯效 / 按键手感与预设**：ATK V75X 有线 / 2.4G 模式显示完整 RGB 灯效控制（18 种内置效果、亮度、速度、颜色与自定义拾色器）。切换至蓝牙键盘或 Filco MINILA-R 时，左侧卡片自动切换为专属按键响应与快捷预设面板：在 macOS 与 Windows 下均可实时调节按键**重复速度**（`117 ms`–`25 ms`）与**触发延迟**（`683 ms`–`150 ms`），ATK V75X 蓝牙提供「游戏极速 / 编程顺手 / 均衡办公」预设，Filco MINILA-R 提供「HHKB 编程 / Vim 极客 / 经典 60%」专属预设，Logitech K380 提供「编程顺手 / 高效办公 / Vim 极客」预设，Microsoft Designer Compact 提供「高效办公 / 编程顺手 / 紧凑极客」预设，均支持一键恢复默认。
- **键盘**：ATK V75X 有线 / 2.4G 模式支持全部 8 项硬件参数（Windows/macOS、回报率、休眠、无冲、低延迟、Win 锁、WASD 互换、Logo 亮度）。蓝牙键盘与 Filco MINILA-R 在 macOS 与 Windows 下均按键盘型号展示专属控制：ATK V75X 蓝牙展示固件、回报率（`125 Hz`）、无冲（`全键`）、蓝牙地址并可实时调节 **Windows/macOS**、**CapsLock 角色**（标准 / Control / Escape / 禁用）、**Caps 防误触延迟**、**Win 锁**与**WASD 互换**；Filco MINILA-R 额外提供 60% 布局专属的 **Esc ↔ ~** 与 **退格 ↔ \\** 互换开关；**Logitech K380** 通过原生跨平台 **HID++ 2.0** 协议支持硬件 **F 键模式（F1–F12 标准 ↔ 多媒体优先）**、**Easy-Switch 蓝牙通道（1 / 2 / 3）** 查看与切换、真实固件版本与硬件电量读取；**Microsoft Designer Compact** 支持 BLE 实时电量采集、版本号识别与紧凑布局键位调节（macOS 通过单设备 `hidutil` 实时生效并支持断连重连自动恢复，Windows 通过原生实时映射与重复速率引擎即时生效，并在设备断连或退出时自动恢复）。
- **电池**：鼠标悬停或按左右方向键可逐次查看电量采样，支持按设备过滤。ATK V75X 蓝牙、Microsoft Designer Compact 等 BLE 设备在 macOS（`pmset` / `SPBluetoothDataType`）与 Windows（PnP BLE 电量属性）下均实时采集并记录曲线；Logitech K380 通过 HID++ 2.0 读取硬件电量；未上报电量的设备（如 Filco MINILA-R）如实提示供电方式与未上报电量。充电记录按时间倒序排列，滚动列表可查看最近 90 天的记录。每行显示开始时间、时长和电量变化，悬停可查看结束时间。充电记录按上报状态 02 或有线电量上升分组，状态 01 时也观察到电量上升的记录标记为推测。时间为采样可见时间，可能不包含实际充电的首尾。

拖动顶栏空白处可移动窗口，双击顶栏可最大化或还原。

## macOS 外观

macOS 26 及以上默认使用原生 Liquid Glass，macOS 13 至 15 自动回退到系统毛玻璃。顶栏提供玻璃效果切换按钮，可实时切换 **液态玻璃**（`liquidGlassRegular`）、**极透玻璃**（`liquidGlassClear`）、**经典磨砂**（`hudWindow`）与 **纯色不透明** 四种外观并自动保存偏好。系统模式开关只改变键盘按键映射，窗口外观跟随运行 NeoKey 的系统与所选玻璃模式。

[macOS 窗口配置](src-tauri/tauri.macos.conf.json) 与 [main.rs](src-tauri/src/main.rs) 共同通过 Tauri 的 [windowEffects](https://v2.tauri.app/reference/config/#windoweffects) 启用原生玻璃并校准红绿灯位置，无论通过 Tauri CLI 还是直接 `cargo build` 构建都能生效。透明 WebView 需要 `macOSPrivateApi` 及对应的 Cargo 特性，本配置用于站外分发。面板和顶栏的通透度与玻璃高光由 [studio.css](ui/studio.css) 中的 `.macos` 规则控制。

## 电池数据与隐私

NeoKey 在后台自动采样，有线每 2 分钟、无线每 10 分钟。读取失败后每分钟重试。启动、打开面板时的读取、手动刷新和设置回读都会记录，并从本次读取重新计时。休眠和系统调度可能延长间隔。退出程序后停止采样。

沿用原有数据目录。记录保存在 Tauri 的 app_local_data_dir 下的 `battery.jsonl`（Windows 下的蓝牙/Filco 设备键位预设保存在同目录 `device_tuning.json`）。Windows 路径为 `%LOCALAPPDATA%\local.v75x.studio\battery.jsonl`。macOS 路径为 `~/Library/Application Support/local.v75x.studio/battery.jsonl`。文件持续追加，应用读取最近 90 天。每行仅含 Unix 毫秒时间、电量、状态码、是否无线、固件版本及可选的设备标识与连接方式（向后兼容旧记录）。没有遥测上传、按键内容记录、固件刷写或开机自启。

连续无线观测达到 1 小时且净下降至少 10 个百分点，才根据该段平均速度估算剩余时间，结果显示在当前电量旁。相邻无线样本间隔超过 16 分钟、报告充电、电量上升、固件或连接变化会重新分段。满电续航用每段的小时数 × 100 ÷ 下降百分点折算，取最近最多三段的中位数。有六段后，同最早三段中位数比较。耗电受背光和休眠影响，固件没有提供电池健康度、实际容量、循环数或寿命终止日期。

## 设备范围与保护

有线与 2.4G 模式仅使用厂商 HID 集合 FF1C:0092、报告 04 和 64 字节帧。USB 320F:5055 按 V75X 产品名筛选。2.4G 320F:5088 支持指定 V75X 接收器。曾报告 VGN VXE75 的接收器另核对键盘返回的版本 1.10 与 80 键标志，未通过时只读。蓝牙与 Filco MINILA-R（蓝牙/USB）模式在 macOS 与 Windows 下均只读枚举设备信息与 BLE 电量（不打开按键 HID 通道）：macOS 通过系统原生单设备 `hidutil` 提供键位映射与重复速率控制；Windows 通过原生 `CfgMgr32` PnP 接口读取蓝牙连接状态、地址与 BLE 电量，并仅在用户启用自定义键位/速率时按需启用实时映射（不记录任何按键内容，恢复默认、设备断开或退出程序时立即卸载还原）。实测 ATK V75X 蓝牙固件未开放灯效/硬件参数通道，灯效和硬件设置仍需有线或 2.4G。

后端串行读写，查询码为 03、05、1A。写入前核对设备、版本及字段原值，再读完整的 56 字节配置并保留其他字段，用 06 写回。有线单包，无线 24+24+8。写后两次核验，回读不符显示错误。无线掉线可能出现部分写入，恢复连接后请检查，避免同时使用其他键盘驱动。没有通用 USB 写入接口。

## 从源码构建

安装 Rust stable 及对应平台的 [Tauri 2 编译依赖](https://v2.tauri.app/start/prerequisites/)。Windows 需要 MSVC 工具链和 WebView2。Linux 需要 WebKitGTK 4.1、libudev 开发包和目标 hidraw 设备访问权限。macOS 使用 hidapi 共享访问。Windows x64 已实测，macOS 和 Linux 需在对应机器验证。

```sh
cargo build --locked --release --manifest-path src-tauri/Cargo.toml
cargo test --locked --release --manifest-path src-tauri/Cargo.toml
node --test tests/model.test.mjs
```

程序位于 `src-tauri/target/release/neokey`，Windows 后缀为 .exe。发布的 `NeoKey.exe` 由构建产物复制而来，不纳入 Git。前端无 npm 运行依赖。生成图标与运行前端逻辑测试（电量模型、图表刻度和时间标签）使用 Node 20 或更高版本。需要重做图标时在项目目录运行 `node icons.mjs`。

窗口外观定义在 `tauri.conf.json`。Windows 通过 `tauri.windows.conf.json` 启用自绘标题栏。macOS 将原生窗口按钮叠放在顶栏上。Linux 保留系统标题栏。窗口按钮和拖动只通过 `window_action` 这一个命令访问窗口，没有开放的通用窗口接口。

常规测试不访问硬件。只读实机检查可用 `cargo test --release --manifest-path src-tauri/Cargo.toml read_device -- --ignored --nocapture`，蓝牙 HID 只读探测可用 `cargo test --release --manifest-path src-tauri/Cargo.toml probe_bluetooth -- --ignored --nocapture`。另有带环境变量保护的硬件写回测试，仅用于有人看护的有线 v1.10 测试。

## 自动发布

向 `main` 推送或手动运行 [Release NeoKey](.github/workflows/release.yml) 会先测试前端，再分别在 Windows 和 macOS 上测试、构建和验证。两个平台都成功后，工作流才会为该提交创建 GitHub Release。仅发布任务有仓库写权限，使用内置的 `GITHUB_TOKEN`。

版本从 `tauri.conf.json` 的基础版本开始，补丁号加上工作流运行编号减一。第一次为 `v0.1.0`，同一次运行重试沿用原版本号。失败的运行可能使编号跳过。

在 Mac 上可用以下命令构建通用安装镜像，输出位于 `src-tauri/target/universal-apple-darwin/release/bundle/dmg/`。

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
npx --yes @tauri-apps/cli@2.13.1 build --ci --target universal-apple-darwin -- --locked
```
