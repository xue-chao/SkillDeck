use slint::Image;
use std::fmt::Write as _;

pub fn svg(w: u32, h: u32, body: &str) -> Image {
    Image::load_from_svg_data(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">{body}</svg>"#).as_bytes()).unwrap_or_default()
}

pub fn plot(days: &[u32], light: bool, bars: bool) -> Image {
    let max = days.iter().max().copied().unwrap_or(0);
    if max == 0 {
        return Image::default();
    }
    let stroke = if light { "#248548" } else { "#a2f85c" };
    let mut body = String::new();
    let step = 600. / days.len() as f64;
    for (i, &n) in days.iter().enumerate() {
        let x = i as f64 * step;
        let height = n as f64 / max as f64 * 124.;
        let y = 130. - height;
        if bars {
            let _ = write!(
                body,
                r#"<rect x="{x:.1}" y="{y:.1}" width="{:.1}" height="{height:.1}" rx="1.5" fill="{stroke}"/>"#,
                step * 0.76
            );
        } else {
            let _ = write!(body, "{x:.1},{y:.1} ");
        }
    }
    if !bars {
        body = format!(
            r#"<polygon points="0,140 {body} 600,140" fill="{stroke}" opacity=".09"/><polyline points="{body}" stroke="{stroke}" stroke-linejoin="round" fill="none" stroke-width="6"/>"#
        );
    }
    svg(600, 140, &body)
}

pub fn ridge(light: bool) -> Image {
    let line = if light { "#2d9848" } else { "#a1fa53" };
    let bg = if light { "#f7fff9" } else { "#142016" };
    let mut svg_body = String::new();
    for j in 0..35 {
        let z = j as f64 / 34.;
        let mut pts = String::new();
        for i in 0..=88 {
            let x = i as f64 / 88.;
            let u = x + 0.19 * (z - 0.5);
            let peak = |a: f64, b: f64, c: f64, d: f64| {
                (-((u - a) / c).powi(2) - ((z - b) / d).powi(2)).exp()
            };
            let v = peak(0.56, 0.38, 0.14, 0.31) * 0.68
                + peak(0.28, 0.23, 0.13, 0.29) * 0.34
                + peak(0.91, 0.68, 0.18, 0.35) * 0.45
                + peak(0.35, 0.8, 0.19, 0.27) * 0.26;
            let fade = (x * 3.).min(1.);
            let y = 160.
                * (0.68 + 0.51 * z
                    - fade
                        * (v + 0.044 * (u * 25. + z * 14.).sin()
                            + 0.021 * (u * 46. - 8. * z).cos()));
            let _ = write!(pts, "{:.1},{y:.1} ", x * 600.);
        }
        let _ = write!(
            svg_body,
            r#"<polygon points="0,200 {pts} 600,200" fill="{bg}"/><polyline points="{pts}" stroke="{line}" stroke-opacity=".52" fill="none" stroke-width=".8"/>"#
        );
    }
    let overlay = if light { "#ffffff" } else { "#171a19" };
    let _ = write!(
        svg_body,
        r##"<defs><linearGradient id="fade"><stop stop-color="{overlay}"/><stop offset=".36" stop-color="{overlay}" stop-opacity=".05"/></linearGradient></defs><rect width="600" height="160" fill="url(#fade)"/>"##
    );
    svg(600, 160, &svg_body)
}
