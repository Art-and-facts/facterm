//! Small vector icons drawn with the painter (the bundled fonts lack most
//! symbol glyphs, and drawing keeps them crisp at any scale).

use egui::{Color32, Painter, Pos2, Shape, Stroke, pos2, vec2};

/// A filled chevron: pointing right (closed) or down (open).
pub fn chevron(p: &Painter, c: Pos2, open: bool, color: Color32) {
    let pts = if open {
        vec![
            pos2(c.x - 3.5, c.y - 2.0),
            pos2(c.x + 3.5, c.y - 2.0),
            pos2(c.x, c.y + 2.5),
        ]
    } else {
        vec![
            pos2(c.x - 2.0, c.y - 3.5),
            pos2(c.x + 2.5, c.y),
            pos2(c.x - 2.0, c.y + 3.5),
        ]
    };
    p.add(Shape::convex_polygon(pts, color, Stroke::NONE));
}

/// A folder outline, optionally with a small plus (new folder).
pub fn folder(p: &Painter, c: Pos2, color: Color32, plus: bool) {
    let s = Stroke::new(1.2, color);
    let body = egui::Rect::from_center_size(c + vec2(0.0, 1.0), vec2(12.0, 8.5));
    p.rect_stroke(body, 1.5, s, egui::StrokeKind::Middle);
    p.line_segment(
        [
            body.left_top() + vec2(0.5, 0.0),
            body.left_top() + vec2(4.0, -2.0),
        ],
        s,
    );
    p.line_segment(
        [
            body.left_top() + vec2(4.0, -2.0),
            body.left_top() + vec2(6.5, 0.0),
        ],
        s,
    );
    if plus {
        let m = body.center();
        p.line_segment([m - vec2(2.5, 0.0), m + vec2(2.5, 0.0)], s);
        p.line_segment([m - vec2(0.0, 2.5), m + vec2(0.0, 2.5)], s);
    }
}

/// A plus sign.
pub fn plus(p: &Painter, c: Pos2, color: Color32) {
    let s = Stroke::new(1.4, color);
    p.line_segment([c - vec2(5.0, 0.0), c + vec2(5.0, 0.0)], s);
    p.line_segment([c - vec2(0.0, 5.0), c + vec2(0.0, 5.0)], s);
}
