use crate::{
    client_net::{self as net, Bulk, Event, Network, Notify, NETWORK_EVENT},
    client_store::{self as store, Config, Disk, Entry},
};
use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine};
use clipbridge::{packet, ACK, IMAGE_MAX, TEXT, TEXT_MAX};
use rand::{rngs::OsRng, RngCore};
use std::{
    cell::RefCell,
    collections::VecDeque,
    ffi::OsString,
    fs, io,
    mem::{size_of, zeroed},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver, SyncSender},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{
        BeginPaint, CreateDIBSection, DeleteObject, EndPaint, GetStockObject, InvalidateRect,
        BITMAPINFO, BITMAPINFOHEADER, BI_RGB, COLOR_WINDOW, DEFAULT_GUI_FONT, DIB_RGB_COLORS,
        HBITMAP, PAINTSTRUCT,
    },
    System::{
        DataExchange::*,
        LibraryLoader::GetModuleHandleW,
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
        Registry::*,
        Threading::CreateMutexW,
    },
    UI::{
        Controls::{Dialogs::*, DRAWITEMSTRUCT},
        Shell::*,
        WindowsAndMessaging::*,
    },
};

mod ui;

const TRAY: u32 = WM_APP + 1;
const CF_DIB: u32 = 8;
const CF_TEXT_UNICODE: u32 = 13;
const CF_DIBV5: u32 = 17;
const MENU_SETTINGS: u32 = 1;
const MENU_SEND: u32 = 2;
const MENU_PAUSE: u32 = 3;
const MENU_EXIT: u32 = 4;
const MENU_CLEAR: u32 = 5;
const RECALL: u32 = 100;
const RESEND: u32 = 300;
const SETTINGS_SAVE: usize = 1001;
const SETTINGS_CANCEL: usize = 1002;
const EDIT_URL: i32 = 2001;
const EDIT_KEY: i32 = 2002;
const EDIT_SLOT: i32 = 2003;
const EDIT_STARTUP: i32 = 2004;
const RETRY_CLIPBOARD: usize = 1;
const RETRY_TRAY: usize = 2;
const PREVIEW_WIDTH: usize = 32;
const PREVIEW_HEIGHT: usize = 20;

struct App {
    hwnd: HWND,
    panel: HWND,
    data: PathBuf,
    config: Config,
    net: Option<Network>,
    events: Receiver<Event>,
    post: SyncSender<Event>,
    disk: SyncSender<Disk>,
    disk_worker: Option<std::thread::JoinHandle<()>>,
    errors: Receiver<()>,
    history: Vec<Entry>,
    recent_text: VecDeque<(u64, Vec<u8>)>,
    latest_text: Option<(u64, Instant)>,
    status: String,
    marker: u32,
    png: u32,
    last_clipboard: u32,
    retries: u8,
    taskbar_created: u32,
}

pub fn run() {
    if let Err(error) = unsafe { launch() } {
        eprintln!("ClipBridge startup: {error}");
        unsafe {
            say(null_mut(), &format!("启动失败\n{error}"), MB_ICONERROR);
        }
        std::process::exit(1);
    }
}

unsafe fn launch() -> io::Result<()> {
    let data = std::env::var_os("CLIPBRIDGE_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("LOCALAPPDATA").map(|path| PathBuf::from(path).join("ClipBridge"))
        })
        .ok_or_else(|| io::Error::other("LOCALAPPDATA unavailable"))?;
    fs::create_dir_all(&data)?;
    let mutex = CreateMutexW(null(), 0, wide("Local\\ClipBridge.Desktop.v1").as_ptr());
    if mutex.is_null() {
        return Err(io::Error::last_os_error());
    }
    if GetLastError() == ERROR_ALREADY_EXISTS {
        CloseHandle(mutex);
        return Ok(());
    }
    let result = run_window(data);
    CloseHandle(mutex);
    result
}

