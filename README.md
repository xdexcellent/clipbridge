<div align="center">

<img src="assets/logo.png" alt="ClipBridge Logo" width="104" />

# ClipBridge

**轻量的 Windows 跨网络剪贴板同步与文件传输工具**

两台电脑连接同一个自托管中转后，即使不在同一局域网，<br />
也能在一台电脑复制文字或图片，在另一台直接 `Ctrl+V`，或一键发送大文件。

<p>
  <strong>简体中文</strong>
  &nbsp;|&nbsp;
  <a href="README.en.md">English</a>
</p>

<p>
  <a href="https://github.com/xdexcellent/clipbridge/releases/latest">
    <img src="https://img.shields.io/github/v/release/xdexcellent/clipbridge?style=flat-square&color=0f766e&label=Release" alt="Latest Release" />
  </a>
  <img src="https://img.shields.io/badge/Client-Windows%20x64-0f2332?style=flat-square" alt="Windows x64" />
  <img src="https://img.shields.io/badge/Relay-Linux%20systemd-0f2332?style=flat-square" alt="Linux Relay" />
  <img src="https://img.shields.io/badge/Built%20with-Rust%20%2B%20Win32-dea584?style=flat-square" alt="Rust + Win32" />
  <img src="https://img.shields.io/badge/Crypto-E2EE%20AES--256--GCM--SIV-0f766e?style=flat-square" alt="E2EE" />
</p>

<p>
  <a href="https://github.com/xdexcellent/clipbridge/releases/latest/download/ClipBridge-Setup.exe"><strong>⬇️ 下载 Windows 安装包</strong></a>
  &nbsp;·&nbsp;
  <a href="#快速开始">快速开始</a>
  &nbsp;·&nbsp;
  <a href="#linux-自托管中转部署">中转部署</a>
  &nbsp;·&nbsp;
  <a href="#安全与架构">安全与架构</a>
  &nbsp;·&nbsp;
  <a href="#从源码构建与验证">源码构建</a>
</p>

<br />

<img src="docs/images/connection-settings.png" alt="ClipBridge Windows 连接设置界面" width="600" />

</div>

---

## 核心特性

| 特性 | 说明 |
| :--- | :--- |
| **🔢 6 位数字码配对** | 一台生成 6 位配对码，另一台输入即可完成 X25519 密钥协商与绑定；配对码 5 分钟有效且用后即毁，配对成功后自动保存并断线重连。 |
| **📋 文字与图片双向同步** | 通过 Win32 系统事件监听剪贴板变化，收到的文字和图片自动写入本机剪贴板；支持自动忽略密码管理器标记的敏感内容。 |
| **🕒 本机剪贴板历史** | 左键点击托盘图标即可查看最近 100 条记录（带图片缩略图与来源设备标识），支持一键恢复到本机剪贴板或手动重发，断网时仍可翻看历史。 |
| **📦 大文件分块传输** | 从托盘发起发送，对方确认并选择保存位置后按 64 KiB 分块传输，接收端经 SHA-256 完整性校验后再落盘，单文件最高支持 4 GiB。 |
| **⚡ 双通道互不阻塞** | 文字控制通道与图片/文件大包通道相互独立，即使正在传输大文件，复制文字依然可以即时同步。 |
| **🪶 原生轻量常驻** | 纯 Rust 与原生 Win32 API 编写，支持 Per-Monitor HiDPI 清晰渲染，无 Electron / WebView 依赖，低占用常驻系统托盘。 |

---

## 安全与架构

ClipBridge 采用**零信任中转 + 端到端加密**架构：自托管中转只负责鉴权与密文转发，无法解密任何剪贴板内容或文件数据。

```mermaid
flowchart LR
    A["💻 Windows 电脑 A<br/>ClipBridge 客户端"]
    R["☁️ 自托管 Linux 中转<br/>clipbridge-relay（仅转发密文）"]
    B["💻 Windows 电脑 B<br/>ClipBridge 客户端"]

    A <==>|"TLS 证书指纹固定<br/>/sync + /bulk 双通道<br/>AES-256-GCM-SIV"| R
    R <==>|"TLS 证书指纹固定<br/>/sync + /bulk 双通道<br/>AES-256-GCM-SIV"| B
```

