use super::*;
use std::cell::{Cell, OnceCell};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::{
    Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
    Controls::{EM_SETCUEBANNER, EM_SETLIMITTEXT},
    Input::Ime::{ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, GCS_COMPSTR},
};
use windows_sys::Win32::UI::{
    Controls::WM_MOUSELEAVE,
    HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
    Input::KeyboardAndMouse::{SetFocus, TrackMouseEvent, TME_CANCEL, TME_LEAVE, TRACKMOUSEEVENT},
};

const WIDTH: i32 = 416;
const HEIGHT: i32 = 508;
const ROW_TOP: i32 = 142;
const ROW_HEIGHT: i32 = 50;
const ROWS: usize = 6;
const SEARCH: i32 = 2401;
const READ_RESULT: usize = 2;
const HIDE_COPIED: usize = 3;
pub(super) const REFRESH: u32 = WM_APP + 5;
const PREVIOUS: u32 = 11;
const NEXT: u32 = 12;
const DISMISS: u32 = 13;
pub(super) const fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    r | (g << 8) | (b << 16)
}

pub(super) const PAPER: COLORREF = rgb(246, 249, 250);
pub(super) const INK: COLORREF = rgb(19, 41, 55);
pub(super) const WHITE: COLORREF = rgb(255, 255, 255);
const MUTED: COLORREF = rgb(75, 101, 112);
const EDGE: COLORREF = rgb(221, 230, 235);
const MINT: COLORREF = rgb(222, 247, 240);
pub(super) const TEAL: COLORREF = rgb(6, 111, 99);
thread_local! {
    static LAST_APP: Cell<HWND> = const { Cell::new(null_mut()) };
}

// Clicking the notification area can make Explorer foreground before the tray callback.
unsafe extern "system" fn foreground_changed(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if hwnd.is_null() || IsWindowVisible(hwnd) == 0 {
        return;
    }
    let mut class = [0u16; 64];
    let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
    let name = String::from_utf16_lossy(&class[..len.max(0) as usize]);
    if !matches!(
        name.as_str(),
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "Progman"
            | "WorkerW"
            | "ClipBridgeHistoryPanel"
    ) {
        LAST_APP.set(hwnd);
    }
}

pub(super) struct ForegroundTracker(HWINEVENTHOOK);
impl ForegroundTracker {
    pub(super) unsafe fn start() -> Self {
        foreground_changed(null_mut(), 0, GetForegroundWindow(), 0, 0, 0, 0);
        Self(SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            null_mut(),
            Some(foreground_changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        ))
    }
}
impl Drop for ForegroundTracker {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                UnhookWinEvent(self.0);
            }
        }
    }
}

struct PendingRead {
    id: u64,
    image: bool,
    sequence: u32,
    result: Receiver<io::Result<Vec<u8>>>,
}

struct Panel {
    owner: HWND,
    first: usize,
    rows: usize,
    desired_rows: usize,
    hovered: u32,
    selected: Option<usize>,
    dpi: Dpi,
    tracking: bool,
    query: String,
    matches: Vec<u64>,
    feedback: Option<&'static str>,
    copied: Option<u64>,
    pending: Option<PendingRead>,
    return_to: HWND,
    edit_font: HFONT,
    fonts: OnceCell<Fonts>,
}

impl Panel {
    fn filter(&mut self, app: &App) {
        let selected = self.selected.and_then(|i| self.matches.get(i).copied());
        self.matches.clear();
        self.matches.extend(
            app.history
                .iter()
                .filter(|entry| {
                    self.query.is_empty()
                        || entry.label.to_lowercase().contains(&self.query)
                        || entry
                            .source_label(&app.config.peer_name)
                            .to_lowercase()
                            .contains(&self.query)
                        || (!entry.remote
                            && app.config.device_name.to_lowercase().contains(&self.query))
                })
                .map(|entry| entry.id),
        );
        self.selected = selected.and_then(|id| self.matches.iter().position(|other| *other == id));
        let last_page = self.matches.len().saturating_sub(1) / self.rows * self.rows;
        self.first = self.first.min(last_page);
        if let Some(i) = self.selected {
            self.first = i / self.rows * self.rows;
        }
    }

    fn offset(&self) -> i32 {
        (ROWS - self.rows) as i32 * ROW_HEIGHT
    }

    fn height(&self) -> i32 {
        HEIGHT - self.offset()
    }

    fn highlight(&self, action: u32) -> f32 {
        if self.hovered == action {
            1.0
        } else {
            0.0
        }
    }