unsafe fn run_window(data: PathBuf) -> io::Result<()> {
    let instance = GetModuleHandleW(null());
    let class_name = wide("ClipBridgeDesktopWindow");
    let icon = ui::app_icon(32, false);
    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        hIcon: icon,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: (COLOR_WINDOW + 1) as _,
        lpszClassName: class_name.as_ptr(),
        ..zeroed()
    };
    if RegisterClassW(&class) == 0 {
        return Err(io::Error::last_os_error());
    }
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        class_name.as_ptr(),
        wide("ClipBridge · 连接设置").as_ptr(),
        WS_CAPTION | WS_SYSMENU,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        512,
        482,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return Err(io::Error::last_os_error());
    }

    let config = store::load_config(&data);
    let history = store::history(&data);
    let (disk, work) = mpsc::sync_channel(5);
    let (disk_errors, errors) = mpsc::sync_channel(1);
    let (post, events) = mpsc::sync_channel(12);
    let disk_dir = data.clone();
    let initial_history = history.clone();
    let worker = std::thread::spawn(move || {
        store::disk_worker(disk_dir, initial_history, work, disk_errors)
    });

    let app = Box::new(RefCell::new(App {
        hwnd,
        panel: null_mut(),
        data,
        config,
        history,
        net: None,
        events,
        post,
        disk,
        errors,
        recent_text: VecDeque::new(),
        latest_text: None,
        status: String::new(),
        disk_worker: Some(worker),
        marker: RegisterClipboardFormatW(wide("ClipBridge.InternalClipboardWrite.v1").as_ptr()),
        png: RegisterClipboardFormatW(wide("PNG").as_ptr()),
        last_clipboard: GetClipboardSequenceNumber(),
        retries: 0,
        taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
    }));
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*app as *const RefCell<App>) as isize);
    if AddClipboardFormatListener(hwnd) == 0 {
        let error = io::Error::last_os_error();
        DestroyWindow(hwnd);
        return Err(error);
    }
    if !tray_icon(hwnd, NIM_ADD, "ClipBridge") {
        SetTimer(hwnd, RETRY_TRAY, 2000, None);
    }
    app.borrow_mut().reconnect();
    if app.borrow().config.code.is_empty() && !std::env::args().any(|arg| arg == "--background") {
        show_settings(hwnd, &app.borrow().config);
    }

    let mut message: MSG = zeroed();
    let outcome = loop {
        match GetMessageW(&mut message, null_mut(), 0, 0) {
            -1 => break Err(io::Error::last_os_error()),
            0 => break Ok(()),
            _ => {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    };
    let App {
        disk, disk_worker, ..
    } = app.into_inner();
    drop(disk);
    if let Some(worker) = disk_worker {
        let _ = worker.join();
    }
    outcome
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<App>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let app = &*ptr;
    if (msg == WM_TIMER && w == RETRY_TRAY)
        || (msg >= 0xc000 && app.try_borrow().is_ok_and(|app| msg == app.taskbar_created))
    {
        if let Ok(app) = app.try_borrow() {
            if tray_icon(hwnd, NIM_ADD, &format!("ClipBridge · {}", app.status)) {
                KillTimer(hwnd, RETRY_TRAY);
            } else {
                SetTimer(hwnd, RETRY_TRAY, 2000, None);
            }
        }
        return 0;
    }
    if msg == TRAY {
        if l as u32 == WM_LBUTTONUP || l as u32 == WM_RBUTTONUP {
            let left = l as u32 == WM_LBUTTONUP;
            if left {
                let existing = app.borrow().panel;
                let panel = ui::show_panel(hwnd, existing);
                if !panel.is_null() {
                    app.borrow_mut().panel = panel;
                    return 0;
                }
            }
            let menu = app
                .try_borrow()
                .ok()
                .map(|app| (build_menu(&app, left), app.history.clone()));
            if let Some(((menu, thumbnails), history)) = menu {
                let action = open_menu(hwnd, menu);
                for thumbnail in thumbnails {
                    DeleteObject(thumbnail);
                }
                if action > 0 {
                    on_menu(hwnd, app, action, &history);
                }
            }
        }
        return 0;
    }
    if msg == NETWORK_EVENT {
        loop {
            let event = app
                .try_borrow()
                .ok()
                .and_then(|app| app.events.try_recv().ok());
            match event {
                Some(Event::Offer { id, name, size }) => receive_offer(hwnd, app, id, name, size),
                Some(event) => {
                    if let Ok(mut app) = app.try_borrow_mut() {
                        app.on_event(event);
                        app.refresh_panel();
                    }
                }
                None => break,
            }
        }
        return 0;
    }
    match msg {
        WM_CLIPBOARDUPDATE | WM_TIMER => {
            if let Ok(mut app) = app.try_borrow_mut() {
                app.capture();
                app.refresh_panel();
            }
            0
        }
        WM_PAINT => {
            let mut paint: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut paint);
            ui::paint_settings(hwnd, dc);
            EndPaint(hwnd, &paint);
            0
        }
        WM_ERASEBKGND => 1,
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => ui::background(hwnd, w as _, l as _),
        WM_DRAWITEM if w == SETTINGS_SAVE || w == SETTINGS_CANCEL => {
            ui::draw_settings_button(&*(l as *const DRAWITEMSTRUCT));
            1
        }
        WM_COMMAND => {
            match w & 0xffff {
                SETTINGS_SAVE => save_settings(hwnd, app),
                SETTINGS_CANCEL => {
                    ShowWindow(hwnd, SW_HIDE);
                }
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_DESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            RemoveClipboardFormatListener(hwnd);
            tray_icon(hwnd, NIM_DELETE, "");
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

impl App {
    fn refresh_panel(&self) {
        unsafe {
            if !self.panel.is_null() && IsWindowVisible(self.panel) != 0 {
                InvalidateRect(self.panel, null(), 0);
            }
        }
    }

    fn status(&mut self, status: &str) {
        self.status = status.to_owned();
        unsafe {
            tray_icon(self.hwnd, NIM_MODIFY, &format!("ClipBridge · {status}"));
        }
    }

    fn reconnect(&mut self) {
        self.net = None;
        while self.events.try_recv().is_ok() {}
        self.latest_text = None;
        if self.config.paused {
            self.status("同步已暂停");
            return;
        }
        if let Some((endpoint, key)) =
            net::endpoint(&self.config.address, &self.config.code).filter(|_| self.config.slot <= 1)
        {
            self.net = Some(net::start(
                endpoint,
                key,
                self.config.slot,
                Notify {
                    tx: self.post.clone(),
                    window: self.hwnd as usize,
                },
            ));
            self.status("正在连接");
        } else {
            self.status("请设置服务器和配对码");
        }
    }

    fn send_text(&mut self, data: &[u8]) {
        if let Some(network) = &self.net {
            let id = OsRng.next_u64();
            if network.control.try_send(packet(TEXT, id, data)).is_ok() {
                self.latest_text = Some((id, Instant::now()));
                self.status("等待同步回执");
            } else {
                self.status("同步连接繁忙");
            }
        }
    }

    fn remember(&mut self, image: bool, data: Vec<u8>, remote: bool, sync: bool) {
        let id = OsRng.next_u64();
        let label = if image {
            image_caption(&data)
        } else {
            let text = String::from_utf8_lossy(&data);
            let label: String = text
                .chars()
                .take(54)
                .map(|ch| if ch.is_control() { ' ' } else { ch })
                .collect();
            if label.trim().is_empty() {
                "空白文本".into()
            } else {
                label
            }
        };
        let entry = Entry {
            id,
            label,
            remote,
            image,
            size: data.len() as u64,
            preview: if image { make_preview(&data) } else { None },
        };
        let command = if image {
            let send = self
                .net
                .as_ref()
                .filter(|_| sync)
                .map(|network| network.bulk.clone());
            Disk::SaveImage {
                entry: entry.clone(),
                image: data,
                send,
            }
        } else {
            if sync {
                self.send_text(&data);
            }
            self.recent_text.push_front((id, data.clone()));
            self.recent_text.truncate(8);
            Disk::SaveText {
                entry: entry.clone(),
                text: data,
            }
        };
        if self.disk.try_send(command).is_err() {
            self.status("历史记录暂忙");
            return;
        }
        self.history.insert(0, entry);
        self.history.truncate(store::HISTORY_LIMIT);
    }

    fn capture(&mut self) {
        unsafe {
            let sequence = GetClipboardSequenceNumber();
            if sequence == self.last_clipboard {
                KillTimer(self.hwnd, RETRY_CLIPBOARD);
                return;
            }
            let Some(clip) = Clipboard::open(self.hwnd) else {
                if self.retries < 6 {
                    self.retries += 1;
                    SetTimer(self.hwnd, RETRY_CLIPBOARD, 30, None);
                } else {
                    self.last_clipboard = sequence;
                    self.retries = 0;
                    KillTimer(self.hwnd, RETRY_CLIPBOARD);
                }
                return;
            };
            self.last_clipboard = GetClipboardSequenceNumber();
            self.retries = 0;
            KillTimer(self.hwnd, RETRY_CLIPBOARD);
            let data = clip.get(self.marker, 32);
            let capture = if data.is_some() || sensitive_clipboard() {
                None
            } else {
                copy_text(&clip)
                    .map(|bytes| (false, bytes))
                    .or_else(|| copy_image(&clip, self.png).map(|bytes| (true, bytes)))
            };
            drop(clip);
            if let Some((image, data)) = capture {
                self.remember(image, data, false, true);
            }
        }
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Status(status) => self.status(status),
            Event::Text { id, sequence, data } => {
                if self.net.is_none() {
                    return;
                }
                let success = unsafe {
                    write_clipboard(
                        self.hwnd,
                        self.marker,
                        self.png,
                        false,
                        &data,
                        Some(sequence),
                    )
                };
                if success {
                    if let Some(network) = &self.net {
                        let _ = network.control.try_send(packet(ACK, id, &[]));
                    }
                    self.status("已收到文字");
                }
                self.remember(false, data, true, false);
            }
            Event::Image { sequence, data } => {
                if self.net.is_none() {
                    return;
                }
                if unsafe {
                    write_clipboard(
                        self.hwnd,
                        self.marker,
                        self.png,
                        true,
                        &data,
                        Some(sequence),
                    )
                } {
                    self.status("已收到图片");
                }
                self.remember(true, data, true, false);
            }
            Event::Received(path) => {
                self.status("文件已保存");
                unsafe {
                    balloon(self.hwnd, &path);
                }
            }
            Event::Delivered { id } => {
                if let Some((_, sent)) = self.latest_text.filter(|(pending, _)| *pending == id) {
                    self.status(&format!("已同步 · {} ms", sent.elapsed().as_millis()));
                    self.latest_text = None;
                }
            }
            Event::Offer { .. } => {}
        }
    }
}

struct Clipboard;

impl Clipboard {
    unsafe fn open(hwnd: HWND) -> Option<Self> {
        (OpenClipboard(hwnd) != 0).then_some(Self)
    }

    unsafe fn get(&self, format: u32, max: usize) -> Option<Vec<u8>> {
        let memory = GetClipboardData(format);
        if memory.is_null() {
            return None;
        }
        let size = GlobalSize(memory);
        if size == 0 || size > max {
            return None;
        }
        let pointer = GlobalLock(memory);
        if pointer.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(pointer.cast::<u8>(), size).to_vec();
        GlobalUnlock(memory);
        Some(bytes)
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

unsafe fn sensitive_clipboard() -> bool {
    let excluded =
        RegisterClipboardFormatW(wide("ExcludeClipboardContentFromMonitorProcessing").as_ptr());
    IsClipboardFormatAvailable(excluded) != 0
}

unsafe fn copy_text(clip: &Clipboard) -> Option<Vec<u8>> {
    let bytes = clip.get(CF_TEXT_UNICODE, TEXT_MAX * 2 + 2)?;
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|ch| *ch != 0)
        .collect();
    let data = String::from_utf16_lossy(&units).into_bytes();
    (!data.is_empty() && data.len() <= TEXT_MAX).then_some(data)
}

unsafe fn copy_image(clip: &Clipboard, png: u32) -> Option<Vec<u8>> {
    for (format, tag) in [(CF_DIBV5, 1u8), (CF_DIB, 2), (png, 3)] {
        if let Some(bytes) = clip.get(format, net::RAW_IMAGE_MAX - 1) {
            let mut image = Vec::with_capacity(1 + bytes.len());
            image.push(tag);
            image.extend(bytes);
            if image_parts(&image, png).is_some() {
                return Some(image);
            }
        }
    }
    None
}

fn image_parts(data: &[u8], png: u32) -> Option<(u32, &[u8])> {
    let (&tag, bytes) = data.split_first()?;
    match tag {
        1 | 2 => {
            let header = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
            let width = i32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?);
            let height = i32::from_le_bytes(bytes.get(8..12)?.try_into().ok()?).unsigned_abs();
            (header >= 40
                && header <= bytes.len()
                && width > 0
                && width <= 16384
                && (1..=16384).contains(&height))
            .then_some((if tag == 1 { CF_DIBV5 } else { CF_DIB }, bytes))
        }
        3 if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => Some((png, bytes)),
        _ => None,
    }
}

fn image_caption(data: &[u8]) -> String {
    if let Some((format, bytes)) = image_parts(data, 0) {
        if format == CF_DIB || format == CF_DIBV5 {
            let width = i32::from_le_bytes(bytes[4..8].try_into().unwrap_or_default());
            let height =
                i32::from_le_bytes(bytes[8..12].try_into().unwrap_or_default()).unsigned_abs();
            return format!("图片 {width} × {height}");
        }
    }
    "图片".into()
}

fn make_preview(data: &[u8]) -> Option<String> {
    let (format, dib) = image_parts(data, 0)?;
    if format == 0 {
        return None;
    }
    let integer =
        |at: usize| u32::from_le_bytes(dib[at..at + 4].try_into().expect("validated header"));
    let width = integer(4) as usize;
    let signed_height = integer(8) as i32;
    let height = signed_height.unsigned_abs() as usize;
    let bits = u16::from_le_bytes([dib[14], dib[15]]);
    let compression = integer(16);
    if !matches!(bits, 24 | 32) || !matches!(compression, 0 | 3) {
        return None;
    }
    let mut offset = integer(0) as usize;
    if compression == 3 {
        let masks = dib.get(40..52)?;
        if masks != [0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 0] {
            return None;
        }
        offset = offset.max(52);
    }
    offset = offset.checked_add(integer(32) as usize * 4)?;
    let bytes_per_pixel = usize::from(bits / 8);
    let stride = (width * bytes_per_pixel + 3) & !3;
    let pixels = dib.get(offset..offset.checked_add(stride.checked_mul(height)?)?)?;
    let mut small = vec![0u8; PREVIEW_WIDTH * PREVIEW_HEIGHT * 4];
    for y in 0..PREVIEW_HEIGHT {
        let source_y = y * height / PREVIEW_HEIGHT;
        let row = if signed_height < 0 {
            source_y
        } else {
            height - 1 - source_y
        };
        for x in 0..PREVIEW_WIDTH {
            let source = row * stride + (x * width / PREVIEW_WIDTH) * bytes_per_pixel;
            let destination = (y * PREVIEW_WIDTH + x) * 4;
            small[destination..destination + 3].copy_from_slice(&pixels[source..source + 3]);
            small[destination + 3] = 255;
        }
    }
    Some(STANDARD_NO_PAD.encode(small))
}

unsafe fn attach_preview(menu: HMENU, id: u32, entry: &Entry) -> Option<HBITMAP> {
    let preview = entry.preview.as_ref()?;
    let pixels = STANDARD_NO_PAD.decode(preview).ok()?;
    if pixels.len() != PREVIEW_WIDTH * PREVIEW_HEIGHT * 4 {
        return None;
    }
    let bitmap_info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: PREVIEW_WIDTH as i32,
            biHeight: -(PREVIEW_HEIGHT as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..zeroed()
        },
        ..zeroed()
    };
    let mut bitmap_pixels = null_mut();
    let bitmap = CreateDIBSection(
        null_mut(),
        &bitmap_info,
        DIB_RGB_COLORS,
        &mut bitmap_pixels,
        null_mut(),
        0,
    );
    if bitmap.is_null() {
        return None;
    }
    std::ptr::copy_nonoverlapping(pixels.as_ptr(), bitmap_pixels.cast(), pixels.len());
    let info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_BITMAP,
        hbmpItem: bitmap,
        ..zeroed()
    };
    if SetMenuItemInfoW(menu, id, 0, &info) == 0 {
        DeleteObject(bitmap);
        return None;
    }
    Some(bitmap)
}

unsafe fn put(format: u32, bytes: &[u8]) -> bool {
    use windows_sys::Win32::Foundation::GlobalFree;
    let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
    if memory.is_null() {
        return false;
    }
    let target = GlobalLock(memory);
    if target.is_null() {
        GlobalFree(memory);
        return false;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), target.cast(), bytes.len());
    GlobalUnlock(memory);
    if SetClipboardData(format, memory).is_null() {
        GlobalFree(memory);
        return false;
    }
    true
}

