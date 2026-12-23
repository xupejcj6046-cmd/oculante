use super::*;
use crate::appstate::OculanteState;
use crate::filebrowser::BrowserDir;
use crate::shortcuts::InputEvent::*;

/// 排序方式：下一張、上一張照這個順序走，跟開檔視窗用同一個設定
fn sort_menu(ui: &mut Ui, state: &mut OculanteState) {
    use crate::file_sort::SortBy;
    let sort = &mut state.volatile_settings.file_sort;
    let arrow = if sort.descending { "↓" } else { "↑" };
    ui.menu_button(format!("排序：{} {arrow}", sort.by.label()), |ui| {
        ui.label(RichText::new("上一張、下一張照這個順序").small());
        for by in SortBy::iter() {
            if ui.selectable_label(sort.by == by, by.label()).clicked() {
                sort.by = by;
            }
        }
        ui.separator();
        if ui
            .selectable_label(!sort.descending, "↑ 由小到大（A→Z、舊→新）")
            .clicked()
        {
            sort.descending = false;
        }
        if ui
            .selectable_label(sort.descending, "↓ 由大到小（Z→A、新→舊）")
            .clicked()
        {
            sort.descending = true;
        }
    })
    .response
    .on_hover_text("改變資料夾裡圖片的順序");
}

#[derive(Clone, Copy, PartialEq)]
enum WindowButton {
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// 跟 Windows 標題列一樣的最小化、最大化／還原、關閉按鈕，用線畫，不靠圖示字型
fn window_button(ui: &mut Ui, kind: WindowButton, dark: bool) -> Response {
    let size = vec2(32., 32.);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());

    if response.hovered() {
        let fill = if kind == WindowButton::Close {
            CLOSE_HOVER
        } else {
            bar_highlight(dark, false)
        };
        ui.painter().rect_filled(rect, 0., fill);
    }
    let color = if response.hovered() && kind == WindowButton::Close {
        WHITE
    } else {
        TEXT.in_theme(dark)
    };
    let stroke = Stroke::new(1., color);
    let c = rect.center();
    let h = 5.;
    let painter = ui.painter();
    match kind {
        WindowButton::Minimize => {
            painter.line_segment([c + vec2(-h, 0.), c + vec2(h, 0.)], stroke);
        }
        WindowButton::Maximize => {
            painter.rect_stroke(
                Rect::from_center_size(c, vec2(2. * h, 2. * h)),
                0.,
                stroke,
                StrokeKind::Inside,
            );
        }
        WindowButton::Restore => {
            let front = Rect::from_min_size(c + vec2(-h, -h + 2.), vec2(2. * h - 2., 2. * h - 2.));
            painter.rect_stroke(front, 0., stroke, StrokeKind::Inside);
            // 後面那個只露出上面和右邊
            painter.line_segment([c + vec2(-h + 2., -h + 2.), c + vec2(-h + 2., -h)], stroke);
            painter.line_segment([c + vec2(-h + 2., -h), c + vec2(h, -h)], stroke);
            painter.line_segment([c + vec2(h, -h), c + vec2(h, h - 2.)], stroke);
            painter.line_segment([c + vec2(h, h - 2.), c + vec2(h - 2., h - 2.)], stroke);
        }
        WindowButton::Close => {
            painter.line_segment([c + vec2(-h, -h), c + vec2(h, h)], stroke);
            painter.line_segment([c + vec2(-h, h), c + vec2(h, -h)], stroke);
        }
    }
    response
}

/// 沒有系統標題列時，工具列右上角畫最小化、最大化／還原、關閉
pub(super) fn window_buttons(ui: &mut Ui, ctx: &Context, dark: bool) {
    let maximized = ctx.input(|i| i.viewport().maximized).unwrap_or(false);
    if window_button(ui, WindowButton::Minimize, dark)
        .on_hover_text("最小化")
        .clicked()
    {
        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
    }
    let (kind, tip) = if maximized {
        (WindowButton::Restore, "還原")
    } else {
        (WindowButton::Maximize, "最大化")
    };
    if window_button(ui, kind, dark).on_hover_text(tip).clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }
    if window_button(ui, WindowButton::Close, dark)
        .on_hover_text("關閉程式")
        .clicked()
    {
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
}