    fn fit(&mut self, dpi: Dpi, work: RECT) {
        self.dpi = dpi;
        let available = dpi.logical(work.bottom - work.top) - 16;
        let hidden = (HEIGHT - available).max(0);
        self.rows =
            (ROWS as i32 - (hidden + ROW_HEIGHT - 1) / ROW_HEIGHT).clamp(1, ROWS as i32) as usize;
        self.rows = self.rows.min(self.desired_rows);
    }

    fn page(&mut self, first: usize) {
        self.first = first;
        self.selected = None;
        self.hovered = 0;
    }
}

pub(super) const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Dpi(i32);

impl Default for Dpi {
    fn default() -> Self {
        Self(96)
    }
}

impl Dpi {
    pub(super) fn new(dpi: u32) -> Self {
        if dpi == 0 {
            Self::default()
        } else {
            Self(dpi as i32)
        }
    }

    pub(super) unsafe fn window(hwnd: HWND) -> Self {
        Self::new(GetDpiForWindow(hwnd))
    }

    pub(super) unsafe fn monitor(monitor: HMONITOR, fallback: Self) -> Self {
        let (mut dpi, mut vertical) = (0, 0);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical) == 0 {
            Self::new(dpi)
        } else {
            fallback
        }
    }

    pub(super) fn pixels(self, value: i32) -> i32 {
        (value as f32 * self.0 as f32 / 96.0).round() as i32
    }

    pub(super) fn logical(self, value: i32) -> i32 {
        (value as f32 * 96.0 / self.0 as f32).round() as i32
    }

    pub(super) fn bounds(self, value: RECT) -> RECT {
        rect(
            self.pixels(value.left),
            self.pixels(value.top),
            self.pixels(value.right),
            self.pixels(value.bottom),
        )
    }

    pub(super) unsafe fn drawing(self, dc: HDC, draw: impl FnOnce(HDC)) {
        let saved = SaveDC(dc);
        if saved != 0 {
            SetMapMode(dc, MM_ANISOTROPIC);
            SetWindowExtEx(dc, 96, 96, null_mut());
            SetViewportExtEx(dc, self.0, self.0, null_mut());
        }
        draw(dc);
        if saved != 0 {
            RestoreDC(dc, saved);
        }
    }

    pub(super) unsafe fn buffered(self, dc: HDC, width: i32, height: i32, draw: impl FnOnce(HDC)) {
        let (width, height) = (self.pixels(width), self.pixels(height));
        let buffer = CreateCompatibleDC(dc);
        let bitmap = CreateCompatibleBitmap(dc, width, height);
        if !buffer.is_null() && !bitmap.is_null() {
            let former = SelectObject(buffer, bitmap);
            self.drawing(buffer, draw);
            BitBlt(dc, 0, 0, width, height, buffer, 0, 0, SRCCOPY);
            SelectObject(buffer, former);
        } else {
            self.drawing(dc, draw);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !buffer.is_null() {
            DeleteDC(buffer);
        }
    }
}

pub(super) fn mix(a: COLORREF, b: COLORREF, amount: f32) -> COLORREF {
    let amount = amount.clamp(0.0, 1.0);
    let channel = |shift: u32| {
        let from = ((a >> shift) & 0xff) as f32;
        let to = ((b >> shift) & 0xff) as f32;
        ((from + (to - from) * amount).round() as u32) << shift
    };
    channel(0) | channel(8) | channel(16)
}

pub(super) fn ease_out(amount: f32) -> f32 {
    1.0 - (1.0 - amount.clamp(0.0, 1.0)).powi(3)
}

pub(super) fn approach(value: &mut f32, target: f32, factor: f32) -> bool {
    if *value == target {
        return false;
    }
    *value += (target - *value) * factor;
    if (target - *value).abs() < 0.004 {
        *value = target;
    }
    true
}

pub(super) unsafe fn fill(dc: HDC, area: RECT, color: COLORREF) {
    SetDCBrushColor(dc, color);
    FillRect(dc, &area, GetStockObject(DC_BRUSH));
}

pub(super) unsafe fn card(dc: HDC, area: RECT, color: COLORREF, border: COLORREF, radius: i32) {
    let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
    let pen = SelectObject(dc, GetStockObject(DC_PEN));
    SetDCBrushColor(dc, color);
    SetDCPenColor(dc, border);
    RoundRect(
        dc,
        area.left,
        area.top,
        area.right,
        area.bottom,
        radius,
        radius,
    );
    SelectObject(dc, pen);
    SelectObject(dc, brush);
}

pub(super) unsafe fn font(height: i32, weight: i32, face: &str) -> HFONT {
    CreateFontW(
        -height,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        DEFAULT_PITCH as u32,
        wide(face).as_ptr(),
    )
}