unsafe fn write_clipboard(
    hwnd: HWND,
    marker: u32,
    png: u32,
    image: bool,
    data: &[u8],
    expected: Option<u32>,
) -> bool {
    let text;
    let (format, bytes) = if image {
        let Some(parts) = image_parts(data, png) else {
            return false;
        };
        parts
    } else {
        let Ok(value) = std::str::from_utf8(data) else {
            return false;
        };
        text = wide(value)
            .iter()
            .flat_map(|ch| ch.to_le_bytes())
            .collect::<Vec<_>>();
        (CF_TEXT_UNICODE, text.as_slice())
    };
    let Some(_guard) = Clipboard::open(hwnd) else {
        return false;
    };
    if expected.is_some_and(|sequence| sequence != GetClipboardSequenceNumber())
        || EmptyClipboard() == 0
    {
        return false;
    }
    let _ = put(marker, b"ClipBridge");
    put(format, bytes)
}

unsafe fn tray_icon(hwnd: HWND, action: u32, tip: &str) -> bool {
    let mut icon = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY,
        hIcon: ui::app_icon(GetSystemMetrics(SM_CXSMICON), true),
        ..zeroed()
    };
    fill_wide(&mut icon.szTip, tip);
    Shell_NotifyIconW(action, &icon) != 0
}