/// 從工具列轉向：打開編輯面板，在那裡存檔
fn rotate_from_bar(state: &mut OculanteState, clockwise: bool) {
    state.persistent_settings.edit_enabled = true;
    let edit = &mut state.edit_state;
    crate::ui::simple_edit::rotate(&mut edit.image_op_stack, &mut edit.simple, clockwise);
    state.reset_image = true;
}

/// A magnification step must never jump in the opposite direction.
fn stepped_zoom(cur: f32, up: bool) -> Option<f32> {
    const STEP: f32 = 1.25;
    const MAX: f32 = 40.0;
    const MIN: f32 = 0.01;
    if !cur.is_finite() || cur <= 0. {
        return None;
    }
    match up {
        true if cur < MAX => Some((cur * STEP).min(MAX)),
        false if cur > MIN => Some((cur / STEP).max(MIN)),
        _ => None,
    }
}

#[cfg(test)]
mod toolbar_zoom_tests {
    use super::stepped_zoom;
    #[test]
    fn no_reverse_jump_on_tiny_or_oversized_fit() {
        assert_eq!(stepped_zoom(0.001, false), None);
        let next = stepped_zoom(0.001, true).unwrap();
        assert!(next > 0.001 && next < 0.002);
        assert_eq!(stepped_zoom(39.9, true), Some(40.));
        assert_eq!(stepped_zoom(41., true), None);
        assert_eq!(stepped_zoom(0.011, false), Some(0.01));
        for bad in [f32::NAN, 0., -1., f32::INFINITY] {
            assert_eq!(stepped_zoom(bad, false), None);
            assert_eq!(stepped_zoom(bad, true), None);
        }
    }
    #[test]
    fn one_zoom_step_each_way_recovers_original() {
        assert_eq!(
            stepped_zoom(stepped_zoom(1., true).unwrap(), false),
            Some(1.)
        );
    }
}

