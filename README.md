# ClipBridge

<img src="assets/logo.png" alt="ClipBridge Logo" width="112">

ClipBridge 是一个轻量的 Windows 托盘工具，用于在两台电脑之间同步剪贴板和发送文件。两台电脑连到同一个自托管中转服务后，即使不在同一个局域网，也可以在一台电脑上复制，在另一台直接按 `Ctrl+V`。

[下载 Windows x64 安装包](https://github.com/xdexcellent/clipbridge/releases/latest/download/ClipBridge-Setup.exe)

![ClipBridge Windows 连接设置](docs/images/connection-settings.png)

## 功能

- **6 位码配对**。两台电脑各自设置设备名。在其中一台生成配对码，另一台输入即可加入。配对完成后，客户端保存连接并自动重连。
- **同步文字和图片**。双向同步，收到的内容自动写入 Windows 剪贴板。
- **找回最近复制的内容**。左键点击托盘图标查看本机复制和远端收到的记录。点选一条即可恢复到本机剪贴板，也可以手动发给另一台电脑。断网时仍可使用本机历史。
- **发送文件**。从托盘发起传输，对方确认后选择保存路径。文件分块传输，接收端通过 SHA-256 校验后保存。
- **轻量后台运行**。客户端用 Rust 和原生 Win32 实现，通过系统事件监听剪贴板变化。文字使用独立连接，传文件时仍可同步。登录自启可在托盘设置中开启，默认关闭。

## 快速开始

在两台 Windows 电脑上安装客户端。发布版已内置默认中转。首次打开会进入连接设置，也可从系统托盘打开。

1. 两台电脑各自填写设备名。
2. 在一台电脑上点击 **生成配对码**。
3. 在另一台输入 6 位数字，点击 **加入配对**。配对码有效期为 5 分钟，成功使用后即失效。

配对成功后，在一台电脑上复制文字，到另一台按 `Ctrl+V`。重启应用后会自动恢复连接。需要更换配对设备时，在连接设置中点击 **重新配对**。升级安装会继续使用此前保存的配对。

## Windows 客户端构建

需要 Git、Rust stable 和与 Rust 工具链匹配的链接器。使用 MSVC 工具链时，可安装包含 C++ 构建工具和 Windows SDK 的 Visual Studio Build Tools。编译前为安装包预置中转公网地址和公开证书，并在两台设备上使用同一份构建。

```powershell
git clone https://github.com/xdexcellent/clipbridge.git ClipBridge-src
cd ClipBridge-src
$env:CLIPBRIDGE_DEFAULT_RELAY = '203.0.113.10:8788'
$env:CLIPBRIDGE_DEFAULT_RELAY_CERT = (Get-Content .\relay-public-cert.txt -Raw).Trim()
cargo build --locked --release --bin clipbridge
.\target\release\clipbridge.exe
```

可将生成的 `clipbridge.exe` 复制到另一台 Windows 电脑。若移动了已启用登录自启的程序，请在新位置运行并重新保存自启设置。

### Windows 安装包

编译客户端后，可以用 NSIS 打包当前用户安装向导。安装目录可在向导中选择。安装向导在开始菜单添加 ClipBridge，并在 Windows 已安装应用中提供卸载入口。卸载时可保留本机配对信息和历史记录，便于重新安装。

```powershell
$version = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages[0].version
makensis /INPUTCHARSET UTF8 "/DVERSION=$version" "/DCLIENT=$(Resolve-Path target\release\clipbridge.exe)" installer\ClipBridge.nsi
```

## Linux 中转部署

以下步骤适用于使用 systemd 的 Linux 主机，需要 Git、Rust stable 和本机 C 链接器。

### 构建中转

```sh
git clone https://github.com/xdexcellent/clipbridge.git
cd clipbridge
cargo build --locked --release --bin clipbridge-relay
sudo install -m 0755 target/release/clipbridge-relay /usr/local/bin/clipbridge-relay
```

### 公网 IP 直连

在启动服务前生成中转身份，并使用 systemd 凭据功能把身份文件交给服务进程。以下示例使用 TCP `8788`，在服务器和云防火墙放行对应端口。Windows 客户端用构建时预置的公开证书验证中转身份。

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

导出公开证书，将其保存为 Windows 构建步骤中的 `relay-public-cert.txt`。重启或升级中转时，保留同一个 `direct.json`，已配对的客户端即可继续连接。

```sh
sudo /usr/local/bin/clipbridge-relay --direct-cert /etc/clipbridge/direct.json > relay-public-cert.txt
```

### 配置并启动服务

首次部署时运行 `clipbridge-relay --new-pair` 生成兼容旧客户端的令牌。创建环境文件，将生成的完整令牌填入 `CLIPBRIDGE_TOKEN`。已有部署可继续使用原令牌。新客户端生成的 6 位码走公网 IP 直连。

```sh
sudo touch /etc/clipbridge.env
sudo chmod 0600 /etc/clipbridge.env
sudoedit /etc/clipbridge.env
```

```ini
CLIPBRIDGE_TOKEN=replace-with-generated-token
```

中转默认在 `127.0.0.1:8787` 监听，由同一台主机上的反向代理提供公网入口。可以在环境文件中覆盖以下设置。

| 环境变量 | 默认值 | 用途 |
| --- | --- | --- |
| `CLIPBRIDGE_LISTEN` | `127.0.0.1:8787` | 中转监听地址 |
| `CLIPBRIDGE_BULK_BPS` | `3000000` | 图片和文件的合计中转限速，单位为 bit/s。设为 `0` 可关闭限速 |

```sh
sudo install -m 0644 deploy/clipbridge.service /etc/systemd/system/clipbridge.service
sudo systemctl daemon-reload
sudo systemctl enable clipbridge.service
sudo systemctl restart clipbridge.service
sudo systemctl status clipbridge.service
```

### 旧版客户端的 HTTPS 反向代理

已有使用 `wss://` 地址配对的客户端可以继续通过 HTTPS 反向代理连接。将 Caddy 示例里的域名换成指向主机的域名，并确认 TLS 证书可用。 [Caddy 反向代理文档](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy#streaming)

```caddyfile
clip.example.com {
    reverse_proxy 127.0.0.1:8787
}
```

### 更新中转

在 Linux 主机的仓库目录运行以下命令。

```sh
sh deploy/update-relay.sh
```

脚本拉取当前分支的更新。构建成功后会替换服务二进制文件、重启服务并显示部署的提交号。已有的配对信息可继续使用。

## 数据与限制

剪贴板和文件内容在两端之间加密，中转通过独立令牌验证连接，只转发密文。本机设置和历史保存在 `%LOCALAPPDATA%\ClipBridge`，由 Windows DPAPI 保护。

每台客户端保存一组当前配对。中转可以容纳多组独立配对。实时同步和文件发送需要两台电脑同时在线，文件传输中断后可重新发送。

| 内容 | 上限 |
| --- | --- |
| 文字 | 64 KiB |
| 图片 | 压缩后 16 MiB，解压后 40 MiB |
| 单个文件 | 4 GiB |
| 本机历史 | 最近 100 条，内容合计约 64 MiB |

## 开发验证

在 Windows 上运行集成测试，可验证 6 位码的一次性使用、自动重连、加密图片传输、文件完整性和传文件期间的文字往返。

```powershell
cargo test --locked --release --test transport -- --nocapture
```