unsafe fn balloon(hwnd: HWND, tip: &str) {
    let mut icon = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO,
        ..zeroed()
    };
    fill_wide(&mut icon.szInfoTitle, "ClipBridge 文件已接收");
    fill_wide(&mut icon.szInfo, tip);
    Shell_NotifyIconW(NIM_MODIFY, &icon);
}

unsafe fn menu_label(menu: HMENU, id: u32, flags: u32, label: &str) {
    AppendMenuW(menu, flags | MF_STRING, id as usize, wide(label).as_ptr());
}

unsafe fn build_menu(app: &App, left: bool) -> (HMENU, Vec<HBITMAP>) {
    let menu = CreatePopupMenu();
    let mut thumbnails = Vec::new();
    let status = if app.errors.try_recv().is_ok() {
        "历史写盘失败"
    } else {
        &app.status
    };
    menu_label(menu, 0, MF_GRAYED, status);
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    if left {
        if app.history.is_empty() {
            menu_label(menu, 0, MF_GRAYED, "暂无剪贴板历史");
        }
        for (index, group) in app.history.chunks(18).enumerate() {
            let target = if index == 0 { menu } else { CreatePopupMenu() };
            for (offset, entry) in group.iter().enumerate() {
                let id = RECALL + (index * 18 + offset) as u32;
                menu_label(target, id, 0, &entry_label(entry));
                if index == 0 {
                    if let Some(bitmap) = attach_preview(target, id, entry) {
                        thumbnails.push(bitmap);
                    }
                }
            }
            if index > 0 {
                let title = format!("第 {}–{} 条", index * 18 + 1, index * 18 + group.len());
                AppendMenuW(menu, MF_POPUP, target as usize, wide(&title).as_ptr());
            }
        }
        if !app.history.is_empty() && app.net.is_some() {
            let resend = CreatePopupMenu();
            for (index, entry) in app.history.iter().take(18).enumerate() {
                menu_label(resend, RESEND + index as u32, 0, &entry_label(entry));
            }
            AppendMenuW(
                menu,
                MF_POPUP,
                resend as usize,
                wide("发送历史到另一台").as_ptr(),
            );
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
    }
    menu_label(
        menu,
        MENU_SEND,
        if app.net.is_some() { 0 } else { MF_GRAYED },
        "发送文件…",
    );
    menu_label(menu, MENU_SETTINGS, 0, "设置…");
    menu_label(
        menu,
        MENU_PAUSE,
        0,
        if app.config.paused {
            "恢复跨设备同步"
        } else {
            "暂停跨设备同步"
        },
    );
    menu_label(
        menu,
        MENU_CLEAR,
        if app.history.is_empty() { MF_GRAYED } else { 0 },
        "清空历史…",
    );
    menu_label(menu, MENU_EXIT, 0, "退出 ClipBridge");
    (menu, thumbnails)
}

fn entry_label(entry: &Entry) -> String {
    format!(
        "{}  {}",
        entry.label.replace('&', "&&"),
        if entry.remote {
            "· 来自另一台"
        } else {
            "· 本机"
        }
    )
}

unsafe fn open_menu(hwnd: HWND, menu: HMENU) -> u32 {
    let mut point: POINT = zeroed();
    GetCursorPos(&mut point);
    SetForegroundWindow(hwnd);
    let command = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
        point.x,
        point.y,
        0,
        hwnd,
        null(),
    ) as u32;
    DestroyMenu(menu);
    PostMessageW(hwnd, WM_NULL, 0, 0);
    command
}

