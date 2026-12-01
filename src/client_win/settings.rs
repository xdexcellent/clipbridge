use super::*;
use ui::{brand, card, fill, font, rect, rgb, text, INK, TEAL, WHITE};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    UI::{
        Controls::{
            DRAWITEMSTRUCT, EM_SETCUEBANNER, EM_SETLIMITTEXT, EM_SETSEL, ODS_FOCUS, ODS_SELECTED,
        },
        Input::KeyboardAndMouse::{GetFocus, SetFocus},
    },
};

pub(super) const WIDTH: i32 = 640;
pub(super) const HEIGHT: i32 = 482;
pub(super) const ADDRESS: i32 = 2001;
pub(super) const PAIR: i32 = 2002;
pub(super) const DEVICE_A: usize = 2003;
pub(super) const DEVICE_B: usize = 2004;
pub(super) const STARTUP: usize = 2005;
pub(super) const CLOSE: usize = 2006;

const NAVY: COLORREF = rgb(15, 39, 52);
const NAVY_CARD: COLORREF = rgb(21, 52, 65);
const RAIL_BORDER: COLORREF = rgb(45, 82, 94);
const RAIL_INK: COLORREF = rgb(242, 250, 249);
const RAIL_MUTED: COLORREF = rgb(175, 201, 203);
const MINT: COLORREF = rgb(113, 220, 194);
const FIELD: COLORREF = rgb(246, 249, 250);
const SELECTED: COLORREF = rgb(232, 248, 242);
const OUTLINE: COLORREF = rgb(217, 229, 232);
const MUTED: COLORREF = rgb(76, 99, 111);
const ERROR: COLORREF = rgb(154, 46, 48);

#[derive(Default)]
pub(super) struct Draft {
    pub(super) slot: usize,
    pub(super) startup: bool,
    pub(super) error: String,
    input_font: HFONT,
}

impl Drop for Draft {
    fn drop(&mut self) {
        if !self.input_font.is_null() {
            unsafe {
                DeleteObject(self.input_font);
            }
        }
    }
}

const ADDRESS_BOX: RECT = RECT {
    left: 220,
    top: 108,
    right: 606,
    bottom: 150,
};
const PAIR_BOX: RECT = RECT {
    left: 220,
    top: 184,
    right: 606,
    bottom: 226,
};

pub(super) unsafe fn shape(hwnd: HWND) {
    let edge = CreateRoundRectRgn(0, 0, WIDTH + 1, HEIGHT + 1, 26, 26);
    if !edge.is_null() && SetWindowRgn(hwnd, edge, 0) == 0 {
        DeleteObject(edge);
    }
}

