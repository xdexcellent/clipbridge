use super::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::{
    Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED},
    Input::KeyboardAndMouse::SetFocus,
};

const WIDTH: i32 = 416;
const HEIGHT: i32 = 526;
const ROW_TOP: i32 = 220;
const ROW_HEIGHT: i32 = 50;
const ROWS: usize = 5;
const PREVIOUS: u32 = 11;
const NEXT: u32 = 12;
const DISMISS: u32 = 13;

const fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    r | (g << 8) | (b << 16)
}

pub(super) const PAPER: COLORREF = rgb(246, 249, 250);
pub(super) const INK: COLORREF = rgb(19, 41, 55);
const WHITE: COLORREF = rgb(255, 255, 255);
const MUTED: COLORREF = rgb(75, 101, 112);
const EDGE: COLORREF = rgb(221, 230, 235);
const MINT: COLORREF = rgb(222, 247, 240);
const TEAL: COLORREF = rgb(6, 111, 99);
const GOLD: COLORREF = rgb(146, 93, 32);

struct Panel {
    owner: HWND,
    first: usize,
    hovered: u32,
    selected: Option<usize>,
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

unsafe fn fill(dc: HDC, area: RECT, color: COLORREF) {
    SetDCBrushColor(dc, color);
    FillRect(dc, &area, GetStockObject(DC_BRUSH));
}

unsafe fn card(dc: HDC, area: RECT, color: COLORREF, border: COLORREF, radius: i32) {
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

struct Fonts {
    title: HFONT,
    normal: HFONT,
    small: HFONT,
    strong: HFONT,
}

impl Fonts {
    unsafe fn new() -> Self {
        unsafe fn make(height: i32, weight: i32) -> HFONT {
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
                wide("Segoe UI").as_ptr(),
            )
        }
        Self {
            title: make(26, 650),
            normal: make(15, 400),
            small: make(13, 400),
            strong: make(15, 620),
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

unsafe fn text(dc: HDC, font: HFONT, value: &str, mut area: RECT, color: COLORREF, align: u32) {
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

unsafe fn brand(dc: HDC, x: i32, y: i32, size: i32) {
    DrawIconEx(
        dc,
        x,
        y,
        app_icon(size, false),
        size,
        size,
        0,
        null_mut(),
        DI_NORMAL,
    );
}

unsafe fn button(dc: HDC, fonts: &Fonts, area: RECT, label: &str, active: bool, accent: bool) {
    let (background, border, ink) = if accent {
        let color = if active { rgb(8, 94, 83) } else { TEAL };
        (color, color, WHITE)
    } else if active {
        (MINT, rgb(136, 205, 187), TEAL)
    } else {
        (WHITE, EDGE, INK)
    };
    card(dc, area, background, border, 13);
    text(dc, fonts.strong, label, area, ink, DT_CENTER);
}

pub(super) unsafe fn paint_settings(hwnd: HWND, dc: HDC) {
    let fonts = Fonts::new();
    let mut bounds: RECT = zeroed();
    GetClientRect(hwnd, &mut bounds);
    fill(dc, bounds, PAPER);
    fill(dc, rect(0, 0, bounds.right, 101), WHITE);
    fill(dc, rect(0, 100, bounds.right, 101), EDGE);
    brand(dc, 24, 23, 50);
    text(
        dc,
        fonts.title,
        "ClipBridge",
        rect(88, 22, bounds.right - 24, 54),
        INK,
        DT_LEFT,
    );
    text(
        dc,
        fonts.normal,
        "连接两台电脑",
        rect(89, 55, bounds.right - 24, 78),
        MUTED,
        DT_LEFT,
    );
    card(dc, rect(21, 119, bounds.right - 21, 353), WHITE, EDGE, 16);
    fill(dc, rect(0, 398, bounds.right, 399), EDGE);
}

pub(super) unsafe fn draw_settings_button(item: &DRAWITEMSTRUCT) {
    let fonts = Fonts::new();
    let save = item.CtlID == SETTINGS_SAVE as u32;
    let label = if save { "保存连接" } else { "取消" };
    button(
        item.hDC,
        &fonts,
        item.rcItem,
        label,
        item.itemState & ODS_SELECTED != 0,
        save,
    );
    if item.itemState & ODS_FOCUS != 0 {
        let area = rect(
            item.rcItem.left + 3,
            item.rcItem.top + 3,
            item.rcItem.right - 3,
            item.rcItem.bottom - 3,
        );
        DrawFocusRect(item.hDC, &area);
    }
}

pub(super) unsafe fn background(hwnd: HWND, dc: HDC, control: HWND) -> LRESULT {
    let id = GetDlgCtrlID(control);
    let mut area: RECT = zeroed();
    GetWindowRect(control, &mut area);
    let mut origin = POINT {
        x: area.left,
        y: area.top,
    };
    ScreenToClient(hwnd, &mut origin);
    SetTextColor(dc, if id == 0 { MUTED } else { INK });
    SetBkMode(dc, TRANSPARENT as i32);
    SetDCBrushColor(
        dc,
        if (119..353).contains(&origin.y) {
            WHITE
        } else {
            PAPER
        },
    );
    GetStockObject(DC_BRUSH) as LRESULT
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
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name.as_ptr(),
            wide("ClipBridge 历史").as_ptr(),
            WS_POPUP | WS_BORDER,
            0,
            0,
            WIDTH + 2,
            HEIGHT + 2,
            owner,
            null_mut(),
            instance,
            null(),
        );
        if !window.is_null() {
            let panel = Box::new(Panel {
                owner,
                first: 0,
                hovered: 0,
                selected: None,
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
    let panel = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Panel).as_mut();
    if let Some(panel) = panel {
        panel.first = 0;
        panel.hovered = 0;
        panel.selected = None;
    }
    let mut size: RECT = zeroed();
    GetWindowRect(hwnd, &mut size);
    let width = size.right - size.left;
    let height = size.bottom - size.top;
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..zeroed()
    };
    GetMonitorInfoW(
        MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST),
        &mut monitor,
    );
    let work = monitor.rcWork;
    let x = (anchor.x - width + 20)
        .max(work.left + 8)
        .min((work.right - width - 8).max(work.left + 8));
    let bottom = (anchor.y - 14).min(work.bottom - 8);
    let y = if bottom - height < work.top + 8 {
        (anchor.y + 14)
            .min(work.bottom - height - 8)
            .max(work.top + 8)
    } else {
        bottom - height
    };
    SetWindowPos(hwnd, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW);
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
    if (478..509).contains(&y) {
        return match x {
            286..=336 if panel.first > 0 => PREVIOUS,
            345..=395 if panel.first + ROWS < total => NEXT,
            _ => 0,
        };
    }
    if (20..396).contains(&x) && (ROW_TOP..ROW_TOP + ROW_HEIGHT * ROWS as i32).contains(&y) {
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
    let fonts = Fonts::new();
    fill(dc, rect(0, 0, WIDTH, HEIGHT), PAPER);
    fill(dc, rect(0, 0, WIDTH, 76), WHITE);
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
        "跨设备剪贴板",
        rect(73, 48, 340, 66),
        MUTED,
        DT_LEFT,
    );
    if panel.hovered == DISMISS {
        card(dc, rect(366, 21, 398, 53), MINT, MINT, 12);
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
        &fonts,
        rect(20, 134, 137, 169),
        "发送文件",
        panel.hovered == MENU_SEND,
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
        &fonts,
        rect(148, 134, 264, 169),
        if app.config.paused {
            "恢复同步"
        } else {
            "暂停同步"
        },
        panel.hovered == MENU_PAUSE,
        false,
    );
    button(
        dc,
        &fonts,
        rect(276, 134, 396, 169),
        "连接设置",
        panel.hovered == MENU_SETTINGS,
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
        card(dc, rect(20, 220, 396, 400), WHITE, EDGE, 14);
        text(
            dc,
            fonts.strong,
            "暂无剪贴板历史",
            rect(33, 288, 383, 314),
            INK,
            DT_CENTER,
        );
        text(
            dc,
            fonts.small,
            "复制文字或图片后，记录会出现在这里。",
            rect(33, 319, 383, 341),
            MUTED,
            DT_CENTER,
        );
    }
    for (offset, entry) in app.history.iter().skip(panel.first).take(ROWS).enumerate() {
        let y = ROW_TOP + offset as i32 * ROW_HEIGHT;
        let index = panel.first + offset;
        let focus = panel.hovered == RECALL + index as u32 || panel.selected == Some(index);
        let (surface, border) = if focus {
            (MINT, rgb(128, 195, 180))
        } else {
            (WHITE, EDGE)
        };
        card(dc, rect(20, y, 396, y + 43), surface, border, 13);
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
            if entry.remote {
                "来自另一台设备"
            } else {
                "来自本机"
            },
            rect(75, y + 23, 383, y + 40),
            MUTED,
            DT_LEFT,
        );
    }
    fill(dc, rect(20, 473, 396, 474), EDGE);
    text(
        dc,
        fonts.small,
        "点击复制 · 右键发送",
        rect(20, 478, 270, 509),
        MUTED,
        DT_LEFT,
    );
    if panel.first > 0 {
        button(
            dc,
            &fonts,
            rect(286, 478, 337, 509),
            "上页",
            panel.hovered == PREVIOUS,
            false,
        );
    }
    if panel.first + ROWS < app.history.len() {
        button(
            dc,
            &fonts,
            rect(345, 478, 396, 509),
            "下页",
            panel.hovered == NEXT,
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
    let x = l as i16 as i32;
    let y = (l >> 16) as i16 as i32;
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut paint: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut paint);
            if let Ok(app) = app.try_borrow() {
                let buffer = CreateCompatibleDC(dc);
                let bitmap = CreateCompatibleBitmap(dc, WIDTH, HEIGHT);
                if !buffer.is_null() && !bitmap.is_null() {
                    let former = SelectObject(buffer, bitmap);
                    paint_panel(buffer, panel, &app);
                    BitBlt(dc, 0, 0, WIDTH, HEIGHT, buffer, 0, 0, SRCCOPY);
                    SelectObject(buffer, former);
                } else {
                    paint_panel(dc, panel, &app);
                }
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                if !buffer.is_null() {
                    DeleteDC(buffer);
                }
            }
            EndPaint(hwnd, &paint);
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
                if action != panel.hovered {
                    panel.hovered = action;
                    InvalidateRect(hwnd, null(), 0);
                }
            } else if msg == WM_LBUTTONUP {
                match action {
                    PREVIOUS | NEXT => {
                        panel.first = if action == NEXT {
                            panel.first + ROWS
                        } else {
                            panel.first.saturating_sub(ROWS)
                        };
                        panel.selected = None;
                        panel.hovered = 0;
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
                    panel.first = index / ROWS * ROWS;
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
            if delta > 0 {
                panel.first = panel.first.saturating_sub(ROWS);
            }
            if delta < 0 && panel.first + ROWS < total {
                panel.first += ROWS;
            }
            panel.selected = None;
            panel.hovered = 0;
            InvalidateRect(hwnd, null(), 0);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, w, l)
}
