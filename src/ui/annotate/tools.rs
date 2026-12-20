//! The tools that draw annotations and the icons of their buttons.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// Selects and moves, draws nothing
    Select,
    Arrow,
    Line,
    Frame,
    Circle,
    Text,
    Pen,
    Redact,
    Spotlight,
    Counter,
    Stamp(Stamp),
    /// 用塗的馬賽克
    Mosaic,
}

impl Tool {
    /// Those that draw, a tile each
    #[cfg(test)]
    pub(super) const ALL: [Tool; 10] = [
        Tool::Arrow,
        Tool::Frame,
        Tool::Circle,
        Tool::Text,
        Tool::Pen,
        Tool::Line,
        Tool::Redact,
        Tool::Spotlight,
        Tool::Counter,
        Tool::Mosaic,
    ];

    /// 簡單編輯面板放的工具，照阿梓相簿
    pub(crate) const SIMPLE: [Tool; 6] = [
        Tool::Line,
        Tool::Arrow,
        Tool::Frame,
        Tool::Circle,
        Tool::Text,
        Tool::Mosaic,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Tool::Select => "選取",
            Tool::Arrow => "箭頭",
            Tool::Line => "直線",
            Tool::Frame => "方框",
            Tool::Circle => "圓框",
            Tool::Text => "文字",
            Tool::Pen => "畫筆",
            Tool::Redact => "遮蔽",
            Tool::Spotlight => "聚光",
            Tool::Counter => "編號",
            Tool::Mosaic => "馬賽克",
            Tool::Stamp(stamp) => stamp.name(),
        }
    }

    pub(super) fn hint(self) -> &'static str {
        match self {
            Tool::Select if cfg!(target_os = "macos") => {
                "點一下要改的東西，拖一個框選取框裡的，Cmd+A 全選"
            }
            Tool::Select => "點一下要改的東西，拖一個框選取框裡的，Ctrl+A 全選",
            Tool::Arrow => "從箭頭的尾巴拖到要指的地方，按住 Shift 每 15 度一格",
            Tool::Line => "拖出一條直線，按住 Shift 每 15 度一格",
            Tool::Frame => "拖出一個方框，按住 Shift 是正方形",
            Tool::Circle => "拖出一個圓框，按住 Shift 是正圓",
            Tool::Text => "點一下要放字的地方，點已經有的字可以改",
            Tool::Pen => "隨手畫",
            Tool::Redact => "拖一個框蓋住不想給人看的地方",
            Tool::Spotlight => "框出要看的地方，其他變暗，按住 Shift 是正方形",
            Tool::Counter => "點一下放下一個編號，拖曳決定大小",
            Tool::Mosaic => "用滑鼠塗過要打碼的地方",
            Tool::Stamp(_) => "點一下放圖示，拖曳決定大小，按右鍵換別的圖示",
        }
    }

    pub(super) fn icon(self) -> Icon {
        match self {
            Tool::Select => Icon::Mouse,
            Tool::Arrow => Icon::Arrow,
            Tool::Line => Icon::Line,
            Tool::Frame => Icon::Frame,
            Tool::Circle => Icon::Circle,
            Tool::Text => Icon::Text,
            Tool::Pen => Icon::Pen,
            Tool::Redact => Icon::Pixelate,
            Tool::Spotlight => Icon::Spotlight,
            Tool::Counter => Icon::Counter,
            Tool::Mosaic => Icon::Mosaic,
            Tool::Stamp(stamp) => Icon::Stamp(stamp),
        }
    }
}

/// What the button of a tool or of a way to hide shows
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Icon {
    Mouse,
    Arrow,
    Line,
    Frame,
    Circle,
    Text,
    Pen,
    Pixelate,
    Fill,
    Spotlight,
    Counter,
    Stamp(Stamp),
    /// 塗抹馬賽克：斜斜一條格子
    Mosaic,
    /// 實心的圓
    FilledCircle,
}