pub(crate) fn open_picture(ui: &mut Ui, state: &mut OculanteState) {
    let ctx = ui.ctx().clone();
    state.filebrowser_last_dir = if ctx.input(|i| i.modifiers.shift) {
        BrowserDir::CurrentImageDir
    } else {
        BrowserDir::LastOpenDir
    };

    #[cfg(feature = "file_open")]
    browse_for_image_path(state);
    #[cfg(not(feature = "file_open"))]
    {
        use crate::filebrowser::BrowserState;

        let path_override = state.filebrowser_path();
        BrowserState::check_refresh_entries(ui, state.filebrowser_last_dir, Some(&path_override));
        ui.ctx()
            .data_mut(|w| w.insert_temp(Id::new(crate::filebrowser::START_PATH_ID), path_override));

        crate::ui::open_popup(ui.ctx(), Id::new(window_id::OPEN));
        ctx.request_repaint();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Action {
    Open,
    Prev,
    Next,
    Replay,
    Repeat,
    Fit,
    Smaller,
    Actual,
    Larger,
    Edit,
    Info,
    Full,
    /// 釘選控制列：釘住就一直顯示，不自動淡出
    Pin,
    More,
}
use self::Action::*;

const ROW: [Action; 14] = [
    Open, Prev, Next, Replay, Repeat, Fit, Smaller, Actual, Larger, Edit, Info, Full, Pin, More,
];
/// 只有動圖才有的按鈕
const ANIM: [Action; 2] = [Replay, Repeat];
const FILES: [Action; 3] = [Open, Prev, Next];
const WINDOW: [Action; 1] = [Full];
const VIEW: [Action; 5] = [Fit, Smaller, Actual, Larger, Info];
const EDIT: [Action; 1] = [Edit];
/// 收起來時，「更多」選單裡有「釘選控制列」可以勾（只有測試拿來核對）
#[cfg(test)]
const PIN: [Action; 1] = [Pin];

pub(super) fn percent(scale: f32) -> String {
    let pct = scale * 100.;
    if !scale.is_finite() || scale <= 0. {
        "—".into()
    } else if pct >= 10. {
        format!("{pct:.0}%")
    } else if pct >= 0.01 {
        format!("{pct:.2}%")
    } else {
        "<0.01%".into()
    }
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Open => "開啟",
            Prev => CARET_LEFT,
            Next => CARET_RIGHT,
            Replay => "重播",
            Repeat => "重複",
            Fit => "看整張",
            Smaller => "−",
            Actual => "0000%",
            Larger => "+",
            Edit => "編輯",
            Info => INFO,
            Full => ARROWS_OUT_SIMPLE,
            // 圖釘是畫出來的，這個字只用來量寬度
            Pin => "釘",
            More => "更多",
        }
    }
    fn description(self) -> (&'static str, Option<crate::shortcuts::InputEvent>) {
        match self {
            Open => ("開啟圖片（按住 Shift 從目前資料夾開始）", Some(Browse)),
            Prev => ("上一張", Some(PreviousImage)),
            Next => ("下一張", Some(NextImage)),
            Replay => ("從第一格重播", Some(ReplayAnimation)),
            Repeat => ("重複播放：播完從頭再播", Some(RepeatAnimation)),
            Fit => ("看整張", Some(ResetView)),
            Smaller => ("縮小", Some(ZoomOut)),
            Actual => ("原始大小 100%", Some(ZoomActualSize)),
            Larger => ("放大", Some(ZoomIn)),
            Edit => ("編輯圖片", Some(EditMode)),
            Info => ("圖片資訊", Some(InfoMode)),
            Full => ("切換全螢幕", Some(Fullscreen)),
            Pin => ("釘選控制列", None),
            More => ("更多操作與偏好設定", None),
        }
    }
    fn enabled(self, s: &OculanteState) -> bool {
        match self {
            Open | Full | Pin | More => true,
            Prev | Next => s.scrubber.can_step(self == Next),
            Replay | Repeat => s.animated,
            Smaller | Larger => {
                s.current_image.is_some()
                    && stepped_zoom(s.image_geometry.scale, self == Larger).is_some()
            }
            _ => s.current_image.is_some(),
        }
    }
    fn run(self, ui: &mut Ui, s: &mut OculanteState) {
        match self {
            Open => open_picture(ui, s),
            Prev => prev_image(s),
            Next => next_image(s),
            Replay => {
                s.replay_requested = true;
                ui.ctx().request_repaint();
            }
            Repeat => {
                s.toggle_animation_repeat();
                ui.ctx().request_repaint();
            }
            Fit => s.reset_image = true,
            Smaller | Actual | Larger => {
                let z = if self == Actual {
                    Some(1.)
                } else {
                    stepped_zoom(s.image_geometry.scale, self == Larger)
                };
                if let Some(z) = z {
                    set_zoom(z, None, s);
                    s.reset_image = false;
                }
            }
            Edit => s.persistent_settings.edit_enabled ^= true,
            Info => s.persistent_settings.info_enabled ^= true,
            Full => toggle_fullscreen(ui.ctx(), s),
            Pin => s.persistent_settings.pin_controls ^= true,
            More => unreachable!(),
        }
    }
    fn font(self) -> FontId {
        FontId::proportional(
            if matches!(self, Prev | Next | Full | Smaller | Larger | Info) {
                18.
            } else {
                15.
            },
        )
    }
    fn group(self) -> u8 {
        match self {
            Open | Prev | Next => 0,
            Replay | Repeat => 4,
            Fit | Smaller | Actual | Larger => 1,
            Edit | Info => 2,
            Full | Pin | More => 3,
        }
    }
}

/// 控制列上有哪些按鈕：重播、重複只在動圖時出現
fn row_actions(animated: bool) -> Vec<Action> {
    ROW.into_iter()
        .filter(|a| animated || !ANIM.contains(a))
        .collect()
}

// 先量一次，再整組收合。極窄時保留「更多」，其餘操作也能從選單進入。
fn layout_row(
    rect: Rect,
    animated: bool,
    measure: impl Fn(Action, &str) -> f32,
) -> Vec<(Action, Rect)> {
    let actions = row_actions(animated);
    let mut items: Vec<_> = actions
        .iter()
        .map(|&a| {
            let mut w = measure(a, a.label());
            if a == Actual {
                w = w.max(measure(a, "<0.01%"));
            }
            (a, (w.ceil() + 12.).max(32.))
        })
        .collect();
    let mut row = Vec::with_capacity(actions.len());
    for removed in [
        &[][..],
        &[Pin],
        &[Info],
        &[Smaller, Larger],
        &ANIM,
        &[Fit],
        &[Edit],
        &[Actual],
        &[Full],
        &[Prev, Next],
        &[Open],
    ] {
        items.retain(|(a, _)| !removed.contains(a));
        row.clear();
        let mut x = rect.left();
        let mut last = None;
        for &(a, w) in &items {
            if let Some(group) = last {
                x += if group == a.group() { 4. } else { 16. };
            }
            last = Some(a.group());
            row.push((
                a,
                Rect::from_min_size(pos2(x, rect.center().y - 16.), vec2(w, 32.)),
            ));
            x += w;
        }
        if x <= rect.right() || items.len() == 1 {
            let dx = (rect.right() - x) * 0.5;
            for (_, r) in &mut row {
                *r = r.translate(vec2(dx, 0.)).intersect(rect);
            }
            return row;
        }
    }
    unreachable!()
}

