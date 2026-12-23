//! 看圖時只用獨立的 Area。編輯時才用 Panel 改變畫布。
use super::{
    BAR, FOLDER, SECONDARY, TEXT, WHITE, drag_area, lookup, open_picture, top_bar, window_open,
};
use crate::{appstate::OculanteState, shortcuts::InputEvent, utils::next_image};
use egui::*;
use std::time::Duration;

/// 滑鼠停在圖上不動，多久後淡出（跟 MPV 差不多）
const IDLE: u64 = 1000;
const FIRST: u64 = 2200;
/// 淡出動畫的長度
const FADE: u64 = 180;
const HINT: u64 = 1200;

#[derive(Default, Clone, Copy)]
struct Input {
    loaded: bool,
    moved: bool,
    hold: bool,
    gesture: bool,
    modal: bool,
    pinned: bool,
    /// 滑鼠這一幀離開了視窗或圖片區：不等，馬上淡出
    left: bool,
}

#[derive(Default)]
struct Timer {
    first_seen: bool,
    until: u64,
    held: bool,
    alpha: f32,
}

impl Timer {
    // 回傳下次需要更新的間隔。持續按住、拖曳、完全隱藏都由輸入事件喚醒。
    fn tick(&mut self, now: u64, input: Input) -> Option<u64> {
        if input.gesture && !input.modal && !input.pinned {
            self.held = true;
            return None;
        }
        if input.loaded && !self.first_seen {
            self.until = now + FIRST;
            self.first_seen = true;
        }
        if input.hold || input.modal || input.pinned {
            self.held = true;
            self.alpha = 1.;
            return None;
        }
        if std::mem::take(&mut self.held) || input.moved {
            self.until = self.until.max(now + IDLE);
        }
        if input.left {
            self.until = self.until.min(now);
        }
        if !self.first_seen && self.until == 0 {
            self.alpha = 0.;
            return None;
        }
        if now < self.until {
            self.alpha = 1.;
            return Some(self.until - now);
        }
        let remaining = (self.until + FADE).saturating_sub(now);
        self.alpha = remaining as f32 / FADE as f32;
        (remaining > 0).then_some(remaining.min(16))
    }
}

struct Hint {
    text: String,
    until: u64,
    /// 張數和檔名，控制列本來就有，只在控制列隱藏時顯示
    in_bar: bool,
}

#[derive(Default)]
pub(crate) struct Overlay {
    timer: Timer,
    hint: Option<Hint>,
    scale: Option<f32>,
    canvas: Option<Rect>,
    load: Option<usize>,
    shown: Option<(std::path::PathBuf, usize)>,
    canvas_press: bool,
    /// 上一幀滑鼠在視窗的圖片區或控制列上
    inside: bool,
}

fn now_ms(ctx: &Context) -> u64 {
    ctx.input(|i| (i.time * 1000.).round() as u64)
}

fn bar_rect(canvas: Rect) -> Rect {
    let w = (canvas.width() - 24.).clamp(0., 860.);
    Rect::from_center_size(pos2(canvas.center().x, canvas.bottom() - 58.), vec2(w, 76.))
}

fn title_rect(ctx: &Context) -> Rect {
    let screen = ctx.content_rect();
    if crate::window_config::has_decorations()
        || ctx.input(|i| i.viewport().fullscreen == Some(true))
    {
        Rect::NOTHING
    } else {
        Rect::from_min_size(screen.min, vec2(screen.width(), 36.))
    }
}

fn editing(s: &OculanteState) -> bool {
    s.persistent_settings.edit_enabled
        && !s.persistent_settings.zen_mode
        && s.current_image.is_some()
}

fn over(ctx: &Context, s: &OculanteState, canvas: Rect, p: Pos2) -> bool {
    !s.persistent_settings.zen_mode
        && !editing(s)
        && (title_rect(ctx).contains(p)
            || (s.current_image.is_some() && bar_rect(canvas).contains(p)))
}

// 滾輪在本幀排版前就到，不能只查上一幀的 layer。
pub(crate) fn intercepts(ctx: &Context, s: &OculanteState, p: Pos2) -> bool {
    let canvas = crate::image_editing::canvas_rect(ctx);
    if editing(s) {
        return p.y < ctx.content_rect().top() + 40.;
    }
    over(
        ctx,
        s,
        if canvas.is_finite() {
            canvas
        } else {
            ctx.content_rect()
        },
        p,
    )
}

