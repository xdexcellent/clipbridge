# ClipBridge 0.1

两台 Windows 电脑通过自托管中转同步文字和图片，也可互发文件。客户端用 Rust 和原生 Win32，Windows x64 版解压即可运行。服务端包针对 Linux x86-64，也提供 Windows x64 版供本机测试。

## 使用

1. 在中转机运行 `clipbridge-relay --new-pair`。它会输出一条 **Pairing code** 和一个 **CLIPBRIDGE_TOKEN**。配对码填进两台客户端，服务端环境只保存 `CLIPBRIDGE_TOKEN`。
2. 启动中转程序并配置 HTTPS 反向代理。两台电脑运行 `ClipBridge.exe`，填写同一个 `wss://` 地址和配对码，设备分别填 **A**、**B**。
3. 在 A 复制一段文字，在 B 按 **Ctrl+V**。A 的托盘提示会显示收到写入回执所用的时间。图片也会自动写入，两台电脑均可发送。
4. 左击托盘查看历史。选择一条会写入本机剪贴板。「发送历史到另一台」可以明确重发一条旧内容。右击托盘可发送文件、暂停同步、清空历史或打开设置。
5. 在设置内选择「登录 Windows 后自动启动」。默认关闭。开启后程序下次登录时进入托盘。移动 exe 后，在新位置重新保存自启设置。手动退出或删除程序前，可在设置关闭自启。

离线时可以使用本机历史。两台电脑同时在线时才实时同步内容。文件由对方确认并选择一个新文件名后开始接收，SHA-256 校验成功后写入目标路径。连接中断需要重新发送。当前中转支持一对设备。

## 腾讯云 Linux 部署

### 从 GitHub 拉取和更新

在腾讯云上用日常登录账号运行以下命令，生成这台服务器专用的 SSH 密钥。将输出的公钥加到仓库的 **Settings → Deploy keys**，保留默认的只读权限。私钥保存在服务器上。 [GitHub 部署密钥说明](https://docs.github.com/en/authentication/connecting-to-github-with-ssh/managing-deploy-keys#deploy-keys)

```sh
ssh-keygen -t ed25519 -f "$HOME/.ssh/clipbridge_deploy" -C "clipbridge-tencent"
cat "$HOME/.ssh/clipbridge_deploy.pub"
```

添加公钥后克隆并构建中转程序。需要在服务器上安装 Git、Rust 和本机链接器。

```sh
git clone --branch main -c core.sshCommand="ssh -i '$HOME/.ssh/clipbridge_deploy' -o IdentitiesOnly=yes" \
    git@github.com:xdexcellent/clipbridge.git
cd clipbridge
cargo build --locked --release --bin clipbridge-relay
```

首次部署按下文安装 systemd 服务和 HTTPS 代理。用 Git 构建时，将安装命令的二进制源文件改为 `target/release/clipbridge-relay`，服务文件使用仓库里的 `deploy/clipbridge.service`。之后服务器上运行以下命令，即可拉取当前分支的更新、构建并重启中转。编译成功后脚本才替换服务二进制。

```sh
sh deploy/update-relay.sh
```

### 首次安装服务

在腾讯云运行 `uname -m`，如果返回 `x86_64`，可用发布包中的 `clipbridge-relay-linux-x86_64`。以下步骤使用 systemd 和 Caddy，已有 HTTPS 反向代理时可复用它。

```sh
sudo install -m 0755 clipbridge-relay-linux-x86_64 /usr/local/bin/clipbridge-relay
clipbridge-relay --new-pair
sudo touch /etc/clipbridge.env
sudo chmod 0600 /etc/clipbridge.env
sudoedit /etc/clipbridge.env
```

将输出的令牌填入环境文件。图片与文件合计默认限速 3 Mbps，适用于这台公网出网峰值 4 Mbps 的实例。

```ini
CLIPBRIDGE_TOKEN=在这里粘贴生成的令牌
CLIPBRIDGE_LISTEN=127.0.0.1:8787
CLIPBRIDGE_BULK_BPS=3000000
```

把 `deploy/clipbridge.service` 传到服务器，并安装服务。

```sh
sudo install -m 0644 clipbridge.service /etc/systemd/system/clipbridge.service
sudo systemctl daemon-reload
sudo systemctl enable --now clipbridge.service
sudo systemctl status clipbridge.service
```

在 Caddy 中添加以下配置，把示例域名换成指向该服务器、可提供有效 TLS 证书的域名。使用 Caddy 自动签发证书时，在腾讯云防火墙和系统防火墙放行其需要的公网端口。中转端口 8787 绑定在回环地址。

```caddyfile
clip.example.com {
    reverse_proxy 127.0.0.1:8787
}
```

重载反向代理后，两台客户端填写 `wss://clip.example.com`。Caddy 的 `reverse_proxy` 自动支持 WebSocket 升级。 [Caddy 文档](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy#streaming)

### 仅在 Windows 本机验证

在 PowerShell 中运行 Windows 版中转程序。将下面的值替换为它生成的令牌，再打开客户端。客户端地址使用 `ws://127.0.0.1:8787`。一台 Windows 电脑正常只运行一个托盘实例，源码里的传输测试可在本机启动一对测试端。

```powershell
.\clipbridge-relay-windows-x64.exe --new-pair
$env:CLIPBRIDGE_TOKEN = '填入生成的令牌'
.\clipbridge-relay-windows-x64.exe
```

## 数据与范围

- 网络内容使用从配对码导出的独立端到端加密密钥。中转程序持有独立的访问令牌，只转发加密数据，不保存剪贴板或文件。
- 本机配置与历史保存在 `%LOCALAPPDATA%\ClipBridge`，用当前用户的 Windows DPAPI 保护。历史限最近 100 条，内容压缩后合计最多约 64 MiB。
- 文字最大 64 KiB，图片压缩后最大 16 MiB，文件最大 4 GiB。文字和其他数据走独立连接。历史菜单会为支持的位图显示缩略图，点选图片即可恢复。
- 首版文件使用云端中转。以 3 Mbps 持续传输 100 MB，理论传输时间约 4 分 27 秒，实际取决于两端线路。

## 从源码构建

在 Windows x64 使用 Rust 和本机链接器运行 `cargo build --locked --release`。在 Linux x86-64 运行 `cargo build --locked --release --bin clipbridge-relay`。Windows 可运行 `cargo test --locked --release --test transport -- --nocapture` 复测加密图片、文件校验和并发短文本往返。