pub(super) unsafe fn show(hwnd: HWND, app: &RefCell<App>) {
    if IsWindowVisible(hwnd) != 0 {
        SetForegroundWindow(hwnd);
        return;
    }
    let config = app.borrow().config.clone();
    let reference_font = {
        let mut app = app.borrow_mut();
        app.settings.slot = config.slot.min(1);
        app.settings.startup = startup_enabled();
        app.settings.error.clear();
        if app.settings.input_font.is_null() {
            app.settings.input_font = font(16, 400, "Microsoft YaHei UI");
        }
        app.settings.input_font
    };
    if GetDlgItem(hwnd, ADDRESS).is_null() {
        create_edit(
            hwnd,
            ADDRESS,
            ADDRESS_BOX,
            "例如 203.0.113.10:8788",
            0,
            reference_font,
        );
        create_edit(
            hwnd,
            PAIR,
            PAIR_BOX,
            "粘贴配对码",
            ES_PASSWORD as u32,
            reference_font,
        );
        create_button(hwnd, DEVICE_A, "设备 A", rect(220, 292, 407, 337));
        create_button(hwnd, DEVICE_B, "设备 B", rect(419, 292, 606, 337));
        create_button(
            hwnd,
            STARTUP,
            "登录 Windows 后自动启动",
            rect(220, 351, 606, 391),
        );
        create_button(hwnd, SETTINGS_CANCEL, "取消", rect(388, 429, 486, 465));
        create_button(hwnd, SETTINGS_SAVE, "保存连接", rect(496, 429, 606, 465));
        create_button(hwnd, CLOSE, "关闭", rect(569, 24, 606, 61));
    }
    SetDlgItemTextW(hwnd, ADDRESS, wide(&config.address).as_ptr());
    SetDlgItemTextW(hwnd, PAIR, wide(&config.code).as_ptr());
    let mut cursor: POINT = zeroed();
    GetCursorPos(&mut cursor);
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..zeroed()
    };
    if GetMonitorInfoW(
        MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST),
        &mut monitor,
    ) != 0
    {
        let work = monitor.rcWork;
        let x = (work.left + work.right - WIDTH) / 2;
        let y = (work.top + work.bottom - HEIGHT) / 2;
        SetWindowPos(
            hwnd,
            null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    InvalidateRect(hwnd, null(), 0);
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    SetFocus(GetDlgItem(hwnd, ADDRESS));
    SendDlgItemMessageW(hwnd, ADDRESS, EM_SETSEL, 0, -1);
}

unsafe fn create_edit(hwnd: HWND, id: i32, area: RECT, cue: &str, flags: u32, input_font: HFONT) {
    let edit = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        wide("").as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32 | flags,
        area.left + 13,
        area.top + 11,
        area.right - area.left - 26,
        22,
        hwnd,
        id as usize as _,
        GetModuleHandleW(null()),
        null(),
    );
    SendMessageW(edit, WM_SETFONT, input_font as usize, 0);
    SendMessageW(edit, EM_SETLIMITTEXT, 1024, 0);
    SendMessageW(edit, EM_SETCUEBANNER, 0, wide(cue).as_ptr() as isize);
}

unsafe fn create_button(hwnd: HWND, id: usize, label: &str, area: RECT) {
    CreateWindowExW(
        0,
        wide("BUTTON").as_ptr(),
        wide(label).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
        area.left,
        area.top,
        area.right - area.left,
        area.bottom - area.top,
        hwnd,
        id as _,
        GetModuleHandleW(null()),
        null(),
    );
}

pub(super) unsafe fn edit_background(dc: HDC) -> LRESULT {
    SetTextColor(dc, INK);
    SetBkColor(dc, FIELD);
    SetDCBrushColor(dc, FIELD);
    GetStockObject(DC_BRUSH) as LRESULT
}

pub(super) unsafe fn keyboard(hwnd: HWND, message: &MSG) -> bool {
    if IsWindowVisible(hwnd) == 0 || (message.hwnd != hwnd && IsChild(hwnd, message.hwnd) == 0) {
        return false;
    }
    if message.message == WM_KEYDOWN {
        if message.wParam == 0x1b {
            ShowWindow(hwnd, SW_HIDE);
            return true;
        }
        let id = GetDlgCtrlID(message.hwnd);
        if message.wParam == 0x0d {
            let command = if id == ADDRESS || id == PAIR || message.hwnd == hwnd {
                SETTINGS_SAVE
            } else {
                id as usize
            };
            SendMessageW(hwnd, WM_COMMAND, command, message.hwnd as isize);
            return true;
        }
    }
    IsDialogMessageW(hwnd, message) != 0
}

pub(super) unsafe fn change(hwnd: HWND, app: &RefCell<App>, id: usize) {
    let mut draft = app.borrow_mut();
    match id {
        DEVICE_A => draft.settings.slot = 0,
        DEVICE_B => draft.settings.slot = 1,
        STARTUP => draft.settings.startup = !draft.settings.startup,
        _ => return,
    }
    drop(draft);
    for control in [DEVICE_A, DEVICE_B, STARTUP] {
        InvalidateRect(GetDlgItem(hwnd, control as i32), null(), 0);
    }
}

