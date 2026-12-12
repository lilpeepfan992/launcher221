//! Нативные перформанс-ядра HorizonCore.
//! Шум v0 (этап 5 заменит на SIMD-версию), мешер добавляется на этапе 5.
//! Дорожная карта: docs/ROADMAP_java_client.md
//!
//! ABI (extern "C", вызов из Java через Panama FFM, см. java-client NativeBridge):
//! - `horizon_kernels_version() -> i32`
//! - `horizon_noise_eval(x: f32, y: f32, z: f32) -> f32` — value-noise 3D в [-1, 1]

fn hash3(x: u32, y: u32, z: u32) -> u32 {
    let mut h = x ^ y.wrapping_mul(0x9E37_79B9) ^ z.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    h = h.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 16;
    h
}

#[inline]
fn lattice(ix: u32, iy: u32, iz: u32) -> f32 {
    // 24-битный хеш -> [0, 1) -> [-1, 1)
    let v = (hash3(ix, iy, iz) >> 8) as f32 / 16_777_216.0;
    v * 2.0 - 1.0
}

#[inline]
fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[no_mangle]
pub extern "C" fn horizon_kernels_version() -> i32 {
    1
}

#[no_mangle]
pub extern "C" fn horizon_noise_eval(x: f32, y: f32, z: f32) -> f32 {
    let xf = x.floor();
    let yf = y.floor();
    let zf = z.floor();
    let ix = xf as i32 as u32;
    let iy = yf as i32 as u32;
    let iz = zf as i32 as u32;
    let fx = x - xf;
    let fy = y - yf;
    let fz = z - zf;
    let ux = smooth(fx);
    let uy = smooth(fy);
    let uz = smooth(fz);
    let c000 = lattice(ix, iy, iz);
    let c100 = lattice(ix.wrapping_add(1), iy, iz);
    let c010 = lattice(ix, iy.wrapping_add(1), iz);
    let c110 = lattice(ix.wrapping_add(1), iy.wrapping_add(1), iz);
    let c001 = lattice(ix, iy, iz.wrapping_add(1));
    let c101 = lattice(ix.wrapping_add(1), iy, iz.wrapping_add(1));
    let c011 = lattice(ix, iy.wrapping_add(1), iz.wrapping_add(1));
    let c111 = lattice(ix.wrapping_add(1), iy.wrapping_add(1), iz.wrapping_add(1));
    let x00 = lerp(c000, c100, ux);
    let x10 = lerp(c010, c110, ux);
    let x01 = lerp(c001, c101, ux);
    let x11 = lerp(c011, c111, ux);
    let y0 = lerp(x00, x10, uy);
    let y1 = lerp(x01, x11, uy);
    lerp(y0, y1, uz)
}

/// Этап 5: экспорт `horizon_mesher_build` (culled/greedy-мешер чанка).
/// Планируемый ABI: `int horizon_mesher_build(const uint8_t* blocks, size_t len,
/// int32_t* out_quads, size_t out_cap)` — зафиксируем при реализации моста.
/// Java-версия мешера (этап 2a) служит эталоном поведения для натива.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_in_range() {
        for i in 0..1000 {
            let t = i as f32 * 0.137;
            let n = horizon_noise_eval(t, t * 1.7 + 3.1, -t * 0.5);
            assert!((-1.0..=1.0).contains(&n), "n={n}");
        }
    }

    #[test]
    fn version() {
        assert_eq!(horizon_kernels_version(), 1);
    }
}
