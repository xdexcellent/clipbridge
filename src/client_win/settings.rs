use super::*;
use std::cell::OnceCell;
use ui::{
    approach, brand, card, ease_out, fill, font, mix, rect, rgb, text, Dpi, INK, TEAL, WHITE,
};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    UI::{
        Controls::{
            DRAWITEMSTRUCT, EM_SETCUEBANNER, EM_SETLIMITTEXT, EM_SETREADONLY, EM_SETSEL,
            ODS_DISABLED, ODS_FOCUS, ODS_SELECTED,
        },
        Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus},
    },
};

pub(super) const WIDTH: i32 = 640;
pub(super) const HEIGHT: i32 = 482;
pub(super) const NAME: i32 = 2001;
pub(super) const PAIR: i32 = 2002;
pub(super) const PAIR_ACTION: usize = 2003;
pub(super) const RELAY: i32 = 2004;
pub(super) const STARTUP: usize = 2005;
pub(super) const CLOSE: usize = 2006;
pub(super) const CHANGE_RELAY: usize = 2007;
/// Frame timer driving every settings-window animation.
pub(super) const ANIMATE: usize = 3;

const RAIL_RIGHT: i32 = 188;
const RAIL_TOP: COLORREF = rgb(19, 49, 63);
const RAIL_BOTTOM: COLORREF = rgb(10, 29, 40);
const NAVY_CARD: COLORREF = rgb(21, 52, 65);
const NAVY_ACTIVE: COLORREF = rgb(22, 68, 76);
const RAIL_BORDER: COLORREF = rgb(45, 82, 94);
const RAIL_INK: COLORREF = rgb(242, 250, 249);
const RAIL_MUTED: COLORREF = rgb(175, 201, 203);
const MINT: COLORREF = rgb(113, 220, 194);
const FIELD: COLORREF = rgb(246, 249, 250);
const SELECTED: COLORREF = rgb(232, 248, 242);
const OUTLINE: COLORREF = rgb(217, 229, 232);
const HOVER_EDGE: COLORREF = rgb(150, 205, 190);
const HOVER_FIELD: COLORREF = rgb(239, 247, 246);
const HALO: COLORREF = rgb(206, 238, 229);
const MUTED: COLORREF = rgb(76, 99, 111);
const ERROR: COLORREF = rgb(154, 46, 48);

const CARD_A: i32 = 116;
const CARD_B: i32 = 256;
const LINE_TOP: i32 = CARD_A + 66;
const LINE_BOTTOM: i32 = CARD_B - 2;
const LINE_MID: i32 = (LINE_TOP + LINE_BOTTOM) / 2;
const LINE_X: i32 = 93;

const HOVERABLE: [usize; 6] = [
    PAIR_ACTION,
    CHANGE_RELAY,
    STARTUP,
    CLOSE,
    SETTINGS_SAVE,
    SETTINGS_CANCEL,
];

#[derive(Default)]
pub(super) struct Draft {
    pub(super) startup: bool,
    pub(super) error: String,
    pub(super) pairing: bool,
    pub(super) edit_relay: bool,
    pub(super) show_pin: bool,
    pub(super) job: Option<(u64, net::PairJob)>,
    pub(super) completed: Option<Config>,
    peer: String,
    relay: String,
    dpi: Dpi,
    input_font: HFONT,
    fonts: OnceCell<Fonts>,
    /// When the window was last shown; drives looping rail animations.
    shown: Option<Instant>,
    last: Option<Instant>,
    origin: (i32, i32),
    entrance: f32,
    toggle_anim: f32,
    focus: [f32; 3],
    hover: [f32; HOVERABLE.len()],
    shake: f32,
}

impl Draft {
    fn action_label(&self) -> &'static str {
        if self.show_pin {
            "重新生成"
        } else if self.pairing {
            "生成配对码"
        } else {
            "重新配对"
        }
    }

    fn save_label(&self) -> &'static str {
        if self.job.is_some() {
            "等待配对"
        } else if self.completed.is_some() {
            "重试保存"
        } else if self.pairing {
            "加入配对"
        } else {
            "保存设置"
        }
    }

    pub(super) fn logical(&self, physical: i32) -> i32 {
        self.dpi.logical(physical)
    }

    fn fonts(&self) -> &Fonts {
        self.fonts.get_or_init(|| unsafe { Fonts::new() })
    }

    fn time(&self) -> f32 {
        self.shown
            .map_or(10.0, |shown| shown.elapsed().as_secs_f32())
    }

    fn hover(&self, id: usize) -> f32 {
        HOVERABLE
            .iter()
            .position(|item| *item == id)
            .map_or(0.0, |index| self.hover[index])
    }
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