unsafe fn on_menu(hwnd: HWND, app: &RefCell<App>, action: u32, history: &[Entry]) {
    match action {
        MENU_SETTINGS => {
            let config = app.borrow().config.clone();
            show_settings(hwnd, &config);
        }
        MENU_EXIT => {
            DestroyWindow(hwnd);
        }
        MENU_SEND => {
            if let Some(path) = file_dialog(hwnd, None) {
                let mut app = app.borrow_mut();
                if app
                    .net
                    .as_ref()
                    .is_none_or(|network| network.bulk.try_send(Bulk::File(path)).is_err())
                {
                    app.status("文件传输暂不可用");
                }
            }
        }
        MENU_PAUSE => {
            let mut app = app.borrow_mut();
            let mut config = app.config.clone();
            config.paused = !config.paused;
            if store::save_config(&app.data, &config).is_ok() {
                app.config = config;
                app.reconnect();
            } else {
                app.status("保存同步设置失败");
            }
        }
        MENU_CLEAR => {
            if say(
                hwnd,
                "清空本机保存的所有剪贴板历史？",
                MB_YESNO | MB_ICONQUESTION,
            ) == IDYES
            {
                let mut app = app.borrow_mut();
                if app.disk.try_send(Disk::Clear).is_ok() {
                    app.history.clear();
                    app.recent_text.clear();
                } else {
                    app.status("历史记录暂忙");
                }
            }
        }
        RECALL..=199 | RESEND..=399 => {
            let send = action >= RESEND;
            let index = action - if send { RESEND } else { RECALL };
            let mut app = app.borrow_mut();
            let Some(entry) = history.get(index as usize) else {
                return;
            };
            let data =
                if let Some((_, bytes)) = app.recent_text.iter().find(|(id, _)| *id == entry.id) {
                    Ok(bytes.clone())
                } else if entry.image && send {
                    store::load_compressed(&app.data, entry)
                } else {
                    store::load_entry(&app.data, entry)
                };
            match data {
                Ok(data) if send && entry.image => {
                    if data.len() as u64 <= IMAGE_MAX {
                        if let Some(network) = &app.net {
                            let _ = network.bulk.try_send(Bulk::Image(data));
                        }
                    }
                }
                Ok(data) if send => app.send_text(&data),
                Ok(data) => {
                    if write_clipboard(hwnd, app.marker, app.png, entry.image, &data, None) {
                        app.status("已复制历史记录");
                    } else {
                        app.status("剪贴板正在使用，请重试");
                    }
                }
                Err(_) => app.status("此条记录已淘汰，或仍在保存"),
            }
        }
        _ => {}
    }
}

