use super::*;
use std::cell::OnceCell;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::{
    Controls::WM_MOUSELEAVE,
    HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
    Input::KeyboardAndMouse::{SetFocus, TrackMouseEvent, TME_CANCEL, TME_LEAVE, TRACKMOUSEEVENT},
};

const WIDTH: i32 = 416;
const HEIGHT: i32 = 526;
const ROW_TOP: i32 = 220;
const ROW_HEIGHT: i32 = 50;
const ROWS: usize = 5;
const PREVIOUS: u32 = 11;
const NEXT: u32 = 12;
const DISMISS: u32 = 13;
const ANIMATE_PANEL: usize = 1;
const ACTIONS: [u32; 6] = [
    DISMISS,
    MENU_SEND,
    MENU_PAUSE,
    MENU_SETTINGS,
    PREVIOUS,
    NEXT,
];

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
const GOLD: COLORREF = rgb(146, 93, 32);

struct Panel {
    owner: HWND,
    first: usize,
    rows: usize,
    hovered: u32,
    selected: Option<usize>,
    dpi: Dpi,
    motion: bool,
    tracking: bool,
    shown: Option<Instant>,
    last_frame: Option<Instant>,
    hover: [f32; ACTIONS.len() + ROWS],
    fonts: OnceCell<Fonts>,
}

impl Panel {
    fn offset(&self) -> i32 {
        (ROWS - self.rows) as i32 * ROW_HEIGHT
    }

    fn height(&self) -> i32 {
        HEIGHT - self.offset()
    }

    fn hover_slot(&self, action: u32) -> Option<usize> {
        ACTIONS.iter().position(|id| *id == action).or_else(|| {
            let row = action.checked_sub(RECALL + self.first as u32)? as usize;
            (row < self.rows).then_some(ACTIONS.len() + row)
        })
    }

    fn highlight(&self, action: u32) -> f32 {
        self.hover_slot(action).map_or(0.0, |slot| self.hover[slot])
    }

    fn fit(&mut self, dpi: Dpi, work: RECT) {
        self.dpi = dpi;
        let available = dpi.logical(work.bottom - work.top) - 16;
        let hidden = (HEIGHT - available).max(0);
        self.rows =
            (ROWS as i32 - (hidden + ROW_HEIGHT - 1) / ROW_HEIGHT).clamp(1, ROWS as i32) as usize;
    }

