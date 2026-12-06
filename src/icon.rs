pub const SIZE: u32 = 36;

const SAMPLES: u32 = 4;
const PADDING: f64 = 3.0;
const CUT_RADIUS_RATIO: f64 = 0.82;
const CUT_OFFSET: (f64, f64) = (0.42, -0.30);

fn covered(x: f64, y: f64) -> bool {
    let center = SIZE as f64 / 2.0;
    let radius = center - PADDING;
    let (dx, dy) = (x - center, y - center);
    let in_disc = dx * dx + dy * dy <= radius * radius;
    let cut = radius * CUT_RADIUS_RATIO;
    let (cx, cy) = (CUT_OFFSET.0 * radius, CUT_OFFSET.1 * radius);
    let (ex, ey) = (dx - cx, dy - cy);
    let in_cut = ex * ex + ey * ey <= cut * cut;
    in_disc && !in_cut
}

pub fn rgba() -> Vec<u8> {
    let mut buffer = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for py in 0..SIZE {
        for px in 0..SIZE {
            let mut hits = 0;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = px as f64 + (sx as f64 + 0.5) / SAMPLES as f64;
                    let y = py as f64 + (sy as f64 + 0.5) / SAMPLES as f64;
                    if covered(x, y) {
                        hits += 1;
                    }
                }
            }
            let alpha = (hits * 255 / (SAMPLES * SAMPLES)) as u8;
            buffer.extend_from_slice(&[0, 0, 0, alpha]);
        }
    }
    buffer
}
