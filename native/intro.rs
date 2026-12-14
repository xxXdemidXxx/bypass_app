use std::f32::consts::TAU;
use tiny_skia::*;
pub const H: u32 = 470;
pub const LENGTH: f32 = 2.36;
pub const BEAR: &[u8] = include_bytes!("../assets/bear_icon.png");

fn color(v: u32) -> Color {
    Color::from_rgba8((v >> 16) as u8, (v >> 8) as u8, v as u8, 255)
}
fn paint(v: u32) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color(v));
    p
}
fn circle(pic: &mut Pixmap, x: f32, y: f32, r: f32, v: u32) {
    let mut path = PathBuilder::new();
    path.push_circle(x, y, r);
    pic.fill_path(
        &path.finish().unwrap(),
        &paint(v),
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}
fn stroke(pic: &mut Pixmap, path: PathBuilder, width: f32, v: u32) {
    let pen = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    pic.stroke_path(
        &path.finish().unwrap(),
        &paint(v),
        &pen,
        Transform::identity(),
        None,
    );
}
fn smooth(v: f32) -> f32 {
    let v = v.clamp(0., 1.);
    v * v * (3. - 2. * v)
}
fn shape(pic: &mut Pixmap, pts: &[(f32, f32)], ink: u32, opacity: f32, transform: Transform) {
    let mut path = PathBuilder::new();
    path.move_to(pts[0].0, pts[0].1);
    for &(x, y) in &pts[1..] {
        path.line_to(x, y);
    }
    path.close();
    let mut p = paint(ink);
    p.set_color_rgba8(
        (ink >> 16) as u8,
        (ink >> 8) as u8,
        ink as u8,
        (opacity * 255.) as u8,
    );
    pic.fill_path(
        &path.finish().unwrap(),
        &p,
        FillRule::Winding,
        transform,
        None,
    );
}
fn glow(pic: &mut Pixmap, x: f32, y: f32, r: f32, c: u32, alpha: f32) {
    let mut col = color(c);
    col.set_alpha(alpha);
    let mut p = Paint::default();
    let center = Point::from_xy(x, y);
    let mut edge = col;
    edge.set_alpha(0.);
    p.shader = RadialGradient::new(
        center,
        center,
        r,
        vec![GradientStop::new(0., col), GradientStop::new(1., edge)],
        SpreadMode::Pad,
        Transform::identity(),
    )
    .unwrap();
    pic.fill_rect(
        Rect::from_xywh(x - r, y - r, r * 2., r * 2.).unwrap(),
        &p,
        Transform::identity(),
        None,
    );
}

// Geometric mark from https://commons.wikimedia.org/wiki/File:RKN_site_logo_(2013-2021).svg
fn mark(pic: &mut Pixmap, x: f32, y: f32, angle: f32) {
    let tr = Transform::from_translate(-512., -512.)
        .post_scale(0.113, 0.113)
        .post_rotate(angle)
        .post_translate(x, y);
    let path = [
        (765.75, 167.57),
        (598.33, 0.),
        (425.5, 0.),
        (0., 425.5),
        (0., 598.5),
        (167.4, 765.91),
        (295.75, 637.56),
        (170.19, 512.),
        (512., 170.19),
        (637.56, 295.75),
    ];
    shape(pic, &path, 0x1e8ece, 1., tr);
    shape(
        pic,
        &[(512., 339.), (685., 512.), (512., 685.), (339., 512.)],
        0x0b4680,
        1.,
        tr,
    );
    shape(
        pic,
        &path.map(|(x, y)| (1024. - x, 1024. - y)),
        0x0b4680,
        1.,
        tr,
    );
}

// The emblem stays crisp while tumbling. The rim and the specular highlights
// use the same light source as the bear.
fn orb() -> Pixmap {
    let mut ball = Pixmap::new(240, 240).unwrap();
    let (x, y) = (120., 120.);
    circle(&mut ball, x, y, 86., 0x0d1e40);
    circle(&mut ball, x, y, 82., 0x2674bc);
    circle(&mut ball, x, y - 3., 80., 0x8febff);
    circle(&mut ball, x, y - 4., 75., 0x254375);
    let center = Point::from_xy(x - 22., y - 23.);
    let p = Paint {
        shader: RadialGradient::new(
            center,
            center,
            103.,
            vec![
                GradientStop::new(0., color(0xffffff)),
                GradientStop::new(0.7, color(0xe9f9ff)),
                GradientStop::new(1., color(0x9abff0)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap(),
        ..Default::default()
    };
    let mut core = PathBuilder::new();
    core.push_circle(x, y - 4., 72.);
    ball.fill_path(
        &core.finish().unwrap(),
        &p,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    mark(&mut ball, x, y - 4., 0.);
    let mut gleam = PathBuilder::new();
    gleam.move_to(56., 74.);
    gleam.quad_to(71., 50., 99., 44.);
    stroke(&mut ball, gleam, 5., 0xffffff);
    circle(&mut ball, 108., 42.5, 2.7, 0xffffff);
    let mut rim = PathBuilder::new();
    rim.move_to(165., 183.);
    rim.quad_to(187., 169., 194., 145.);
    stroke(&mut ball, rim, 3., 0x65caff);
    ball
}
fn draw(
    pic: &mut Pixmap,
    sprite: &Pixmap,
    anchor: (f32, f32),
    at: (f32, f32),
    scale: f32,
    angle: f32,
    opacity: f32,
) {
    let tr = Transform::from_translate(-anchor.0, -anchor.1)
        .post_scale(scale, scale)
        .post_rotate(angle)
        .post_translate(at.0, at.1);
    pic.draw_pixmap(
        0,
        0,
        sprite.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bilinear,
            opacity,
            ..Default::default()
        },
        tr,
        None,
    );
}
fn burst(pic: &mut Pixmap, x: f32, y: f32, s: f32, age: f32) {
    if !(0.0..0.37).contains(&age) {
        return;
    }
    let q = age / 0.37;
    let tr = Transform::identity();
    glow(pic, x, y, 145. * s, 0xffbb33, (1. - q).powi(4));
    for i in 0..21 {
        let a = TAU * i as f32 / 21. + 0.17;
        let ray = |len: f32, aa: f32| (x + aa.cos() * len * s, y + aa.sin() * len * s);
        let d = q.sqrt() * 145.;
        let far = d + (1. - q) * if i % 2 == 0 { 105. } else { 54. };
        let w = 0.135 * (1. - q);
        shape(
            pic,
            &[ray(d, a - w), ray(far, a), ray(d, a + w)],
            if i % 3 == 0 { 0xff8c21 } else { 0xffed80 },
            1. - q * q,
            tr,
        );
    }
    if q < 0.32 {
        let pts: Vec<_> = (0..16)
            .map(|i| {
                let a = TAU * i as f32 / 16.;
                let r = (1. - q / 0.32) * if i % 2 == 0 { 83. } else { 31. };
                (x + r * a.cos() * s, y + r * a.sin() * s)
            })
            .collect();
        shape(pic, &pts, 0xfffce9, 1., tr);
    }
}
// Tapered brush strokes trace the swept plane of the heel.
fn ribbon(pic: &mut Pixmap, center: (f32, f32), s: f32, phase: f32, front: bool) {
    if !(0.0..1.0).contains(&phase) {
        return;
    }
    for (i, c) in [0xf08b22, 0xffc539, 0xfff1a4].into_iter().enumerate() {
        let offset = i as f32 * 0.055;
        let start = phase * TAU * 1.12 - 3.5 + offset;
        let mut points = Vec::with_capacity(66);
        let point = |u: f32, side: f32| {
            let a = start + u * 2.9;
            let w = (u * std::f32::consts::PI).sin() * [8., 5., 2.][i];
            let r = 1. + offset;
            let x = (r * 181. + side * w) * a.cos();
            let y = (r * 69. + side * w) * a.sin();
            (center.0 + (x + 0.22 * y) * s, center.1 + (y - 0.18 * x) * s)
        };
        for j in 0..=32 {
            points.push(point(j as f32 / 32., 1.));
        }
        for j in (0..=32).rev() {
            points.push(point(j as f32 / 32., -1.));
        }
        if (phase > 0.39 && (start + 1.45).sin().is_sign_positive()) == front {
            shape(
                pic,
                &points,
                c,
                (phase * std::f32::consts::PI).sin() * 0.88,
                Transform::identity(),
            );
        }
    }
}
const IMPACT: f32 = 1.12;
const LAUNCH: f32 = 1.20;
fn ball_position(t: f32, edge: f32) -> (f32, f32) {
    let drift = smooth((t - 0.61) / 0.43);
    let flight = ((t - LAUNCH) / 0.38).clamp(0., 1.5);
    let x = 118. * drift + (edge + 100. - 118.) * flight;
    let y = 10. * (1. - smooth(t / 0.28)) - 8. * drift - 154. * flight + 72. * flight * flight;
    (x, y)
}

pub struct Intro {
    sprites: Vec<Pixmap>,
    ball: Pixmap,
}
impl Intro {
    pub fn new() -> Self {
        fn tile(sheet: &Pixmap, i: i32) -> Pixmap {
            let rect = IntRect::from_xywh(i % 3 * 512, i / 3 * 512, 512, 512).unwrap();
            sheet.as_ref().clone_rect(rect).unwrap()
        }
        let sheet = Pixmap::decode_png(include_bytes!("../assets/kick.png")).expect("kick poses");
        let mut sprites: Vec<_> = (0..6).map(|i| tile(&sheet, i)).collect();
        let guard =
            Pixmap::decode_png(include_bytes!("../assets/boxing.png")).expect("guard poses");
        sprites.push(tile(&guard, 5));
        sprites.push(tile(&guard, 0));
        Self {
            sprites,
            ball: orb(),
        }
    }
    pub fn frame(&self, t: f32, width: u32, height: u32) -> Pixmap {
        let mut pic = Pixmap::new(width, height).unwrap();
        let s = height as f32 / H as f32;
        let edge = width as f32 * 0.5 / s;
        let screen = |x: f32, y: f32| ((x + edge) * s, (y + H as f32 * 0.5) * s);
        let (bx, by) = ball_position(t, edge);
        let flight = ((t - LAUNCH) / 0.38).clamp(0., 1.5);
        let spin = (t - LAUNCH).max(0.);
        let enter = smooth(t / 0.29);
        let settle = smooth((t - 0.26) / 0.15);
        let size = 0.89 + 0.135 * enter - 0.025 * settle;
        let alpha = smooth(t / 0.22);
        let tilt = -14. * (1. - enter) + 3. * (enter - settle) - 9. * smooth((t - 0.65) / 0.45)
            + spin * 1170.;
        let id = Transform::identity();
        if flight > 0. && flight < 1.46 {
            for i in 0..7 {
                let u = i as f32 / 6. - 0.5;
                let x = bx - 20.;
                let len = (flight * (edge - 18.)).min(105. + (i * 53 % 156) as f32);
                let y = by + u * 135.;
                let dy = len * (154. - 144. * flight) / (edge - 18.);
                shape(
                    &mut pic,
                    &[
                        screen(x, y - 7.),
                        screen(x - len, y + dy),
                        screen(x, y + 7.),
                    ],
                    if i % 2 == 0 { 0x3da9ff } else { 0xb3f3ff },
                    0.68 * (1. - smooth((flight - 0.8) / 0.63)),
                    id,
                );
            }
        }
        if flight <= 1.05 {
            draw(
                &mut pic,
                &self.ball,
                (120., 120.),
                screen(bx, by),
                size * s,
                tilt,
                alpha,
            );
        }
        // Pause long enough for the solitary emblem to register. All actor
        // positions are in stage coordinates with the desktop centre as origin.
        if !(0.58..LENGTH).contains(&t) {
            return pic;
        }
        let enter = ((t - 0.58) / 0.25).clamp(0., 1.);
        let travel = 1. - (1. - enter).powi(2);
        let run = -edge - 170. + (edge - 78.) * travel;
        let leap = smooth((t - 0.79) / 0.34);
        let kick = smooth((t - 1.025) / 0.095);
        let fall = ((t - 1.25) / 0.33).clamp(0., 1.);
        let stand = smooth((t - 1.69) / 0.20);
        let leave = smooth((t - 2.02) / (LENGTH - 2.02));
        let (index, anchor, x, y, angle, scale) = if t < 0.76 {
            (
                0,
                (238., 273.),
                run,
                25. - 20. * (enter * std::f32::consts::PI).sin(),
                9. - 10. * enter,
                0.64,
            )
        } else if t < 0.905 {
            let lift = smooth((t - 0.76) / 0.20);
            (
                1,
                (247., 270.),
                run + 56. * leap,
                19. - 62. * lift,
                3. - 19. * lift,
                0.62,
            )
        } else if t < 1.035 {
            let turn = smooth((t - 0.905) / 0.13);
            (
                2,
                (226., 253.),
                -248. + 89. * leap,
                -30. - 18. * (turn * std::f32::consts::PI).sin() + 20. * turn,
                -17. + 43. * turn,
                0.61,
            )
        } else if t < 1.36 {
            // The heel reaches (32,-8) exactly as the orb's left edge does.
            let pass = smooth((t - LAUNCH) / 0.18);
            (
                3,
                (232., 275.),
                -195. + 54. * kick + 66. * pass,
                -10. + 26. * kick + 2. * pass,
                23. - 23. * kick - 12. * pass,
                0.69,
            )
        } else if t < 1.565 {
            (
                4,
                (230., 264.),
                -95. + 81. * fall,
                4. + 24. * fall * fall,
                -15. + 16. * fall,
                0.62,
            )
        } else if t < 1.755 {
            let land = smooth((t - 1.565) / 0.10);
            (
                5,
                (246., 304.),
                -21. + 21. * land,
                34. + 5. * land - 12. * stand,
                4. - 4. * land,
                0.65,
            )
        } else if t < 1.84 {
            (
                7,
                (228., 256.),
                0.,
                37. - 16. * stand,
                -3. + 3. * stand,
                0.64,
            )
        } else {
            (
                6,
                (211., 258.),
                0.,
                21. - 3. * ((t - 1.84) * 11.).sin() - 8. * leave,
                0.,
                0.64 + 0.02 * leave,
            )
        };
        let phase = (t - 0.84) / 0.46;
        let orbit = screen(x, y + 26.);
        if t < 0.99 {
            let a = (1. - smooth((t - 0.76) / 0.23)) * enter;
            for i in 0..11 {
                let y = y + (i * 59 % 220) as f32 - 105.;
                let tail = x - 54. - (i * 91 % 70) as f32;
                let len = 65. + (i * 47 % 160) as f32;
                shape(
                    &mut pic,
                    &[
                        screen(tail, y - 3.),
                        screen(tail - len, y + 9.),
                        screen(tail, y + 3.),
                    ],
                    if i % 3 == 0 { 0xff881a } else { 0xffdc61 },
                    0.78 * a,
                    id,
                );
            }
        }
        ribbon(&mut pic, orbit, s, phase, false);
        draw(
            &mut pic,
            &self.sprites[index],
            anchor,
            screen(x, y),
            s * scale,
            angle,
            1. - leave,
        );
        ribbon(&mut pic, orbit, s, phase, true);
        let (px, py) = screen(36., -8.);
        burst(&mut pic, px, py, s, t - IMPACT);
        if (1.565..1.82).contains(&t) {
            let q = (t - 1.565) / 0.255;
            for sign in [-1., 1.] {
                for i in 0..6 {
                    let speed = 40. + (i * 79 % 115) as f32;
                    let x = sign * (77. + q * speed);
                    let y = 158. - (14. + (i * 31 % 56) as f32) * q * (1. - q) * 4.;
                    shape(
                        &mut pic,
                        &[
                            screen(x, y),
                            screen(x - 8. * sign, y + 4.),
                            screen(x - 16. * sign, y + 1.),
                        ],
                        if i % 2 == 0 { 0xffad27 } else { 0xffec94 },
                        1. - q,
                        id,
                    );
                }
            }
        }
        pic
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trajectory() {
        assert_eq!(ball_position(0.5, 960.), (0., 0.));
        for edge in [400., 640., 960., 1920.] {
            let (x, y) = ball_position(IMPACT, edge);
            assert!((x - 86. - 32.).abs() < 1. && (y + 8.).abs() < 1.);
            assert_eq!(ball_position(LAUNCH, edge), (x, y));
            assert!(ball_position(LAUNCH + 0.38, edge).0 > edge + 86.);
        }
    }
    #[test]
    fn transparent() {
        let scene = Intro::new();
        for n in 0..118 {
            let frame = scene.frame(n as f32 / 50., 1100, H);
            assert!(
                frame.pixels().iter().filter(|p| p.alpha() == 0).count() > 1100 * H as usize / 2
            );
            for (x, y) in [(0, 0), (1099, 0), (0, H - 1), (1099, H - 1)] {
                assert_eq!(frame.pixel(x, y).unwrap().alpha(), 0);
            }
        }
    }
}
