<div align="center">

<img src="assets/logo.png" alt="ClipBridge Logo" width="104" />

# ClipBridge

**Lightweight cross-network clipboard sync and file transfer for Windows**

Connect two Windows PCs through a self-hosted encrypted relay—even across different networks.<br />
Copy text or images on one PC and press `Ctrl+V` on the other, or send large files from the system tray.

<p>
  <a href="README.md">简体中文</a>
  &nbsp;|&nbsp;
  <strong>English</strong>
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
  <a href="https://github.com/xdexcellent/clipbridge/releases/latest/download/ClipBridge-Setup.exe"><strong>⬇️ Download Windows Installer</strong></a>
  &nbsp;·&nbsp;
  <a href="#quick-start">Quick Start</a>
  &nbsp;·&nbsp;
  <a href="#self-hosted-linux-relay">Linux Relay</a>
  &nbsp;·&nbsp;
  <a href="#security--architecture">Security</a>
  &nbsp;·&nbsp;
  <a href="#build-from-source--testing">Build from Source</a>
</p>

<br />

<img src="docs/images/connection-settings.png" alt="ClipBridge Windows Connection Settings" width="600" />

</div>

---

## Key Features

| Feature | Description |
| :--- | :--- |
| **🔢 6-Digit Code Pairing** | Generate a one-time 6-digit PIN on one PC and enter it on the other to negotiate an X25519 shared key. Codes expire in 5 minutes and invalidate upon use; once paired, clients reconnect automatically. |
| **📋 Real-Time Text & Image Sync** | Event-driven clipboard listener via native Win32 APIs writes incoming text and images straight to the Windows clipboard, while automatically ignoring sensitive entries flagged by password managers. |
| **🕒 Local Clipboard History** | Left-click the tray icon to browse the latest 100 entries (with image thumbnails and source device labels). Click to restore locally or manually resend to your peer—local history works even offline. |
| **📦 Verified Large File Transfers** | Send files up to 4 GiB from the tray menu. Once accepted by the peer, files stream in 64 KiB chunks and are verified via SHA-256 before moving into place. |
| **⚡ Dual-Lane Non-Blocking Transport** | Text control messages and bulk image/file payloads travel over separate WebSocket lanes so clipboard text stays instant even during large file transfers. |
| **🪶 Native & Lightweight** | Built with pure Rust and Win32 APIs with Per-Monitor HiDPI rendering—no Electron or WebView runtime, minimal memory footprint in the system tray. |

---

## Security & Architecture

ClipBridge uses a **zero-trust relay + end-to-end encryption** model: the self-hosted relay only authenticates connections and forwards opaque ciphertext frames—it can never read clipboard contents or files.

```mermaid
flowchart LR
    A["💻 Windows PC A<br/>ClipBridge Client"]
    R["☁️ Self-Hosted Linux Relay<br/>clipbridge-relay (ciphertext only)"]
    B["💻 Windows PC B<br/>ClipBridge Client"]

    A <==>|"Pinned TLS Fingerprint<br/>/sync + /bulk Dual Lanes<br/>AES-256-GCM-SIV"| R
    R <==>|"Pinned TLS Fingerprint<br/>/sync + /bulk Dual Lanes<br/>AES-256-GCM-SIV"| B
```

- **Key Agreement & Derivation**: 6-digit pairing performs an ephemeral **X25519** key exchange and derives a 32-byte shared secret with **HKDF-SHA256**.
- **End-to-End Encryption**: All text, image, and file payloads are encrypted client-side using **AES-256-GCM-SIV** with distinct derived keys per lane (`control` / `bulk`) and direction, plus random 96-bit nonces.
- **Certificate Pinning**: Direct-IP relays use a self-signed TLS identity. Clients display the **SHA-256 certificate fingerprint** for out-of-band verification on first pairing and pin it on every subsequent connection.
- **Encrypted Local Storage**: Settings and clipboard history are stored in `%LOCALAPPDATA%\ClipBridge` and protected at rest via **Windows DPAPI**.
- **Clipboard Privacy**: Automatically skips items marked with `ExcludeClipboardContentFromMonitorProcessing` and tags synced writes with `CanUploadToCloudClipboard = 0` so Windows Cloud Clipboard will not echo them back.

---

## Quick Start