/// Draws an icon in the middle of `rect`, in lines as thick as those of the icon
/// font, `scale` times as large
pub(super) fn paint_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    icon: Icon,
    color: Color32,
    scale: f32,
) {
    // in a box of 16 by 16
    let at = |x: f32, y: f32| rect.center() + egui::vec2(x - 8., y - 8.) * scale;
    let stroke = Stroke::new(1.6 * scale, color);
    let square = egui::Rect::from_min_max(at(2.5, 3.5), at(13.5, 12.5));
    match icon {
        Icon::Mouse => {
            painter.text(
                at(8., 8.),
                egui::Align2::CENTER_CENTER,
                crate::icons::MOUSE,
                egui::FontId::proportional(14. * scale),
                color,
            );
        }
        Icon::Arrow => {
            painter.line_segment([at(2.5, 13.5), at(13., 3.)], stroke);
            painter.add(egui::Shape::line(
                vec![at(7., 3.), at(13., 3.), at(13., 9.)],
                stroke,
            ));
            for end in [at(2.5, 13.5), at(7., 3.), at(13., 3.), at(13., 9.)] {
                painter.circle_filled(end, stroke.width / 2., color);
            }
        }
        Icon::Line => {
            let ends = [at(2.5, 13.5), at(13.5, 2.5)];
            painter.line_segment(ends, stroke);
            for end in ends {
                painter.circle_filled(end, stroke.width / 2., color);
            }
        }
        Icon::Frame => {
            painter.rect_stroke(square, 1., stroke, egui::StrokeKind::Middle);
        }
        Icon::Circle => {
            painter.circle_stroke(at(8., 8.), 5.8 * scale, stroke);
        }
        Icon::Text => {
            painter.text(
                at(8., 8.),
                egui::Align2::CENTER_CENTER,
                "Aa",
                egui::FontId::proportional(13. * scale),
                color,
            );
        }
        Icon::Pen => {
            painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
                [at(2., 12.), at(5., 0.), at(10., 17.), at(14., 4.)],
                false,
                TRANSPARENT,
                stroke,
            ));
        }
        Icon::Pixelate => {
            // blocks of two shades, as a pixelated area
            for row in 0..3 {
                for column in 0..3 {
                    let shade = if (row + column) % 2 == 0 {
                        color
                    } else {
                        opacity(color, Opacity::Light)
                    };
                    let min = at(2. + column as f32 * 4., 2. + row as f32 * 4.);
                    painter.rect_filled(
                        egui::Rect::from_min_size(min, egui::vec2(4., 4.) * scale),
                        0.,
                        shade,
                    );
                }
            }
        }
        Icon::Fill => {
            painter.rect_filled(square, 1., color);
        }
        Icon::FilledCircle => {
            painter.circle_filled(at(8., 8.), 6.6 * scale, color);
        }
        Icon::Mosaic => {
            // 從左下往右上一條格子，像塗過一筆
            for (column, row) in [(0, 2), (1, 2), (1, 1), (2, 1), (2, 0), (3, 0)] {
                let shade = if (row + column) % 2 == 0 {
                    color
                } else {
                    opacity(color, Opacity::Light)
                };
                let min = at(1. + column as f32 * 3.5, 3. + row as f32 * 3.5);
                painter.rect_filled(
                    egui::Rect::from_min_size(min, egui::vec2(3.5, 3.5) * scale),
                    0.,
                    shade,
                );
            }
        }
        Icon::Counter => {
            painter.circle_stroke(at(8., 8.), 5.8 * scale, stroke);
            let thin = Stroke::new(1.4 * scale, color);
            painter.line_segment([at(8.6, 5.), at(8.6, 11.)], thin);
            painter.line_segment([at(8.6, 5.), at(6.8, 6.5)], thin);
        }
        Icon::Spotlight => {
            painter.rect_filled(square, 1., opacity(color, Opacity::Light));
            painter.circle_filled(at(8., 8.), 3.4 * scale, color);
        }
        Icon::Stamp(stamp) => {
            painter.text(
                at(8., 8.),
                egui::Align2::CENTER_CENTER,
                stamp.glyph(),
                egui::FontId::proportional(14. * scale),
                color,
            );
        }
    }
}