    fn page(&mut self, first: usize) {
        self.first = first;
        self.selected = None;
        self.hovered = 0;
        self.hover.fill(0.0);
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
            title: font(26, 650, "Segoe UI"),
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

unsafe fn button(dc: HDC, fonts: &Fonts, area: RECT, label: &str, hover: f32, accent: bool) {
    let (background, border, ink) = if accent {
        let color = mix(TEAL, rgb(8, 94, 83), hover);
        (color, color, WHITE)
    } else {
        (
            mix(WHITE, MINT, hover),
            mix(EDGE, rgb(136, 205, 187), hover),
            mix(INK, TEAL, hover),
        )
    };
    card(dc, area, background, border, 13);
    text(dc, fonts.strong, label, area, ink, DT_CENTER);
}

unsafe fn panel_shape(hwnd: HWND, width: i32, height: i32, dpi: Dpi) {
    let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, dpi.pixels(24), dpi.pixels(24));
    if !region.is_null() && SetWindowRgn(hwnd, region, 0) == 0 {
        DeleteObject(region);
    }
}

unsafe fn client_animations() -> bool {
    let mut enabled: BOOL = 1;
    SystemParametersInfoW(
        SPI_GETCLIENTAREAANIMATION,
        0,
        (&mut enabled as *mut BOOL).cast(),
        0,
    );
    enabled != 0
}

unsafe fn start_animation(hwnd: HWND, panel: &mut Panel) {
    if panel.last_frame.is_none() {
        panel.last_frame = Some(Instant::now());
    }
    if SetTimer(hwnd, ANIMATE_PANEL, 15, None) == 0 {
        panel.shown = None;
        panel.last_frame = None;
        panel.hover.fill(0.0);
        if let Some(slot) = panel.hover_slot(panel.hovered) {
            panel.hover[slot] = 1.0;
        }
        SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn hover_panel(hwnd: HWND, panel: &mut Panel, action: u32) {
    if panel.hovered == action {
        return;
    }
    panel.hovered = action;
    if panel.motion {
        start_animation(hwnd, panel);
    } else {
        panel.hover.fill(0.0);
        if let Some(slot) = panel.hover_slot(action) {
            panel.hover[slot] = 1.0;
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn tick_panel(hwnd: HWND, panel: &mut Panel) {
    let now = Instant::now();
    let dt = panel
        .last_frame
        .replace(now)
        .map_or(0.016, |last| (now - last).as_secs_f32());
    if let Some(shown) = panel.shown {
        let elapsed = ((now - shown).as_secs_f32() / 0.18).min(1.0);
        SetLayeredWindowAttributes(
            hwnd,
            0,
            (ease_out(elapsed) * 255.0).round() as u8,
            LWA_ALPHA,
        );
        if elapsed == 1.0 {
            panel.shown = None;
        }
    }
    let target = panel.hover_slot(panel.hovered);
    let factor = 1.0 - (-dt * 24.0).exp();
    let mut changed = false;
    for (slot, amount) in panel.hover.iter_mut().enumerate() {
        changed |= approach(amount, if target == Some(slot) { 1.0 } else { 0.0 }, factor);
    }
    if changed {
        InvalidateRect(hwnd, null(), 0);
    }
    if !changed && panel.shown.is_none() {
        KillTimer(hwnd, ANIMATE_PANEL);
        panel.last_frame = None;
    }
}

pub(super) unsafe fn show_panel(owner: HWND, existing: HWND) -> HWND {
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
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
            class_name.as_ptr(),
            wide("ClipBridge 历史").as_ptr(),
            WS_POPUP,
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
                hovered: 0,
                selected: None,
                dpi: Dpi::default(),
                motion: true,
                tracking: false,
                shown: None,
                last_frame: None,
                hover: [0.0; ACTIONS.len() + ROWS],
                fonts: OnceCell::new(),
            });
            SetWindowLongPtrW(window, GWLP_USERDATA, Box::into_raw(panel) as isize);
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
    let (width, height, motion) = {
        let panel = &mut *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Panel);
        panel.page(0);
        panel.last_frame = None;
        panel.fit(dpi, work);
        panel.motion = client_animations();
        (dpi.pixels(WIDTH), dpi.pixels(panel.height()), panel.motion)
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
    SetLayeredWindowAttributes(hwnd, 0, if motion { 0 } else { 255 }, LWA_ALPHA);
    panel_shape(hwnd, width, height, dpi);
    SetWindowPos(hwnd, HWND_TOPMOST, x, y, width, height, SWP_SHOWWINDOW);
    InvalidateRect(hwnd, null(), 0);
    if motion {
        let panel = &mut *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Panel);
        panel.shown = Some(Instant::now());
        start_animation(hwnd, panel);
    }
    SetForegroundWindow(hwnd);
    SetFocus(hwnd);
    hwnd
}

fn body_action(panel: &Panel, x: i32, y: i32, total: usize, can_send: bool) -> u32 {
    if (366..398).contains(&x) && (21..53).contains(&y) {
        return DISMISS;
    }
    if (134..169).contains(&y) {
        return match x {
            20..=136 if can_send => MENU_SEND,
            148..=263 => MENU_PAUSE,
            276..=395 => MENU_SETTINGS,
            _ => 0,
        };
    }
    if (478 - panel.offset()..509 - panel.offset()).contains(&y) {
        return match x {
            286..=336 if panel.first > 0 => PREVIOUS,
            345..=395 if panel.first + panel.rows < total => NEXT,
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
    let footer = panel.offset();
    fill(dc, rect(0, 0, WIDTH, height), EDGE);
    fill(dc, rect(1, 1, WIDTH - 1, height - 1), PAPER);
    for y in (1..75).step_by(2) {
        fill(
            dc,
            rect(1, y, WIDTH - 1, (y + 2).min(75)),
            mix(WHITE, rgb(225, 247, 242), (y - 1) as f32 / 74.0),
        );
    }
    fill(dc, rect(0, 75, WIDTH, 76), EDGE);
    brand(dc, 17, 13, 47);
    text(
        dc,
        fonts.title,
        "ClipBridge",
        rect(72, 14, 350, 48),
        INK,
        DT_LEFT,
    );
    text(
        dc,
        fonts.small,
        if app.config.peer_name.is_empty() {
            "跨设备剪贴板"
        } else {
            &app.config.peer_name
        },
        rect(73, 48, 340, 66),
        MUTED,
        DT_LEFT,
    );
    let close_hover = panel.highlight(DISMISS);
    if close_hover > 0.0 {
        let surface = mix(rgb(236, 249, 246), MINT, close_hover);
        card(dc, rect(366, 21, 398, 53), surface, surface, 12);
    }
    text(
        dc,
        fonts.title,
        "×",
        rect(366, 21, 398, 53),
        MUTED,
        DT_CENTER,
    );

    card(dc, rect(20, 89, 396, 122), MINT, MINT, 12);
    let status = if app.errors.try_recv().is_ok() {
        "历史写盘失败"
    } else {
        app.status.as_str()
    };
    let color = if status.starts_with("已") {
        TEAL
    } else {
        GOLD
    };
    card(dc, rect(33, 103, 41, 111), color, color, 8);
    text(
        dc,
        fonts.normal,
        status,
        rect(51, 89, 384, 122),
        INK,
        DT_LEFT,
    );

    button(
        dc,
        fonts,
        rect(20, 134, 137, 169),
        "发送文件",
        panel.highlight(MENU_SEND),
        app.net.is_some(),
    );
    if app.net.is_none() {
        card(dc, rect(20, 134, 137, 169), PAPER, EDGE, 13);
        text(
            dc,
            fonts.strong,
            "发送文件",
            rect(20, 134, 137, 169),
            MUTED,
            DT_CENTER,
        );
    }
    button(
        dc,
        fonts,
        rect(148, 134, 264, 169),
        if app.config.paused {
            "恢复同步"
        } else {
            "暂停同步"
        },
        panel.highlight(MENU_PAUSE),
        false,
    );
    button(
        dc,
        fonts,
        rect(276, 134, 396, 169),
        "连接设置",
        panel.highlight(MENU_SETTINGS),
        false,
    );

    text(
        dc,
        fonts.strong,
        "剪贴板历史",
        rect(20, 187, 204, 212),
        INK,
        DT_LEFT,
    );
    text(
        dc,
        fonts.small,
        &format!("{} 条", app.history.len()),
        rect(276, 187, 396, 212),
        MUTED,
        DT_RIGHT,
    );
    if app.history.is_empty() {
        let bottom = 400.min(height - 57);
        card(dc, rect(20, 220, 396, bottom), WHITE, EDGE, 14);
        let center = (220 + bottom) / 2;
        text(
            dc,
            fonts.strong,
            "暂无剪贴板历史",
            rect(33, center - 21, 383, center + 5),
            INK,
            DT_CENTER,
        );
        text(
            dc,
            fonts.small,
            "复制文字或图片后，记录会出现在这里。",
            rect(33, center + 7, 383, center + 29),
            MUTED,
            DT_CENTER,
        );
    }
    for (offset, entry) in app
        .history
        .iter()
        .skip(panel.first)
        .take(panel.rows)
        .enumerate()
    {
        let y = ROW_TOP + offset as i32 * ROW_HEIGHT;
        let index = panel.first + offset;
        let selected = panel.selected == Some(index);
        let hover = panel.highlight(RECALL + index as u32);
        let amount = if selected { hover.max(0.8) } else { hover };
        let surface = mix(WHITE, MINT, amount);
        let border = mix(EDGE, rgb(128, 195, 180), amount);
        card(dc, rect(20, y, 396, y + 43), surface, border, 13);
        if amount > 0.0 {
            let accent = mix(surface, TEAL, amount);
            card(dc, rect(22, y + 12, 25, y + 31), accent, accent, 3);
        }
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
            rect(75, y + 3, 383, y + 23),
            INK,
            DT_LEFT,
        );
        text(
            dc,
            fonts.small,
            entry.source_label(&app.config.peer_name),
            rect(75, y + 23, 383, y + 40),
            MUTED,
            DT_LEFT,
        );
    }
    fill(dc, rect(20, 473 - footer, 396, 474 - footer), EDGE);
    text(
        dc,
        fonts.small,
        "点击复制 · 右键发送",
        rect(20, 478 - footer, 270, 509 - footer),
        MUTED,
        DT_LEFT,
    );
    if panel.first > 0 {
        button(
            dc,
            fonts,
            rect(286, 478 - footer, 337, 509 - footer),
            "上页",
            panel.highlight(PREVIOUS),
            false,
        );
    }
    if panel.first + panel.rows < app.history.len() {
        button(
            dc,
            fonts,
            rect(345, 478 - footer, 396, 509 - footer),
            "下页",
            panel.highlight(NEXT),
            false,
        );
    }
}

unsafe fn panel_action(hwnd: HWND, owner: HWND, app: &RefCell<App>, action: u32) {
    let history = app.borrow().history.clone();
    ShowWindow(hwnd, SW_HIDE);
    if action != DISMISS {
        on_menu(owner, app, action, &history);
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
        WM_TIMER if w == ANIMATE_PANEL => {
            tick_panel(hwnd, panel);
            return 0;
        }
        WM_SHOWWINDOW if w == 0 => {
            KillTimer(hwnd, ANIMATE_PANEL);
            panel.shown = None;
            panel.last_frame = None;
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
        WM_ACTIVATE if w & 0xffff == WA_INACTIVE as usize && IsWindowVisible(hwnd) != 0 => {
            ShowWindow(hwnd, SW_HIDE);
            return 0;
        }
        WM_MOUSEMOVE | WM_LBUTTONUP | WM_RBUTTONUP => {
            let action = if let Ok(app) = app.try_borrow() {
                body_action(panel, x, y, app.history.len(), app.net.is_some())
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
                    _ => panel_action(hwnd, owner, app, action),
                }
            } else if (RECALL..RESEND).contains(&action) {
                let (online, history) = {
                    let app = app.borrow();
                    (app.net.is_some(), app.history.clone())
                };
                let menu = CreatePopupMenu();
                menu_label(menu, action, 0, "复制到本机");
                menu_label(
                    menu,
                    RESEND + action - RECALL,
                    if online { 0 } else { MF_GRAYED },
                    "发送到另一台",
                );
                let selected = open_menu(owner, menu);
                if selected > 0 {
                    ShowWindow(hwnd, SW_HIDE);
                    on_menu(owner, app, selected, &history);
                }
            }
            return 0;
        }
        WM_KEYDOWN => {
            let total = app.borrow().history.len();
            match w as u16 {
                0x1b => {
                    ShowWindow(hwnd, SW_HIDE);
                }
                0x0d => {
                    if let Some(i) = panel.selected.filter(|i| *i < total) {
                        panel_action(hwnd, owner, app, RECALL + i as u32);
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
            let total = app.borrow().history.len();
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