unsafe fn file_dialog(hwnd: HWND, save: Option<&str>) -> Option<PathBuf> {
    let mut file = [0u16; 4096];
    if let Some(name) = save {
        fill_wide(&mut file, name);
    }
    let filter = wide("所有文件\0*.*\0");
    let title = wide(if save.is_some() {
        "保存接收的文件"
    } else {
        "选择要发送的文件"
    });
    let mut form = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrFilter: filter.as_ptr(),
        lpstrTitle: title.as_ptr(),
        Flags: OFN_EXPLORER
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT
            | if save.is_some() { 0 } else { OFN_FILEMUSTEXIST },
        ..zeroed()
    };
    let result = if save.is_some() {
        GetSaveFileNameW(&mut form)
    } else {
        GetOpenFileNameW(&mut form)
    };
    if result == 0 {
        return None;
    }
    let last = file.iter().position(|ch| *ch == 0)?;
    Some(PathBuf::from(OsString::from_wide(&file[..last])))
}

unsafe fn receive_offer(hwnd: HWND, app: &RefCell<App>, id: u64, name: String, size: u64) {
    let answer = say(
        hwnd,
        &format!("另一台电脑发送了文件\n{name}\n{size} 字节\n\n是否接收？"),
        MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND,
    );
    let command = if answer == IDYES {
        file_dialog(hwnd, Some(&name))
            .filter(|path| !path.exists())
            .map_or(Bulk::Reject(id), |path| Bulk::Accept(id, path))
    } else {
        Bulk::Reject(id)
    };
    if let Some(network) = &app.borrow().net {
        let _ = network.bulk.try_send(command);
    }
}