// 固定列先配置按鈕，等編輯結果與畫布尺寸就緒才填倍率。
pub(crate) struct ZoomLabel(Painter, Pos2, Color32);

impl ZoomLabel {
    pub(crate) fn paint(self, scale: f32) {
        self.0.text(self.1, Align2::CENTER_CENTER, percent(scale), Actual.font(), self.2);
    }
}

pub(super) fn controls(ui: &mut Ui, rect: Rect, s: &mut OculanteState, dark: bool) -> Option<ZoomLabel> {
    let row = layout_row(rect, s.animated, |a, t| {
        ui.painter()
            .layout_no_wrap(t.into(), a.font(), WHITE)
            .size()
            .x
    });
    let mut zoom = None;
    for &(a, r) in &row {
        let enabled = a.enabled(s);
        let response = ui.interact(
            r,
            ui.id().with(a),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let selected = (a == Edit && s.persistent_settings.edit_enabled)
            || (a == Info && s.persistent_settings.info_enabled)
            || (a == Repeat && s.animation_repeats())
            || (a == Pin && s.persistent_settings.pin_controls);
        let mut color = TEXT.in_theme(dark);
        if selected {
            let (bg, fg) = selected_colors(accent_color(ui.ctx()), dark);
            ui.painter().rect_filled(r, 3., bg);
            color = fg;
        } else if enabled
            && (response.hovered() || response.has_focus() || response.is_pointer_button_down_on())
        {
            ui.painter().rect_filled(
                r,
                3.,
                bar_highlight(dark, response.is_pointer_button_down_on()),
            );
        }
        if !enabled {
            color = opacity(color, Opacity::Half);
        }
        let painter = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
        if a == Actual {
            zoom = Some(ZoomLabel(painter, r.center(), color));
        } else if a == Pin {
            paint_pin(&painter, r.center(), color, selected);
        } else {
            painter.text(r.center(), Align2::CENTER_CENTER, a.label(), a.font(), color);
        }
        let update = a == More && s.available_update().is_some();
        if update {
            // 有新版時「更多」右上角加個小點，選單第一項就是新版
            ui.painter().with_clip_rect(r).circle_filled(
                r.right_top() + vec2(-5., 5.),
                2.5,
                accent_color(ui.ctx()),
            );
        }
        let (mut desc, key) = a.description();
        if update {
            desc = "更多操作與偏好設定（有新版）";
        }
        if a == Edit && selected {
            desc = "收合編輯面板";
        }
        if a == Full && ui.ctx().input(|i| i.viewport().fullscreen == Some(true)) {
            desc = "離開全螢幕（Esc）";
        }
        if a == Pin && selected {
            desc = "取消釘選（控制列會自動淡出）";
        }
        if a == Repeat {
            desc = if selected {
                "重複播放：開（播完從頭再播）"
            } else {
                "重複播放：關（播完停在最後一格）"
            };
        }
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, desc));
        let response = if let Some(key) = key {
            tooltip(
                response,
                desc,
                &lookup(&s.persistent_settings.shortcuts, &key),
                ui,
            )
        } else {
            response.on_hover_text(desc)
        };
        if a == More {
            if ui.is_enabled() {
                more_menu(&response, s, &row);
            }
        } else if ui.is_enabled() && enabled && response.clicked() {
            a.run(ui, s);
        }
    }
    zoom
}