pub(super) unsafe fn error(hwnd: HWND, app: &RefCell<App>, value: &str) {
    app.borrow_mut().settings.error = value.to_owned();
    InvalidateRect(hwnd, &rect(220, 389, 606, 411), 0);
}

struct Fonts {
    title: HFONT,
    brand: HFONT,
    label: HFONT,
    normal: HFONT,
    small: HFONT,
}

impl Fonts {
    unsafe fn new() -> Self {
        Self {
            title: font(31, 650, "Microsoft YaHei UI"),
            brand: font(19, 650, "Segoe UI"),
            label: font(15, 650, "Microsoft YaHei UI"),
            normal: font(15, 400, "Microsoft YaHei UI"),
            small: font(13, 400, "Microsoft YaHei UI"),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for font in [self.title, self.brand, self.label, self.normal, self.small] {
                DeleteObject(font);
            }
        }
    }
}

unsafe fn draw_device(dc: HDC, fonts: &Fonts, y: i32, letter: &str, color: COLORREF) {
    card(dc, rect(29, y, 159, y + 64), NAVY_CARD, RAIL_BORDER, 17);
    card(dc, rect(45, y + 18, 77, y + 40), NAVY_CARD, color, 5);
    fill(dc, rect(60, y + 40, 62, y + 45), color);
    fill(dc, rect(54, y + 45, 68, y + 47), color);
    text(
        dc,
        fonts.brand,
        letter,
        rect(95, y + 15, 145, y + 47),
        color,
        DT_LEFT,
    );
}

pub(super) unsafe fn paint(hwnd: HWND, dc: HDC, draft: &Draft) {
    let fonts = Fonts::new();
    fill(dc, rect(0, 0, WIDTH, HEIGHT), OUTLINE);
    fill(dc, rect(1, 1, 188, HEIGHT - 1), NAVY);
    fill(dc, rect(188, 1, WIDTH - 1, HEIGHT - 1), WHITE);
    brand(dc, 25, 29, 34);
    text(
        dc,
        fonts.brand,
        "ClipBridge",
        rect(66, 26, 180, 62),
        RAIL_INK,
        DT_LEFT,
    );
    draw_device(dc, &fonts, 131, "A", RAIL_INK);
    fill(dc, rect(93, 195, 95, 240), RAIL_BORDER);
    card(dc, rect(89, 211, 99, 221), MINT, MINT, 10);
    draw_device(dc, &fonts, 240, "B", MINT);
    fill(dc, rect(29, 351, 159, 352), RAIL_BORDER);
    for (i, line) in ["两台电脑填写同一个", "地址和配对码，分别", "选择 A 和 B。"]
        .iter()
        .enumerate()
    {
        let y = 371 + i as i32 * 24;
        text(
            dc,
            fonts.small,
            line,
            rect(30, y, 172, y + 22),
            RAIL_MUTED,
            DT_LEFT,
        );
    }
    text(
        dc,
        fonts.title,
        "连接设置",
        rect(220, 23, 550, 64),
        INK,
        DT_LEFT,
    );
    text(
        dc,
        fonts.label,
        "中转地址",
        rect(220, 79, 606, 102),
        INK,
        DT_LEFT,
    );
    text(
        dc,
        fonts.small,
        "例如 203.0.113.10:8788",
        rect(414, 79, 606, 102),
        MUTED,
        DT_RIGHT,
    );
    text(
        dc,
        fonts.label,
        "配对码",
        rect(220, 155, 606, 178),
        INK,
        DT_LEFT,
    );
    let focus = GetFocus();
    for (area, field) in [(ADDRESS_BOX, ADDRESS), (PAIR_BOX, PAIR)] {
        let edge = if focus == GetDlgItem(hwnd, field) {
            TEAL
        } else {
            OUTLINE
        };
        card(dc, area, FIELD, edge, 14);
    }
    text(
        dc,
        fonts.small,
        "公网 IP 直连使用 CB2. 开头的配对码",
        rect(220, 232, 606, 257),
        MUTED,
        DT_LEFT,
    );
    text(
        dc,
        fonts.label,
        "这台电脑",
        rect(220, 264, 606, 286),
        INK,
        DT_LEFT,
    );
    fill(dc, rect(220, 411, 606, 412), OUTLINE);
    if !draft.error.is_empty() {
        text(
            dc,
            fonts.small,
            &draft.error,
            rect(220, 389, 606, 411),
            ERROR,
            DT_LEFT,
        );
    }
}