fn area(
    ctx: &Context,
    id: &str,
    rect: Rect,
    alpha: f32,
    blocked: bool,
    draw: impl FnOnce(&mut Ui),
) {
    if alpha <= 0. || !rect.is_positive() {
        return;
    }
    Area::new(Id::new(id))
        .order(Order::Middle)
        .fixed_pos(rect.min)
        .default_size(rect.size())
        .movable(false)
        .fade_in(false)
        .constrain(false)
        .interactable(!blocked)
        .show(ctx, |ui| {
            ui.set_width(rect.width());
            ui.set_height(rect.height());
            ui.set_clip_rect(rect);
            if blocked {
                ui.disable();
            }
            ui.set_opacity(alpha);
            draw(ui);
        });
}

fn window_strip(ui: &mut Ui, rect: Rect, fill: Color32, dark: bool) {
    let ctx = ui.ctx().clone();
    let mut buttons = rect;
    buttons.min.x = (rect.right() - 96.).max(rect.left());
    let mut drag = rect;
    drag.max.x = buttons.left();
    if drag.is_positive() {
        let mut child = ui.new_child(UiBuilder::new().max_rect(drag));
        drag_area(&mut child);
    }
    ui.painter().rect_filled(buttons, 0., fill);
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(buttons)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.spacing_mut().item_spacing.x = 0.;
    top_bar::window_buttons(&mut child, &ctx, dark);
}

pub(crate) fn fixed_bar(ui: &mut Ui, s: &mut OculanteState) -> Option<top_bar::ZoomLabel> {
    let zen = s.persistent_settings.zen_mode;
    let own = title_rect(ui.ctx()).is_positive();
    if !(editing(s) || (zen && own)) {
        return None;
    }
    Panel::top("editing_controls")
        .exact_size(40.)
        .frame(egui::Frame::NONE.fill(super::PANEL.of(ui)))
        .show_separator_line(false)
        .show(ui, |ui| {
            let mut r = ui.available_rect_before_wrap();
            if window_open(ui.ctx(), s) || s.window_was_open {
                ui.disable();
            }
            if own {
                let mut strip = r;
                strip.min.x =
                    (r.right() - if zen { r.width() - 64. } else { 124. }).max(r.left() + 48.);
                let (fill, dark) = (super::PANEL.of(ui), ui.visuals().dark_mode);
                window_strip(ui, strip, fill, dark);
                r.max.x = strip.left();
            }
            if zen {
                let more = ui.button("更多");
                if ui.is_enabled() {
                    top_bar::more_menu(&more, s, &[]);
                }
                None
            } else {
                let dark = ui.visuals().dark_mode;
                top_bar::controls(ui, r.shrink2(vec2(4., 0.)), s, dark)
            }
        })
        .inner
}

impl Overlay {
    pub(crate) fn notify(&mut self, ctx: &Context, text: String) {
        self.hint = Some(Hint {
            text,
            until: now_ms(ctx) + HINT,
            in_bar: false,
        });
    }

