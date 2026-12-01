# ClipBridge

ClipBridge 是一个轻量的 Windows 托盘工具，用于在两台电脑之间同步剪贴板和发送文件。两台电脑连到同一个自托管中转服务后，即使不在同一个局域网，也可以在一台电脑上复制，在另一台直接按 `Ctrl+V`。

![ClipBridge Windows 连接设置](docs/images/connection-settings.png)

## 功能

- **同步文字和图片**。双向同步，收到的内容自动写入 Windows 剪贴板。
- **找回最近复制的内容**。左键点击托盘图标查看本机复制和远端收到的记录。点选一条即可恢复到本机剪贴板，也可以手动发给另一台电脑。断网时仍可使用本机历史。
- **发送文件**。从托盘发起传输，对方确认后选择保存路径。文件分块传输，接收端通过 SHA-256 校验后保存。
- **轻量后台运行**。客户端用 Rust 和原生 Win32 实现，通过系统事件监听剪贴板变化。文字使用独立连接，传文件时仍可同步。登录自启可在托盘设置中开启，默认关闭。

## 快速开始

先在一台双方都能访问的主机上部署中转，再在两台 Windows 电脑上运行客户端。右键点击托盘图标即可打开连接设置。

使用公网 IP 直连时，按下文生成中转身份，再运行 `clipbridge-relay --new-pair <身份文件路径>` 获取配对信息。两项输出分别用于设备配对和中转身份验证。

| 输出 | 填写位置 |
| --- | --- |
| `Pairing code` | 两台 Windows 客户端的配对码 |
| `CLIPBRIDGE_TOKEN` | 中转服务的环境配置 |

在两台客户端的托盘设置中填入相同的中转地址和配对码，设备分别选 **A** 和 **B**。公网 IP 直连填写 `IP:端口` 和 `CB2.` 开头的配对码。通过反向代理连接时，填写 `wss://clip.example.com` 和原格式配对码。保存后，在 A 上复制一段文字，再到 B 上按 `Ctrl+V`。B 成功写入剪贴板后，A 的托盘提示会显示收到回执所用的时间。

## Windows 客户端构建

需要 Git、Rust stable 和与 Rust 工具链匹配的链接器。使用 MSVC 工具链时，可安装包含 C++ 构建工具和 Windows SDK 的 Visual Studio Build Tools。

```powershell
git clone https://github.com/xdexcellent/clipbridge.git ClipBridge-src
cd ClipBridge-src
cargo build --locked --release --bin clipbridge
.\target\release\clipbridge.exe
```

可将生成的 `clipbridge.exe` 复制到另一台 Windows 电脑。若移动了已启用登录自启的程序，请在新位置运行并重新保存自启设置。

### Windows 安装包

编译客户端后，可以用 NSIS 打包当前用户安装向导。安装目录可在向导中选择。安装向导在开始菜单添加 ClipBridge，并在 Windows 已安装应用中提供卸载入口。卸载时可保留本机配对信息和历史记录，便于重新安装。

```powershell
makensis /INPUTCHARSET UTF8 "/DCLIENT=$(Resolve-Path target\release\clipbridge.exe)" installer\ClipBridge.nsi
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

在启动服务前生成中转身份，并使用 systemd 凭据功能把身份文件交给服务进程。以下示例使用 TCP `8788`，在服务器和云防火墙放行对应端口后，两台客户端填 `公网IP:8788`。应用自动建立加密连接，并用配对码内的服务器身份验证中转。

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

首次部署时可以运行以下命令，一次输出直连配对码和中转令牌。选用这一对值填客户端和服务端。

```sh
sudo /usr/local/bin/clipbridge-relay --new-pair /etc/clipbridge/direct.json
```

已有部署可以直接转换原配对码，继续使用原服务端令牌。以下输入步骤在 Bash 中执行。

```bash
read -rs -p '原配对码：' clipbridge_pair
printf '\n'
printf '%s\n' "$clipbridge_pair" | sudo /usr/local/bin/clipbridge-relay --direct-pair /etc/clipbridge/direct.json
unset clipbridge_pair
```

### 配置并启动服务

如果只使用 HTTPS 反向代理，在首次部署时运行 `clipbridge-relay --new-pair` 生成配对信息。创建环境文件，将生成的完整中转令牌填入 `CLIPBRIDGE_TOKEN`。已有的中转令牌可以继续使用。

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

### 通过 HTTPS 反向代理连接

将 Caddy 示例里的域名换成指向主机的域名。加载配置并确认 TLS 证书可用后，在 Windows 客户端填写对应的 `wss://` 地址。 [Caddy 反向代理文档](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy#streaming)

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

每个中转实例支持一对设备。实时同步和文件发送需要两台电脑同时在线，文件传输中断后可重新发送。

| 内容 | 上限 |
| --- | --- |
| 文字 | 64 KiB |
| 图片 | 压缩后 16 MiB，解压后 40 MiB |
| 单个文件 | 4 GiB |
| 本机历史 | 最近 100 条，内容合计约 64 MiB |

## 开发验证

在 Windows 上运行集成测试，可验证加密图片传输、文件完整性和传文件期间的文字往返。

```powershell
cargo test --locked --release --test transport -- --nocapture
```