unsafe fn show_settings(hwnd: HWND, config: &Config) {
    if GetDlgItem(hwnd, EDIT_URL).is_null() {
        control(hwnd, "STATIC", "中转地址", 0, 39, 136, 420, 20, 0);
        control(
            hwnd,
            "EDIT",
            "",
            WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            39,
            160,
            416,
            31,
            EDIT_URL,
        );
        control(hwnd, "STATIC", "配对码", 0, 39, 205, 420, 20, 0);
        control(
            hwnd,
            "EDIT",
            "",
            WS_BORDER | WS_TABSTOP | (ES_AUTOHSCROLL | ES_PASSWORD) as u32,
            39,
            229,
            416,
            31,
            EDIT_KEY,
        );
        control(hwnd, "STATIC", "设备编号", 0, 39, 280, 98, 20, 0);
        control(
            hwnd,
            "EDIT",
            "",
            WS_BORDER | WS_TABSTOP | ES_UPPERCASE as u32,
            39,
            304,
            58,
            29,
            EDIT_SLOT,
        );
        control(
            hwnd,
            "STATIC",
            "一台填 A，另一台填 B",
            0,
            109,
            309,
            136,
            20,
            0,
        );
        control(
            hwnd,
            "BUTTON",
            "登录 Windows 后自动启动",
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            254,
            303,
            201,
            28,
            EDIT_STARTUP,
        );
        control(
            hwnd,
            "STATIC",
            "公网 IP 直连请填写 IP:端口 和 CB2. 开头的配对码。",
            0,
            23,
            366,
            457,
            20,
            0,
        );
        control(
            hwnd,
            "BUTTON",
            "取消",
            WS_TABSTOP | BS_OWNERDRAW as u32,
            260,
            412,
            98,
            34,
            SETTINGS_CANCEL as i32,
        );
        control(
            hwnd,
            "BUTTON",
            "保存连接",
            WS_TABSTOP | BS_OWNERDRAW as u32,
            369,
            412,
            110,
            34,
            SETTINGS_SAVE as i32,
        );
    }
    SetDlgItemTextW(hwnd, EDIT_URL, wide(&config.address).as_ptr());
    SetDlgItemTextW(hwnd, EDIT_KEY, wide(&config.code).as_ptr());
    SetDlgItemTextW(
        hwnd,
        EDIT_SLOT,
        wide(if config.slot == 0 { "A" } else { "B" }).as_ptr(),
    );
    SendMessageW(
        GetDlgItem(hwnd, EDIT_STARTUP),
        BM_SETCHECK,
        if startup_enabled() { 1 } else { 0 },
        0,
    );
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
}