const NAME_BOX: RECT = RECT {
    left: 220,
    top: 108,
    right: 606,
    bottom: 150,
};
const RELAY_BOX: RECT = RECT {
    left: 220,
    top: 184,
    right: 606,
    bottom: 226,
};
const PAIR_BOX: RECT = RECT {
    left: 220,
    top: 260,
    right: 408,
    bottom: 302,
};
const RAIL: RECT = RECT {
    left: 0,
    top: 0,
    right: RAIL_RIGHT + 1,
    bottom: HEIGHT,
};
const ACCENT: RECT = RECT {
    left: 216,
    top: 62,
    right: 270,
    bottom: 74,
};
const ERROR_AREA: RECT = RECT {
    left: 206,
    top: 389,
    right: 620,
    bottom: 411,
};

fn inflate(area: RECT, by: i32) -> RECT {
    rect(
        area.left - by,
        area.top - by,
        area.right + by,
        area.bottom + by,
    )
}

fn rail_bg(y: i32) -> COLORREF {
    mix(RAIL_TOP, RAIL_BOTTOM, y as f32 / HEIGHT as f32)
}

/// Vertical position of the sync "packet" travelling A -> B -> A.
fn packet(time: f32) -> i32 {
    let period = 2.6;
    let p = time.rem_euclid(period) / period;
    let u = if p < 0.5 { p * 2.0 } else { (1.0 - p) * 2.0 };
    let u = ((u - 0.12) / 0.76).clamp(0.0, 1.0);
    let eased = u * u * (3.0 - 2.0 * u);
    let top = (LINE_TOP + 5) as f32;
    let bottom = (LINE_BOTTOM - 5) as f32;
    (top + (bottom - top) * eased).round() as i32
}

unsafe fn dot(dc: HDC, cx: i32, cy: i32, r: i32, color: COLORREF) {
    if r > 0 {
        card(
            dc,
            rect(cx - r, cy - r, cx + r + 1, cy + r + 1),
            color,
            color,
            2 * r + 1,
        );
    }
}

unsafe fn outline(dc: HDC, area: RECT, color: COLORREF, radius: i32) {
    let pen = CreatePen(PS_SOLID, 1, color);
    let old_pen = SelectObject(dc, pen);
    let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
    RoundRect(
        dc,
        area.left,
        area.top,
        area.right,
        area.bottom,
        radius,
        radius,
    );
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    DeleteObject(pen);
}

unsafe fn set_shape(hwnd: HWND, dpi: Dpi) {
    let edge = CreateRoundRectRgn(
        0,
        0,
        dpi.pixels(WIDTH) + 1,
        dpi.pixels(HEIGHT) + 1,
        dpi.pixels(26),
        dpi.pixels(26),
    );
    if !edge.is_null() && SetWindowRgn(hwnd, edge, 0) == 0 {
        DeleteObject(edge);
    }
}