struct Fonts {
    title: HFONT,
    normal: HFONT,
    small: HFONT,
    strong: HFONT,
}

impl Fonts {
    unsafe fn new() -> Self {
        Self {
            title: font(21, 620, "Microsoft YaHei UI"),
            normal: font(15, 400, "Microsoft YaHei UI"),
            small: font(13, 400, "Microsoft YaHei UI"),
            strong: font(15, 620, "Microsoft YaHei UI"),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for font in [self.title, self.normal, self.small, self.strong] {
                DeleteObject(font);
            }
        }
    }
}

pub(super) unsafe fn text(
    dc: HDC,
    font: HFONT,
    value: &str,
    mut area: RECT,
    color: COLORREF,
    align: u32,
) {
    let previous = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, color);
    DrawTextW(
        dc,
        wide(value).as_ptr(),
        -1,
        &mut area,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align,
    );
    SelectObject(dc, previous);
}

pub(super) unsafe fn app_icon(size: i32, tray: bool) -> HICON {
    let id = if tray { 102usize } else { 101usize };
    let icon = LoadImageW(
        GetModuleHandleW(null()),
        id as _,
        IMAGE_ICON,
        size,
        size,
        LR_SHARED,
    );
    if icon.is_null() {
        LoadIconW(null_mut(), IDI_APPLICATION)
    } else {
        icon
    }
}

pub(super) unsafe fn brand(dc: HDC, x: i32, y: i32, size: i32) {
    let mut corners = [
        POINT { x, y },
        POINT {
            x: x + size,
            y: y + size,
        },
    ];
    let pixels = if LPtoDP(dc, corners.as_mut_ptr(), 2) != 0 {
        (corners[1].x - corners[0].x).max(1)
    } else {
        size
    };
    DrawIconEx(
        dc,
        x,
        y,
        app_icon(pixels, false),
        size,
        size,
        0,
        null_mut(),
        DI_NORMAL,
    );
}

unsafe fn panel_shape(hwnd: HWND, width: i32, height: i32, dpi: Dpi) {
    let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, dpi.pixels(24), dpi.pixels(24));
    if !region.is_null() && SetWindowRgn(hwnd, region, 0) == 0 {
        DeleteObject(region);
    }
}

unsafe fn hover_panel(hwnd: HWND, panel: &mut Panel, action: u32) {
    if panel.hovered != action {
        panel.hovered = action;
        InvalidateRect(hwnd, null(), 0);
    }
}

pub(super) unsafe fn show_panel(owner: HWND, existing: HWND, count: usize) -> HWND {
    let mut anchor: POINT = zeroed();
    GetCursorPos(&mut anchor);
    if !existing.is_null() && IsWindowVisible(existing) != 0 {
        ShowWindow(existing, SW_HIDE);
        return existing;
    }
    let hwnd = if existing.is_null() {
        let instance = GetModuleHandleW(null());
        let class_name = wide("ClipBridgeHistoryPanel");
        let class = WNDCLASSW {
            lpfnWndProc: Some(panel_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: app_icon(32, false),
            lpszClassName: class_name.as_ptr(),
            ..zeroed()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return null_mut();
        }
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name.as_ptr(),
            wide("ClipBridge 历史").as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            WIDTH,
            HEIGHT,
            owner,
            null_mut(),
            instance,
            null(),
        );
        if !window.is_null() {
            let panel = Box::new(Panel {
                owner,
                first: 0,
                rows: ROWS,
                desired_rows: ROWS,
                hovered: 0,
                selected: None,
                dpi: Dpi::default(),
                tracking: false,
                query: String::new(),
                matches: Vec::new(),
                feedback: None,
                copied: None,
                pending: None,
                return_to: null_mut(),
                edit_font: null_mut(),
                fonts: OnceCell::new(),
            });
            SetWindowLongPtrW(window, GWLP_USERDATA, Box::into_raw(panel) as isize);
            let search = CreateWindowExW(
                0,
                wide("EDIT").as_ptr(),
                null(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                0,
                0,
                1,
                1,
                window,
                SEARCH as usize as _,
                instance,
                null(),
            );
            if search.is_null() {
                DestroyWindow(window);
                return null_mut();
            }
            SendMessageW(search, EM_SETLIMITTEXT, 128, 0);
            SendMessageW(
                search,
                EM_SETCUEBANNER,
                1,
                wide("记录摘要或设备名称").as_ptr() as isize,
            );
        }
        window
    } else {
        existing
    };
    if hwnd.is_null() {
        return hwnd;
    }
    let monitor = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
    let dpi = Dpi::monitor(monitor, Dpi::window(hwnd));
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..zeroed()
    };
    GetMonitorInfoW(monitor, &mut info);
    let work = info.rcWork;
    let (width, height) = {
        let panel = &mut *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Panel);
        panel.page(0);
        panel.desired_rows = count.clamp(3, ROWS);
        panel.fit(dpi, work);
        panel.query.clear();
        panel.copied = None;
        panel.feedback = None;
        foreground_changed(null_mut(), 0, GetForegroundWindow(), 0, 0, 0, 0);
        panel.return_to = LAST_APP.get();
        (dpi.pixels(WIDTH), dpi.pixels(panel.height()))
    };
    let x = (anchor.x - width + dpi.pixels(20))
        .max(work.left + 8)
        .min((work.right - width - 8).max(work.left + 8));
    let bottom = (anchor.y - dpi.pixels(14)).min(work.bottom - 8);
    let y = if bottom - height < work.top + 8 {
        (anchor.y + dpi.pixels(14))
            .min(work.bottom - height - 8)
            .max(work.top + 8)
    } else {
        bottom - height
    };
    position_search(hwnd, dpi);
    SetDlgItemTextW(hwnd, SEARCH, wide("").as_ptr());
    SendMessageW(hwnd, REFRESH, 0, 0);
    panel_shape(hwnd, width, height, dpi);
    SetWindowPos(hwnd, HWND_TOPMOST, x, y, width, height, SWP_SHOWWINDOW);
    SetForegroundWindow(hwnd);
    SetFocus(GetDlgItem(hwnd, SEARCH));
    InvalidateRect(hwnd, null(), 0);
    hwnd
}

