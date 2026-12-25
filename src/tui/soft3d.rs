//! A small 3D renderer for half-block pixels. Flat faces, a depth buffer, ordered dither between the four
//! shades of a paint, and outlines. It knows nothing about what it draws.

use ratatui::style::Color;
use std::f32::consts::TAU;

/// Right, up, towards the viewer.
pub type V3 = [f32; 3];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn scale(a: V3, k: f32) -> V3 {
    a.map(|v| v * k)
}
fn sub(a: V3, b: V3) -> V3 {
    add(a, scale(b, -1.0))
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn unit(a: V3) -> V3 {
    scale(a, 1.0 / dot(a, a).sqrt().max(1e-9))
}

/// From the origin of the model to the eye.
const DISTANCE: f32 = 75.0;
/// Nothing closer to the eye than this is drawn.
const NEAR: f32 = 1.0;
/// Where the light comes from: above, a bit from the left and the front.
const LIGHT: V3 = [-0.3, 1.0, 0.35];

/// An eye that looks at the origin from a circle around it.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    yaw: (f32, f32),
    pitch: (f32, f32),
    focal: f32,
    middle: (f32, f32),
}

impl Camera {
    /// Angles in degrees. All `points` just fit into a picture of this size at a `zoom` of 1.
    pub fn fit(yaw: f32, pitch: f32, zoom: f32, (w, h): (u16, u16), points: &[V3]) -> Camera {
        let mut c = Camera { yaw: yaw.to_radians().sin_cos(), pitch: pitch.to_radians().sin_cos(), focal: 1.0, middle: (0.0, 0.0) };
        let seen: Vec<_> = points.iter().filter_map(|p| c.project(c.view(*p))).collect();
        let range = |f: fn(&V3) -> f32| seen.iter().map(f).fold((f32::MAX, f32::MIN), |r, v| (r.0.min(v), r.1.max(v)));
        let (x, y) = (range(|p| p[0]), range(|p| p[1]));
        let (w, h) = (w as f32, h as f32);
        c.focal = zoom * ((w - 2.0) / (x.1 - x.0).max(1e-3)).min((h - 2.0) / (y.1 - y.0).max(1e-3)).max(1.0);
        c.middle = (w / 2.0 - c.focal * (x.0 + x.1) / 2.0, h / 2.0 - c.focal * (y.0 + y.1) / 2.0);
        c
    }

    /// As the eye sees it: right, up, and how far away.
    fn view(&self, p: V3) -> V3 {
        let ((sy, cy), (sp, cp)) = (self.yaw, self.pitch);
        let (x, z) = (p[0] * cy + p[2] * sy, p[2] * cy - p[0] * sy);
        [x, p[1] * cp - z * sp, DISTANCE - p[1] * sp - z * cp]
    }

    /// To pixels, with the inverse of the depth: that one can be mixed along a face. Nothing behind the eye.
    fn project(&self, v: V3) -> Option<V3> {
        let near = 1.0 / v[2];
        (v[2] >= NEAR).then(|| [self.middle.0 + self.focal * v[0] * near, self.middle.1 - self.focal * v[1] * near, near])
    }

    pub fn pixel(&self, p: V3) -> Option<(f32, f32)> {
        self.project(self.view(p)).map(|p| (p[0], p[1]))
    }
}