pub(super) unsafe fn draw_item(item: &DRAWITEMSTRUCT, draft: &Draft) {
    let fonts = Fonts::new();
    let r = item.rcItem;
    let dc = item.hDC;
    let pressed = item.itemState & ODS_SELECTED != 0;
    let focused = item.itemState & ODS_FOCUS != 0;
    let id = item.CtlID as usize;
    fill(dc, r, WHITE);
    match id {
        DEVICE_A | DEVICE_B => {
            let a = id == DEVICE_A;
            let selected = draft.slot == usize::from(!a);
            let border = if selected || focused { TEAL } else { OUTLINE };
            card(dc, r, if selected { SELECTED } else { FIELD }, border, 14);
            let marker = if selected { TEAL } else { OUTLINE };
            card(dc, rect(13, 14, 30, 31), WHITE, marker, 17);
            if selected {
                card(dc, rect(17, 18, 26, 27), TEAL, TEAL, 9);
            }
            text(
                dc,
                fonts.label,
                if a { "设备 A" } else { "设备 B" },
                rect(39, 0, r.right - 10, r.bottom),
                INK,
                DT_LEFT,
            );
        }
        STARTUP => {
            card(
                dc,
                r,
                if pressed { SELECTED } else { FIELD },
                if focused { TEAL } else { FIELD },
                14,
            );
            text(
                dc,
                fonts.normal,
                "登录 Windows 后自动启动",
                rect(13, 0, r.right - 60, r.bottom),
                INK,
                DT_LEFT,
            );
            let color = if draft.startup {
                TEAL
            } else {
                rgb(151, 172, 182)
            };
            let x = r.right - 51;
            card(dc, rect(x, 10, x + 38, 30), color, color, 20);
            let dot = x + if draft.startup { 19 } else { 3 };
            card(dc, rect(dot, 13, dot + 14, 27), WHITE, WHITE, 14);
        }
        CLOSE => {
            let background = if focused || pressed { FIELD } else { WHITE };
            card(dc, r, background, background, 12);
            let pen = CreatePen(PS_SOLID, 2, MUTED);
            let previous = SelectObject(dc, pen);
            let x = (r.left + r.right) / 2;
            let y = (r.top + r.bottom) / 2;
            MoveToEx(dc, x - 5, y - 5, null_mut());
            LineTo(dc, x + 6, y + 6);
            MoveToEx(dc, x + 5, y - 5, null_mut());
            LineTo(dc, x - 6, y + 6);
            SelectObject(dc, previous);
            DeleteObject(pen);
        }
        _ => {
            let primary = id == SETTINGS_SAVE;
            let color = if primary {
                if pressed {
                    rgb(4, 89, 79)
                } else {
                    TEAL
                }
            } else if pressed {
                FIELD
            } else {
                WHITE
            };
            let border = if primary {
                color
            } else if focused {
                TEAL
            } else {
                OUTLINE
            };
            card(dc, r, color, border, 13);
            text(
                dc,
                fonts.label,
                if primary { "保存连接" } else { "取消" },
                r,
                if primary { WHITE } else { INK },
                DT_CENTER,
            );
            if primary && focused {
                let area = rect(4, 4, r.right - 4, r.bottom - 4);
                DrawFocusRect(dc, &area);
            }
        }
    }
}