/// 圖釘圖示：釘住時實心，沒釘時空心
fn paint_pin(painter: &Painter, center: Pos2, color: Color32, pinned: bool) {
    let p = |x: f32, y: f32| center + vec2(x, y);
    let stroke = Stroke::new(1.5, color);
    let body = vec![p(-3.5, -7.), p(3.5, -7.), p(3.5, -5.5), p(4.5, 1.), p(-4.5, 1.), p(-3.5, -5.5)];
    if pinned {
        painter.add(Shape::convex_polygon(body, color, Stroke::NONE));
    } else {
        painter.add(Shape::closed_line(body, stroke));
    }
    painter.line_segment([p(-6., 1.), p(6., 1.)], stroke);
    painter.line_segment([p(0., 1.), p(0., 8.)], stroke);
}

fn menu_actions(ui: &mut Ui, state: &mut OculanteState, actions: &[Action], row: &[(Action, Rect)]) {
    for &a in actions {
        if row.iter().any(|(visible, _)| *visible == a)
            || (state.current_image.is_none() && !a.enabled(state))
            || (a == Info && state.persistent_settings.zen_mode)
        {
            continue;
        }
        if a == Repeat {
            let mut on = state.animation_repeats();
            if ui
                .checkbox(&mut on, "重複播放")
                .on_hover_text(format!(
                    "播完從頭再播（{}）",
                    lookup(&state.persistent_settings.shortcuts, &RepeatAnimation)
                ))
                .changed()
            {
                a.run(ui, state);
            }
            continue;
        }
        let (mut title, key) = a.description();
        if a == Edit && state.persistent_settings.edit_enabled {
            title = "收合編輯面板";
        }
        if a == Open {
            title = "瀏覽檔案";
        }
        let label = match a {
            Fit => format!("{MOVE} {title}"),
            Actual => format!("{FRAME} {title}"),
            _ => title.to_owned(),
        };
        let mut b = Button::new(label);
        if let Some(k) = key {
            b = b.shortcut_text(lookup(&state.persistent_settings.shortcuts, &k));
        }
        if ui.add_enabled(a.enabled(state), b).clicked() {
            a.run(ui, state);
            ui.close();
        }
    }
}

/// 用瀏覽器開 Release 頁，不卡畫面
pub(super) fn open_release_page(url: String) {
    std::thread::spawn(move || {
        _ = open::that(url);
    });
}