/// How a face looks.
#[derive(Clone, Copy, Debug)]
pub struct Paint {
    /// From the dark side to the light.
    pub shades: [Color; 4],
    /// From 0 to 1. `None`: as much as falls on the face.
    pub light: Option<f32>,
    pub outline: Option<Color>,
    /// Outlines run between different ids, and `at` finds them again. 0 is nothing.
    pub id: u16,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Dot {
    color: Color,
    outline: Option<Color>,
    id: u16,
    near: f32,
}

pub struct Canvas {
    pub w: u16,
    pub h: u16,
    camera: Camera,
    dots: Vec<Option<Dot>>,
}

/// The order in which a growing light fills four by four pixels.
const DITHER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

fn shade(shades: &[Color; 4], light: f32, x: usize, y: usize) -> Color {
    let v = light.clamp(0.0, 1.0) * 3.0;
    // Close to a shade there are no single dots, only that shade.
    let more = (v.fract() - 0.2) / 0.6 > (DITHER[y % 4][x % 4] as f32 + 0.5) / 16.0;
    shades[(v as usize + more as usize).min(3)]
}

/// The part of a polygon that lies in front of the eye.
fn clip(points: &[V3]) -> Vec<V3> {
    let mut out = Vec::with_capacity(points.len() + 1);
    for (i, &b) in points.iter().enumerate() {
        let a = points[(i + points.len() - 1) % points.len()];
        if (a[2] >= NEAR) != (b[2] >= NEAR) {
            let mut p = add(a, scale(sub(b, a), (NEAR - a[2]) / (b[2] - a[2])));
            p[2] = NEAR;
            out.push(p);
        }
        if b[2] >= NEAR {
            out.push(b);
        }
    }
    out
}

impl Canvas {
    pub fn new(w: u16, h: u16, camera: Camera) -> Canvas {
        Canvas { w, h, camera, dots: vec![None; w as usize * h as usize] }
    }

    pub fn color(&self, x: u16, y: u16) -> Option<Color> {
        self.dot(x as i32, y as i32).map(|d| d.color)
    }
    /// What is at a pixel.
    pub fn at(&self, x: u16, y: u16) -> u16 {
        self.dot(x as i32, y as i32).map_or(0, |d| d.id)
    }
    fn dot(&self, x: i32, y: i32) -> Option<Dot> {
        let inside = (0..self.w as i32).contains(&x) && (0..self.h as i32).contains(&y);
        if inside { self.dots[y as usize * self.w as usize + x as usize] } else { None }
    }

    fn put(&mut self, x: usize, y: usize, near: f32, p: &Paint, light: f32) {
        let d = &mut self.dots[y * self.w as usize + x];
        if d.is_none_or(|d| near > d.near) {
            *d = Some(Dot { color: shade(&p.shades, light, x, y), outline: p.outline, id: p.id, near });
        }
    }

    /// A flat polygon without dents. Its corners run against the clock for whom it faces; from behind it is not drawn.
    pub fn face(&mut self, points: &[V3], p: &Paint) {
        let normal = unit(cross(sub(points[1], points[0]), sub(points[2], points[0])));
        let light = p.light.unwrap_or_else(|| 0.12 + 0.88 * dot(normal, unit(LIGHT)).max(0.0));
        let c = self.camera;
        let seen = clip(&points.iter().map(|p| c.view(*p)).collect::<Vec<_>>());
        let v: Vec<V3> = seen.into_iter().filter_map(|p| c.project(p)).collect();
        for i in 2..v.len() {
            self.triangle([v[0], v[i - 1], v[i]], p, light);
        }
    }

    fn triangle(&mut self, [a, b, c]: [V3; 3], p: &Paint, light: f32) {
        let side = |a: V3, b: V3, x: f32, y: f32| (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]);
        // The y of the screen runs down, so what faces the eye turns the other way.
        let area = side(a, b, c[0], c[1]);
        if area >= 0.0 {
            return;
        }
        let range = |k: usize, max: u16| {
            let (lo, hi) = (a[k].min(b[k]).min(c[k]), a[k].max(b[k]).max(c[k]));
            (lo - 0.5).ceil().max(0.0) as usize..((hi - 0.5).floor() + 1.0).clamp(0.0, max as f32) as usize
        };
        for y in range(1, self.h) {
            for x in range(0, self.w) {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let k = [side(b, c, px, py) / area, side(c, a, px, py) / area, side(a, b, px, py) / area];
                if k.iter().all(|k| *k >= 0.0) {
                    self.put(x, y, k[0] * a[2] + k[1] * b[2] + k[2] * c[2], p, light);
                }
            }
        }
    }

