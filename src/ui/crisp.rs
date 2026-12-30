//! Sharp borders: egui 0.29 leaves boxes and lines at fractions of a pixel, so
//! a 1 px border spreads over two and each side comes out of a different
//! strength. It also paints a translucent border twice on the top and on the
//! left of a box that has a fill. At the end of every pass the shapes move to the pixels of the
//! screen, whatever its scale.
use egui::layers::ShapeIdx;
use egui::epaint::RectShape;
use egui::{Color32, LayerId, Order, Pos2, Rect, Rounding, Shape, Stroke};

pub fn install(ctx: &egui::Context) {
    ctx.on_end_pass("crisp borders", std::sync::Arc::new(sharpen));
}

fn sharpen(ctx: &egui::Context) {
    let ppp = ctx.pixels_per_point();
    let mut layers: Vec<LayerId> = ctx.memory(|m| m.layer_ids().collect());
    // panels and painters that are not in an area
    layers.push(LayerId::background());
    layers.push(LayerId::debug());
    layers.sort_by_key(|l| (l.order as usize, l.id.value()));
    layers.dedup();
    ctx.graphics_mut(|g| {
        for layer in layers.into_iter().filter(|l| l.order != Order::Debug) {
            let Some(list) = g.get_mut(layer) else { continue };
            for i in 0..list.next_idx().0 {
                list.mutate_shape(ShapeIdx(i), |s| {
                    let clip = s.clip_rect;
                    snap(&mut s.shape, clip, ppp);
                });
            }
        }
    });
}

fn px(v: f32, ppp: f32) -> f32 {
    (v * ppp).round() / ppp
}

/// Whole pixels, one at least.
fn snap_stroke(s: Stroke, ppp: f32) -> Stroke {
    if s.width <= 0.0 { s } else { Stroke::new((s.width * ppp).round().max(1.0) / ppp, s.color) }
}

/// The border is drawn around the box: on the side where the box touches the
/// edge of the visible area it would be cut away, so it goes inside.
fn keep_inside(r: &mut RectShape, clip: Rect, ppp: f32) {
    let w = r.stroke.width;
    let clip = Rect::from_min_max(Pos2::new(px(clip.min.x, ppp), px(clip.min.y, ppp)), Pos2::new(px(clip.max.x, ppp), px(clip.max.y, ppp)));
    let e = 0.01;
    let cut = |inside: f32| if inside > -e && inside < w - e { w - inside.max(0.0) } else { 0.0 };
    let before = r.rect;
    r.rect.min.x += cut(before.min.x - clip.min.x);
    r.rect.min.y += cut(before.min.y - clip.min.y);
    r.rect.max.x -= cut(clip.max.x - before.max.x);
    r.rect.max.y -= cut(clip.max.y - before.max.y);
    if r.rect != before {
        let less = |c: f32| (c - w).max(0.0);
        r.rounding = Rounding { nw: less(r.rounding.nw), ne: less(r.rounding.ne), sw: less(r.rounding.sw), se: less(r.rounding.se) };
    }
}