pub(super) fn more_menu(response: &Response, state: &mut OculanteState, row: &[(Action, Rect)]) {
    let ctx = response.ctx.clone();
    let width = (ctx.content_rect().width() - 24.).clamp(72., 226.);
    Popup::menu(response).width(width).show(|ui| {
        let screen = ctx.content_rect();
        let room = (response.rect.top() - screen.top()).max(screen.bottom() - response.rect.bottom());
        let height = (room - ui.spacing().menu_margin.sum().y - 4.).max(32.);
        // 最多 17 個常駐項目加上收起的按鈕，另留分隔線和子選單的高度。
        let update = state.available_update();
        let rows = if state.current_image.is_some() {
            17 + row_actions(state.animated)
                .len()
                .saturating_sub(row.len().max(1))
        } else {
            15
        } + usize::from(update.is_some());
        // 彈出選單預設最高 400，不放寬的話視窗再高也要捲動。
        ui.set_max_height(height);
        ui.spacing_mut().item_spacing.y = 1.;
        ui.spacing_mut().interact_size.y = ((height - 64.) / rows as f32 - 1.).clamp(20., 28.);
        ScrollArea::vertical()
            .min_scrolled_height(0.)
            .max_height(height)
            .show(ui, |ui| {
                ui.set_min_width(width - 16.);
                if let Some(release) = &update {
                    if ui
                        .button(format!("有新版 {}", release.version.label()))
                        .on_hover_text("開啟 GitHub 的下載頁，不會自動安裝")
                        .clicked()
                    {
                        open_release_page(release.url());
                        ui.close();
                    }
                    ui.separator();
                }
                recent_button(ui, state);
                // 最近開啟的圖示按鈕會加高內距，別讓它影響其餘項目。
                ui.spacing_mut().button_padding.y = 1.;
                if state.current_path.is_some() {
                    sort_menu(ui, state);
                }
                menu_actions(ui, state, &FILES, row);
                if state.animated {
                    menu_actions(ui, state, &ANIM, row);
                }
                ui.separator();
                menu_actions(ui, state, &VIEW, row);
                menu_actions(ui, state, &WINDOW, row);
                if ui
                    .checkbox(
                        &mut state.always_on_top,
                        format!("{ARROW_LINE_UP} 視窗置頂"),
                    )
                    .changed()
                {
                    ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if state.always_on_top {
                        WindowLevel::AlwaysOnTop
                    } else {
                        WindowLevel::Normal
                    }));
                }
                ui.checkbox(&mut state.persistent_settings.show_scrub_bar, "圖片位置列");
                ui.checkbox(
                    &mut state.persistent_settings.pin_controls,
                    "釘選控制列",
                )
                .on_hover_text("控制列一直顯示，不自動淡出");
                if ui
                    .button(if state.persistent_settings.zen_mode {
                        "離開禪模式"
                    } else {
                        "禪模式"
                    })
                    .clicked()
                {
                    toggle_zen_mode(state, &ctx);
                    ui.close();
                }
                if state.current_image.is_some() && !state.persistent_settings.zen_mode {
                    ui.separator();
                    menu_actions(ui, state, &EDIT, row);
                    if ui
                        .add_enabled(simple_edit::can_quick_crop(state), Button::new("拉框裁切"))
                        .clicked()
                    {
                        simple_edit::quick_crop(&ctx, state);
                        ctx.request_repaint();
                        ui.close();
                    }
                    for (title, clockwise) in [("向左轉", false), ("向右轉", true)] {
                        if ui
                            .button(title)
                            .on_hover_text("預覽轉向，存檔後才會修改檔案")
                            .clicked()
                        {
                            rotate_from_bar(state, clockwise);
                            ctx.request_repaint();
                            ui.close();
                        }
                    }
                }
                ui.separator();
                if let Some(img) = effective_image(state)
                    && ui.button(format!("{COPY} 複製圖片")).clicked()
                {
                    clipboard_copy(img);
                    state.send_message_info("已複製圖片");
                    ui.close();
                }
                if let Some(path) = &state.current_path
                    && ui.button(format!("{FILE} 複製檔案路徑")).clicked()
                {
                    clipboard_copy_path(path);
                    state.send_message_info("已複製路徑");
                    ui.close();
                }
                if ui
                    .button(format!("{CLIPBOARD} 貼上圖片"))
                    .on_hover_text("從剪貼簿貼上圖片")
                    .clicked()
                {
                    match clipboard_to_image() {
                        Ok(img) => {
                            state.current_path = None;
                            // Stop in the event that an animation is running
                            state.player.stop();
                            _ = state
                                .player
                                .image_sender
                                .send(crate::utils::Frame::new_still(img));
                            ctx.request_repaint();
                            // Since pasted data has no path, make sure it's not set
                            state.send_message_info("已貼上圖片");
                        }
                        Err(e) => state.send_message_err(&e.to_string()),
                    }
                    ui.close();
                }

                ui.separator();
                if state.current_path.is_some()
                    && ui
                        .button(format!("{PLACEHOLDER} 從清單移除這張"))
                        .on_hover_text("跳到下一張，這張先不看。不會刪除檔案。")
                        .clicked()
                {
                    clear_image(state);
                    ui.close();
                }

                if state.current_image.is_some() {
                    if ui
                        .button("關閉圖片")
                        .on_hover_text("保留原檔，回到開啟畫面")
                        .clicked()
                    {
                        close_image(state);
                        ui.close();
                    }
                    if state.current_path.is_some() {
                        let action = if DELETE_TO_TRASH {
                            "移到資源回收筒…"
                        } else {
                            "刪除檔案…"
                        };
                        if ui.button(format!("{TRASH} {action}")).clicked() {
                            request_delete_current_file(ui.ctx(), state);
                            ui.close();
                        }
                    }
                    ui.separator();
                }
                if ui.button(format!("{GEAR} 偏好設定")).clicked() {
                    state.settings_enabled = !state.settings_enabled;
                    ui.close();
                }

                if ui.button(format!("{EXIT} 結束程式")).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
    });
}

