//! A-B loop & frame stepping (adapted from Loafer19/vivi).

use crate::backend::player::Player;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Point {
    A,
    B,
}

fn point(p: &Player, name: &str) -> Option<f64> {
    p.get(name)
        .filter(|v| v != "no")
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
}

pub fn current_points(p: &Player) -> (Option<f64>, Option<f64>) {
    (point(p, "ab-loop-a"), point(p, "ab-loop-b"))
}

pub fn fmt(t: f64) -> String {
    let t = t.max(0.0);
    let cs = (t * 100.0).round() as u64;
    let (m, s, c) = (cs / 6000, cs / 100 % 60, cs % 100);
    if m >= 60 {
        format!("{}:{:02}:{:02}.{c:02}", m / 60, m % 60, s)
    } else {
        format!("{m}:{s:02}.{c:02}")
    }
}

pub fn state_text(a: Option<f64>, b: Option<f64>) -> String {
    match (a, b) {
        (Some(x), Some(y)) => format!("Loop {} → {}", fmt(x), fmt(y)),
        (Some(x), None) => format!("A = {} · set B", fmt(x)),
        (None, Some(y)) => format!("B = {} · set A", fmt(y)),
        _ => "Off".into(),
    }
}

pub fn set_point(p: &Player, which: Point) -> String {
    let Some(t) = p.get_f64("time-pos").filter(|v| v.is_finite() && *v >= 0.0) else {
        return "No active media".into();
    };
    let (a, b) = current_points(p);
    let (na, nb) = match which {
        Point::A => match b {
            Some(bv) if t > bv => (Some(bv), Some(t)),
            _ => (Some(t), b),
        },
        Point::B => match a {
            Some(av) if t < av => (Some(t), Some(av)),
            _ => (a, Some(t)),
        },
    };
    if let Some(av) = na {
        p.set("ab-loop-a", &format!("{av:.3}"));
    }
    if let Some(bv) = nb {
        p.set("ab-loop-b", &format!("{bv:.3}"));
    }
    state_text(na, nb)
}

pub fn clear(p: &Player) {
    p.set("ab-loop-a", "no");
    p.set("ab-loop-b", "no");
}

pub fn cycle(p: &Player) -> String {
    let (a, b) = current_points(p);
    match (a, b) {
        (None, None) => set_point(p, Point::A),
        (Some(_), None) => set_point(p, Point::B),
        _ => {
            clear(p);
            "A-B Loop cleared".into()
        }
    }
}