    pub(crate) fn show(&mut self, ctx: &Context, s: &mut OculanteState, canvas: Rect) {
        let now = now_ms(ctx);
        let modal = window_open(ctx, s) || s.window_was_open;
        let popup = Popup::is_any_open(ctx);
        // 滑鼠離開視窗的那一幀 interact_pos 還留著舊位置，會把控制列卡在畫面上，要用 latest_pos。
        // 換圖、縮放的按鍵和滾輪只出短訊息，不叫出整條控制列蓋住圖。Tab 才是要操作按鈕。
        let (pointer, pressed, down, pointer_moved, tab) = ctx.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.any_pressed(),
                i.pointer.any_down(),
                i.events.iter().any(|e| matches!(e, Event::PointerMoved(_))),
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        Event::Key {
                            key: Key::Tab,
                            pressed: true,
                            ..
                        }
                    )
                }),
            )
        });
        let hovered = pointer.is_some_and(|p| over(ctx, s, canvas, p));
        // 滑鼠移出視窗（latest_pos 變成 None）或移出圖片區，控制列馬上淡出
        let inside = hovered || pointer.is_some_and(|p| canvas.contains(p));
        // 在資訊、編輯面板上移動滑鼠不叫出控制列，在圖片區或控制列上移動才算
        let moved = tab || (pointer_moved && inside);
        let left = std::mem::replace(&mut self.inside, inside) && !inside;
        if pressed {
            self.canvas_press =
                !hovered && !popup && !modal && pointer.is_some_and(|p| canvas.contains(p));
        }
        let gesture = self.canvas_press && !popup;
        if !down {
            self.canvas_press = false;
        }
        let loaded = s.current_image.is_some() && s.is_loaded;
        // 視窗或面板改變大小時，倍率跟著變，不算使用者縮放
        let same_canvas = self.canvas.replace(canvas) == Some(canvas);
        let load = s.player.current_load();
        if loaded && self.load != Some(load) {
            let shown = s.shown_path.as_ref()
                .filter(|p| Some(*p) == s.current_path.as_ref() && !s.network_mode);
            let page = s.current_item();
            let same_path = self.shown.as_ref().filter(|(p, _)| Some(p) == shown);
            let text = match (same_path, shown) {
                (Some((_, previous)), _) if *previous != page => s.sequence()
                    .map(|seq| format!("第 {} / {} 頁", page + 1, seq.count)),
                (None, Some(path)) if self.load.is_some() => s.folder_position()
                    .map(|(index, total)| format!("{index} / {total}　{}",
                        path.file_name().unwrap_or_default().to_string_lossy())),
                _ => None,
            };
            self.hint = text.map(|text| Hint {
                text,
                until: now + HINT,
                in_bar: same_path.is_none(),
            });
            self.shown = shown.map(|path| (path.clone(), page));
            self.load = Some(load);
        } else if loaded
            && same_canvas
            && self.scale.is_some_and(|z| z != s.image_geometry.scale)
            && !s.reset_image
        {
            self.notify(
                ctx,
                format!("縮放 {}", top_bar::percent(s.image_geometry.scale)),
            );
        }
        self.scale = (loaded && same_canvas && !s.reset_image).then_some(s.image_geometry.scale);
        if self.hint.as_ref().is_some_and(|h| now >= h.until) || !loaded {
            self.hint = None;
        }
        let mut toast_rect = canvas;
        if editing(s) || s.persistent_settings.zen_mode {
            self.timer.held = true;
            // 編輯中的通知留在面板，避免圖片下緣的拖曳落到通知上。
            if editing(s) && canvas.right() < ctx.content_rect().right() - 128. {
                toast_rect.min.x = canvas.right();
                toast_rect.max.x = ctx.content_rect().right();
            }
            s.toasts.show(ctx, toast_rect);
            return;
        }
        let hint = self.hint.as_ref();
        let input = Input {
            loaded,
            moved,
            hold: hovered
                || popup
                || ctx.egui_wants_keyboard_input()
                || (down && !gesture),
            gesture,
            modal,
            pinned: s.persistent_settings.pin_controls || s.current_image.is_none(),
            left,
        };
        if let Some(delay) = self.timer.tick(now, input) {
            ctx.request_repaint_after(Duration::from_millis(delay));
        }
        let alpha = self.timer.alpha;
        let title = title_rect(ctx);
        let bar = bar_rect(canvas);
        if title.is_positive() {
            toast_rect.min.y = toast_rect.top().max(title.bottom());
        }
        let blocked = modal || gesture;
        area(ctx, "window_strip", title, alpha, blocked, |ui| {
            window_strip(ui, title, BAR, true)
        });
        if let Some(hint) = hint {
            ctx.request_repaint_after(Duration::from_millis(hint.until - now));
            if alpha <= 0. {
                hint_label(ctx, toast_rect, &hint.text);
            }
        }
        if s.current_image.is_some() && bar.is_positive() {
            toast_rect.max.y = bar.top().max(toast_rect.top() + 1.);
            area(ctx, "viewer_controls", bar, alpha, blocked, |ui| {
                ui.painter().rect_filled(bar, 4., BAR);
                let inner = bar.shrink2(vec2(10., 8.));
                let mut header = inner;
                header.max.y = header.top() + 22.;
                let hint = hint.filter(|h| !h.in_bar).map(|h| h.text.as_str());
                caption(ui, header, s, hint);
                let mut buttons = inner;
                buttons.min.y = buttons.bottom() - 32.;
                if let Some(zoom) = top_bar::controls(ui, buttons, s, true) {
                    zoom.paint(s.image_geometry.scale);
                }
            });
        }
        s.toasts.show(ctx, toast_rect);
    }
}