- **配对与密钥派生**：6 位码配对过程使用临时 **X25519** 密钥交换，经 **HKDF-SHA256** 派生 32 字节共享主密钥。
- **端到端加密**：文字、图片与文件均在客户端侧使用 **AES-256-GCM-SIV** 加密（控制/大包及收/发方向各自派生独立密钥，配合 96-bit 随机 Nonce）。
- **公网直连证书固定**：中转使用自签名 TLS 身份证书，客户端首次配对时展示 **SHA-256 证书指纹** 供人工核对，并在后续连接中固定校验，防范中间人攻击。
- **本机数据加密存储**：配置与剪贴板历史保存在 `%LOCALAPPDATA%\ClipBridge`，由 **Windows DPAPI** 加密保护。
- **剪贴板隐私保护**：自动跳过带有 `ExcludeClipboardContentFromMonitorProcessing` 标记的敏感剪贴板项，写入同步内容时标记 `CanUploadToCloudClipboard = 0` 以避免被系统云剪贴板重复回传。

---

## 快速开始

> [!IMPORTANT]
> 公开构建的客户端不内置公共服务器，请先准备一台两台电脑都能访问的 [自托管 Linux 中转](#linux-自托管中转部署)。

### 1. 安装客户端

在两台 Windows x64 电脑上下载并运行安装包（无需管理员权限，默认安装到当前用户目录，覆盖安装会自动保留已有配置与历史）：

- 👉 **[下载 ClipBridge-Setup.exe (Windows x64)](https://github.com/xdexcellent/clipbridge/releases/latest/download/ClipBridge-Setup.exe)**

### 2. 完成 6 位码配对

首次启动会自动打开 **连接设置** 窗口：

1. 在两台电脑上分别填写本机 **设备名**，并填写相同的中转地址（`公网 IP:端口`，例如 `203.0.113.10:8788`）。
2. 在 **电脑 A** 点击 **生成配对码**，首次连接中转时核对显示的证书指纹。
3. 在 **电脑 B** 输入这组 6 位数字并点击 **加入配对**，核对同一个证书指纹。
4. 配对完成后，在任意一台电脑复制文字或图片，到另一台直接 `Ctrl+V` 即可粘贴。

> [!TIP]
> 更换中转服务器时，只需在两台电脑的 **设置** 中点击 **重新配置中转**，输入新地址并重新配对即可。

### 3. 系统托盘操作

| 操作 | 功能说明 |
| :--- | :--- |
| **左键点击托盘图标** | 打开历史后直接输入记录摘要或设备名进行搜索。用方向键选择，按 Enter 或点击记录复制，按 Esc 关闭。右键点击记录可手动重发。 |
| **右键点击托盘图标** | **发送文件…**、打开 **设置…**（修改设备名 / 开关登录自启 / 重新配对）、**暂停或恢复同步**、**清空历史…**、退出程序。 |

![ClipBridge 托盘历史面板](docs/images/history-panel.png)

*登录 Windows 自动启动可在托盘设置中开启，默认关闭。*

---

## Linux 自托管中转部署

以下步骤适用于运行 `systemd` 的 Linux 服务器，构建环境需安装 `git`、Rust stable 工具链与本机 C 链接器。

### 1. 构建并安装中转程序

```sh
git clone https://github.com/xdexcellent/clipbridge.git
cd clipbridge
cargo build --locked --release --bin clipbridge-relay
sudo install -m 0755 target/release/clipbridge-relay /usr/local/bin/clipbridge-relay
```

### 2. 初始化公网 IP 直连身份

生成中转自签 TLS 身份文件，并通过 systemd `LoadCredential` 安全挂载给服务进程。以下示例使用 TCP `8788`，请在系统防火墙与云安全组放行该端口：

```sh
sudo install -d -m 0700 /etc/clipbridge
sudo /usr/local/bin/clipbridge-relay --init-direct /etc/clipbridge/direct.json

sudo mkdir -p /etc/systemd/system/clipbridge.service.d
sudo tee /etc/systemd/system/clipbridge.service.d/direct.conf >/dev/null <<'EOF'
[Service]
LoadCredential=clipbridge-direct:/etc/clipbridge/direct.json
Environment=CLIPBRIDGE_DIRECT_LISTEN=0.0.0.0:8788
EOF
```

查看证书 SHA-256 指纹，通过可信渠道发给配对用户用于首次配对核验（后续重启或升级中转时，只要保留同一个 `direct.json`，已配对客户端即可无缝重连）：

```sh
sudo /usr/local/bin/clipbridge-relay --direct-fingerprint /etc/clipbridge/direct.json
```

### 3. 配置环境文件并启动服务

首次部署时运行 `--new-pair` 生成服务令牌，并写入 `/etc/clipbridge.env` 的 `CLIPBRIDGE_TOKEN`（新客户端的 6 位码配对走公网直连通道，该令牌同时兼容旧版直连令牌模式）：

```sh
/usr/local/bin/clipbridge-relay --new-pair

sudo touch /etc/clipbridge.env
sudo chmod 0600 /etc/clipbridge.env
sudoedit /etc/clipbridge.env
```

`/etc/clipbridge.env` 示例：

```ini
CLIPBRIDGE_TOKEN=replace-with-generated-token
```

安装并启动 systemd 服务（默认以 `DynamicUser=yes` 与 `NoNewPrivileges=yes` 低权限隔离运行）：

```sh
sudo install -m 0644 deploy/clipbridge.service /etc/systemd/system/clipbridge.service
sudo systemctl daemon-reload
sudo systemctl enable --now clipbridge.service
sudo systemctl status clipbridge.service
```

#### 环境变量说明

| 环境变量 | 默认值 | 说明 |
| :--- | :--- | :--- |
| `CLIPBRIDGE_TOKEN` | *必填* | 中转认证令牌，由 `clipbridge-relay --new-pair` 生成。 |
| `CLIPBRIDGE_LISTEN` | `127.0.0.1:8787` | 本地明文 WebSocket 监听地址（供本机反向代理转发）。 |
| `CLIPBRIDGE_DIRECT_LISTEN` | *未启用* | 公网 TLS 直连监听地址（如 `0.0.0.0:8788`），启用后支持 6 位码配对。 |
| `CLIPBRIDGE_DIRECT_IDENTITY` | `$CREDENTIALS_DIRECTORY/clipbridge-direct` | 直连身份文件路径；未显式设置时自动读取 systemd `LoadCredential`。 |
| `CLIPBRIDGE_BULK_BPS` | `3000000` | 图片与文件大包通道合计限速（单位 `bit/s`，默认约 3 Mbps）；设为 `0` 关闭限速。 |

<details>
<summary><strong>🔄 日常更新中转</strong></summary>

在 Linux 主机的仓库目录下运行更新脚本，它会自动拉取当前分支、编译新二进制文件、原子替换并重启服务，已有配对信息不受影响：

```sh
sh deploy/update-relay.sh
```

</details>

<details>
<summary><strong>🌐 旧版客户端 HTTPS / wss:// 反向代理（Caddy 示例）</strong></summary>

已有使用 `wss://` 地址配对的旧客户端可继续通过反向代理连接 `127.0.0.1:8787`。将下方域名替换为指向本机的域名并确保 TLS 证书可用（参考 [Caddy 反向代理文档](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy#streaming)）：

```caddyfile
clip.example.com {
    reverse_proxy 127.0.0.1:8787
}
```

</details>

<details>
<summary><strong>🛠️ clipbridge-relay 命令行子参数速查</strong></summary>

| 命令 | 说明 |
| :--- | :--- |
| `clipbridge-relay --init-direct <path>` | 创建新的自签 TLS 身份文件（权限 `0600`）。 |
| `clipbridge-relay --direct-fingerprint <path>` | 打印身份证书的 SHA-256 指纹。 |
| `clipbridge-relay --direct-cert <path>` | 导出 Base64url 编码的公钥证书。 |
| `clipbridge-relay --new-pair [identity]` | 生成配对密钥与对应的 `CLIPBRIDGE_TOKEN`。 |
| `clipbridge-relay --direct-pair <path>` | 从标准输入读取已有配对码并封装为带证书的直连配对码。 |

</details>

---

## 规格与限制

- **配对与在线模型**：每台客户端保存一组当前配对；单个中转可同时容纳多组相互独立的配对。实时同步和文件传输需要两台电脑同时在线，文件传输中断后可重新发送。
- **本机数据目录**：默认位于 `%LOCALAPPDATA%\ClipBridge`（可通过环境变量 `CLIPBRIDGE_DATA_DIR` 覆盖）。

| 项目 | 上限 / 规格 |
| :--- | :--- |
| 单条文字 | 64 KiB（UTF-8） |
| 单张图片 | zlib 压缩后 16 MiB，解压后 40 MiB |
| 单个文件 | 4 GiB（64 KiB 分块传输 + SHA-256 校验） |
| 本机剪贴板历史 | 最近 100 条，内容合计约 64 MiB |
| 6 位配对码有效期 | 5 分钟（单次有效，带频率限制） |

---

## 从源码构建与验证

### Windows 客户端构建

环境要求：Git、Rust stable 以及匹配的 C/C++ 链接器（使用 MSVC 工具链时需安装包含 C++ 构建工具和 Windows SDK 的 Visual Studio Build Tools）。

```powershell
git clone https://github.com/xdexcellent/clipbridge.git ClipBridge-src
cd ClipBridge-src
cargo build --locked --release --bin clipbridge
.\target\release\clipbridge.exe
```

编译产物 `clipbridge.exe` 为单文件可执行程序，可直接复制到其他 Windows x64 电脑运行。若移动了已开启登录自启的可执行文件，请在新路径运行一次并重新保存自启开关。

### 打包 Windows 安装向导（NSIS）

构建客户端后，可使用 [NSIS](https://nsis.sourceforge.io/) 打包当前用户安装程序（自动创建开始菜单快捷方式与 Windows 卸载项；卸载时保留本机配对信息与历史记录以便重装）：

```powershell
$version = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages[0].version
makensis /INPUTCHARSET UTF8 "/DVERSION=$version" "/DCLIENT=$(Resolve-Path target\release\clipbridge.exe)" installer\ClipBridge.nsi
```

### 运行集成测试

在 Windows 环境下运行端到端传输集成测试，覆盖 6 位码一次性使用、自动重连、加密图片传输、大文件 SHA-256 完整性及传文件期间文字并行往返：

```powershell
cargo test --locked --release --test transport -- --nocapture
```

<details>
<summary><strong>📁 仓库目录结构</strong></summary>

```text
.
├── src/
│   ├── lib.rs              # 协议帧定义、HKDF 密钥派生与 AES-256-GCM-SIV 加密
│   ├── direct.rs           # 自签 TLS 身份、证书指纹计算与 Certificate Pinning
│   ├── pairing.rs          # X25519 6 位码配对协议与票据编解码
│   ├── relay.rs            # Linux 中转服务端主程序与双通道转发/限速
│   ├── relay_pair.rs       # 中转侧 6 位码配对撮合与限流
│   ├── client.rs           # Windows 客户端入口
│   ├── client_net.rs       # 客户端双通道 WebSocket 与文件分块传输
│   ├── client_store.rs     # DPAPI 加密配置与本地历史持久化
│   └── client_win/         # 原生 Win32 托盘、剪贴板监听与 HiDPI 连接设置界面
├── deploy/                 # Linux systemd unit 与中转一键更新脚本
├── installer/              # NSIS Windows 安装包脚本
├── assets/                 # 应用图标、托盘图标与安装向导素材
├── docs/images/            # README 界面预览图
└── tests/transport.rs      # 端到端集成测试
```

</details>