pub(super) fn recent_button(ui: &mut Ui, state: &mut OculanteState) {
    ui.styled_menu_button(format!("{CLOCK} 最近開啟"), |ui| {
        ScrollArea::vertical().max_height(300.).show(ui, |ui| {
            ui.set_max_width(250.0);
            if state.volatile_settings.recent_images.is_empty() {
                ui.label("還沒有開過圖片");
            } else {
                for r in &state.volatile_settings.recent_images.clone() {
                    let ext = r
                        .extension()
                        .map(|e| e.to_string_lossy().to_uppercase())
                        .unwrap_or_default();
                    let filename = r
                        .file_stem()
                        .map(|f| f.to_string_lossy().to_string())
                        .unwrap_or_default();

                    let res = ui.horizontal(|ui| {
                        let (background, text) = selection_colors(ui);
                        let (_, icon_rect) = ui.allocate_space(Vec2::splat(24.));
                        ui.painter().rect(
                            icon_rect,
                            4.0,
                            background,
                            Stroke::NONE,
                            StrokeKind::Inside,
                        );
                        ui.painter().text(
                            icon_rect.center(),
                            Align2::CENTER_CENTER,
                            &ext,
                            FontId::proportional(9.),
                            text,
                        );
                        ui.add(
                            egui::Button::new(RichText::new(&filename))
                                .min_size(vec2(210.0, 0.0))
                                .truncate(),
                        )
                        .clicked()
                    });

                    if res.inner {
                        state.load(r);
                        ui.close();
                    }
                }
                ui.separator();
                if ui
                    .add(
                        egui::Button::new(RichText::new("清除紀錄"))
                            .min_size(vec2(210.0, 0.0))
                            .truncate(),
                    )
                    .clicked()
                {
                    state.volatile_settings.recent_images.clear();
                    ui.close();
                }
            }
        });
    });
}

/// 圖釘按鈕：按一下釘住、再按一下取消，預設不釘
#[test]
fn the_pin_button_toggles_pinned_controls() {
    let ctx = Context::default();
    let mut s = OculanteState::default();
    s.persistent_settings = Default::default();
    assert!(!s.persistent_settings.pin_controls);
    let mut output = ctx.run_ui(RawInput::default(), |ui| {
        assert!(Pin.enabled(&s));
        Pin.run(ui, &mut s);
        assert!(s.persistent_settings.pin_controls);
        Pin.run(ui, &mut s);
        assert!(!s.persistent_settings.pin_controls);
    });
    output.textures_delta.clear();
    // 寬的控制列上看得到圖釘
    let mut output = ctx.run_ui(RawInput::default(), |ui| {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(836., 32.));
        let row = layout_row(rect, false, |a, t| {
            ui.painter().layout_no_wrap(t.into(), a.font(), WHITE).size().x
        });
        assert!(row.iter().any(|(a, _)| *a == Pin));
    });
    output.textures_delta.clear();
}

#[test]
fn measured_controls_never_overlap_or_lose_actions() {
    let ctx = Context::default();
    let mut output = ctx.run_ui(RawInput::default(), |ui| {
        for (width, animated) in [320.0_f32, 480., 720., 1024., 1920.]
            .into_iter()
            .flat_map(|w| [(w, false), (w, true)])
        {
            for scale in [1., 1.25, 1.5, 2.] {
                let rect = Rect::from_min_size(
                    Pos2::ZERO,
                    vec2((width / scale - 24.0_f32).min(860.) - 20., 32.),
                );
                let row = layout_row(rect, animated, |a, t| {
                    ui.painter()
                        .layout_no_wrap(t.into(), a.font(), WHITE)
                        .size()
                        .x
                });
                assert!(
                    row.iter()
                        .all(|(_, r)| r.is_positive() && rect.contains_rect(*r))
                );
                assert!(
                    row.windows(2)
                        .all(|pair| pair[0].1.right() <= pair[1].1.left())
                );
                let visible = |a| row.iter().any(|(b, _)| *b == a);
                assert!(visible(More));
                if width / scale >= 320. {
                    assert!([Open, Prev, Next, Full].into_iter().all(visible));
                }
                // 靜態圖不顯示重播、重複
                if !animated {
                    assert!(!visible(Replay) && !visible(Repeat));
                }
                assert_eq!(visible(Replay), visible(Repeat));
                for action in row_actions(animated) {
                    assert!(
                        visible(action)
                            || [&FILES[..], &VIEW, &EDIT, &WINDOW, &ANIM, &PIN]
                                .iter()
                                .any(|group| group.contains(&action)),
                        "{action:?} missing at {width} / {scale}"
                    );
                }
                assert_eq!(visible(Smaller), visible(Larger));
                // 圖釘最先收起來，它還在就表示全部都在
                if visible(Pin) {
                    assert_eq!(row.len(), row_actions(animated).len());
                }
            }
        }
    });
    output.textures_delta.clear();
}