/// 控制列隱藏時的短訊息，放左上角，不接收滑鼠
fn hint_label(ctx: &Context, canvas: Rect, text: &str) {
    let painter = ctx
        .layer_painter(LayerId::new(Order::Middle, Id::new("viewer_hint")))
        .with_clip_rect(canvas);
    let font = FontId::proportional(15.);
    let lay = |t: &str| painter.layout_no_wrap(t.into(), font.clone(), TEXT.in_theme(true));
    let label = middle_ellipsis(text, (canvas.width() - 52.).max(0.), |t| lay(t).size().x);
    let galley = lay(&label);
    let rect = Rect::from_min_size(canvas.min + vec2(16., 16.), galley.size() + vec2(20., 12.));
    painter.rect_filled(rect, 4., BAR);
    painter.galley(rect.min + vec2(10., 6.), galley, WHITE);
}

fn middle_ellipsis(name: &str, width: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(name) <= width {
        return name.into();
    }
    let chars: Vec<_> = name.chars().collect();
    let ext = name
        .rsplit_once('.')
        .map_or(0, |(_, suffix)| suffix.chars().count() + 1);
    let mut best = "…".to_owned();
    let (mut low, mut high) = (0, chars.len());
    while low < high {
        let keep = (low + high) / 2;
        let tail = ext.max(keep / 2).min(keep);
        let candidate = chars[..keep - tail]
            .iter()
            .chain(['…'].iter())
            .chain(chars[chars.len() - tail..].iter())
            .collect::<String>();
        if measure(&candidate) <= width {
            best = candidate;
            low = keep + 1;
        } else {
            high = keep;
        }
    }
    best
}

fn caption(ui: &mut Ui, mut r: Rect, s: &OculanteState, hint: Option<&str>) {
    let font = FontId::proportional(14.);
    let path = s.shown_path.as_ref();
    let fallback = if s.network_mode {
        "網路圖片"
    } else {
        "剪貼簿圖片"
    };
    let name = path
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy())
        .unwrap_or(fallback.into());
    let text = hint.unwrap_or(&name);
    let painter = ui.painter().with_clip_rect(r);
    if let Some((index, total)) = s.folder_position() {
        let count = format!("{index} / {total}");
        let used = painter.text(
            r.right_center(),
            Align2::RIGHT_CENTER,
            count,
            font.clone(),
            SECONDARY.in_theme(true),
        );
        r.max.x = used.left() - 12.;
    }
    if !r.is_positive() {
        return;
    }
    let label = middle_ellipsis(text, r.width(), |t| {
        painter
            .layout_no_wrap(t.into(), font.clone(), WHITE)
            .size()
            .x
    });
    painter.with_clip_rect(r).text(
        r.left_center(),
        Align2::LEFT_CENTER,
        label,
        font,
        TEXT.in_theme(true),
    );
    if let Some(p) = path {
        ui.interact(r, ui.id().with("path"), Sense::hover())
            .on_hover_text(p.display().to_string());
    }
}

// egui 每一輪輸入都會清掉上次的延遲重繪。只保留同一個到期時間，
// 若中途被其他事件喚醒，只補排剩餘時間，不要求連續重繪。
pub(crate) fn loading_due(ctx: &Context, s: &OculanteState) -> bool {
    if s.is_loaded || s.current_path.is_none() || s.network_mode {
        return false;
    }
    let now = now_ms(ctx);
    let load = s.player.current_load();
    let id = Id::new("viewer_loading_deadline");
    let deadline = ctx.data_mut(|d| {
        let entry = d.get_temp_mut_or_insert_with(id, || (load, now + 200));
        if entry.0 != load {
            *entry = (load, now + 200);
        }
        entry.1
    });
    if now < deadline {
        // egui 會自動提早一個預測幀，補回來避免到期前被反覆喚醒。
        let lead = ctx.input(|i| Duration::from_secs_f32(i.predicted_dt));
        ctx.request_repaint_after(Duration::from_millis(deadline - now) + lead);
        return false;
    }
    true
}