fn snap(shape: &mut Shape, clip: Rect, ppp: f32) {
    match shape {
        Shape::Vec(all) => all.iter_mut().for_each(|s| snap(s, clip, ppp)),
        // not the shadows, nor the pictures
        Shape::Rect(r) if r.blur_width == 0.0 && !r.uv.is_positive() && r.rect.is_finite() && r.rect.is_positive() => {
            let min = Pos2::new(px(r.rect.min.x, ppp), px(r.rect.min.y, ppp));
            let one = 1.0 / ppp;
            let max = Pos2::new(px(r.rect.max.x, ppp).max(min.x + one), px(r.rect.max.y, ppp).max(min.y + one));
            r.rect = Rect::from_min_max(min, max);
            if r.stroke.is_empty() {
                return;
            }
            r.stroke = snap_stroke(r.stroke, ppp);
            let w = r.stroke.width;
            if r.rect.width() > 4.0 * w && r.rect.height() > 4.0 * w {
                keep_inside(r, clip, ppp);
            }
            // the fill by itself, up to the middle of the border
            if r.fill != Color32::TRANSPARENT {
                let (mut fill, mut border) = (r.clone(), r.clone());
                fill.stroke = Stroke::NONE;
                fill.rect = r.rect.expand(w / 2.0);
                border.fill = Color32::TRANSPARENT;
                *shape = Shape::Vec(vec![Shape::Rect(fill), Shape::Rect(border)]);
            }
        }
        // separators and the like, not the lines of the drawings
        Shape::LineSegment { points: [a, b], stroke } if stroke.width > 0.0 && stroke.width <= 1.5 => {
            let (vertical, horizontal) = (a.x == b.x, a.y == b.y);
            if vertical == horizontal {
                return;
            }
            stroke.width = (stroke.width * ppp).round().max(1.0) / ppp;
            let half = stroke.width / 2.0;
            if vertical {
                a.x = px(a.x - half, ppp) + half;
                b.x = a.x;
            } else {
                a.y = px(a.y - half, ppp) + half;
                b.y = a.y;
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(v: f32, ppp: f32) -> bool {
        ((v * ppp) - (v * ppp).round()).abs() < 0.01
    }

    #[test]
    fn borders_on_whole_pixels() {
        let far = Rect::from_min_max(Pos2::new(-500.0, -500.0), Pos2::new(500.0, 500.0));
        for ppp in [1.0, 1.25, 1.333_333_4, 1.5, 1.666_666_6, 2.0] {
            let mut s = Shape::Vec(vec![
                Shape::Rect(egui::epaint::RectShape::new(Rect::from_min_max(Pos2::new(10.3, 7.6), Pos2::new(60.4, 27.1)), 8.0, Color32::BLACK, Stroke::new(1.0, Color32::WHITE))),
                Shape::line_segment([Pos2::new(3.0, 9.37), Pos2::new(90.0, 9.37)], Stroke::new(1.0, Color32::WHITE)),
            ]);
            snap(&mut s, far, ppp);
            let Shape::Vec(v) = &s else { unreachable!() };
            let Shape::Vec(b) = &v[0] else { unreachable!() };
            let (Shape::Rect(fill), Shape::Rect(r)) = (&b[0], &b[1]) else { unreachable!() };
            assert!(fill.stroke.is_empty() && fill.fill == Color32::BLACK && r.fill == Color32::TRANSPARENT);
            for x in [r.rect.min.x, r.rect.min.y, r.rect.max.x, r.rect.max.y, r.stroke.width] {
                assert!(whole(x, ppp), "{x} at {ppp}");
            }
            assert!(r.stroke.width * ppp > 0.99);
            assert!((r.rect.min.x - 10.3).abs() <= 0.51 / ppp && r.rounding == Rounding::same(8.0));
            let Shape::LineSegment { points, stroke } = &v[1] else { unreachable!() };
            assert!(whole(points[0].y - stroke.width / 2.0, ppp) && points[0].y == points[1].y);
        }
    }

    #[test]
    fn a_border_at_the_edge_is_not_cut() {
        let clip = Rect::from_min_max(Pos2::new(6.0, 0.0), Pos2::new(200.0, 100.0));
        let b = |x0: f32, x1: f32| {
            let mut s = Shape::Rect(egui::epaint::RectShape::new(Rect::from_min_max(Pos2::new(x0, 20.0), Pos2::new(x1, 40.0)), 8.0, Color32::BLACK, Stroke::new(1.0, Color32::WHITE)));
            snap(&mut s, clip, 1.0);
            let Shape::Vec(v) = s else { unreachable!() };
            let Shape::Rect(r) = &v[1] else { unreachable!() };
            (r.rect.min.x, r.rect.max.x)
        };
        assert_eq!(b(6.0, 30.0), (7.0, 30.0));
        assert_eq!(b(170.0, 200.0), (170.0, 199.0));
        assert_eq!(b(50.0, 80.0), (50.0, 80.0));
        assert_eq!(b(-20.0, 80.0), (-20.0, 80.0), "scrolled away: nothing to show");
    }

    #[test]
    fn applied_to_what_is_on_screen() {
        let ctx = egui::Context::default();
        install(&ctx);
        let frame = || {
            ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.painter().rect_stroke(Rect::from_min_max(Pos2::new(20.4, 30.4), Pos2::new(50.7, 60.7)), 4.0, Stroke::new(1.0, Color32::RED));
                });
                egui::Window::new("w").default_pos([100.3, 80.6]).show(ctx, |ui| ui.button("ok"));
            })
        };
        // a window is measured in the first one
        frame();
        let out = frame();
        fn borders(s: &Shape, n: &mut usize) {
            match s {
                Shape::Vec(v) => v.iter().for_each(|s| borders(s, n)),
                Shape::Rect(r) if !r.stroke.is_empty() => {
                    *n += 1;
                    assert!([r.rect.min.x, r.rect.min.y, r.rect.max.x, r.rect.max.y].iter().all(|v| whole(*v, 1.0)), "{:?}", r.rect);
                }
                _ => {}
            }
        }
        let mut n = 0;
        out.shapes.iter().for_each(|s| borders(&s.shape, &mut n));
        assert!(n >= 2, "{n}");
    }
}
