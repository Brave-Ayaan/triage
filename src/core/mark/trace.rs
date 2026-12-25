//! A small path tracer. The scene, the random numbers and the arithmetic (only + - * / and square
//! roots, which every processor rounds alike) are fixed, so every picture has the same checksum.

type V = [f32; 3];

fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: V, b: V) -> V {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}
fn times(a: V, k: f32) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn unit(a: V) -> V {
    times(a, 1.0 / dot(a, a).sqrt())
}

struct Ball {
    at: V,
    r: f32,
    colour: V,
    /// 0 is matt, 1 a mirror.
    shine: f32,
    light: f32,
}

const fn ball(at: V, r: f32, colour: V, shine: f32, light: f32) -> Ball {
    Ball { at, r, colour, shine, light }
}

const SCENE: [Ball; 7] = [
    ball([0.0, -1000.0, 0.0], 1000.0, [0.6, 0.6, 0.55], 0.0, 0.0),
    ball([0.0, 1.0, 0.0], 1.0, [0.9, 0.9, 0.9], 1.0, 0.0),
    ball([-2.2, 0.8, 0.6], 0.8, [0.8, 0.3, 0.2], 0.0, 0.0),
    ball([2.1, 0.7, 0.4], 0.7, [0.2, 0.5, 0.8], 0.3, 0.0),
    ball([0.7, 0.35, 1.7], 0.35, [0.3, 0.8, 0.3], 0.0, 0.0),
    ball([-0.8, 0.3, 1.9], 0.3, [0.9, 0.8, 0.3], 0.8, 0.0),
    ball([3.0, 6.0, 3.0], 1.5, [1.0, 0.9, 0.7], 0.0, 8.0),
];
const W: u32 = 96;
const H: u32 = 54;
const BOUNCES: u32 = 6;

fn chance(s: &mut u32) -> f32 {
    *s ^= *s << 13;
    *s ^= *s >> 17;
    *s ^= *s << 5;
    (*s >> 8) as f32 / 16_777_216.0
}

/// A random direction, without sine and cosine, whose last digit depends on the library.
fn direction(s: &mut u32) -> V {
    loop {
        let v = [chance(s) * 2.0 - 1.0, chance(s) * 2.0 - 1.0, chance(s) * 2.0 - 1.0];
        let d = dot(v, v);
        if d > 0.0001 && d <= 1.0 {
            return times(v, 1.0 / d.sqrt());
        }
    }
}

/// The nearest ball that the ray meets, and how far away.
fn hit(from: V, to: V) -> Option<(f32, &'static Ball)> {
    let mut best: Option<(f32, &Ball)> = None;
    for b in &SCENE {
        let o = sub(from, b.at);
        let half = dot(o, to);
        let d = half * half - (dot(o, o) - b.r * b.r);
        if d <= 0.0 {
            continue;
        }
        let root = d.sqrt();
        let t = if -half - root > 0.002 { -half - root } else { -half + root };
        if t > 0.002 && best.is_none_or(|x| t < x.0) {
            best = Some((t, b));
        }
    }
    best
}

/// The light along one path, and how many rays it took.
fn path(mut from: V, mut to: V, s: &mut u32) -> (V, u32) {
    let (mut light, mut left) = ([0f32; 3], [1f32; 3]);
    for n in 1..=BOUNCES {
        let Some((t, b)) = hit(from, to) else {
            let up = 0.5 * (to[1] + 1.0);
            return (add(light, mul(left, [0.8 - 0.4 * up, 0.85 - 0.25 * up, 1.0])), n);
        };
        if b.light > 0.0 {
            return (add(light, mul(left, times(b.colour, b.light))), n);
        }
        let at = add(from, times(to, t));
        let mut out = times(sub(at, b.at), 1.0 / b.r);
        if dot(out, to) > 0.0 {
            out = times(out, -1.0);
        }
        to = if chance(s) < b.shine { sub(to, times(out, 2.0 * dot(to, out))) } else { unit(add(out, times(direction(s), 0.999))) };
        from = at;
        left = mul(left, b.colour);
        light = add(light, times(left, 0.01));
    }
    (light, BOUNCES)
}

/// The checksum and the number of rays of every picture.
pub const PICTURE: (u64, u32) = (3_250_609_952_362_882_574, 9766);

/// Draws the picture once and returns its checksum and its rays.
pub fn picture() -> (u64, u32) {
    let (mut sum, mut rays) = (0u64, 0);
    for y in 0..H {
        for x in 0..W {
            let mut s = (y * W + x + 1).wrapping_mul(0x9E37_79B9);
            let px = (x as f32 + chance(&mut s)) / W as f32 * 2.0 - 1.0;
            let py = 1.0 - (y as f32 + chance(&mut s)) / H as f32 * 2.0;
            let (c, n) = path([0.0, 1.6, 7.0], unit([px * 0.89, py * 0.5 - 0.08, -1.6]), &mut s);
            rays += n;
            sum = c.iter().fold(sum, |a, v| a.rotate_left(5).wrapping_mul(31) ^ v.to_bits() as u64);
        }
    }
    (sum, rays)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_picture_is_the_same() {
        assert_eq!(super::picture(), super::PICTURE);
    }
}