pub(crate) fn loading(ctx: &Context, canvas: Rect, s: &OculanteState) {
    let name = s.current_path.as_ref().and_then(|p| p.file_name())
        .unwrap_or_default().to_string_lossy();
    let mut area = canvas;
    if title_rect(ctx).is_positive() {
        area.min.y = area.top().max(title_rect(ctx).bottom());
    }
    hint_label(ctx, area, &format!("載入中　{name}"));
}

/// 解碼器的英文原因看不懂，畫面上寫白話，原文留在滑鼠提示
fn plain_reason(reason: &str) -> &str {
    let first = reason.lines().next().unwrap_or_default().trim();
    if first.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) {
        first
    } else {
        "檔案可能損壞，或不是支援的圖片格式"
    }
}

pub(crate) fn empty_view(ctx: &Context, s: &mut OculanteState, canvas: Rect, error: Option<&str>) {
    let blocked = window_open(ctx, s) || s.window_was_open;
    let width = (canvas.width() - 24.).clamp(60., 480.);
    let height = if error.is_some() { 204. } else { 224. };
    let mut rect = Rect::from_center_size(canvas.center(), vec2(width, height));
    if title_rect(ctx).is_positive() {
        rect.min.y = rect.min.y.max(title_rect(ctx).bottom());
    }
    rect = rect.intersect(canvas);
    area(ctx, "no_image_hint", rect, 1., blocked, |ui| {
        ScrollArea::vertical().max_height(rect.height()).min_scrolled_height(0.)
            .show(ui, |ui| ui.vertical_centered(|ui| {
                ui.set_width(ui.available_width().min(width));
                ui.spacing_mut().item_spacing.y = 8.;
                if let Some(reason) = error {
                    ui.heading("這張圖打不開");
                    if let Some(path) = s.current_path.as_ref() {
                        ui.add(
                            Label::new(
                                path.file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .as_ref(),
                            )
                            .truncate(),
                        )
                        .on_hover_text(path.display().to_string());
                    }
                    ui.add(Label::new(RichText::new(plain_reason(reason)).weak()).truncate())
                        .on_hover_text(reason);
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(((width - 264.) * 0.5).max(0.));
                        if ui.button("再試一次").clicked() {
                            s.reload();
                        }
                        if ui
                            .add_enabled(
                                s.scrubber.can_step(true)
                                    && s.current_path.as_ref().is_some_and(|p| s.scrubber.is_at(p)),
                                Button::new("下一張"),
                            )
                            .clicked()
                        {
                            next_image(s);
                        }
                        if ui.button("開啟其他圖片").clicked() {
                            open_picture(ui, s);
                        }
                    });
                } else {
                    ui.label(RichText::new(FOLDER).size(36.));
                    ui.heading("拖曳圖片到這裡");
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(((width - 192.) * 0.5).max(0.));
                        if ui.button("開啟圖片").clicked() {
                            open_picture(ui, s);
                        }
                        top_bar::recent_button(ui, s);
                    });
                    ui.label(
                        RichText::new(lookup(
                            &s.persistent_settings.shortcuts,
                            &InputEvent::Browse,
                        ))
                        .small()
                        .weak(),
                    );
                }
                let more = ui.button("更多").on_hover_text("更多操作與偏好設定");
                if !blocked {
                    top_bar::more_menu(&more, s, &[]);
                }
            }));
    });
}