    /// A line one pixel wide, at any distance. It wins against the face it lies on.
    pub fn line(&mut self, a: V3, b: V3, p: &Paint) {
        let v = clip(&[self.camera.view(a), self.camera.view(b)]);
        let v: Vec<V3> = v.into_iter().filter_map(|p| self.camera.project(p)).collect();
        // Clipping gives a cut line its new end twice, in any order.
        let Some(a) = v.first() else { return };
        let Some(b) = v.iter().find(|p| *p != a) else { return };
        let d = sub(*b, *a);
        let steps = d[0].abs().max(d[1].abs()).ceil().max(1.0);
        // Zoomed in, a line can end far outside.
        for i in 0..=steps.min(10_000.0) as u32 {
            let q = add(*a, scale(d, i as f32 / steps));
            if (0.0..self.w as f32).contains(&q[0]) && (0.0..self.h as f32).contains(&q[1]) {
                self.put(q[0] as usize, q[1] as usize, q[2] * 1.003, p, p.light.unwrap_or(1.0));
            }
        }
    }

    /// A box from one corner along three edges, given like right, up and front.
    pub fn block(&mut self, o: V3, [a, b, c]: [V3; 3], side: &Paint, top: &Paint) {
        let at = |k: [bool; 3]| [a, b, c].iter().zip(k).filter(|e| e.1).fold(o, |s, e| add(s, *e.0));
        let (n, y) = (false, true);
        for (face, paint) in [
            ([[n, n, y], [y, n, y], [y, y, y], [n, y, y]], side),
            ([[n, n, n], [n, y, n], [y, y, n], [y, n, n]], side),
            ([[y, n, n], [y, y, n], [y, y, y], [y, n, y]], side),
            ([[n, n, n], [n, n, y], [n, y, y], [n, y, n]], side),
            ([[n, y, n], [n, y, y], [y, y, y], [y, y, n]], top),
            ([[n, n, n], [y, n, n], [y, n, y], [n, n, y]], side),
        ] {
            self.face(&face.map(at), paint);
        }
    }

    /// A box that stands straight.
    pub fn cube(&mut self, o: V3, size: V3, side: &Paint, top: &Paint) {
        self.block(o, [[size[0], 0.0, 0.0], [0.0, size[1], 0.0], [0.0, 0.0, size[2]]], side, top);
    }

    /// A standing cylinder with its lid.
    pub fn cylinder(&mut self, o: V3, radius: f32, high: f32, side: &Paint, top: &Paint) {
        const N: usize = 20;
        let at = |i: usize, y: f32| {
            let (s, c) = (i as f32 / N as f32 * TAU).sin_cos();
            add(o, [c * radius, y, -s * radius])
        };
        for i in 0..N {
            self.face(&[at(i, 0.0), at(i + 1, 0.0), at(i + 1, high), at(i, high)], side);
        }
        self.face(&std::array::from_fn::<_, N, _>(|i| at(i, high)), top);
    }