fn body_action(panel: &Panel, x: i32, y: i32, total: usize, can_send: bool) -> u32 {
    if (374..410).contains(&x) && (4..40).contains(&y) {
        return DISMISS;
    }
    let footer = panel.height() - 36;
    if (footer..footer + 32).contains(&y) {
        return match x {
            12..=92 if can_send => MENU_SEND,
            99..=178 => MENU_PAUSE,
            184..=245 => MENU_SETTINGS,
            291..=340 if panel.first > 0 => PREVIOUS,
            345..=403 if panel.first + panel.rows < total => NEXT,
            _ => 0,
        };
    }
    if (20..396).contains(&x) && (ROW_TOP..ROW_TOP + ROW_HEIGHT * panel.rows as i32).contains(&y) {
        let offset = y - ROW_TOP;
        let index = panel.first + (offset / ROW_HEIGHT) as usize;
        if offset % ROW_HEIGHT < 43 && index < total {
            return RECALL + index as u32;
        }
    }
    0
}

unsafe fn preview(dc: HDC, entry: &Entry, x: i32, y: i32) -> bool {
    let Some(pixels) = entry
        .preview
        .as_ref()
        .and_then(|data| STANDARD_NO_PAD.decode(data).ok())
    else {
        return false;
    };
    if pixels.len() != PREVIEW_WIDTH * PREVIEW_HEIGHT * 4 {
        return false;
    }
    let info = BITMAPINFO {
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
    StretchDIBits(
        dc,
        x,
        y,
        34,
        22,
        0,
        0,
        PREVIEW_WIDTH as i32,
        PREVIEW_HEIGHT as i32,
        pixels.as_ptr().cast(),
        &info,
        DIB_RGB_COLORS,
        SRCCOPY,
    );
    true
}

unsafe fn paint_panel(dc: HDC, panel: &Panel, app: &App) {
    let fonts = panel.fonts.get_or_init(|| Fonts::new());
    let height = panel.height();
    fill(dc, rect(0, 0, WIDTH, height), EDGE);
    fill(dc, rect(1, 1, WIDTH - 1, height - 1), WHITE);
    fill(dc, rect(0, 0, WIDTH, 44), rgb(20, 61, 64));
    brand(dc, 16, 9, 26);
    text(
        dc,
        fonts.strong,
        "ClipBridge",
        rect(51, 0, 147, 44),
        WHITE,
        DT_LEFT,
    );
    let connection = if app.config.paused {
        "已暂停"
    } else if !app.config.paired() {
        "尚未配对"
    } else {
        match app.relay_state {
            net::ControlState::Connected => "中转已连接",
            net::ControlState::Connecting => "连接中",
            net::ControlState::Retrying => "重连中",
        }
    };
    let peer = if app.config.peer_name.is_empty() {
        connection.to_owned()
    } else {
        format!("{} · {connection}", app.config.peer_name)
    };
    text(
        dc,
        fonts.small,
        &peer,
        rect(151, 0, 365, 44),
        rgb(207, 231, 224),
        DT_RIGHT,
    );
    text(
        dc,
        fonts.strong,
        "×",
        rect(374, 4, 410, 40),
        WHITE,
        DT_CENTER,
    );
    text(
        dc,
        fonts.title,
        "剪贴板历史",
        rect(20, 50, 280, 87),
        INK,
        DT_LEFT,
    );
    text(
        dc,
        fonts.small,
        &format!("{} 条", panel.matches.len()),
        rect(286, 50, 396, 87),
        MUTED,
        DT_RIGHT,
    );
    card(dc, rect(20, 92, 396, 129), PAPER, EDGE, 12);
    let pen = SelectObject(dc, GetStockObject(DC_PEN));
    let brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
    SetDCPenColor(dc, MUTED);
    Ellipse(dc, 32, 103, 43, 114);
    MoveToEx(dc, 41, 112, null_mut());
    LineTo(dc, 46, 117);
    SelectObject(dc, brush);
    SelectObject(dc, pen);
    text(
        dc,
        fonts.small,
        "搜索",
        rect(53, 92, 88, 129),
        MUTED,
        DT_LEFT,
    );
    if panel.matches.is_empty() {
        let (title, hint) = if panel.query.is_empty() {
            ("暂无剪贴板历史", "复制文字或图片后，就能在这里找到。")
        } else {
            ("没有匹配的记录", "可尝试更短的关键词，或搜索来源设备。")
        };
        let mid = ROW_TOP + panel.rows as i32 * ROW_HEIGHT / 2;
        text(
            dc,
            fonts.strong,
            title,
            rect(24, mid - 29, 392, mid),
            INK,
            DT_CENTER,
        );
        text(
            dc,
            fonts.small,
            hint,
            rect(24, mid, 392, mid + 26),
            MUTED,
            DT_CENTER,
        );
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    for (offset, id) in panel
        .matches
        .iter()
        .skip(panel.first)
        .take(panel.rows)
        .enumerate()
    {
        let Some(entry) = app.history.iter().find(|entry| entry.id == *id) else {
            continue;
        };
        let y = ROW_TOP + offset as i32 * ROW_HEIGHT;
        let index = panel.first + offset;
        let hover = panel.highlight(RECALL + index as u32);
        let amount = if panel.selected == Some(index) {
            hover.max(0.8)
        } else {
            hover
        };
        let surface = mix(WHITE, MINT, amount);
        card(dc, rect(18, y, 398, y + 45), surface, surface, 10);
        card(
            dc,
            rect(30, y + 6, 64, y + 37),
            if entry.image { MINT } else { PAPER },
            EDGE,
            10,
        );
        if !entry.image || !preview(dc, entry, 30, y + 10) {
            text(
                dc,
                fonts.strong,
                if entry.image { "图" } else { "Aa" },
                rect(30, y + 6, 64, y + 37),
                TEAL,
                DT_CENTER,
            );
        }
        text(
            dc,
            fonts.normal,
            &entry.label,
            rect(75, y + 3, 363, y + 23),
            INK,
            DT_LEFT,
        );
        text(
            dc,
            fonts.small,
            &history_detail(entry, &app.config.peer_name, now),
            rect(75, y + 23, 383, y + 40),
            MUTED,
            DT_LEFT,
        );
        if panel.copied == Some(entry.id) {
            text(
                dc,
                fonts.strong,
                "✓",
                rect(368, y + 2, 396, y + 43),
                TEAL,
                DT_CENTER,
            );
        }
    }
    let info = height - 66;
    fill(dc, rect(18, info, 398, info + 1), EDGE);
    text(
        dc,
        fonts.small,
        panel.feedback.unwrap_or(&app.status),
        rect(20, info + 2, 268, info + 28),
        MUTED,
        DT_LEFT,
    );
    text(
        dc,
        fonts.small,
        "↑↓ 选择  ↵ 复制",
        rect(265, info + 2, 396, info + 28),
        MUTED,
        DT_RIGHT,
    );
    let top = height - 36;
    for (id, left, right, label, enabled) in [
        (MENU_SEND, 12, 92, "发送文件", app.net.is_some()),
        (
            MENU_PAUSE,
            99,
            178,
            if app.config.paused {
                "恢复同步"
            } else {
                "暂停同步"
            },
            true,
        ),
        (MENU_SETTINGS, 184, 245, "设置", true),
        (PREVIOUS, 291, 340, "上页", panel.first > 0),
        (
            NEXT,
            345,
            403,
            "下页",
            panel.first + panel.rows < panel.matches.len(),
        ),
    ] {
        if enabled {
            let area = rect(left, top, right, top + 28);
            let surface = mix(WHITE, MINT, panel.highlight(id));
            card(dc, area, surface, surface, 8);
            text(dc, fonts.small, label, area, TEAL, DT_CENTER);
        } else if id == MENU_SEND {
            text(
                dc,
                fonts.small,
                label,
                rect(left, top, right, top + 28),
                MUTED,
                DT_CENTER,
            );
        }
    }
}

fn history_detail(entry: &Entry, peer: &str, now: u64) -> String {
    let source = entry.source_label(peer);
    let Some(time) = entry.created_at else {
        return source.to_owned();
    };
    let ago = now.saturating_sub(time);
    let age = match ago {
        0..60 => "刚刚".to_owned(),
        60..3600 => format!("{} 分钟前", ago / 60),
        3600..86400 => format!("{} 小时前", ago / 3600),
        _ => format!("{} 天前", ago / 86400),
    };
    format!("{source} · {age}")
}

unsafe fn position_search(hwnd: HWND, dpi: Dpi) {
    let control = GetDlgItem(hwnd, SEARCH);
    if control.is_null() {
        return;
    }
    let face = font(dpi.pixels(15), 400, "Microsoft YaHei UI");
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Panel;
    let old = std::mem::replace(&mut (*ptr).edit_font, face);
    SendMessageW(control, WM_SETFONT, face as usize, 1);
    if !old.is_null() {
        DeleteObject(old);
    }
    SetWindowPos(
        control,
        null_mut(),
        dpi.pixels(91),
        dpi.pixels(99),
        dpi.pixels(292),
        dpi.pixels(23),
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
}

pub(super) unsafe fn search_keyboard(msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN
        || !matches!(msg.wParam, 0x1b | 0x0d | 0x26 | 0x28)
        || GetDlgCtrlID(msg.hwnd) != SEARCH
    {
        return false;
    }
    let context = ImmGetContext(msg.hwnd);
    if !context.is_null() {
        let composing = ImmGetCompositionStringW(context, GCS_COMPSTR, null_mut(), 0) > 0;
        ImmReleaseContext(msg.hwnd, context);
        if composing {
            return false;
        }
    }
    SendMessageW(GetParent(msg.hwnd), WM_KEYDOWN, msg.wParam, msg.lParam);
    true
}

unsafe fn complete_copy(
    hwnd: HWND,
    panel: &mut Panel,
    app: &RefCell<App>,
    id: u64,
    image: bool,
    sequence: u32,
    data: io::Result<Vec<u8>>,
) {
    let feedback = match data {
        Err(_) => "记录无法读取，请选择其他记录",
        Ok(_) if sequence != GetClipboardSequenceNumber() => "剪贴板已更新，请再选一次",
        Ok(bytes) => {
            let content = ClipboardContent::new(image, &bytes);
            let written = app
                .borrow_mut()
                .put_clipboard(content, &bytes, Some(sequence));
            if written {
                app.borrow_mut().status("已复制历史记录");
                panel.feedback = Some("✓ 已复制");
                panel.copied = Some(id);
                let target = panel.return_to;
                InvalidateRect(hwnd, null(), 0);
                UpdateWindow(hwnd);
                if GetForegroundWindow() == hwnd
                    && IsWindowVisible(target) != 0
                    && IsIconic(target) == 0
                {
                    SetForegroundWindow(target);
                }
                if SetTimer(hwnd, HIDE_COPIED, 200, None) == 0 {
                    ShowWindow(hwnd, SW_HIDE);
                }
                return;
            }
            "剪贴板正在使用，请重试"
        }
    };
    panel.feedback = Some(feedback);
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn recall(hwnd: HWND, panel: &mut Panel, app: &RefCell<App>, entry: Entry) {
    panel.pending = None;
    KillTimer(hwnd, READ_RESULT);
    let sequence = GetClipboardSequenceNumber();
    let cached = app
        .borrow()
        .recent_text
        .iter()
        .find(|(id, _)| *id == entry.id)
        .map(|(_, data)| data.clone());
    if let Some(bytes) = cached {
        complete_copy(hwnd, panel, app, entry.id, false, sequence, Ok(bytes));
        return;
    }
    let (reply, result) = mpsc::sync_channel(1);
    let pending = PendingRead {
        id: entry.id,
        image: entry.image,
        sequence,
        result,
    };
    if app
        .borrow()
        .disk
        .try_send(Disk::Load { entry, reply })
        .is_ok()
        && SetTimer(hwnd, READ_RESULT, 16, None) != 0
    {
        panel.pending = Some(pending);
        panel.feedback = Some("正在读取记录…");
    } else {
        panel.feedback = Some("历史记录暂忙，请重试");
    }
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn panel_action(hwnd: HWND, panel: &mut Panel, app: &RefCell<App>, action: u32) {
    if (RECALL..RESEND).contains(&action) {
        let entry = panel
            .matches
            .get((action - RECALL) as usize)
            .and_then(|id| {
                app.borrow()
                    .history
                    .iter()
                    .find(|entry| entry.id == *id)
                    .cloned()
            });
        if let Some(entry) = entry {
            recall(hwnd, panel, app, entry);
        }
        return;
    }
    let owner = panel.owner;
    ShowWindow(hwnd, SW_HIDE);
    if action != DISMISS {
        on_menu(owner, app, action, &[]);
    }
}

unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Panel;
    let Some(panel) = ptr.as_mut() else {
        return DefWindowProcW(hwnd, msg, w, l);
    };
    let owner = panel.owner;
    let app = (GetWindowLongPtrW(owner, GWLP_USERDATA) as *const RefCell<App>).as_ref();
    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        DeleteObject(panel.edit_font);
        drop(Box::from_raw(ptr));
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let Some(app) = app else {
        return DefWindowProcW(hwnd, msg, w, l);
    };
    let x = panel.dpi.logical(l as i16 as i32);
    let y = panel.dpi.logical((l >> 16) as i16 as i32);
    match msg {
        WM_ERASEBKGND => return 1,
        WM_CTLCOLOREDIT => {
            let dc = w as HDC;
            SetTextColor(dc, INK);
            SetBkColor(dc, PAPER);
            SetDCBrushColor(dc, PAPER);
            return GetStockObject(DC_BRUSH) as LRESULT;
        }
        WM_COMMAND if w & 0xffff == SEARCH as usize && (w >> 16) == EN_CHANGE as usize => {
            panel.query = edit(hwnd, SEARCH).to_lowercase();
            panel.page(0);
            panel.pending = None;
            panel.feedback = None;
            KillTimer(hwnd, READ_RESULT);
            if let Ok(app) = app.try_borrow() {
                panel.filter(&app);
            }
            InvalidateRect(hwnd, null(), 0);
            return 0;
        }
        REFRESH => {
            if let Ok(app) = app.try_borrow() {
                panel.filter(&app);
                if app.errors.try_recv().is_ok() {
                    panel.feedback = Some("历史写盘失败");
                }
            }
            InvalidateRect(hwnd, null(), 0);
            return 0;
        }
        WM_TIMER if w == READ_RESULT => {
            if let Some(read) = panel.pending.take() {
                let result = match read.result.try_recv() {
                    Ok(data) => data,
                    Err(mpsc::TryRecvError::Empty) => {
                        panel.pending = Some(read);
                        return 0;
                    }
                    Err(_) => Err(io::Error::other("history worker disconnected")),
                };
                KillTimer(hwnd, READ_RESULT);
                complete_copy(hwnd, panel, app, read.id, read.image, read.sequence, result);
            }
            return 0;
        }
        WM_TIMER if w == HIDE_COPIED => {
            KillTimer(hwnd, HIDE_COPIED);
            ShowWindow(hwnd, SW_HIDE);
            return 0;
        }
        WM_PAINT => {
            let mut paint: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut paint);
            if let Ok(app) = app.try_borrow() {
                panel.dpi.buffered(dc, WIDTH, panel.height(), |buffer| {
                    paint_panel(buffer, panel, &app)
                });
            }
            EndPaint(hwnd, &paint);
            return 0;
        }
        WM_PRINTCLIENT => {
            if let Ok(app) = app.try_borrow() {
                panel
                    .dpi
                    .buffered(w as HDC, WIDTH, panel.height(), |buffer| {
                        paint_panel(buffer, panel, &app)
                    });
            }
            return 0;
        }
        WM_DPICHANGED => {
            if let Some(frame) = (l as *const RECT).as_ref() {
                let dpi = Dpi::new((w & 0xffff) as u32);
                let mut monitor = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..zeroed()
                };
                GetMonitorInfoW(
                    MonitorFromRect(frame, MONITOR_DEFAULTTONEAREST),
                    &mut monitor,
                );
                panel.fit(dpi, monitor.rcWork);
                let (width, height) = (dpi.pixels(WIDTH), dpi.pixels(panel.height()));
                let work = monitor.rcWork;
                let x = frame.left.min(work.right - width - 8).max(work.left + 8);
                let y = frame.top.min(work.bottom - height - 8).max(work.top + 8);
                position_search(hwnd, dpi);
                panel_shape(hwnd, width, height, dpi);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    x,
                    y,
                    width,
                    height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                InvalidateRect(hwnd, null(), 0);
            }
            return 0;
        }
        WM_SHOWWINDOW if w == 0 => {
            KillTimer(hwnd, READ_RESULT);
            KillTimer(hwnd, HIDE_COPIED);
            panel.pending = None;
            panel.copied = None;
            panel.fonts.take();
            if panel.tracking {
                let mut tracking = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_CANCEL,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut tracking);
                panel.tracking = false;
            }
            return 0;
        }
        WM_MOUSELEAVE => {
            panel.tracking = false;
            hover_panel(hwnd, panel, 0);
            return 0;
        }
        WM_ACTIVATE
            if w & 0xffff == WA_INACTIVE as usize
                && panel.copied.is_none()
                && IsWindowVisible(hwnd) != 0 =>
        {
            ShowWindow(hwnd, SW_HIDE);
            return 0;
        }
        WM_MOUSEMOVE | WM_LBUTTONUP | WM_RBUTTONUP => {
            let action = if let Ok(app) = app.try_borrow() {
                body_action(panel, x, y, panel.matches.len(), app.net.is_some())
            } else {
                return 0;
            };
            if msg == WM_MOUSEMOVE {
                if !panel.tracking {
                    let mut tracking = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    panel.tracking = TrackMouseEvent(&mut tracking) != 0;
                }
                hover_panel(hwnd, panel, action);
            } else if msg == WM_LBUTTONUP {
                match action {
                    PREVIOUS | NEXT => {
                        let first = if action == NEXT {
                            panel.first + panel.rows
                        } else {
                            panel.first.saturating_sub(panel.rows)
                        };
                        panel.page(first);
                        InvalidateRect(hwnd, null(), 0);
                    }
                    0 => {}
                    _ => panel_action(hwnd, panel, app, action),
                }
            } else if (RECALL..RESEND).contains(&action) {
                let id = panel.matches[(action - RECALL) as usize];
                let Some(entry) = app
                    .borrow()
                    .history
                    .iter()
                    .find(|entry| entry.id == id)
                    .cloned()
                else {
                    return 0;
                };
                let menu = CreatePopupMenu();
                menu_label(menu, RECALL, 0, "复制到本机");
                menu_label(
                    menu,
                    RESEND,
                    if app.borrow().net.is_some() {
                        0
                    } else {
                        MF_GRAYED
                    },
                    "发送到另一台",
                );
                match open_menu(hwnd, menu) {
                    RECALL => recall(hwnd, panel, app, entry),
                    RESEND => {
                        ShowWindow(hwnd, SW_HIDE);
                        on_menu(owner, app, RESEND, &[entry]);
                    }
                    _ => {}
                }
            }
            return 0;
        }
        WM_KEYDOWN => {
            let total = panel.matches.len();
            match w as u16 {
                0x1b => {
                    let target = panel.return_to;
                    if GetForegroundWindow() == hwnd
                        && IsWindowVisible(target) != 0
                        && IsIconic(target) == 0
                    {
                        SetForegroundWindow(target);
                    }
                    ShowWindow(hwnd, SW_HIDE);
                }
                0x0d => {
                    if let Some(i) = panel.selected.or(Some(panel.first)).filter(|i| *i < total) {
                        panel_action(hwnd, panel, app, RECALL + i as u32);
                    }
                }
                0x26 | 0x28 if total > 0 => {
                    let index = panel.selected.map_or(panel.first.min(total - 1), |index| {
                        if w == 0x26 {
                            index.saturating_sub(1)
                        } else {
                            (index + 1).min(total - 1)
                        }
                    });
                    let first = index / panel.rows * panel.rows;
                    if panel.first != first {
                        panel.page(first);
                    }
                    panel.selected = Some(index);
                    InvalidateRect(hwnd, null(), 0);
                }
                _ => {}
            }
            return 0;
        }
        WM_MOUSEWHEEL => {
            let total = panel.matches.len();
            let delta = (w >> 16) as i16;
            let first = if delta > 0 {
                panel.first.saturating_sub(panel.rows)
            } else if delta < 0 && panel.first + panel.rows < total {
                panel.first + panel.rows
            } else {
                panel.first
            };
            panel.page(first);
            InvalidateRect(hwnd, null(), 0);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, w, l)
}