#[cfg(test)]
impl Overlay {
    pub(crate) fn alpha(&self) -> f32 {
        self.timer.alpha
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_open_fade_interrupt_and_sleep() {
        let mut t = Timer::default();
        let idle = Input {
            loaded: true,
            ..Default::default()
        };
        assert_eq!(t.tick(100, idle), Some(2200));
        assert_eq!(t.tick(2299, idle), Some(1));
        assert_eq!(t.tick(2390, idle), Some(16));
        assert_eq!(t.alpha, 0.5);
        assert_eq!(
            t.tick(
                2400,
                Input {
                    moved: true,
                    ..idle
                }
            ),
            Some(1000)
        );
        assert_eq!(t.alpha, 1.);
        assert_eq!(t.tick(3579, idle), Some(1));
        assert_eq!(t.tick(3580, idle), None);
        assert_eq!(t.alpha, 0.);
        assert_eq!(t.tick(10000, idle), None);
    }

    #[test]
    fn focus_menu_pin_and_dialog_restart_on_release() {
        let idle = Input {
            loaded: true,
            ..Default::default()
        };
        for locked in [
            Input { hold: true, ..idle },
            Input {
                pinned: true,
                ..idle
            },
            Input {
                modal: true,
                ..idle
            },
        ] {
            let mut t = Timer::default();
            t.tick(0, idle);
            assert_eq!(t.tick(3500, locked), None);
            assert_eq!(t.tick(9000, locked), None);
            assert_eq!(t.alpha, 1.);
            assert_eq!(t.tick(9100, idle), Some(1000));
        }
    }

    /// 滑鼠移出視窗或圖片區就馬上淡出，不等 1 秒；從控制列直接移出去也一樣
    #[test]
    fn leaving_fades_right_away() {
        let idle = Input {
            loaded: true,
            ..Default::default()
        };
        let mut t = Timer::default();
        t.tick(0, idle);
        assert_eq!(t.tick(3000, Input { moved: true, ..idle }), Some(1000));
        // 移出去的那一刻開始淡出，0.18 秒後完全看不到
        assert_eq!(t.tick(3050, Input { left: true, ..idle }), Some(16));
        t.tick(3140, idle);
        assert_eq!(t.alpha, 0.5);
        assert_eq!(t.tick(3230, idle), None);
        assert_eq!(t.alpha, 0.);
        // 停在控制列上不會消失，移出去就淡出
        t.tick(4000, Input { hold: true, moved: true, ..idle });
        assert_eq!(t.tick(9000, Input { hold: true, ..idle }), None);
        assert_eq!(t.alpha, 1.);
        t.tick(9010, Input { left: true, ..idle });
        assert_eq!(t.tick(9190, idle), None);
        assert_eq!(t.alpha, 0.);
        // 釘住、開著對話框時，移出去也不收
        let mut t = Timer::default();
        t.tick(0, Input { pinned: true, left: true, ..idle });
        assert_eq!(t.alpha, 1.);
    }

    #[test]
    fn canvas_drag_freezes_each_phase() {
        for start in [1200, 2290, 2400] {
            let mut t = Timer::default();
            let idle = Input {
                loaded: true,
                ..Default::default()
            };
            t.tick(0, idle);
            t.tick(start, idle);
            let alpha = t.alpha;
            assert_eq!(
                t.tick(
                    9000,
                    Input {
                        gesture: true,
                        moved: true,
                        hold: true,
                        ..idle
                    }
                ),
                None
            );
            assert_eq!(t.alpha, alpha);
        }
    }

    #[test]
    fn a_failed_picture_says_why_in_plain_words() {
        assert_eq!(plain_reason("找不到檔案\nos error 2"), "找不到檔案");
        for raw in ["Format error decoding Jpeg", ""] {
            assert!(plain_reason(raw).starts_with("檔案可能損壞"));
        }
    }

    #[test]
    fn filename_keeps_extension_and_unicode() {
        let label = middle_ellipsis("台北的夏天與街道.jpg", 8., |s| {
            s.chars().count() as f32
        });
        assert!(label.starts_with("台北") && label.ends_with("….jpg"));
        assert_eq!(label.chars().count(), 8);
    }

    #[test]
    fn moving_onto_controls_blocks_input_before_layout() {
        let ctx = Context::default();
        let mut state = OculanteState::default();
        state.persistent_settings = Default::default();
        state.current_image = Some(std::sync::Arc::new(image::DynamicImage::new_rgba8(2, 2)));
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(720., 480.));
        let mut output = ctx.run_ui(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let ctx = ui.ctx();
                ctx.data_mut(|d| d.insert_temp(Id::new(crate::image_editing::CANVAS_RECT), screen));
                let p = bar_rect(screen).center();
                assert!(intercepts(ctx, &state, p));
                assert!(!intercepts(ctx, &state, screen.center()));
                state.persistent_settings.edit_enabled = true;
                assert!(!intercepts(ctx, &state, p));
                state.persistent_settings.edit_enabled = false;
                state.persistent_settings.zen_mode = true;
                assert!(!intercepts(ctx, &state, p));
                state.persistent_settings.zen_mode = false;
            },
        );
        output.textures_delta.clear();
    }

    /// 開圖、等控制列淡出，再送一幀事件，回傳那一幀和 2 秒後的透明度
    fn after(state: &mut OculanteState, events: Vec<Vec<Event>>) -> (f32, f32, Overlay) {
        after_in(state, Rect::from_min_size(Pos2::ZERO, vec2(720., 480.)), events)
    }

    /// 圖片區是 `canvas`，視窗其他地方當作資訊、編輯面板
    fn after_in(
        state: &mut OculanteState,
        canvas: Rect,
        events: Vec<Vec<Event>>,
    ) -> (f32, f32, Overlay) {
        let ctx = Context::default();
        state.persistent_settings = Default::default();
        state.current_image = Some(std::sync::Arc::new(image::DynamicImage::new_rgba8(2, 2)));
        state.is_loaded = true;
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(720., 480.));
        let mut bar = Overlay::default();
        let mut frame = |time: f64, events: Vec<Event>, bar: &mut Overlay| {
            let input = RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                bar.show(ui.ctx(), state, canvas);
            });
            output.textures_delta.clear();
        };
        frame(0., vec![], &mut bar);
        frame(5., vec![], &mut bar);
        assert_eq!(bar.alpha(), 0.);
        let mut time = 5.;
        for events in events {
            time += 0.05;
            frame(time, events, &mut bar);
        }
        let shown = bar.alpha();
        frame(time + 2., vec![], &mut bar);
        (shown, bar.alpha(), bar)
    }

    #[test]
    fn the_bar_goes_when_the_pointer_leaves_over_it() {
        let over = bar_rect(Rect::from_min_size(Pos2::ZERO, vec2(720., 480.))).center();
        let mut s = OculanteState::default();
        let (shown, _, _) = after(&mut s, vec![vec![Event::PointerMoved(over)]]);
        assert_eq!(shown, 1.);
        let (_, later, _) = after(
            &mut s,
            vec![vec![Event::PointerMoved(over)], vec![Event::PointerGone]],
        );
        assert_eq!(later, 0.);
        // 移出視窗後 0.2 秒內就看不到了
        let (gone, _, _) = after(
            &mut s,
            vec![
                vec![Event::PointerMoved(over)],
                vec![Event::PointerGone],
                vec![],
                vec![],
                vec![],
                vec![],
            ],
        );
        assert_eq!(gone, 0.);
        // 停在圖上不動，大約 1 秒後淡出
        let image = pos2(360., 120.);
        let (shown, _, _) = after(&mut s, vec![vec![Event::PointerMoved(image)]]);
        assert_eq!(shown, 1.);
        let mut frames = vec![vec![Event::PointerMoved(image)]];
        frames.extend(std::iter::repeat_n(vec![], 24));
        let (after_a_second, _, _) = after(&mut s, frames);
        assert_eq!(after_a_second, 0.);
    }

    /// 移到資訊面板後繼續移動滑鼠，控制列也不會又跑出來
    #[test]
    fn moving_over_a_side_panel_keeps_the_bar_away() {
        let mut s = OculanteState::default();
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(480., 480.));
        let panel = |y| Event::PointerMoved(pos2(600., y));
        let mut frames = vec![vec![Event::PointerMoved(pos2(240., 120.))]];
        frames.extend((0..8).map(|i| vec![panel(100. + i as f32 * 10.)]));
        let (shown, _, _) = after_in(&mut s, canvas, frames);
        assert_eq!(shown, 0.);
        // 回到圖片區一動就出來
        let (back, _, _) = after_in(
            &mut s,
            canvas,
            vec![vec![panel(100.)], vec![Event::PointerMoved(pos2(240., 120.))]],
        );
        assert_eq!(back, 1.);
    }

    #[test]
    fn keys_and_wheel_do_not_cover_the_picture_with_the_bar() {
        let key = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let mut s = OculanteState::default();
        assert_eq!(after(&mut s, vec![vec![key(Key::ArrowRight)]]).0, 0.);
        assert_eq!(after(&mut s, vec![vec![key(Key::Tab)]]).0, 1.);
        // 倍率變了要有短訊息，時間到就收
        let (_, _, mut bar) = after(&mut s, vec![]);
        let ctx = Context::default();
        bar.notify(&ctx, "縮放 125%".into());
        assert!(bar.hint.as_ref().is_some_and(|h| !h.in_bar));
    }
}