> [!IMPORTANT]
> Public builds do not include a built-in server. Deploy a [self-hosted Linux relay](#self-hosted-linux-relay) reachable from both PCs first.

### 1. Install the Windows Client

Download and run the per-user installer on both Windows x64 PCs (no administrator privileges required; reinstalling over an existing installation preserves saved settings and history):

- 👉 **[Download ClipBridge-Setup.exe (Windows x64)](https://github.com/xdexcellent/clipbridge/releases/latest/download/ClipBridge-Setup.exe)**

### 2. Pair with a 6-Digit Code

The **Connection Settings** window opens automatically on first launch:

1. Enter a **device name** on each PC and the same relay address (`IP:port`, e.g. `203.0.113.10:8788`).
2. On **PC A**, click **Generate Pairing Code** and verify the relay certificate fingerprint shown on first connection.
3. On **PC B**, enter the 6-digit code, click **Join Pairing**, and verify the exact same fingerprint.
4. Once paired, copy text or an image on either PC and paste it with `Ctrl+V` on the other.

> [!TIP]
> To switch to a different relay server later, open **Settings** on both PCs, click **Reconfigure Relay**, enter the new address, and pair again.

### 3. System Tray Controls

| Action | Description |
| :--- | :--- |
| **Left-click tray icon** | Type part of an entry preview or a device name to filter history. Use the arrow keys to select an entry, press Enter or click to copy, and press Esc to close. Right-click an entry to resend it. |
| **Right-click tray icon** | **Send File…**, open **Settings…** (device name, launch at sign-in, reconfigure relay), **Pause / Resume Sync**, **Clear History…**, or Exit. |

![ClipBridge tray history panel](docs/images/history-panel.png)

*Launch at Windows sign-in can be enabled in tray settings (off by default).*

---

## Self-Hosted Linux Relay

The steps below target a Linux host running `systemd`. You will need `git`, the Rust stable toolchain, and a native C linker.

### 1. Build and Install the Relay Binary

```sh
git clone https://github.com/xdexcellent/clipbridge.git
cd clipbridge
cargo build --locked --release --bin clipbridge-relay
sudo install -m 0755 target/release/clipbridge-relay /usr/local/bin/clipbridge-relay
```

### 2. Initialize the Direct-IP TLS Identity

Create a self-signed relay identity and pass it to the service using systemd `LoadCredential`. The example below listens on TCP `8788`—allow this port in your host firewall and cloud security group:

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

Print the certificate's SHA-256 fingerprint and share it with pairing users over a trusted channel. Keep the same `direct.json` across restarts and upgrades so already-paired clients continue to reconnect seamlessly:

```sh
sudo /usr/local/bin/clipbridge-relay --direct-fingerprint /etc/clipbridge/direct.json
```

### 3. Configure Environment & Start the Service

Generate a relay token with `--new-pair` and place it into `/etc/clipbridge.env` as `CLIPBRIDGE_TOKEN` (6-digit pairing uses the direct TLS listener; this token also preserves compatibility with legacy token-paired clients):

```sh
/usr/local/bin/clipbridge-relay --new-pair

sudo touch /etc/clipbridge.env
sudo chmod 0600 /etc/clipbridge.env
sudoedit /etc/clipbridge.env
```

Example `/etc/clipbridge.env`:

```ini
CLIPBRIDGE_TOKEN=replace-with-generated-token
```

Install and start the systemd unit (runs isolated with `DynamicUser=yes` and `NoNewPrivileges=yes`):

```sh
sudo install -m 0644 deploy/clipbridge.service /etc/systemd/system/clipbridge.service
sudo systemctl daemon-reload
sudo systemctl enable --now clipbridge.service
sudo systemctl status clipbridge.service
```

#### Environment Variables

| Variable | Default | Description |
| :--- | :--- | :--- |
| `CLIPBRIDGE_TOKEN` | *Required* | Relay auth token generated via `clipbridge-relay --new-pair`. |
| `CLIPBRIDGE_LISTEN` | `127.0.0.1:8787` | Local plaintext WebSocket bind address (for a reverse proxy on the same host). |
| `CLIPBRIDGE_DIRECT_LISTEN` | *Disabled* | Public direct TLS bind address (e.g. `0.0.0.0:8788`), required for 6-digit pairing. |
| `CLIPBRIDGE_DIRECT_IDENTITY` | `$CREDENTIALS_DIRECTORY/clipbridge-direct` | Path to the direct TLS identity file; defaults to the systemd credential. |
| `CLIPBRIDGE_BULK_BPS` | `3000000` | Combined image/file transfer rate limit in `bit/s` (~3 Mbps default); set `0` to disable. |

<details>
<summary><strong>🔄 Updating the Relay</strong></summary>

Run the update script inside the cloned repository on your Linux host. It pulls the current branch, builds the release binary, atomically replaces `/usr/local/bin/clipbridge-relay`, and restarts the service without disrupting existing pairings:

```sh
sh deploy/update-relay.sh
```

</details>

<details>
<summary><strong>🌐 HTTPS / wss:// Reverse Proxy for Legacy Clients (Caddy)</strong></summary>

Existing clients paired via a `wss://` URL can continue connecting through an HTTPS reverse proxy to `127.0.0.1:8787`. Replace the domain below with one pointing to your server (see the [Caddy reverse_proxy documentation](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy#streaming)):

```caddyfile
clip.example.com {
    reverse_proxy 127.0.0.1:8787
}
```

</details>

<details>
<summary><strong>🛠️ clipbridge-relay CLI Reference</strong></summary>

| Command | Description |
| :--- | :--- |
| `clipbridge-relay --init-direct <path>` | Create a new self-signed TLS identity file (`0600` permissions). |
| `clipbridge-relay --direct-fingerprint <path>` | Print the SHA-256 fingerprint of the relay certificate. |
| `clipbridge-relay --direct-cert <path>` | Export the Base64url-encoded public certificate. |
| `clipbridge-relay --new-pair [identity]` | Generate a pairing key and corresponding `CLIPBRIDGE_TOKEN`. |
| `clipbridge-relay --direct-pair <path>` | Read an existing pairing code from stdin and wrap it with the pinned relay certificate. |

</details>

---

## Limits & Storage

- **Pairing & Online Model**: Each client stores one active pairing; a single relay can serve multiple independent pairs. Live sync and file transfers require both PCs to be online; interrupted file transfers can be resent.
- **Local Data Directory**: Defaults to `%LOCALAPPDATA%\ClipBridge` (overridable via `CLIPBRIDGE_DATA_DIR`).

| Item | Limit / Specification |
| :--- | :--- |
| Text entry | 64 KiB (UTF-8) |
| Image entry | 16 MiB zlib-compressed / 40 MiB uncompressed |
| Single file | 4 GiB (64 KiB chunks + SHA-256 verification) |
| Local history | Latest 100 entries, ~64 MiB total |
| 6-digit pairing PIN | 5-minute TTL (single-use, rate-limited) |

---

## Build from Source & Testing

### Windows Client

Requirements: Git, Rust stable, and a matching C/C++ linker (for the MSVC toolchain, install Visual Studio Build Tools with C++ build tools and the Windows SDK).

```powershell
git clone https://github.com/xdexcellent/clipbridge.git ClipBridge-src
cd ClipBridge-src
cargo build --locked --release --bin clipbridge
.\target\release\clipbridge.exe
```

`clipbridge.exe` is a standalone single-file executable that can be copied to another Windows x64 PC. If you move an executable that has sign-in autostart enabled, launch it once from the new location and re-save the autostart toggle.

### Windows Installer (NSIS)

After building the client, package a per-user installer with [NSIS](https://nsis.sourceforge.io/) (adds a Start Menu shortcut and Windows uninstaller entry while keeping pairing data and history on uninstall for easy reinstallation):

```powershell
$version = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages[0].version
makensis /INPUTCHARSET UTF8 "/DVERSION=$version" "/DCLIENT=$(Resolve-Path target\release\clipbridge.exe)" installer\ClipBridge.nsi
```

### Integration Tests

Run the Windows integration test suite to verify single-use 6-digit pairing, automatic reconnection, encrypted image sync, SHA-256 file integrity, and concurrent text round-trips during file transfers:

```powershell
cargo test --locked --release --test transport -- --nocapture
```

<details>
<summary><strong>📁 Repository Structure</strong></summary>

```text
.
├── src/
│   ├── lib.rs              # Protocol frames, HKDF key derivation & AES-256-GCM-SIV crypto
│   ├── direct.rs           # Self-signed TLS identity, fingerprints & certificate pinning
│   ├── pairing.rs          # X25519 6-digit pairing protocol & ticket encoding
│   ├── relay.rs            # Linux relay server, dual-lane forwarding & rate limiting
│   ├── relay_pair.rs       # Relay-side 6-digit pairing broker & rate limiter
│   ├── client.rs           # Windows client entry point
│   ├── client_net.rs       # Dual-lane WebSocket client & chunked file transfer
│   ├── client_store.rs     # DPAPI-encrypted config & local history persistence
│   └── client_win/         # Native Win32 tray, clipboard listener & HiDPI settings UI
├── deploy/                 # Linux systemd unit & relay update script
├── installer/              # NSIS Windows installer script
├── assets/                 # App icons, tray icons & installer bitmaps
├── docs/images/            # README preview screenshots
└── tests/transport.rs      # End-to-end integration tests
```

</details>
