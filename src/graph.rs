use eframe::egui::{vec2, Pos2};

const GAP: f32 = 96.0;

pub fn radius(degree: usize, scale: f32) -> f32 {
    // минимум ~24px диаметром на экране, чтобы узел всегда был виден и кликабелен
    let size = 12.0 + degree.min(8) as f32 * 0.8;
    size.min(GAP * scale * 0.32).max(12.0)
}

// Springs are soft; resolve collisions last, including between unrelated notes.
pub fn step(points: &mut [Pos2], edges: &[(usize, usize, f32)], pin: Option<usize>) -> f32 {
    let before = points.to_vec();
    for (i, p) in points.iter_mut().enumerate() {
        if pin != Some(i) {
            *p -= p.to_vec2() * 0.004;
        }
    }
    fn adjust(
        points: &mut [Pos2],
        a: usize,
        b: usize,
        length: f32,
        stiffness: f32,
        pin: Option<usize>,
    ) {
        let delta = points[b] - points[a];
        let dist = delta.length();
        let dir = if dist < 0.001 {
            let angle = (a * 31 + b) as f32 * 2.4;
            vec2(angle.cos(), angle.sin())
        } else {
            delta / dist
        };
        let shift = dir * ((dist - length) * stiffness);
        if pin == Some(a) {
            points[b] -= shift;
        } else if pin == Some(b) {
            points[a] += shift;
        } else {
            points[a] += shift * 0.5;
            points[b] -= shift * 0.5;
        }
    }
    for &(a, b, score) in edges {
        let stiffness = if pin == Some(a) || pin == Some(b) {
            0.36
        } else {
            0.07
        };
        adjust(
            points,
            a,
            b,
            180.0 - 28.0 * score.clamp(0.0, 1.0),
            stiffness,
            pin,
        );
    }
    for pass in 0..5 {
        let mut collision = false;
        for a in 0..points.len() {
            for b in a + 1..points.len() {
                let d2 = points[a].distance_sq(points[b]);
                if d2 < GAP * GAP {
                    collision = true;
                    adjust(points, a, b, GAP, 1.0, pin);
                } else if pass == 0 && d2 < 175.0 * 175.0 {
                    adjust(points, a, b, 175.0, 0.05, pin);
                }
            }
        }
        if !collision && pass > 0 {
            break;
        }
    }
    points
        .iter()
        .zip(before)
        .map(|(p, q)| p.distance(q))
        .fold(0.0, f32::max)
}

#[test]
fn dense_cluster_with_isolates_and_drag() {
    let mut p = vec![Pos2::ZERO; 32];
    let edges: Vec<_> = (0..12)
        .flat_map(|a| (a + 1..12).map(move |b| (a, b, 1.0)))
        .collect();
    for _ in 0..180 {
        step(&mut p, &edges, None);
    }
    for (i, a) in p.iter().enumerate() {
        assert!(a.to_vec2().length() < 700.0);
        for b in &p[..i] {
            assert!(a.distance(*b) > GAP * 0.95);
        }
    }
    let start = p[1];
    let target = Pos2::new(1200.0, 0.0);
    p[0] = target;
    for _ in 0..12 {
        step(&mut p, &edges, Some(0));
    }
    assert_eq!(p[0], target);
    assert!(p[1].x > start.x + 300.0);
}