unsafe fn control(
    hwnd: HWND,
    class: &str,
    label: &str,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    id: i32,
) {
    let window = CreateWindowExW(
        0,
        wide(class).as_ptr(),
        wide(label).as_ptr(),
        WS_CHILD | WS_VISIBLE | style,
        x,
        y,
        width,
        height,
        hwnd,
        id as usize as _,
        GetModuleHandleW(null()),
        null(),
    );
    SendMessageW(
        window,
        WM_SETFONT,
        GetStockObject(DEFAULT_GUI_FONT) as usize,
        1,
    );
}

unsafe fn edit(hwnd: HWND, id: i32) -> String {
    let control = GetDlgItem(hwnd, id);
    let mut buffer = vec![0; GetWindowTextLengthW(control).clamp(0, 1024) as usize + 1];
    let chars = GetWindowTextW(control, buffer.as_mut_ptr(), buffer.len() as i32);
    String::from_utf16_lossy(&buffer[..chars as usize])
        .trim()
        .to_owned()
}

unsafe fn save_settings(hwnd: HWND, app: &RefCell<App>) {
    let address = edit(hwnd, EDIT_URL).trim_end_matches('/').to_owned();
    let code = edit(hwnd, EDIT_KEY);
    let slot = match edit(hwnd, EDIT_SLOT).as_str() {
        "A" => 0,
        "B" => 1,
        _ => {
            say(hwnd, "设备编号请选择 A 或 B。", MB_ICONWARNING);
            return;
        }
    };
    if !(address.is_empty() && code.is_empty()) && net::endpoint(&address, &code).is_none() {
        say(
            hwnd,
            "请填写有效的中转地址和配对码。IP:端口 直接连接需要 CB2. 开头的配对码。",
            MB_ICONWARNING,
        );
        return;
    }
    let startup = SendMessageW(GetDlgItem(hwnd, EDIT_STARTUP), BM_GETCHECK, 0, 0) == 1;
    let previous_startup = startup_enabled();
    if let Err(error) = set_startup(startup) {
        say(hwnd, &format!("保存自启选项失败\n{error}"), MB_ICONERROR);
        return;
    }
    let config = Config {
        address,
        code,
        slot,
        paused: app.borrow().config.paused,
    };
    let data = app.borrow().data.clone();
    if let Err(error) = store::save_config(&data, &config) {
        let _ = set_startup(previous_startup);
        say(hwnd, &format!("保存设置失败\n{error}"), MB_ICONERROR);
        return;
    }
    {
        let mut app = app.borrow_mut();
        app.config = config;
        app.reconnect();
    }
    ShowWindow(hwnd, SW_HIDE);
}

unsafe fn startup_enabled() -> bool {
    let section = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let mut key = null_mut();
    if RegOpenKeyExW(
        HKEY_CURRENT_USER,
        section.as_ptr(),
        0,
        KEY_QUERY_VALUE,
        &mut key,
    ) != ERROR_SUCCESS
    {
        return false;
    }
    let result = RegQueryValueExW(
        key,
        wide("ClipBridge").as_ptr(),
        null(),
        null_mut(),
        null_mut(),
        null_mut(),
    );
    RegCloseKey(key);
    result == ERROR_SUCCESS
}

unsafe fn set_startup(enable: bool) -> io::Result<()> {
    let section = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let mut key = null_mut();
    let opened = RegOpenKeyExW(
        HKEY_CURRENT_USER,
        section.as_ptr(),
        0,
        KEY_SET_VALUE,
        &mut key,
    );
    if opened != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(opened as i32));
    }
    let value = wide("ClipBridge");
    let result = if enable {
        let exe = std::env::current_exe();
        match exe {
            Ok(exe) => {
                let mut command = vec!['"' as u16];
                command.extend(exe.as_os_str().encode_wide());
                command.extend(wide("\" --background"));
                RegSetValueExW(
                    key,
                    value.as_ptr(),
                    0,
                    REG_SZ,
                    command.as_ptr().cast(),
                    (command.len() * 2) as u32,
                )
            }
            Err(error) => {
                RegCloseKey(key);
                return Err(error);
            }
        }
    } else {
        let result = RegDeleteValueW(key, value.as_ptr());
        if result == ERROR_FILE_NOT_FOUND {
            ERROR_SUCCESS
        } else {
            result
        }
    };
    RegCloseKey(key);
    if result == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(result as i32))
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn fill_wide<const N: usize>(target: &mut [u16; N], value: &str) {
    for (slot, unit) in target.iter_mut().take(N - 1).zip(value.encode_utf16()) {
        *slot = unit;
    }
}

unsafe fn say(hwnd: HWND, message: &str, flags: u32) -> i32 {
    MessageBoxW(
        hwnd,
        wide(message).as_ptr(),
        wide("ClipBridge").as_ptr(),
        flags,
    )
}