    /// A straight pipe with six sides, open at both ends.
    pub fn pipe(&mut self, a: V3, b: V3, radius: f32, p: &Paint) {
        let along = unit(sub(b, a));
        let up = if along[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let u = unit(cross(along, up));
        let v = cross(along, u);
        let at = |o: V3, i: usize| {
            let (s, c) = (i as f32 / 6.0 * TAU).sin_cos();
            add(o, add(scale(u, c * radius), scale(v, s * radius)))
        };
        for i in 0..6 {
            self.face(&[at(a, i), at(a, i + 1), at(b, i + 1), at(b, i)], p);
        }
    }

    /// Draws the outlines: pixels next to something else that is not in front of them.
    pub fn outlines(&mut self) {
        let old = Canvas { dots: self.dots.clone(), ..*self };
        for y in 0..self.h as i32 {
            for x in 0..self.w as i32 {
                let Some(d) = old.dot(x, y) else { continue };
                let Some(c) = d.outline else { continue };
                let edge = |q: Option<Dot>| q.is_none_or(|q| q.id != d.id && q.near <= d.near * 1.02);
                if [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| edge(old.dot(x + dx, y + dy))) {
                    self.dots[y as usize * self.w as usize + x as usize] = Some(Dot { color: c, ..d });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The corners of a cube of 10.
    fn corners() -> Vec<V3> {
        (0..8).map(|i| [0, 1, 2].map(|k| if i >> k & 1 == 1 { 5.0 } else { -5.0 })).collect()
    }

    fn paint(id: u16, c: Color) -> Paint {
        Paint { shades: [c; 4], light: Some(1.0), outline: None, id }
    }
    fn canvas(yaw: f32, pitch: f32, zoom: f32) -> Canvas {
        Canvas::new(40, 40, Camera::fit(yaw, pitch, zoom, (40, 40), &corners()))
    }
    /// A square that faces the viewer.
    fn square(size: f32, z: f32) -> [V3; 4] {
        [[-size, -size, z], [size, -size, z], [size, size, z], [-size, size, z]]
    }
    fn count(c: &Canvas, id: u16) -> usize {
        c.dots.iter().flatten().filter(|d| d.id == id).count()
    }

    #[test]
    fn projection() {
        let c = Camera::fit(0.0, 0.0, 1.0, (40, 40), &corners());
        let at = |p| c.pixel(p).unwrap();
        let (x, y) = at([0.0; 3]);
        assert!((x - 20.0).abs() < 0.01 && (y - 20.0).abs() < 0.01);
        // Right is right, up is up, and what is near is larger.
        assert!(at([1.0, 0.0, 0.0]).0 > x && at([0.0, 1.0, 0.0]).1 < y);
        assert!(at([5.0, 0.0, 5.0]).0 > at([5.0, 0.0, -5.0]).0);
        assert!((at([5.0, 0.0, 5.0]).0 - 39.0).abs() < 0.01, "it just fits");
        // A quarter turn brings the right side to the front, and from above the front is at the bottom.
        let c = Camera::fit(90.0, 0.0, 1.0, (40, 40), &corners());
        assert!(c.view([5.0, 0.0, 0.0])[2] > DISTANCE && c.view([-5.0, 0.0, 0.0])[2] < DISTANCE);
        let c = Camera::fit(0.0, 90.0, 1.0, (40, 40), &corners());
        assert!(c.pixel([0.0, 0.0, 5.0]).unwrap().1 > 30.0);
        // Behind the eye there is nothing.
        assert_eq!(c.pixel([0.0, DISTANCE + 5.0, 0.0]), None);
        // At every angle everything fits.
        let all = corners();
        for (yaw, pitch) in [(30.0, 40.0), (200.0, 10.0), (77.0, 85.0)] {
            let c = Camera::fit(yaw, pitch, 1.0, (60, 30), &all);
            assert!(all.iter().all(|p| c.pixel(*p).is_some_and(|p| (0.9..59.1).contains(&p.0) && (0.9..29.1).contains(&p.1))));
        }
    }

    #[test]
    fn the_nearest_face_wins_in_any_order() {
        for order in [[(1, 0.0), (2, 3.0)], [(2, 3.0), (1, 0.0)]] {
            let mut c = canvas(0.0, 0.0, 1.0);
            for (id, z) in order {
                c.face(&square(if id == 1 { 5.0 } else { 2.0 }, z), &paint(id, Color::Red));
            }
            assert_eq!((c.at(20, 20), c.at(6, 20), c.at(0, 0)), (2, 1, 0));
        }
        // Two faces that cross each other share the picture.
        let mut c = canvas(0.0, 0.0, 1.0);
        c.face(&square(5.0, 0.0), &paint(1, Color::Red));
        c.face(&[[-5.0, -5.0, -4.0], [5.0, -5.0, 4.0], [5.0, 5.0, 4.0], [-5.0, 5.0, -4.0]], &paint(2, Color::Red));
        assert_eq!((c.at(8, 20), c.at(32, 20)), (1, 2));
    }

    #[test]
    fn faces_from_behind_are_not_drawn() {
        let mut c = canvas(0.0, 0.0, 1.0);
        let mut back = square(5.0, 0.0);
        back.reverse();
        c.face(&back, &paint(1, Color::Red));
        assert_eq!(count(&c, 1), 0);
        c.face(&square(5.0, 0.0), &paint(1, Color::Red));
        assert!(count(&c, 1) > 1000);
        // Of a box one sees three sides at most, and never one from inside: the sides alone give the same picture.
        let mut c = canvas(35.0, 30.0, 0.8);
        c.cube([-5.0; 3], [10.0; 3], &paint(1, Color::Red), &paint(2, Color::Red));
        let (side, top) = (count(&c, 1), count(&c, 2));
        assert!(side > 200 && top > 100, "{side} {top}");
        let mut c = canvas(35.0, -30.0, 0.8);
        c.cube([-5.0; 3], [10.0; 3], &paint(1, Color::Red), &paint(2, Color::Red));
        assert_eq!(count(&c, 2), 0, "the top does not show from below");
        let mut c = canvas(35.0, 30.0, 0.8);
        c.cylinder([0.0, -3.0, 0.0], 4.0, 6.0, &paint(1, Color::Red), &paint(2, Color::Red));
        c.pipe([-5.0, 5.0, 0.0], [5.0, 5.0, 0.0], 0.8, &paint(3, Color::Red));
        assert!((1..4).all(|id| count(&c, id) > 10));
    }

    #[test]
    fn faces_are_cut_in_front_of_the_eye() {
        let p = |z| [0.0, 0.0, z];
        assert_eq!(clip(&[p(5.0), p(9.0), p(7.0)]).len(), 3);
        assert_eq!(clip(&[p(-5.0), p(0.5), p(-7.0)]), [[0.0; 3]; 0]);
        // One corner behind the eye: a triangle becomes a quad, two: a smaller triangle.
        let v = clip(&[[0.0, 0.0, -1.0], [4.0, 0.0, 3.0], [0.0, 4.0, 3.0]]);
        assert!(v.len() == 4 && v.iter().all(|p| p[2] >= NEAR) && v.contains(&[2.0, 0.0, NEAR]), "{v:?}");
        assert_eq!(clip(&[[0.0, 0.0, -1.0], [4.0, 0.0, -1.0], [0.0, 4.0, 3.0]]).len(), 3);
        // A floor that runs far past the eye still covers the lower half, and nothing else.
        let mut c = canvas(0.0, 0.0, 1.0);
        c.face(&[[-900.0, -3.0, 900.0], [900.0, -3.0, 900.0], [900.0, -3.0, -900.0], [-900.0, -3.0, -900.0]], &paint(1, Color::Red));
        c.line([0.1, -2.0, -50.0], [0.1, -2.0, 900.0], &paint(2, Color::Red));
        assert_eq!((c.at(20, 38), c.at(2, 38), c.at(20, 10)), (2, 1, 0));
    }

    #[test]
    fn light_is_dithered_between_two_shades() {
        let s = [Color::Black, Color::Red, Color::Blue, Color::White];
        let mut last = 0;
        for i in 0..=16 {
            let light = (1.0 + i as f32 / 16.0) / 3.0;
            let v: Vec<Color> = (0..16).map(|k| shade(&s, light, k % 4, k / 4)).collect();
            let n = v.iter().filter(|c| **c == Color::Blue).count();
            assert!(n >= last && v.iter().all(|c| [Color::Red, Color::Blue].contains(c)), "{light}: {v:?}");
            last = n;
        }
        assert!(last >= 15);
        assert_eq!((shade(&s, 0.0, 1, 1), shade(&s, 1.0, 1, 1), shade(&s, 9.0, 0, 0)), (Color::Black, Color::White, Color::White));
    }

    #[test]
    fn outlines_run_around_what_is_in_front() {
        let mut c = canvas(0.0, 0.0, 1.0);
        c.face(&square(5.0, 0.0), &paint(1, Color::Red));
        c.face(&square(2.0, 3.0), &Paint { outline: Some(Color::White), ..paint(2, Color::Blue) });
        c.outlines();
        let edge: Vec<u16> = (0..40).filter(|x| c.color(*x, 20) == Some(Color::White)).collect();
        assert_eq!(edge.len(), 2, "{edge:?}");
        assert_eq!((c.color(20, 20), c.color(4, 20)), (Some(Color::Blue), Some(Color::Red)));
        // Where something else covers it there is no edge.
        c.face(&[[0.0, -5.0, 9.0], [5.0, -5.0, 9.0], [5.0, 5.0, 9.0], [0.0, 5.0, 9.0]], &paint(3, Color::Green));
        c.outlines();
        assert!((17..20).all(|x| c.color(x, 20) == Some(Color::Blue)));
    }
}