pub(super) unsafe fn show(hwnd: HWND, app: &RefCell<App>) {
    if IsWindowVisible(hwnd) != 0 {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
        return;
    }
    let config = app.borrow().config.clone();
    {
        let mut app = app.borrow_mut();
        app.settings.startup = startup_enabled();
        app.settings.error.clear();
        app.settings.pairing = !config.paired();
        app.settings.edit_relay = config.address.is_empty();
        app.settings.relay = config.address.clone();
        app.settings.show_pin = false;
        app.settings.completed = None;
        app.settings.peer = config.peer_name.clone();
    }
    let mut cursor: POINT = zeroed();
    GetCursorPos(&mut cursor);
    let active_monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
    let dpi = Dpi::monitor(active_monitor, Dpi::window(hwnd));
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..zeroed()
    };
    if GetMonitorInfoW(active_monitor, &mut monitor) != 0 {
        let work = monitor.rcWork;
        let width = dpi.pixels(WIDTH);
        let height = dpi.pixels(HEIGHT);
        SetWindowPos(
            hwnd,
            null_mut(),
            work.left + ((work.right - work.left - width) / 2).max(0),
            work.top + ((work.bottom - work.top - height) / 2).max(0),
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    if GetDlgItem(hwnd, NAME).is_null() {
        create_edit(hwnd, NAME, "例如 家里的电脑", 0, 32);
        create_edit(hwnd, RELAY, "例如 203.0.113.10:8788", 0, 128);
        create_edit(hwnd, PAIR, "输入 6 位数字", ES_NUMBER as u32, 6);
        for (id, label, _) in BUTTONS {
            create_button(hwnd, id, label);
        }
    }
    layout(hwnd, app, dpi);
    SetDlgItemTextW(hwnd, NAME, wide(&config.display_name()).as_ptr());
    SetDlgItemTextW(hwnd, RELAY, wide(&config.address).as_ptr());
    SetDlgItemTextW(hwnd, PAIR, wide("").as_ptr());
    refresh(hwnd, app);
    let mut frame: RECT = zeroed();
    GetWindowRect(hwnd, &mut frame);
    {
        let mut app = app.borrow_mut();
        let draft = &mut app.settings;
        draft.origin = (frame.left, frame.top);
        draft.shown = Some(Instant::now());
        draft.last = None;
        draft.entrance = 0.0;
        draft.toggle_anim = if draft.startup { 1.0 } else { 0.0 };
        draft.focus.fill(0.0);
        draft.hover.fill(0.0);
        draft.shake = 0.0;
    }
    // Entrance: fade in while gliding up a few pixels.
    SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA);
    SetWindowPos(
        hwnd,
        null_mut(),
        frame.left,
        frame.top + dpi.pixels(14),
        0,
        0,
        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
    InvalidateRect(hwnd, null(), 0);
    ShowWindow(hwnd, SW_SHOW);
    SetTimer(hwnd, ANIMATE, 15, None);
    SetForegroundWindow(hwnd);
    SetFocus(GetDlgItem(hwnd, NAME));
    SendDlgItemMessageW(hwnd, NAME, EM_SETSEL, 0, -1);
}

pub(super) unsafe fn refresh(hwnd: HWND, app: &RefCell<App>) {
    let (pairing, edit_relay, show_pin, pending, action, save) = {
        let app = app.borrow();
        let draft = &app.settings;
        (
            draft.pairing,
            draft.edit_relay,
            draft.show_pin,
            draft.job.is_some(),
            draft.action_label(),
            draft.save_label(),
        )
    };
    let pin = GetDlgItem(hwnd, PAIR);
    ShowWindow(pin, if pairing { SW_SHOWNA } else { SW_HIDE });
    SendMessageW(pin, EM_SETREADONLY, usize::from(pending), 0);
    EnableWindow(GetDlgItem(hwnd, NAME), i32::from(!pending));
    let relay = GetDlgItem(hwnd, RELAY);
    ShowWindow(relay, if edit_relay { SW_SHOWNA } else { SW_HIDE });
    ShowWindow(
        GetDlgItem(hwnd, CHANGE_RELAY as i32),
        if edit_relay { SW_HIDE } else { SW_SHOWNA },
    );
    EnableWindow(relay, i32::from(!pending));
    EnableWindow(GetDlgItem(hwnd, CHANGE_RELAY as i32), i32::from(!pending));
    EnableWindow(
        GetDlgItem(hwnd, PAIR_ACTION as i32),
        i32::from(!pending || show_pin),
    );
    EnableWindow(GetDlgItem(hwnd, SETTINGS_SAVE as i32), i32::from(!pending));
    SetDlgItemTextW(hwnd, PAIR_ACTION as i32, wide(action).as_ptr());
    SetDlgItemTextW(hwnd, SETTINGS_SAVE as i32, wide(save).as_ptr());
    InvalidateRect(hwnd, null(), 0);
}

pub(super) unsafe fn close(hwnd: HWND, app: &RefCell<App>) {
    app.borrow_mut().settings.job = None;
    KillTimer(hwnd, ANIMATE);
    ShowWindow(hwnd, SW_HIDE);
}

pub(super) unsafe fn peer_changed(hwnd: HWND, app: &RefCell<App>) {
    let mut app = app.borrow_mut();
    app.settings.peer = app.config.peer_name.clone();
    drop(app);
    InvalidateRect(hwnd, null(), 0);
}

pub(super) unsafe fn relay_changed(hwnd: HWND, app: &RefCell<App>) {
    let relay = {
        let mut app = app.borrow_mut();
        let address = app.config.address.clone();
        app.settings.relay = address.clone();
        address
    };
    SetDlgItemTextW(hwnd, RELAY, wide(&relay).as_ptr());
}

/// One animation frame. Called from the ANIMATE timer.
pub(super) unsafe fn tick(hwnd: HWND, app: &RefCell<App>) {
    if IsWindowVisible(hwnd) == 0 {
        KillTimer(hwnd, ANIMATE);
        return;
    }
    let focus = GetFocus();
    let focused = [NAME, RELAY, PAIR].map(|id| !focus.is_null() && GetDlgItem(hwnd, id) == focus);
    let mut cursor: POINT = zeroed();
    GetCursorPos(&mut cursor);
    let under = WindowFromPoint(cursor);
    let hovered = if !under.is_null() && GetParent(under) == hwnd {
        GetDlgCtrlID(under) as usize
    } else {
        0
    };
    let Ok(mut app) = app.try_borrow_mut() else {
        return;
    };
    let draft = &mut app.settings;
    let dpi = draft.dpi;
    let now = Instant::now();
    let dt = draft
        .last
        .map_or(0.016, |last| now.duration_since(last).as_secs_f32())
        .min(0.05);
    draft.last = Some(now);
    let k = 1.0 - (-dt * 16.0).exp();
    let mut dirty = vec![RAIL, ACCENT];
    let mut controls: Vec<usize> = Vec::new();
    let entrance = if draft.entrance < 1.0 {
        draft.entrance = (draft.entrance + dt / 0.28).min(1.0);
        Some((ease_out(draft.entrance), draft.origin))
    } else {
        None
    };
    let toggle = if draft.startup { 1.0 } else { 0.0 };
    if approach(&mut draft.toggle_anim, toggle, k) {
        controls.push(STARTUP);
    }
    for (index, area) in [NAME_BOX, RELAY_BOX, PAIR_BOX].into_iter().enumerate() {
        let target = if focused[index] { 1.0 } else { 0.0 };
        if approach(&mut draft.focus[index], target, k) {
            dirty.push(inflate(area, 5));
        }
    }
    for (index, id) in HOVERABLE.into_iter().enumerate() {
        let target = if hovered == id { 1.0 } else { 0.0 };
        if approach(&mut draft.hover[index], target, k) {
            controls.push(id);
        }
    }
    if draft.shake > 0.0 {
        draft.shake = (draft.shake - dt / 0.45).max(0.0);
        dirty.push(ERROR_AREA);
    }
    drop(app);
    if let Some((progress, (x, y))) = entrance {
        SetLayeredWindowAttributes(hwnd, 0, (progress * 255.0).round() as u8, LWA_ALPHA);
        SetWindowPos(
            hwnd,
            null_mut(),
            x,
            y + ((1.0 - progress) * dpi.pixels(14) as f32).round() as i32,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    for area in dirty {
        InvalidateRect(hwnd, &dpi.bounds(area), 0);
    }
    for id in controls {
        InvalidateRect(GetDlgItem(hwnd, id as i32), null(), 0);
    }
}

const BUTTONS: [(usize, &str, RECT); 6] = [
    (CHANGE_RELAY, "重新配置中转", rect(421, 184, 606, 226)),
    (PAIR_ACTION, "生成配对码", rect(421, 260, 606, 302)),
    (STARTUP, "登录 Windows 后自动启动", rect(220, 351, 606, 391)),
    (SETTINGS_CANCEL, "取消", rect(388, 429, 486, 465)),
    (SETTINGS_SAVE, "保存连接", rect(496, 429, 606, 465)),
    (CLOSE, "关闭", rect(569, 24, 606, 61)),
];

unsafe fn layout(hwnd: HWND, app: &RefCell<App>, dpi: Dpi) {
    let (input_font, old_font) = {
        let mut app = app.borrow_mut();
        let draft = &mut app.settings;
        let mut previous = null_mut();
        if draft.dpi != dpi || draft.input_font.is_null() {
            draft.dpi = dpi;
            let new_font = font(dpi.pixels(16), 400, "Microsoft YaHei UI");
            if !new_font.is_null() {
                previous = std::mem::replace(&mut draft.input_font, new_font);
            }
        }
        (draft.input_font, previous)
    };
    let place = |id: i32, area: RECT| {
        let area = dpi.bounds(area);
        let control = GetDlgItem(hwnd, id);
        if !control.is_null() {
            MoveWindow(
                control,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                1,
            );
        }
    };
    for (id, area) in [(NAME, NAME_BOX), (RELAY, RELAY_BOX), (PAIR, PAIR_BOX)] {
        place(
            id,
            rect(
                area.left + 13,
                area.top + 11,
                area.right - 13,
                area.top + 33,
            ),
        );
        SendDlgItemMessageW(hwnd, id, WM_SETFONT, input_font as usize, 1);
    }
    if !old_font.is_null() {
        DeleteObject(old_font);
    }
    for (id, _, area) in BUTTONS {
        place(id as i32, area);
    }
    set_shape(hwnd, dpi);
    InvalidateRect(hwnd, null(), 0);
}

pub(super) unsafe fn dpi_changed(hwnd: HWND, app: &RefCell<App>, w: WPARAM, l: LPARAM) {
    let dpi = Dpi::new((w & 0xffff) as u32);
    let Some(suggested) = (l as *const RECT).as_ref() else {
        return;
    };
    {
        let mut app = app.borrow_mut();
        app.settings.entrance = 1.0;
        app.settings.origin = (suggested.left, suggested.top);
    }
    SetWindowPos(
        hwnd,
        null_mut(),
        suggested.left,
        suggested.top,
        dpi.pixels(WIDTH),
        dpi.pixels(HEIGHT),
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
    SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
    layout(hwnd, app, dpi);
}

unsafe fn create_edit(hwnd: HWND, id: i32, cue: &str, flags: u32, length: usize) {
    let edit = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        wide("").as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32 | flags,
        0,
        0,
        0,
        0,
        hwnd,
        id as usize as _,
        GetModuleHandleW(null()),
        null(),
    );
    SendMessageW(edit, EM_SETLIMITTEXT, length, 0);
    SendMessageW(edit, EM_SETCUEBANNER, 0, wide(cue).as_ptr() as isize);
}

unsafe fn create_button(hwnd: HWND, id: usize, label: &str) {
    CreateWindowExW(
        0,
        wide("BUTTON").as_ptr(),
        wide(label).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
        0,
        0,
        0,
        0,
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
            SendMessageW(hwnd, WM_COMMAND, SETTINGS_CANCEL, 0);
            return true;
        }
        let id = GetDlgCtrlID(message.hwnd);
        if message.wParam == 0x0d {
            let command = if id == NAME || id == RELAY || id == PAIR || message.hwnd == hwnd {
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
    let mut app = app.borrow_mut();
    app.settings.startup = !app.settings.startup;
    drop(app);
    InvalidateRect(GetDlgItem(hwnd, id as i32), null(), 0);
}

pub(super) unsafe fn error(hwnd: HWND, app: &RefCell<App>, value: &str) {
    {
        let mut app = app.borrow_mut();
        app.settings.error = value.to_owned();
        app.settings.shake = 1.0;
    }
    let area = app.borrow().settings.dpi.bounds(ERROR_AREA);
    InvalidateRect(hwnd, &area, 0);
}

struct Fonts {
    title: HFONT,
    brand: HFONT,
    label: HFONT,
    normal: HFONT,
    small: HFONT,
    tiny: HFONT,
}

impl Fonts {
    unsafe fn new() -> Self {
        Self {
            title: font(31, 650, "Microsoft YaHei UI"),
            brand: font(19, 650, "Segoe UI"),
            label: font(15, 650, "Microsoft YaHei UI"),
            normal: font(15, 400, "Microsoft YaHei UI"),
            small: font(13, 400, "Microsoft YaHei UI"),
            tiny: font(12, 650, "Microsoft YaHei UI"),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for font in [
                self.title,
                self.brand,
                self.label,
                self.normal,
                self.small,
                self.tiny,
            ] {
                DeleteObject(font);
            }
        }
    }
}

unsafe fn draw_device(dc: HDC, fonts: &Fonts, y: i32, label: &str, active: f32, glow: f32) {
    let surface = mix(NAVY_CARD, NAVY_ACTIVE, active);
    let border = mix(mix(RAIL_BORDER, MINT, active * 0.8), MINT, glow * 0.7);
    card(dc, rect(29, y, 159, y + 64), surface, border, 17);
    let ink = mix(RAIL_MUTED, MINT, active);
    let screen = mix(surface, rgb(30, 92, 92), active * 0.6 + glow * 0.4);
    card(dc, rect(45, y + 18, 77, y + 40), screen, ink, 5);
    fill(dc, rect(60, y + 40, 62, y + 45), ink);
    fill(dc, rect(54, y + 45, 68, y + 47), ink);
    text(
        dc,
        fonts.label,
        label,
        rect(89, y + 15, 151, y + 47),
        mix(RAIL_INK, MINT, active),
        DT_LEFT,
    );
}

unsafe fn paint_rail(dc: HDC, fonts: &Fonts, draft: &Draft) {
    let time = draft.time();
    for y in (1..HEIGHT - 1).step_by(4) {
        fill(
            dc,
            rect(1, y, RAIL_RIGHT, (y + 4).min(HEIGHT - 1)),
            rail_bg(y),
        );
    }

    // Slowly breathing background orbs.
    IntersectClipRect(dc, 1, 1, RAIL_RIGHT, HEIGHT - 1);
    let breathe = (time * 0.9).sin();
    let top = 74 + (breathe * 4.0).round() as i32;
    dot(dc, 178, 52, top, mix(rail_bg(52), RAIL_BORDER, 0.2));
    dot(dc, 178, 52, top - 24, mix(rail_bg(52), RAIL_BORDER, 0.3));
    let bottom = 96 - (breathe * 5.0).round() as i32;
    dot(dc, 4, 486, bottom, mix(rail_bg(440), RAIL_BORDER, 0.16));
    SelectClipRgn(dc, null_mut());

    brand(dc, 25, 29, 34);
    text(
        dc,
        fonts.brand,
        "ClipBridge",
        rect(66, 26, 184, 62),
        RAIL_INK,
        DT_LEFT,
    );

    // Connector: marching dashes, pulse rings and a travelling packet.
    for phase in [0.0, 0.5] {
        let q = (time / 2.0 + phase).rem_euclid(1.0);
        let radius = 5 + (q * 18.0).round() as i32;
        outline(
            dc,
            rect(
                LINE_X - radius,
                LINE_MID - radius,
                LINE_X + radius + 1,
                LINE_MID + radius + 1,
            ),
            mix(MINT, rail_bg(LINE_MID), 0.35 + q * 0.65),
            2 * radius + 1,
        );
    }
    let offset = (time * 16.0).rem_euclid(7.0) as i32;
    for y in (LINE_TOP - 7 + offset..LINE_BOTTOM).step_by(7) {
        let from = y.max(LINE_TOP);
        let to = (y + 3).min(LINE_BOTTOM);
        if to > from {
            fill(dc, rect(LINE_X - 1, from, LINE_X + 2, to), RAIL_BORDER);
        }
    }
    dot(dc, LINE_X, LINE_MID, 3, mix(RAIL_BORDER, MINT, 0.5));
    let position = packet(time);
    for i in (1..=3).rev() {
        let y = packet(time - 0.035 * i as f32);
        dot(dc, LINE_X, y, 4 - i, mix(MINT, rail_bg(y), 0.25 * i as f32));
    }
    dot(dc, LINE_X, position, 7, mix(rail_bg(position), MINT, 0.22));
    dot(dc, LINE_X, position, 4, MINT);

    let reach = 14.0;
    let glow_a = 1.0 - ((position - (LINE_TOP + 5)) as f32 / reach).clamp(0.0, 1.0);
    let glow_b = 1.0 - (((LINE_BOTTOM - 5) - position) as f32 / reach).clamp(0.0, 1.0);
    draw_device(dc, fonts, CARD_A, "本机", 1.0, glow_a);
    draw_device(
        dc,
        fonts,
        CARD_B,
        "另一台",
        if draft.pairing { 0.0 } else { 0.6 },
        glow_b,
    );

    fill(dc, rect(29, 351, 159, 352), RAIL_BORDER);
    for (line, y) in [("跨设备剪贴板与文件", 370), ("配对一次，自动重连", 396)] {
        text(
            dc,
            fonts.small,
            line,
            rect(29, y, 168, y + 22),
            RAIL_MUTED,
            DT_LEFT,
        );
    }
}

unsafe fn scene(dc: HDC, draft: &Draft) {
    let fonts = draft.fonts();
    fill(dc, rect(0, 0, WIDTH, HEIGHT), OUTLINE);
    fill(dc, rect(RAIL_RIGHT, 1, WIDTH - 1, HEIGHT - 1), WHITE);
    paint_rail(dc, fonts, draft);

    text(
        dc,
        fonts.title,
        "连接设置",
        rect(220, 23, 550, 64),
        INK,
        DT_LEFT,
    );
    let accent = ease_out((draft.time() - 0.05) / 0.4);
    let width = (34.0 * accent).round() as i32;
    if width > 3 {
        card(dc, rect(221, 66, 221 + width, 70), TEAL, TEAL, 4);
    }
    text(
        dc,
        fonts.label,
        "本机设备名",
        rect(220, 79, 606, 102),
        INK,
        DT_LEFT,
    );
    text(
        dc,
        fonts.small,
        "另一台电脑上会显示此名称",
        rect(414, 79, 606, 102),
        MUTED,
        DT_RIGHT,
    );
    text(
        dc,
        fonts.label,
        "中转服务器",
        rect(220, 155, 606, 178),
        INK,
        DT_LEFT,
    );
    if draft.edit_relay {
        text(
            dc,
            fonts.small,
            "公网 IP:端口",
            rect(414, 155, 606, 178),
            MUTED,
            DT_RIGHT,
        );
    }
    text(
        dc,
        fonts.label,
        if draft.pairing {
            "6 位配对码"
        } else {
            "已配对设备"
        },
        rect(220, 231, 606, 254),
        INK,
        DT_LEFT,
    );
    for (index, area) in [NAME_BOX, RELAY_BOX, PAIR_BOX].into_iter().enumerate() {
        if index == 1 && !draft.edit_relay {
            card(dc, rect(220, 184, 408, 226), FIELD, OUTLINE, 14);
            text(
                dc,
                fonts.normal,
                &draft.relay,
                rect(233, 184, 395, 226),
                INK,
                DT_LEFT,
            );
            continue;
        }
        if index == 2 && !draft.pairing {
            card(dc, area, SELECTED, OUTLINE, 14);
            let name = if draft.peer.is_empty() {
                "已保存配对"
            } else {
                &draft.peer
            };
            text(
                dc,
                fonts.normal,
                name,
                rect(233, 260, 395, 302),
                TEAL,
                DT_LEFT,
            );
            continue;
        }
        let focus = draft.focus[index];
        if focus > 0.01 {
            let halo = mix(WHITE, HALO, focus);
            card(dc, inflate(area, 3), halo, halo, 20);
        }
        card(dc, area, FIELD, mix(OUTLINE, TEAL, focus), 14);
    }
    dot(dc, 226, 320, 7, rgb(224, 242, 237));
    text(
        dc,
        fonts.tiny,
        "i",
        rect(219, 309, 234, 332),
        TEAL,
        DT_CENTER,
    );
    text(
        dc,
        fonts.small,
        if draft.show_pin {
            "在另一台电脑输入此码，5 分钟内有效。"
        } else if draft.job.is_some() {
            "正在联系中转服务…"
        } else if draft.edit_relay && !draft.relay.is_empty() {
            "两台设备需要在新中转上重新配对。"
        } else if draft.pairing {
            "生成配对码，或输入另一台电脑给出的码。"
        } else {
            "重新打开 ClipBridge 时会自动连接此设备。"
        },
        rect(240, 308, 606, 333),
        MUTED,
        DT_LEFT,
    );
    fill(dc, rect(220, 411, 606, 412), OUTLINE);
    if !draft.error.is_empty() {
        let shift = ((draft.shake * 26.0).sin() * 6.0 * draft.shake).round() as i32;
        dot(dc, 227 + shift, 400, 7, ERROR);
        text(
            dc,
            fonts.tiny,
            "!",
            rect(220 + shift, 389, 235 + shift, 411),
            WHITE,
            DT_CENTER,
        );
        text(
            dc,
            fonts.small,
            &draft.error,
            rect(241 + shift, 389, 606, 411),
            ERROR,
            DT_LEFT,
        );
    }
}

pub(super) unsafe fn paint(_hwnd: HWND, dc: HDC, draft: &Draft) {
    draft
        .dpi
        .buffered(dc, WIDTH, HEIGHT, |buffer| scene(buffer, draft));
}

pub(super) unsafe fn draw_item(item: &DRAWITEMSTRUCT, draft: &Draft) {
    draft
        .dpi
        .drawing(item.hDC, |dc| draw_control(item, draft, dc));
}

unsafe fn draw_control(item: &DRAWITEMSTRUCT, draft: &Draft, dc: HDC) {
    let fonts = draft.fonts();
    let dpi = draft.dpi;
    let physical = item.rcItem;
    let r = rect(
        dpi.logical(physical.left),
        dpi.logical(physical.top),
        dpi.logical(physical.right),
        dpi.logical(physical.bottom),
    );
    let pressed = item.itemState & ODS_SELECTED != 0;
    let focused = item.itemState & ODS_FOCUS != 0;
    let disabled = item.itemState & ODS_DISABLED != 0;
    let id = item.CtlID as usize;
    let hover = draft.hover(id);
    fill(dc, r, WHITE);
    match id {
        PAIR_ACTION | CHANGE_RELAY => {
            let edge = mix(OUTLINE, HOVER_EDGE, hover);
            let border = if focused { TEAL } else { edge };
            let surface = mix(FIELD, SELECTED, if pressed { 1.0 } else { hover });
            card(dc, r, surface, border, 14);
            text(
                dc,
                fonts.label,
                if id == CHANGE_RELAY {
                    "重新配置中转"
                } else {
                    draft.action_label()
                },
                r,
                if disabled { MUTED } else { TEAL },
                DT_CENTER,
            );
        }
        STARTUP => {
            let background = if pressed {
                SELECTED
            } else {
                mix(FIELD, HOVER_FIELD, hover)
            };
            let border = if focused {
                TEAL
            } else {
                mix(FIELD, OUTLINE, hover)
            };
            card(dc, r, background, border, 14);
            text(
                dc,
                fonts.normal,
                "登录 Windows 后自动启动",
                rect(13, 0, r.right - 60, r.bottom),
                INK,
                DT_LEFT,
            );
            let t = draft.toggle_anim;
            let color = mix(rgb(151, 172, 182), TEAL, t);
            let x = r.right - 51;
            card(dc, rect(x, 10, x + 38, 30), color, color, 20);
            let knob = x + 3 + (18.0 * t).round() as i32;
            let shadow = mix(color, rgb(0, 0, 0), 0.2);
            card(dc, rect(knob, 14, knob + 14, 28), shadow, shadow, 14);
            card(dc, rect(knob, 13, knob + 14, 27), WHITE, WHITE, 14);
        }
        CLOSE => {
            let background = mix(WHITE, rgb(238, 244, 246), if pressed { 1.0 } else { hover });
            card(dc, r, background, background, 12);
            let pen = CreatePen(PS_SOLID, 2, mix(MUTED, INK, hover));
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
        SETTINGS_SAVE => {
            let color = if disabled {
                rgb(220, 231, 232)
            } else if pressed {
                rgb(4, 89, 79)
            } else {
                mix(TEAL, rgb(10, 134, 118), hover)
            };
            card(dc, r, color, color, 13);
            let shift = (6.0 * hover).round() as i32;
            text(
                dc,
                fonts.label,
                draft.save_label(),
                rect(r.left - shift, r.top, r.right - shift, r.bottom),
                if disabled { MUTED } else { WHITE },
                DT_CENTER,
            );
            if hover > 0.02 && !disabled {
                let pen = CreatePen(PS_SOLID, 2, mix(color, WHITE, hover));
                let previous = SelectObject(dc, pen);
                let cx = r.right - 24 + (4.0 * hover).round() as i32;
                let cy = (r.top + r.bottom) / 2;
                MoveToEx(dc, cx - 3, cy - 4, null_mut());
                LineTo(dc, cx + 1, cy);
                LineTo(dc, cx - 4, cy + 5);
                SelectObject(dc, previous);
                DeleteObject(pen);
            }
            if focused {
                outline(
                    dc,
                    rect(3, 3, r.right - 3, r.bottom - 3),
                    mix(color, WHITE, 0.45),
                    10,
                );
            }
        }
        _ => {
            let background = if pressed {
                rgb(236, 243, 245)
            } else {
                mix(WHITE, FIELD, hover)
            };
            let border = if focused {
                TEAL
            } else {
                mix(OUTLINE, HOVER_EDGE, hover)
            };
            card(dc, r, background, border, 13);
            text(dc, fonts.label, "取消", r, mix(INK, TEAL, hover), DT_CENTER);
        }
    }
}
