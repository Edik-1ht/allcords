//! Allcords — géométrie en pixels logiques. Progression de 0 à 1.
//! Les champs encore inutilisés servent aux commandes du kit qui ne sont pas
//! branchées : le halo, la loupe, les curseurs, les trois points, le menu, les
//! raccourcis. Ils restent ici pour que la géométrie tienne en un seul endroit.
#![allow(dead_code)]
pub const GOLD: u32 = 0xeac675;
pub const PANEL: u32 = 0x141414;
pub const DURATION_MS: f32 = 300.0;

pub fn progress(elapsed_ms: f32, reduced_motion: bool) -> f32 {
    if reduced_motion {
        return 1.0;
    }
    let x = (elapsed_ms / DURATION_MS).clamp(0.0, 1.0);
    // Inversion de x pour la courbe CSS cubic-bezier(.2,.8,.25,1).
    let bezier = |t: f32, a: f32, b: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    if x == 0.0 || x == 1.0 {
        return x;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..14 {
        let mid = (lo + hi) / 2.0;
        if bezier(mid, 0.2, 0.25) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bezier((lo + hi) / 2.0, 0.8, 1.0)
}

pub struct Motion {
    pub label_y: [f32; 2],
    pub halo_scale: f32,
    pub search_width: f32,
    pub sliders_x: [f32; 3],
    pub dots_deg: f32,
    pub knob_x: f32,
    pub menu_deg: f32,
    pub menu_shift: f32,
    pub middle_alpha: f32,
    pub shortcuts: [(f32, f32); 4],
    pub arrow_x: f32,
}

pub fn sample(t: f32, width: f32, height: f32, available: f32) -> Motion {
    let t = t.clamp(0.0, 1.0);
    let limit = available.max(0.0);
    Motion {
        label_y: [-height * t, height * (1.0 - t)],
        halo_scale: 1.0 + 0.23 * t,
        search_width: (46.0 + (limit.clamp(46.0, 250.0) - 46.0) * t).min(limit),
        sliders_x: [4.0 + 19.0 * t, 23.0 - 19.0 * t, 4.0 + 19.0 * t],
        dots_deg: 90.0 * t,
        knob_x: 3.0 + (width - height).max(0.0) * t,
        menu_deg: 45.0 * t,
        menu_shift: 9.0 * t,
        middle_alpha: 1.0 - t,
        shortcuts: [(-46.0, -39.0), (46.0, -39.0), (-46.0, 39.0), (46.0, 39.0)]
            .map(|(x, y)| (x * t, y * t)),
        arrow_x: 9.0 * t,
    }
}

#[test]
fn timing() {
    assert_eq!(progress(0., false), 0.);
    assert_eq!(progress(301., false), 1.);
    assert_eq!(progress(0., true), 1.);
    for i in 0..300 {
        assert!(progress(i as f32, false) <= progress((i + 1) as f32, false));
    }
}
#[test]
fn bounds() {
    let a = sample(1., 58., 32., 180.);
    assert_eq!(a.search_width, 180.);
    assert_eq!(a.shortcuts[3], (46., 39.));
    assert_eq!(a.label_y, [-32., 0.]);
    assert_eq!(sample(0., 32., 32., 25.).search_width, 25.);
    assert_eq!(sample(1., 32., 32., 500.).search_width, 250.);
}
